//! hoadondientu (GDT) client: log in, then read a company's invoice lists.
//!
//! Everything runs in-process against the public tax portal, the same endpoints
//! the old Next.js app proxied. The portal is slow and rate limited, so pages are
//! fetched one at a time, paced by how the portal is currently answering.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::NaiveDate;
use serde_json::Value;

use crate::application::FetchProgress;
use crate::domain::{DateRange, Invoice, InvoiceSide, InvoiceStatus, RelatedInvoice};

use super::captcha;
use super::sqlite::PendingDetail;

const BASE_URL: &str = "https://hoadondientu.gdt.gov.vn/api";
/// Rows asked per list request. The old app used 25, which is four times as many
/// requests for the same month, so we ask for more and fall back to 25 if the
/// portal refuses the page size.
const PAGE_SIZE: usize = 100;
/// What to fall back to when a request with `PAGE_SIZE` fails.
const FALLBACK_PAGE_SIZE: usize = 25;
/// Runaway guard only: a very large month can take thousands of pages when
/// the portal falls back to 25 rows, so this is far above any real range.
const MAX_PAGES: usize = 100_000;
/// How many times one page is asked again after a 429 before the read gives up.
const MAX_RETRIES: u32 = 5;

/// One request at a time per account, spaced apart: normal mode lets
/// companies run in parallel. A 429 cools down only that account; 429s from two
/// accounts without a success in between are an IP block, so the gate switches
/// to one global queue and cool down until a run of successes clears it.
struct RateGate {
    interval: Duration,
    base_cooldown: Duration,
    max_cooldown: Duration,
    detect_window: Duration,
    request: Mutex<()>,
    state: Mutex<GateState>,
}

struct GateSlot<'a> {
    _global: Option<MutexGuard<'a, ()>>,
}

struct GateState {
    global_next_at: Instant,
    ip_blocked: bool,
    global_cooldown_until: Instant,
    global_strikes: u32,
    global_ok_streak: u32,
    last_rate_limit: Option<(String, Instant)>,
    accounts: HashMap<String, AccountState>,
}

#[derive(Default)]
struct AccountState {
    next_at: Option<Instant>,
    cooldown_until: Option<Instant>,
    strikes: u32,
    ok_streak: u32,
}

impl RateGate {
    fn new() -> Self {
        Self::with_timings(
            REQUEST_INTERVAL,
            FIRST_COOLDOWN,
            MAX_COOLDOWN,
            DETECT_WINDOW,
        )
    }

    fn with_timings(
        interval: Duration,
        base_cooldown: Duration,
        max_cooldown: Duration,
        detect_window: Duration,
    ) -> Self {
        let now = Instant::now();
        Self {
            interval,
            base_cooldown,
            max_cooldown,
            detect_window,
            request: Mutex::new(()),
            state: Mutex::new(GateState {
                global_next_at: now,
                ip_blocked: false,
                global_cooldown_until: now,
                global_strikes: 0,
                global_ok_streak: 0,
                last_rate_limit: None,
                accounts: HashMap::new(),
            }),
        }
    }

    fn cooldown_for(&self, strikes: u32) -> Duration {
        let shift = strikes.saturating_sub(1).min(2);
        (self.base_cooldown * (1u32 << shift)).min(self.max_cooldown)
    }

    fn cooldown_wait(&self, state: &GateState, account: &str, now: Instant) -> Option<Instant> {
        let mut until = state.global_cooldown_until;
        if let Some(acc) = state.accounts.get(account)
            && let Some(account_until) = acc.cooldown_until
        {
            until = until.max(account_until);
        }
        (until > now).then_some(until)
    }

    /// Waits out any cooldown without holding a lock, then reserves this call's
    /// slot. In normal mode only this account is paced; when an IP block is
    /// detected every company goes through one global request lock.
    fn acquire(&self, account: &str) -> GateSlot<'_> {
        self.acquire_interruptible(account, None)
            .expect("a gate without a stop flag cannot stop")
    }

    /// Same as `acquire`, but a cancel flag interrupts the cooldown sleep and
    /// refuses the request before it is sent.
    fn acquire_interruptible(
        &self,
        account: &str,
        stop: Option<&AtomicBool>,
    ) -> Option<GateSlot<'_>> {
        loop {
            if stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
                return None;
            }
            let wait = {
                let state = self
                    .state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                let now = Instant::now();
                self.cooldown_wait(&state, account, now)
                    .map_or(Duration::ZERO, |until| {
                        until.saturating_duration_since(now)
                    })
            };
            if !wait.is_zero() && !sleep_unless_stopped(stop, wait) {
                return None;
            }

            let ip_blocked = self
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .ip_blocked;
            if ip_blocked {
                let guard = self
                    .request
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                let spacing = {
                    let mut state = self
                        .state
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    let now = Instant::now();
                    if self.cooldown_wait(&state, account, now).is_some() {
                        None
                    } else {
                        let start = now.max(state.global_next_at);
                        state.global_next_at = start + self.interval;
                        Some(start.saturating_duration_since(now))
                    }
                };
                match spacing {
                    Some(wait) => {
                        if !wait.is_zero() && !sleep_unless_stopped(stop, wait) {
                            return None;
                        }
                        if stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
                            return None;
                        }
                        return Some(GateSlot {
                            _global: Some(guard),
                        });
                    }
                    None => {
                        drop(guard);
                        continue;
                    }
                }
            }

            let spacing = {
                let mut state = self
                    .state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                let now = Instant::now();
                if self.cooldown_wait(&state, account, now).is_some() {
                    None
                } else {
                    let acc = state.accounts.entry(account.to_string()).or_default();
                    let start = now.max(acc.next_at.unwrap_or(now));
                    acc.next_at = Some(start + self.interval);
                    Some(start.saturating_duration_since(now))
                }
            };
            let Some(wait) = spacing else {
                continue;
            };
            if !wait.is_zero() && !sleep_unless_stopped(stop, wait) {
                return None;
            }
            // Mode may have changed while sleeping: join the global queue or
            // wait the new cooldown instead of sending in parallel.
            let ready = {
                let state = self
                    .state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                let now = Instant::now();
                !state.ip_blocked && self.cooldown_wait(&state, account, now).is_none()
            };
            if ready {
                if stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
                    return None;
                }
                return Some(GateSlot { _global: None });
            }
        }
    }

    /// Records how the portal answered.
    fn finish(&self, account: &str, rate_limited: bool, ok: bool) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let now = Instant::now();
        if rate_limited {
            {
                let acc = state.accounts.entry(account.to_string()).or_default();
                acc.strikes = acc.strikes.saturating_add(1);
                acc.ok_streak = 0;
                let delay = self.cooldown_for(acc.strikes);
                acc.cooldown_until =
                    Some(acc.cooldown_until.map_or(now + delay, |old| old.max(now + delay)));
            }
            let cross_account = state.last_rate_limit.as_ref().is_some_and(
                |(previous, at)| {
                    previous != account && now.saturating_duration_since(*at) <= self.detect_window
                },
            );
            if state.ip_blocked || cross_account {
                if state.ip_blocked {
                    state.global_strikes = state.global_strikes.saturating_add(1);
                } else {
                    state.ip_blocked = true;
                    state.global_strikes = 1;
                }
                let global_delay = self.cooldown_for(state.global_strikes);
                state.global_cooldown_until =
                    state.global_cooldown_until.max(now + global_delay);
                state.global_ok_streak = 0;
            }
            state.last_rate_limit = Some((account.to_string(), now));
        } else if ok {
            // A different account still got through, so the last 429 was not
            // an IP-wide block: forget it so unrelated accounts do not escalate.
            if let Some((previous, _)) = &state.last_rate_limit
                && previous != account
            {
                state.last_rate_limit = None;
            }
            if let Some(acc) = state.accounts.get_mut(account) {
                acc.ok_streak += 1;
                if acc.ok_streak >= 10 {
                    acc.strikes = 0;
                    acc.cooldown_until = None;
                }
            }
            if state.ip_blocked {
                state.global_ok_streak += 1;
                if state.global_ok_streak >= 10 {
                    state.ip_blocked = false;
                    state.global_strikes = 0;
                    state.global_ok_streak = 0;
                    state.last_rate_limit = None;
                }
            }
        }
    }
}

/// Sleeps in short slices so a cancel flag stops a long cooldown wait quickly.
fn sleep_unless_stopped(stop: Option<&AtomicBool>, duration: Duration) -> bool {
    let mut left = duration;
    while !left.is_zero() {
        if stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
            return false;
        }
        let step = left.min(Duration::from_millis(50));
        std::thread::sleep(step);
        left = left.saturating_sub(step);
    }
    !stop.is_some_and(|stop| stop.load(Ordering::Relaxed))
}

/// Spacing between requests for one account (or for all accounts while an IP
/// block is detected). The old app used a flat 1.2s per request.
#[cfg(test)]
const REQUEST_INTERVAL: Duration = Duration::from_millis(1);
#[cfg(not(test))]
const REQUEST_INTERVAL: Duration = Duration::from_millis(1200);
/// First pause after a 429, doubled per strike up to the cap.
#[cfg(test)]
const FIRST_COOLDOWN: Duration = Duration::from_millis(20);
#[cfg(not(test))]
const FIRST_COOLDOWN: Duration = Duration::from_secs(60);
#[cfg(test)]
const MAX_COOLDOWN: Duration = Duration::from_millis(80);
#[cfg(not(test))]
const MAX_COOLDOWN: Duration = Duration::from_secs(300);
/// Window in which 429s from two accounts are taken as an IP-wide block.
#[cfg(test)]
const DETECT_WINDOW: Duration = Duration::from_millis(500);
#[cfg(not(test))]
const DETECT_WINDOW: Duration = Duration::from_secs(120);

impl InvoiceSide {
    fn path(self) -> &'static str {
        match self {
            Self::Sold => "sold",
            Self::Purchase => "purchase",
        }
    }

    /// The `action` header the portal expects for this search screen.
    fn action(self) -> &'static str {
        match self {
            Self::Sold => "Tìm kiếm (hóa đơn bán ra)",
            Self::Purchase => "Tìm kiếm (hóa đơn mua vào)",
        }
    }
}

/// Why a portal call failed, as the user reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GdtError(pub String);

impl std::fmt::Display for GdtError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

type GdtResult<T> = Result<T, GdtError>;

/// The two invoice API families the portal serves: regular e-invoices and
/// cash-register (POS) invoices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GdtSource {
    Query,
    ScoQuery,
}

impl GdtSource {
    pub fn api(self) -> &'static str {
        match self {
            Self::Query => "query",
            Self::ScoQuery => "sco-query",
        }
    }

    /// Cash-register invoices carry `M` at the type position of their ký hiệu
    /// (after the optional leading mẫu số digit), the portal's own rule.
    pub fn of_symbol(symbol: &str) -> Self {
        let chars: Vec<char> = symbol.trim().chars().collect();
        if chars.len() < 4 {
            return Self::Query;
        }
        let position = if chars[0].is_ascii_digit() { 4 } else { 3 };
        if chars
            .get(position)
            .is_some_and(|ch| ch.eq_ignore_ascii_case(&'M'))
        {
            Self::ScoQuery
        } else {
            Self::Query
        }
    }

    /// Max 10 days inclusive per request for `sco-query`; regular queries take
    /// the range as given (the caller already walks it month by month).
    pub fn ranges(self, range: DateRange) -> Vec<DateRange> {
        if self == Self::Query {
            return vec![range];
        }
        const MAX_DAYS: i64 = 10;
        let mut ranges = Vec::new();
        for month in range.chunks_by_month() {
            let mut from = month.from;
            while from <= month.to {
                let to = (from + chrono::Duration::days(MAX_DAYS - 1)).min(month.to);
                ranges.push(DateRange::new(from, to));
                let Some(next) = to.succ_opt() else {
                    break;
                };
                from = next;
            }
        }
        ranges
    }
}

pub struct GdtClient {
    base: String,
    agent: ureq::Agent,
    gate: RateGate,
}

impl Default for GdtClient {
    fn default() -> Self {
        Self::new(BASE_URL)
    }
}

impl GdtClient {
    pub fn new(base: impl Into<String>) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(60)))
            // Read the portal's own message instead of surfacing a bare status.
            .http_status_as_error(false)
            .build();
        Self {
            base: base.into(),
            agent: config.into(),
            gate: RateGate::new(),
        }
    }

    /// Logs in with an auto-solved captcha and returns the session token.
    ///
    /// Only a captcha or overload failure is retried: retrying bad credentials
    /// locks the user's tax account.
    pub fn login(&self, username: &str, password: &str) -> GdtResult<String> {
        let mut last_error = GdtError("Đăng nhập không thành công".into());
        for attempt in 0..3 {
            let (key, value) = self.solved_captcha(username, None, None)?;
            let body = serde_json::json!({
                "username": username.trim(),
                "password": password,
                "ckey": key,
                "cvalue": value,
            })
            .to_string();
            let (status, text) = self.post_json(
                username,
                None,
                &format!("{}/security-taxpayer/authenticate", self.base),
                &body,
            )?;
            let json: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            if (200..300).contains(&status) {
                let token = json["token"].as_str().unwrap_or_default().to_string();
                if !token.is_empty() {
                    return Ok(token);
                }
            }
            last_error = GdtError(portal_message(&json, &text, status));
            if !is_retryable(&last_error.0) {
                break;
            }
            std::thread::sleep(Duration::from_millis(500 * (attempt + 1) as u64));
        }
        Err(last_error)
    }

    /// Every invoice of `side` issued in `range`, all pages, from one portal
    /// source (`query` or `sco-query`). SCO ranges are split by the caller.
    pub fn invoices(
        &self,
        token: &str,
        company_id: &str,
        side: InvoiceSide,
        range: DateRange,
        source: GdtSource,
        progress: &FetchProgress,
        stop: &AtomicBool,
        mut on_page: impl FnMut(&[Invoice]) -> GdtResult<()>,
    ) -> GdtResult<()> {
        let search = format!(
            "tdlap=ge={}T00:00:00;tdlap=le={}T23:59:59",
            range.from.format("%d/%m/%Y"),
            range.to.format("%d/%m/%Y"),
        );
        let action = percent_encode(side.action());
        let base = format!(
            "{}/{}/invoices/{}?sort=tdlap:desc",
            self.base,
            source.api(),
            side.path()
        );

        let mut state: Option<String> = None;
        let mut size = PAGE_SIZE;
        let mut retries = 0;
        let mut expected_added = false;

        for _ in 0..MAX_PAGES {
            if stop.load(Ordering::Relaxed) {
                return Err(GdtError("Đã hủy".into()));
            }
            let mut page_url = match &state {
                Some(state) => format!("{base}&size={size}&search={search}&state={state}"),
                None => format!("{base}&size={size}&search={search}"),
            };
            // SCO list requests need a fresh search captcha on every page and retry.
            if source == GdtSource::ScoQuery {
                let (key, value) = self.solved_captcha(token, Some(token), Some(stop))?;
                page_url.push_str(&format!(
                    "&ckey={}&cvalue={}",
                    percent_encode(&key),
                    percent_encode(&value)
                ));
            }
            let headers = [
                ("authorization", format!("Bearer {token}")),
                ("end-point", "/tra-cuu/tra-cuu-hoa-don".to_string()),
                ("action", action.clone()),
            ];
            let (status, text) = self.get(token, Some(stop), &page_url, &headers)?;
            let json: Value = serde_json::from_str(&text).unwrap_or(Value::Null);

            if !(200..300).contains(&status) {
                let message = portal_message(&json, &text, status);
                let rate_limited = status == 429 || status == 503 || is_rate_limit(&message);
                // A 429 is the portal throttling us, not refusing the page size:
                // shrinking the page would only multiply the requests.
                if !rate_limited && size > FALLBACK_PAGE_SIZE {
                    // Try this page again with the page size the old app used.
                    size = FALLBACK_PAGE_SIZE;
                    continue;
                }
                // A rate-limited or overloaded portal is worth waiting out: one
                // 429 should not throw away a whole range. SCO answers 400 for a
                // stale/incorrect search captcha too, so try with a fresh one.
                let retryable =
                    is_retryable(&message) || (source == GdtSource::ScoQuery && status == 400);
                if retryable && retries < MAX_RETRIES {
                    retries += 1;
                    continue;
                }
                return Err(GdtError(message));
            }
            // An answer without `datas` is the portal's error shape, not an
            // empty range, so it must not be written as "no invoices".
            let Some(rows) = json["datas"].as_array().cloned() else {
                return Err(GdtError(portal_message(&json, &text, status)));
            };
            // The portal's own count, for the progress bar. It is an estimate:
            // paging follows `state`, never this number. Add it once per
            // source/chunk call so multi-source and multi-month reads sum up.
            if !expected_added && let Some(total) = json["total"].as_u64() {
                progress.add_expected(total as usize);
                expected_added = total > 0;
            }
            let next_state = json["state"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let repeated = state.is_some() && next_state == state;
            // A repeated cursor with no rows is how the portal ends a range
            // whose last page was exactly full.
            if repeated && !rows.is_empty() {
                return Err(GdtError(
                    "Hệ thống thuế trả về cùng một trang hóa đơn".into(),
                ));
            }
            let page_invoices = invoices_from_rows(company_id, &rows, side);
            progress.add_invoices(&page_invoices);
            on_page(&page_invoices)?;
            if next_state.is_none() || repeated {
                return Ok(());
            }
            state = next_state;
            retries = 0;
        }
        Err(GdtError(
            "Hệ thống thuế trả về quá nhiều trang hóa đơn".into(),
        ))
    }

    /// One invoice's detail (line items, totals, tax) as the portal sends it.
    ///
    /// The detail endpoint identifies an invoice by seller MST, symbol, number
    /// and mẫu số, which is why those four are stored with every row.
    pub fn detail(
        &self,
        token: &str,
        source: GdtSource,
        invoice: &PendingDetail,
        stop: Option<&AtomicBool>,
    ) -> GdtResult<String> {
        let url = format!(
            "{}/{}/invoices/detail?nbmst={}&khhdon={}&shdon={}&khmshdon={}",
            self.base,
            source.api(),
            percent_encode(&invoice.seller_tax_code),
            percent_encode(&invoice.symbol),
            percent_encode(&invoice.number),
            percent_encode(&invoice.symbol_template),
        );
        let (status, text) = self.get(
            token,
            stop,
            &url,
            &[
                ("authorization", format!("Bearer {token}")),
                ("end-point", "/tra-cuu/tra-cuu-hoa-don".to_string()),
                ("action", percent_encode("Xem chi tiết")),
            ],
        )?;
        let json: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if !(200..300).contains(&status)
            || json.get("message").is_some()
            || json.get("error").is_some()
        {
            return Err(GdtError(portal_message(&json, &text, status)));
        }
        Ok(text)
    }

    /// One invoice's original XML, as the portal's `export-xml` answers it.
    ///
    /// Some invoices come back zipped (the portal ships attachments that way),
    /// and a missing original is reported as a JSON body, so both are unpacked
    /// here and the callers only ever see XML or an error.
    pub fn export_xml(
        &self,
        token: &str,
        source: GdtSource,
        invoice: &PendingDetail,
        stop: Option<&AtomicBool>,
    ) -> GdtResult<Vec<u8>> {
        let url = format!(
            "{}/{}/invoices/export-xml?nbmst={}&khhdon={}&shdon={}&khmshdon={}",
            self.base,
            source.api(),
            percent_encode(&invoice.seller_tax_code),
            percent_encode(&invoice.symbol),
            percent_encode(&invoice.number),
            percent_encode(&invoice.symbol_template),
        );
        let (status, bytes) = self.get_bytes(
            token,
            stop,
            &url,
            &[
                ("authorization", format!("Bearer {token}")),
                ("end-point", "/tra-cuu/tra-cuu-hoa-don".to_string()),
                ("action", percent_encode("Tải hóa đơn")),
            ],
        )?;
        let text = String::from_utf8_lossy(&bytes);
        let json: Value = serde_json::from_str(text.trim()).unwrap_or(Value::Null);
        if !(200..300).contains(&status)
            || json.get("message").is_some()
            || json.get("error").is_some()
        {
            return Err(GdtError(portal_message(&json, &text, status)));
        }
        // A zip without an XML in it is not this invoice's original either.
        match unzip_xml(&bytes) {
            Some(Ok(xml)) => Ok(xml),
            Some(Err(message)) => Err(GdtError(message)),
            None => Ok(bytes),
        }
    }

    /// GET that keeps the body as bytes, for the endpoints that answer a file.
    fn get_bytes(
        &self,
        account: &str,
        stop: Option<&AtomicBool>,
        url: &str,
        extra: &[(&str, String)],
    ) -> GdtResult<(u16, Vec<u8>)> {
        let Some(_guard) = self.gate.acquire_interruptible(account, stop) else {
            return Err(GdtError("Đã hủy".into()));
        };
        let started = Instant::now();
        let mut request = portal_headers(self.agent.get(url));
        for (name, value) in extra {
            request = request.header(*name, value.as_str());
        }
        let mut response = request.call().map_err(net)?;
        let status = response.status().as_u16();
        let bytes = response.body_mut().read_to_vec().map_err(net)?;
        let limited = status == 429
            || status == 503
            || (status >= 400 && is_rate_limit(&String::from_utf8_lossy(&bytes)));
        self.gate
            .finish(account, limited, status >= 200 && status < 300);
        log_call("GET", url, status, bytes.len(), started, &bytes);
        Ok((status, bytes))
    }

    /// A captcha the bundled model can read, retried while it cannot. Login
    /// captchas are anonymous; SCO list captchas travel with the session token.
    fn solved_captcha(
        &self,
        account: &str,
        token: Option<&str>,
        stop: Option<&AtomicBool>,
    ) -> GdtResult<(String, String)> {
        for attempt in 0..6 {
            let headers: Vec<(&str, String)> = token
                .map(|token| vec![("authorization", format!("Bearer {token}"))])
                .unwrap_or_default();
            let (status, text) =
                self.get(account, stop, &format!("{}/captcha", self.base), &headers)?;
            if !(200..300).contains(&status) {
                return Err(GdtError(format!("Lỗi khi tải mã xác nhận ({status})")));
            }
            let json: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let key = json["key"].as_str().unwrap_or_default();
            if let Some(solved) = json["content"].as_str().and_then(captcha::solve) {
                return Ok((key.to_string(), solved));
            }
            if attempt < 5 {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        Err(GdtError(
            "Không đọc được mã xác nhận của hệ thống thuế".into(),
        ))
    }

    /// GET with the headers every portal endpoint expects, plus `extra`.
    fn get(
        &self,
        account: &str,
        stop: Option<&AtomicBool>,
        url: &str,
        extra: &[(&str, String)],
    ) -> GdtResult<(u16, String)> {
        let Some(_guard) = self.gate.acquire_interruptible(account, stop) else {
            return Err(GdtError("Đã hủy".into()));
        };
        let started = Instant::now();
        let mut request = portal_headers(self.agent.get(url));
        for (name, value) in extra {
            request = request.header(*name, value.as_str());
        }
        let mut response = request.call().map_err(net)?;
        let status = response.status().as_u16();
        let text = response.body_mut().read_to_string().map_err(net)?;
        let limited = status == 429 || status == 503 || (status >= 400 && is_rate_limit(&text));
        self.gate
            .finish(account, limited, status >= 200 && status < 300);
        log_call("GET", url, status, text.len(), started, text.as_bytes());
        Ok((status, text))
    }

    fn post_json(
        &self,
        account: &str,
        stop: Option<&AtomicBool>,
        url: &str,
        body: &str,
    ) -> GdtResult<(u16, String)> {
        let Some(_guard) = self.gate.acquire_interruptible(account, stop) else {
            return Err(GdtError("Đã hủy".into()));
        };
        let started = Instant::now();
        let request = portal_headers(self.agent.post(url))
            .header("content-type", "application/json;charset=UTF-8")
            .header("referer", "https://hoadondientu.gdt.gov.vn/")
            .header("origin", "https://hoadondientu.gdt.gov.vn");
        let mut response = request.send(body).map_err(net)?;
        let status = response.status().as_u16();
        let text = response.body_mut().read_to_string().map_err(net)?;
        let limited = status == 429 || status == 503 || (status >= 400 && is_rate_limit(&text));
        self.gate
            .finish(account, limited, status >= 200 && status < 300);
        log_call("POST", url, status, text.len(), started, text.as_bytes());
        Ok((status, text))
    }
}

fn portal_headers<B>(request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
    request
        .header("accept", "application/json, text/plain, */*")
        .header("request-id", request_id())
        .header("end-point", "/")
}

/// Where this run's portal calls are written. Always on, in the app's data
/// folder, so a user who never sees a terminal can still read what the portal
/// answered; emptied at the first call of a run so it never grows across runs.
/// `KTA_HTTP_LOG=<path>` writes elsewhere and `KTA_HTTP_LOG=0` turns it off.
pub fn http_log_path() -> Option<PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| {
        let setting = std::env::var("KTA_HTTP_LOG").unwrap_or_else(|_| "1".to_string());
        if setting == "0" {
            return None;
        }
        let path = if setting == "1" {
            dirs::data_dir()?.join("kta").join("http.log")
        } else {
            PathBuf::from(setting)
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&path, "");
        Some(path)
    })
    .as_ref()
    .cloned()
}

/// One line per portal call — method, status, time, size, URL, and the answer
/// when it is not a 2xx — so a 429 storm reads like a network tab after the
/// fact. Request bodies are never written: the login one carries the password.
pub(super) fn log_call(
    method: &str,
    url: &str,
    status: u16,
    bytes: usize,
    started: Instant,
    body: &[u8],
) {
    let Some(path) = http_log_path() else {
        return;
    };
    let mut line = format!(
        "{} {method} {status} {:>5}ms {:>7}b {url}",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
        started.elapsed().as_millis(),
        bytes,
    );
    if !(200..300).contains(&status) {
        // One line per call: a megabyte of XML would be cut here anyway.
        let answer: String = String::from_utf8_lossy(&body[..body.len().min(1200)])
            .trim()
            .chars()
            .take(300)
            .collect();
        if !answer.is_empty() {
            line.push_str("  <- ");
            line.push_str(&answer);
        }
    }
    line.push('\n');
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

fn net(error: ureq::Error) -> GdtError {
    GdtError(format!("Không kết nối được hệ thống thuế: {error}"))
}

/// The first `.xml` inside a zip, or `None` when the payload is not a zip.
fn unzip_xml(bytes: &[u8]) -> Option<Result<Vec<u8>, String>> {
    if !bytes.starts_with(b"PK") {
        return None;
    }
    let mut archive = match zip::ZipArchive::new(std::io::Cursor::new(bytes)) {
        Ok(archive) => archive,
        Err(error) => return Some(Err(format!("Không mở được tệp nén của hóa đơn: {error}"))),
    };
    let found = (0..archive.len()).find(|index| {
        archive
            .by_index(*index)
            .map(|file| !file.is_dir() && file.name().to_lowercase().ends_with(".xml"))
            .unwrap_or(false)
    });
    let Some(found) = found else {
        return Some(Err("Tệp nén của hóa đơn không có XML".into()));
    };
    let mut file = match archive.by_index(found) {
        Ok(file) => file,
        Err(error) => return Some(Err(format!("Không đọc được tệp nén của hóa đơn: {error}"))),
    };
    let mut xml = Vec::new();
    match std::io::Read::read_to_end(&mut file, &mut xml) {
        Ok(_) => Some(Ok(xml)),
        Err(error) => Some(Err(format!("Không đọc được XML của hóa đơn: {error}"))),
    }
}

/// The portal's own verdict that this invoice has no original XML we may read.
/// Asking a second time gets the same answer, so the JSON detail becomes the
/// record instead of the file being retried forever.
pub fn xml_missing(message: &str) -> bool {
    let message = message.to_lowercase();
    [
        "không tồn tại",
        "hồ sơ gốc không tồn tại",
        "không có quyền tải hóa đơn",
        "không có quyền",
        "không tìm thấy",
        "bản ghi không tồn tại",
        "chưa có thông tin",
    ]
    .iter()
    .any(|needle| message.contains(needle))
}

/// The portal answers `{message}` or `{error}`; anything else is shown raw.
fn portal_message(json: &Value, text: &str, status: u16) -> String {
    for key in ["message", "error"] {
        if let Some(message) = json[key].as_str().filter(|m| !m.trim().is_empty()) {
            return message.to_string();
        }
    }
    let text = text.trim();
    if text.is_empty() {
        format!("Lỗi hệ thống thuế ({status})")
    } else {
        text.to_string()
    }
}

/// The session token was missing, rejected or expired: log in again and retry.
pub fn is_auth_error(message: &str) -> bool {
    let message = message.to_lowercase();
    [
        "401",
        "403",
        "unauthorized",
        "forbidden",
        "phiên",
        "hết hạn",
        "chưa đăng nhập",
    ]
    .iter()
    .any(|needle| message.contains(needle))
}

/// Captcha and overload failures are worth another try; credentials are not.
pub fn is_retryable(message: &str) -> bool {
    is_rate_limit(message) || {
        let message = message.to_lowercase();
        [
            "captcha",
            "mã xác thực",
            "mã xác nhận",
            "service unavailable",
            "bad gateway",
            "gateway timeout",
            "temporarily unavailable",
        ]
        .iter()
        .any(|needle| message.contains(needle))
    }
}

/// The portal is rate-limiting this IP/account; the read should be requeued
/// later instead of hammering it.
pub fn is_rate_limit(message: &str) -> bool {
    let message = message.to_lowercase();
    ["429", "quá tải", "too many requests"]
        .iter()
        .any(|needle| message.contains(needle))
}

/// Transient failures worth retrying for a long time: rate limits, captcha
/// hiccups, temporary gateway errors and network problems.
pub fn is_transient(message: &str) -> bool {
    if is_retryable(message) {
        return true;
    }
    let message = message.to_lowercase();
    [
        "không kết nối được",
        "timed out",
        "timeout",
        "connection refused",
        "connection reset",
        "connection closed",
        "service unavailable",
        "bad gateway",
        "gateway timeout",
        "temporarily unavailable",
        "tạm thời không",
    ]
    .iter()
    .any(|needle| message.contains(needle))
}

/// Maps a portal page's rows, skipping only rows no date can place in the table.
fn invoices_from_rows(company_id: &str, rows: &[Value], side: InvoiceSide) -> Vec<Invoice> {
    rows.iter()
        .filter_map(|row| invoice_from_row(company_id, row, side))
        .collect()
}

/// One list row as the domain invoice. A row without any readable date is
/// skipped: the table filters by issue date and cannot place it in a range.
fn invoice_from_row(company_id: &str, row: &Value, side: InvoiceSide) -> Option<Invoice> {
    let number = text(row, "shdon");
    let symbol = text(row, "khhdon");
    // The portal's list row may leave `tdlap` empty for some invoices. The
    // billing month (`thlap`) and the creation stamps still place the row in
    // its month instead of silently losing it from the table.
    let issued_on = date(&text(row, "tdlap"))
        .or_else(|| month_date(&text(row, "thlap")))
        .or_else(|| date(&text(row, "ntao")))
        .or_else(|| date(&text(row, "ncnhat")))?;
    // The partner is whoever is on the other side of the trade.
    let (partner_name, partner_tax_code) = match side {
        InvoiceSide::Sold => (text(row, "nmten"), text(row, "nmmst")),
        InvoiceSide::Purchase => (text(row, "nbten"), text(row, "nbmst")),
    };
    let symbol_template = match text(row, "khmshdon") {
        template if !template.is_empty() => template,
        // The old app's fallback: the leading digit of the symbol is the mẫu số.
        _ => match symbol.chars().next() {
            Some(first) if first.is_ascii_digit() => first.to_string(),
            _ => "1".to_string(),
        },
    };
    let id = match text(row, "id") {
        id if !id.is_empty() => id,
        _ => format!("{}-{}-{}", text(row, "nbmst"), symbol, number),
    };
    Some(Invoice {
        id,
        company_id: company_id.to_string(),
        side,
        number,
        symbol,
        symbol_template,
        seller_tax_code: text(row, "nbmst"),
        issued_on,
        partner_name,
        partner_tax_code,
        related: row
            .as_object()
            .map(RelatedInvoice::from_object)
            .unwrap_or_default(),
        status: status(row["tthai"].as_i64().unwrap_or(1)),
        total_vnd: row["tgtttbso"].as_f64().unwrap_or(0.0).max(0.0).round() as u64,
        detail_loaded: false,
        file_path: None,
    })
}

fn text(row: &Value, key: &str) -> String {
    match &row[key] {
        Value::String(value) => value.trim().to_string(),
        Value::Number(value) => value.to_string(),
        _ => String::new(),
    }
}

/// `tdlap` is a UTC stamp (`2025-01-31T17:00:00Z`), a bare local timestamp
/// (`2025-01-31T10:00:00`) or a Vietnamese date.
///
/// A UTC stamp is midnight in Vietnam written as the previous day at 17:00Z, so
/// taking its first ten characters would put every invoice one day early. The
/// shift is what the old app's `formatDate` did too.
fn date(value: &str) -> Option<NaiveDate> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if let Ok(stamp) = chrono::DateTime::parse_from_rfc3339(value) {
        return Some((stamp.naive_utc() + chrono::TimeDelta::hours(7)).date());
    }
    // Some providers send an offset without the colon (`+0700`) or a space
    // before it; both are the same instant and must shift to Vietnam time too.
    for format in ["%Y-%m-%dT%H:%M:%S%.f%z", "%Y-%m-%d %H:%M:%S%.f%z"] {
        if let Ok(stamp) = chrono::DateTime::parse_from_str(value, format) {
            return Some((stamp.naive_utc() + chrono::TimeDelta::hours(7)).date());
        }
    }
    let head: String = value.chars().take(10).collect();
    NaiveDate::parse_from_str(&head, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(&head, "%d/%m/%Y"))
        .ok()
}

/// `thlap` is the invoice's billing month as `YYYYMM`, used when `tdlap` is
/// missing; the first of that month keeps it inside the right period.
fn month_date(value: &str) -> Option<NaiveDate> {
    let digits: String = value.chars().filter(char::is_ascii_digit).collect();
    if digits.len() < 6 {
        return None;
    }
    let year = digits.get(0..4)?.parse().ok()?;
    let month = digits.get(4..6)?.parse().ok()?;
    NaiveDate::from_ymd_opt(year, month, 1)
}

/// `tthai`: 1 new, 2 replacement, 3 adjustment, 4 replaced, 5 adjusted, 6 cancelled.
fn status(tthai: i64) -> InvoiceStatus {
    match tthai {
        2 => InvoiceStatus::Replacement,
        3 => InvoiceStatus::Adjustment,
        4 => InvoiceStatus::Replaced,
        5 => InvoiceStatus::Adjusted,
        6 => InvoiceStatus::Cancelled,
        _ => InvoiceStatus::New,
    }
}

/// Random-ish request id in UUID shape; the portal only needs it to differ.
fn request_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() as u64)
        .unwrap_or_default();
    let hex = format!(
        "{nanos:016x}{:016x}",
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    format!(
        "{}-{}-4{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[13..16],
        &hex[16..20],
        &hex[20..32],
    )
}

/// `encodeURIComponent`, which is what the old app sent as the `action` header.
fn percent_encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => encoded.push(byte as char),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Shape of one `datas` row from `/api/query/invoices/{sold,purchase}`.
    fn row() -> Value {
        json!({
            "id": "6f1b2c3d-0000-4000-8000-00000000abcd",
            "nbmst": "0101248141",
            "nbten": "CÔNG TY BÁN",
            "nmmst": "0304043037",
            "nmten": "CÔNG TY MUA",
            "shdon": 12345,
            "khhdon": "1C25TAA",
            "tdlap": "2025-01-31T10:20:30",
            "tgtttbso": 1100000.0,
            "tthai": 3,
        })
    }

    #[test]
    fn pos_symbols_select_the_sco_query_source() {
        for symbol in ["C25MAA", "1C25MAA", "k25maa"] {
            assert_eq!(
                GdtSource::of_symbol(symbol),
                GdtSource::ScoQuery,
                "{symbol}"
            );
        }
        for symbol in ["K25THA", "1C25TAA", "K", ""] {
            assert_eq!(GdtSource::of_symbol(symbol), GdtSource::Query, "{symbol}");
        }
    }

    #[test]
    fn sco_ranges_stay_within_ten_days_and_month_boundaries() {
        let may = DateRange::new(
            NaiveDate::from_ymd_opt(2025, 5, 1).unwrap(),
            NaiveDate::from_ymd_opt(2025, 5, 31).unwrap(),
        );
        let chunks = GdtSource::ScoQuery.ranges(may);
        assert_eq!(chunks.len(), 4);
        assert_eq!(chunks[0].days(), 10);
        assert_eq!(chunks[1].days(), 10);
        assert_eq!(chunks[2].days(), 10);
        assert_eq!(chunks[3].days(), 1);
        assert!(chunks.iter().all(|chunk| chunk.days() <= 10));
        assert_eq!(chunks.first().unwrap().from, may.from);
        assert_eq!(chunks.last().unwrap().to, may.to);
        for pair in chunks.windows(2) {
            assert_eq!(pair[1].from, pair[0].to.succ_opt().unwrap());
        }
        assert_eq!(GdtSource::Query.ranges(may), vec![may]);

        // A cross-month choice keeps each month as its own group.
        let cross = DateRange::new(
            NaiveDate::from_ymd_opt(2025, 8, 30).unwrap(),
            NaiveDate::from_ymd_opt(2025, 9, 2).unwrap(),
        );
        let chunks = GdtSource::ScoQuery.ranges(cross);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].to, NaiveDate::from_ymd_opt(2025, 8, 31).unwrap());
        assert_eq!(chunks[1].from, NaiveDate::from_ymd_opt(2025, 9, 1).unwrap());
    }

    #[test]
    fn a_utc_stamp_is_read_in_vietnam_time() {
        // 17:00Z is midnight of the next day in Vietnam, which is the date the
        // invoice itself carries (`NLap`); taking the first ten characters of
        // the stamp would put every invoice one day early.
        let mut row = row();
        row["tdlap"] = json!("2026-08-13T17:00:00Z");
        let invoice = invoice_from_row("c1", &row, InvoiceSide::Purchase).expect("invoice");
        assert_eq!(
            invoice.issued_on,
            NaiveDate::from_ymd_opt(2026, 8, 14).unwrap()
        );
    }

    #[test]
    fn a_purchase_row_keeps_the_seller_as_the_partner() {
        let invoice = invoice_from_row("c1", &row(), InvoiceSide::Purchase).expect("mapped");
        assert_eq!(invoice.id, "6f1b2c3d-0000-4000-8000-00000000abcd");
        assert_eq!(invoice.company_id, "c1");
        assert_eq!(invoice.number, "12345");
        assert_eq!(invoice.symbol, "1C25TAA");
        assert_eq!(
            invoice.issued_on,
            NaiveDate::from_ymd_opt(2025, 1, 31).unwrap()
        );
        assert_eq!(invoice.partner_name, "CÔNG TY BÁN");
        assert_eq!(invoice.partner_tax_code, "0101248141");
        assert_eq!(invoice.status, InvoiceStatus::Adjustment);
        assert_eq!(invoice.total_vnd, 1_100_000);
    }

    #[test]
    fn a_row_carries_its_related_invoice_fields() {
        let mut row = row();
        row["khmshdgoc"] = json!("1");
        row["khhdgoc"] = json!("1C24TAA");
        row["shdgoc"] = json!("99");
        row["tdlhdgoc"] = json!("2025-01-30");
        row["gchdgoc"] = json!("Điều chỉnh giá");
        let invoice = invoice_from_row("c1", &row, InvoiceSide::Purchase).expect("mapped");
        assert_eq!(invoice.related.template, "1");
        assert_eq!(invoice.related.symbol, "1C24TAA");
        assert_eq!(invoice.related.number, "99");
        assert_eq!(
            invoice.related.issued_on,
            NaiveDate::from_ymd_opt(2025, 1, 30)
        );
        assert_eq!(invoice.related.reason, "Điều chỉnh giá");
    }

    #[test]
    fn a_sold_row_keeps_the_buyer_as_the_partner() {
        let invoice = invoice_from_row("c1", &row(), InvoiceSide::Sold).expect("mapped");
        assert_eq!(invoice.partner_name, "CÔNG TY MUA");
        assert_eq!(invoice.partner_tax_code, "0304043037");
    }

    #[test]
    fn a_row_without_a_date_cannot_be_shown() {
        let mut row = row();
        row["tdlap"] = json!("");
        assert!(invoice_from_row("c1", &row, InvoiceSide::Purchase).is_none());
    }

    #[test]
    fn a_row_with_no_issue_stamp_falls_back_to_its_billing_month_or_creation() {
        let mut row = row();
        row["tdlap"] = json!(null);
        row["thlap"] = json!(202506);
        let invoice = invoice_from_row("c1", &row, InvoiceSide::Purchase).expect("by thlap");
        assert_eq!(
            invoice.issued_on,
            NaiveDate::from_ymd_opt(2025, 6, 1).unwrap()
        );

        row.as_object_mut().unwrap().remove("thlap");
        row["ntao"] = json!("2025-07-09T06:52:09.797Z");
        let invoice = invoice_from_row("c1", &row, InvoiceSide::Purchase).expect("by ntao");
        assert_eq!(
            invoice.issued_on,
            NaiveDate::from_ymd_opt(2025, 7, 9).unwrap()
        );
    }

    #[test]
    fn a_stamp_with_a_colonless_offset_is_read_in_vietnam_time() {
        let mut row = row();
        row["tdlap"] = json!("2025-06-29T17:00:00+0000");
        let invoice = invoice_from_row("c1", &row, InvoiceSide::Purchase).expect("mapped");
        assert_eq!(
            invoice.issued_on,
            NaiveDate::from_ymd_opt(2025, 6, 30).unwrap()
        );
    }

    #[test]
    fn unreadable_rows_are_not_counted_as_invoices() {
        let mut bad = row();
        bad["tdlap"] = json!("");
        let rows = vec![row(), bad];
        let mapped = invoices_from_rows("c1", &rows, InvoiceSide::Purchase);
        assert_eq!(mapped.len(), 1);
    }

    #[test]
    fn a_row_without_an_id_falls_back_to_its_numbers() {
        let mut row = row();
        row["id"] = json!(null);
        let invoice = invoice_from_row("c1", &row, InvoiceSide::Purchase).expect("mapped");
        assert_eq!(invoice.id, "0101248141-1C25TAA-12345");
    }

    #[test]
    fn every_invoice_status_code_maps_to_a_label() {
        let statuses: Vec<InvoiceStatus> = (1..=6).map(status).collect();
        assert_eq!(
            statuses,
            vec![
                InvoiceStatus::New,
                InvoiceStatus::Replacement,
                InvoiceStatus::Adjustment,
                InvoiceStatus::Replaced,
                InvoiceStatus::Adjusted,
                InvoiceStatus::Cancelled,
            ]
        );
    }

    #[test]
    fn the_action_header_is_percent_encoded() {
        assert_eq!(
            percent_encode("Tìm kiếm (hóa đơn bán ra)"),
            "T%C3%ACm%20ki%E1%BA%BFm%20(h%C3%B3a%20%C4%91%C6%A1n%20b%C3%A1n%20ra)"
        );
    }

    #[test]
    #[ignore = "calls the live tax portal"]
    fn a_login_with_an_unknown_account_comes_back_with_the_portals_message() {
        let client = GdtClient::default();
        let started = std::time::Instant::now();
        let error = client
            .login("kta-does-not-exist-9f3a", "wrong-password")
            .expect_err("the portal cannot accept this account");
        println!("login error in {:?}: {error}", started.elapsed());
        assert!(!error.0.is_empty());
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "a failed login must come back quickly"
        );
    }

    #[test]
    #[ignore = "calls the live tax portal"]
    fn the_portal_answers_with_a_captcha_this_client_can_read() {
        let (key, value) = GdtClient::default()
            .solved_captcha("test", None, None)
            .expect("captcha");
        assert_eq!(key.len(), 24);
        assert_eq!(value.len(), 6);
        assert!(!value.contains('.'));
    }

    /// Each portal page reaches the caller as soon as it arrives, instead of
    /// waiting until the whole range has been paged through.
    #[test]
    fn list_pages_stream_to_the_caller() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("local server");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let bodies = [
                json!({"datas": [row()], "state": "next", "total": 2}).to_string(),
                {
                    let mut second = row();
                    second["id"] = json!("6f1b2c3d-0000-4000-8000-00000000abce");
                    second["shdon"] = json!(12346);
                    json!({"datas": [second], "total": 2}).to_string()
                },
            ];
            for body in bodies {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut request = [0u8; 4096];
                let _ = stream.read(&mut request);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).expect("write");
            }
        });

        let client = GdtClient::new(format!("http://{addr}"));
        let day = DateRange::new(
            NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
            NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
        );
        let progress = FetchProgress::default();
        let stop = AtomicBool::new(false);
        let pages = std::sync::Mutex::new(Vec::new());
        client
            .invoices(
                "token",
                "c1",
                InvoiceSide::Purchase,
                day,
                GdtSource::Query,
                &progress,
                &stop,
                |page| {
                    pages.lock().expect("lock").push(page.len());
                    Ok(())
                },
            )
            .expect("streamed range");
        server.join().expect("server ends");

        assert_eq!(*pages.lock().expect("lock"), vec![1, 1]);
        assert_eq!(progress.invoices(), 2);
    }

    #[test]
    fn a_single_page_answer_without_a_cursor_is_complete() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("local server");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request);
            let body = json!({"datas": [row()], "total": 1}).to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).expect("write");
        });
        let client = GdtClient::new(format!("http://{addr}"));
        let day = DateRange::new(
            NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
            NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
        );
        client
            .invoices(
                "token",
                "c1",
                InvoiceSide::Purchase,
                day,
                GdtSource::Query,
                &FetchProgress::default(),
                &AtomicBool::new(false),
                |_| Ok(()),
            )
            .expect("single page");
        server.join().expect("server ends");
    }

    #[test]
    fn a_repeated_cursor_with_no_rows_ends_the_range() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("local server");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let bodies = [
                json!({"datas": [row()], "state": "same", "total": 1}).to_string(),
                json!({"datas": [], "state": "same", "total": 1}).to_string(),
            ];
            for body in bodies {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut request = [0u8; 4096];
                let _ = stream.read(&mut request);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).expect("write");
            }
        });
        let client = GdtClient::new(format!("http://{addr}"));
        let day = DateRange::new(
            NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
            NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
        );
        client
            .invoices(
                "token",
                "c1",
                InvoiceSide::Purchase,
                day,
                GdtSource::Query,
                &FetchProgress::default(),
                &AtomicBool::new(false),
                |_| Ok(()),
            )
            .expect("end page with same cursor");
        server.join().expect("server ends");
    }

    #[test]
    fn a_repeated_page_cursor_stops_instead_of_looping() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("local server");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut request = [0u8; 4096];
                let _ = stream.read(&mut request);
                let body = json!({"datas": [row()], "state": "same", "total": 2}).to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).expect("write");
            }
        });
        let client = GdtClient::new(format!("http://{addr}"));
        let day = DateRange::new(
            NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
            NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
        );
        let error = client
            .invoices(
                "token",
                "c1",
                InvoiceSide::Purchase,
                day,
                GdtSource::Query,
                &FetchProgress::default(),
                &AtomicBool::new(false),
                |_| Ok(()),
            )
            .expect_err("the repeated cursor is refused");
        server.join().expect("server ends");
        assert!(error.0.contains("cùng một trang"), "{}", error.0);
    }

    #[test]
    fn an_expired_session_is_told_apart_from_a_bad_password() {
        assert!(is_auth_error("401 Unauthorized"));
        assert!(is_auth_error("Phiên làm việc đã hết hạn"));
        assert!(!is_auth_error("Tên đăng nhập hoặc mật khẩu không đúng"));
    }

    #[test]
    fn only_captcha_and_overload_answers_are_retried() {
        assert!(is_retryable("Mã xác nhận không đúng"));
        assert!(is_retryable("429 Too Many Requests"));
        assert!(!is_retryable("Tên đăng nhập hoặc mật khẩu không đúng"));
    }

    #[test]
    fn one_429_cools_down_only_that_account() {
        let gate = std::sync::Arc::new(RateGate::with_timings(
            Duration::from_millis(1),
            Duration::from_millis(40),
            Duration::from_millis(160),
            Duration::from_millis(500),
        ));
        {
            let _slot = gate.acquire("company-a");
            gate.finish("company-a", true, false);
        }
        let other_started = Instant::now();
        {
            let _slot = gate.acquire("company-b");
            gate.finish("company-b", false, true);
        }
        assert!(
            other_started.elapsed() < Duration::from_millis(30),
            "another company is not blocked by one account's 429: {:?}",
            other_started.elapsed()
        );
        let blocked_started = Instant::now();
        {
            let _slot = gate.acquire("company-a");
            gate.finish("company-a", false, true);
        }
        assert!(
            blocked_started.elapsed() >= Duration::from_millis(30),
            "the rate-limited account waits out its cooldown: {:?}",
            blocked_started.elapsed()
        );
    }

    #[test]
    fn rate_limits_from_two_accounts_cool_down_the_whole_ip() {
        let gate = std::sync::Arc::new(RateGate::with_timings(
            Duration::from_millis(1),
            Duration::from_millis(40),
            Duration::from_millis(160),
            Duration::from_millis(500),
        ));
        {
            let _slot = gate.acquire("company-a");
            gate.finish("company-a", true, false);
        }
        {
            let _slot = gate.acquire("company-b");
            gate.finish("company-b", true, false);
        }
        assert!(gate.state.lock().expect("lock").ip_blocked);
        let started = Instant::now();
        {
            let _slot = gate.acquire("company-c");
            gate.finish("company-c", false, true);
        }
        assert!(
            started.elapsed() >= Duration::from_millis(30),
            "a third company waits for the IP-wide cooldown: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_cancel_interrupts_a_cooldown_wait() {
        let gate = std::sync::Arc::new(RateGate::with_timings(
            Duration::from_millis(1),
            Duration::from_secs(5),
            Duration::from_secs(10),
            Duration::from_millis(500),
        ));
        {
            let _slot = gate.acquire("company-a");
            gate.finish("company-a", true, false);
        }
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let gate_bg = gate.clone();
        let stop_bg = stop.clone();
        let started = Instant::now();
        let handle = std::thread::spawn(move || {
            let slot = gate_bg.acquire_interruptible("company-a", Some(&stop_bg));
            assert!(slot.is_none(), "the cancelled call must not be sent");
        });
        std::thread::sleep(Duration::from_millis(30));
        stop.store(true, Ordering::Relaxed);
        handle.join().expect("cancel thread ends");
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "cancel breaks the 5s cooldown wait quickly: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn ten_successes_return_to_parallel_companies() {
        let gate = std::sync::Arc::new(RateGate::with_timings(
            Duration::from_millis(1),
            Duration::from_millis(10),
            Duration::from_millis(20),
            Duration::from_millis(500),
        ));
        {
            let _slot = gate.acquire("company-a");
            gate.finish("company-a", true, false);
        }
        {
            let _slot = gate.acquire("company-b");
            gate.finish("company-b", true, false);
        }
        assert!(gate.state.lock().expect("lock").ip_blocked);
        for _ in 0..10 {
            let _slot = gate.acquire("company-c");
            gate.finish("company-c", false, true);
        }
        assert!(!gate.state.lock().expect("lock").ip_blocked);
    }

    #[test]
    fn a_429_keeps_the_full_page_size() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("local server");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let mut urls = Vec::new();
            let replies = [
                (
                    "429 Too Many Requests",
                    json!({"message": "429 Too Many Requests"}).to_string(),
                ),
                ("200 OK", json!({"datas": [], "total": 0}).to_string()),
            ];
            for (status, body) in replies {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut request = [0u8; 8192];
                let read = stream.read(&mut request).expect("read");
                urls.push(String::from_utf8_lossy(&request[..read]).to_string());
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).expect("write");
            }
            urls
        });
        let client = GdtClient::new(format!("http://{addr}"));
        let day = DateRange::new(
            NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
            NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
        );
        client
            .invoices(
                "token",
                "c1",
                InvoiceSide::Purchase,
                day,
                GdtSource::Query,
                &FetchProgress::default(),
                &AtomicBool::new(false),
                |_| Ok(()),
            )
            .expect("retried after the cooldown");
        let urls = server.join().expect("server ends");
        assert_eq!(urls.len(), 2);
        assert!(urls.iter().all(|url| url.contains("size=100")), "{urls:?}");
    }
}
