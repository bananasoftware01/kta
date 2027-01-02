//! Invoice import: read a day range of a company's invoices from hoadondientu
//! with the company's account, write the rows into the local database, and record
//! which days that covered.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{Local, NaiveDateTime};

use crate::application::{
    FetchProgress, InvoiceSync, RangeFetch, RepositoryError, RepositoryResult,
};
use crate::domain::{
    Company, DateRange, Invoice, InvoiceSide, InvoiceSync as InvoiceSettings, json_to_xml,
    month_start,
};

use super::files::FileStore;
use super::gdt::{
    GdtClient, GdtError, GdtSource, is_auth_error, is_transient, xml_missing,
};
use super::mock;
use super::sqlite::{InvoiceFile, PendingDetail, SqliteRepository};

/// Pause between details. The detail endpoint is the portal's slowest, and the
/// old app paced it at roughly one request every 1.7s.
const DETAIL_PAUSE: std::time::Duration = std::time::Duration::from_millis(700);
/// Detail/XML passes can run overnight: keep retrying transient failures for
/// roughly 8 hours (100 tries with a 5-minute cap) before giving up.
const MAX_DETAIL_RETRIES: u32 = 100;
const DETAIL_RETRY_MAX_DELAY: std::time::Duration = std::time::Duration::from_secs(300);
#[cfg(test)]
const DETAIL_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(1);
#[cfg(not(test))]
const DETAIL_RETRY_DELAY: std::time::Duration = std::time::Duration::from_secs(2);

pub struct GdtInvoiceSync {
    client: GdtClient,
    repository: SqliteRepository,
    /// Where the original XML and the JSON fallback are written.
    files: FileStore,
    /// The last session token, so reading a quarter does not solve four captchas.
    /// Keyed by username; cleared when the portal rejects it.
    session: Mutex<Option<(String, String)>>,
}

impl GdtInvoiceSync {
    pub fn new(repository: SqliteRepository, files: FileStore) -> Self {
        Self {
            client: GdtClient::default(),
            repository,
            files,
            session: Mutex::new(None),
        }
    }

    /// The invoice sources this company's settings ask for.
    fn sources(settings: &InvoiceSettings) -> Vec<GdtSource> {
        let mut sources = Vec::new();
        if settings.e_invoice {
            sources.push(GdtSource::Query);
        }
        if settings.pos_invoice {
            sources.push(GdtSource::ScoQuery);
        }
        sources
    }

    /// The sides this company's settings ask for.
    fn sides(settings: &InvoiceSettings) -> Vec<InvoiceSide> {
        if !settings.e_invoice && !settings.pos_invoice {
            return Vec::new();
        }
        let mut sides = Vec::new();
        if settings.sale {
            sides.push(InvoiceSide::Sold);
        }
        if settings.buy {
            sides.push(InvoiceSide::Purchase);
        }
        sides
    }

    /// A token for `username`, reused across the months of one long read.
    fn token(&self, username: &str, password: &str) -> Result<String, RepositoryError> {
        let session = self
            .session
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some((cached_user, token)) = session.as_ref()
            && cached_user == username
        {
            return Ok(token.clone());
        }
        drop(session);
        let token = self
            .client
            .login(username, password)
            .map_err(|error| RepositoryError(error.0))?;
        *self
            .session
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) =
            Some((username.to_string(), token.clone()));
        Ok(token)
    }

    fn forget_token(&self) {
        *self
            .session
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = None;
    }

    /// Runs one detail/XML call, retrying rate-limit/overload answers with
    /// backoff and refreshing the session once on an auth error.
    fn call_with_retry<T>(
        &self,
        token: &mut String,
        username: &str,
        password: &str,
        stop: &AtomicBool,
        mut call: impl FnMut(&str) -> Result<T, GdtError>,
    ) -> Result<T, GdtError> {
        let mut auth_retries = 0u32;
        let mut retries = 0u32;
        let mut wait = DETAIL_RETRY_DELAY;
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err(GdtError("Đã hủy".into()));
            }
            match call(token) {
                Ok(value) => return Ok(value),
                Err(error) if is_auth_error(&error.0) && auth_retries < 3 => {
                    auth_retries += 1;
                    self.forget_token();
                    *token = self
                        .token(username, password)
                        .map_err(|error| GdtError(error.0))?;
                }
                Err(error) if is_transient(&error.0) && retries < MAX_DETAIL_RETRIES => {
                    retries += 1;
                    if !wait_unless_stopped(stop, wait) {
                        return Err(GdtError("Đã hủy".into()));
                    }
                    wait = (wait * 2).min(DETAIL_RETRY_MAX_DELAY);
                }
                Err(error) => return Err(error),
            }
        }
    }
}

/// Sleeps in short slices so cancel is noticed during a long retry backoff.
fn wait_unless_stopped(stop: &AtomicBool, duration: std::time::Duration) -> bool {
    let mut left = duration;
    while !left.is_zero() {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        let step = left.min(std::time::Duration::from_millis(50));
        std::thread::sleep(step);
        left = left.saturating_sub(step);
    }
    !stop.load(Ordering::Relaxed)
}

impl InvoiceSync for GdtInvoiceSync {
    fn fetch(
        &self,
        company: &Company,
        side: InvoiceSide,
        range: DateRange,
        progress: &FetchProgress,
        stop: &AtomicBool,
    ) -> RepositoryResult<RangeFetch> {
        let settings = &company.settings.invoices;
        let account = &settings.account;
        let username = account.username.trim();
        // The demo account is served by the app itself, so it needs no password;
        // every real account does.
        let demo = mock::is_demo_account(username);
        if username.is_empty() || (!demo && account.password.is_empty()) {
            return Err(RepositoryError(
                "Chưa đặt tài khoản hoadondientu cho công ty này".into(),
            ));
        }

        let now = Local::now().naive_local();
        if range.from > now.date() {
            return Err(RepositoryError(format!(
                "Khoảng {} chưa tới",
                range.from.format("%d/%m/%Y")
            )));
        }
        // Invoices cannot be issued in the future.
        let range = range
            .clip_to(now.date())
            .expect("the range starts before today");

        let sources = Self::sources(settings);
        if sources.is_empty() {
            return Err(RepositoryError(
                "Chưa chọn nguồn hóa đơn cần tải".into(),
            ));
        }
        let mut invoices = 0;
        for source in sources {
            let read = |progress: &FetchProgress| {
                self.read(company, side, range, source, demo, progress, stop)
            };
            invoices += match read(progress) {
                // A session can expire mid-read; one fresh login is enough to finish.
                Err(error) if !demo && is_auth_error(&error.0) => {
                    self.forget_token();
                    read(progress)?
                }
                other => other?,
            };
        }
        self.repository
            .record_coverage(&company.id, side, range, now)?;
        Ok(RangeFetch {
            rows: invoices,
            at: now,
        })
    }

    fn fetch_details(
        &self,
        company: &Company,
        side: InvoiceSide,
        range: DateRange,
        only: Option<&str>,
        progress: &FetchProgress,
        stop: &AtomicBool,
    ) -> RepositoryResult<usize> {
        let account = &company.settings.invoices.account;
        let username = account.username.trim();
        let demo = mock::is_demo_account(username);
        if username.is_empty() || (!demo && account.password.is_empty()) {
            return Err(RepositoryError(
                "Chưa đặt tài khoản hoadondientu cho công ty này".into(),
            ));
        }

        // Every invoice of the range that has no file yet. A row that already
        // has its JSON detail only needs the XML. A detail tab opened early asks
        // for its own invoice only, so the rest of that day stays queued.
        let mut pending = self.repository.pending_files(&company.id, side, range)?;
        if let Some(only) = only {
            pending.retain(|row| row.invoice_id == only);
        }
        let total = pending.len();
        progress.set_details_total(total);
        if pending.is_empty() {
            return Ok(0);
        }

        let mut token = if demo {
            String::new()
        } else {
            self.token(username, &account.password)?
        };
        let now = Local::now().naive_local();
        let pause = if demo {
            mock::DEMO_DETAIL_PAUSE
        } else {
            DETAIL_PAUSE
        };
        let mut stored = 0;
        let mut failed = 0usize;
        let mut last_error: Option<GdtError> = None;
        'pending: for invoice in pending {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            // The JSON detail is the cache the table and the detail view read;
            // without it the XML has nothing to fall back to either.
            let source = GdtSource::of_symbol(&invoice.symbol);
            let detail = match self.repository.detail_json(&company.id, &invoice.invoice_id)? {
                Some(detail) => detail,
                None => {
                    let result = if demo {
                        Ok(mock::detail(&invoice.invoice_id))
                    } else {
                        self.call_with_retry(
                            &mut token,
                            username,
                            &account.password,
                            stop,
                            |token| self.client.detail(token, source, &invoice, Some(stop)),
                        )
                    };
                    match result {
                        Ok(detail) => {
                            self.repository
                                .save_detail(&company.id, &invoice.invoice_id, &detail, now)?;
                            detail
                        }
                        // One invoice the portal will not answer must not end the
                        // pass: skip it and retry it on the next one.
                        Err(error) => {
                            if stop.load(Ordering::Relaxed) {
                                break 'pending;
                            }
                            failed += 1;
                            last_error = Some(error);
                            continue;
                        }
                    }
                }
            };

            // The XML is the record. A portal that has no original for this
            // invoice is answered once; the JSON detail is converted to the same
            // XML shape instead of leaving a JSON-only record that XML export
            // and the original-PDF lookup cannot use.
            let (kind, bytes) = if demo {
                ("xml", mock::xml(&invoice.invoice_id))
            } else if self.repository.file_path_of(&company.id, &invoice.invoice_id, "json")?.is_some() {
                // Old JSON-only record from before conversion existed: convert
                // it now without asking the portal for the same missing XML.
                match json_to_xml(&detail) {
                    Ok(xml) => ("xml", xml.into_bytes()),
                    Err(message) => {
                        failed += 1;
                        last_error = Some(GdtError(message));
                        continue;
                    }
                }
            } else {
                let result = self.call_with_retry(
                    &mut token,
                    username,
                    &account.password,
                    stop,
                    |token| self.client.export_xml(token, source, &invoice, Some(stop)),
                );
                match result {
                    Ok(xml) => ("xml", xml),
                    Err(error) if xml_missing(&error.0) => match json_to_xml(&detail) {
                        Ok(xml) => ("xml", xml.into_bytes()),
                        Err(message) => {
                            failed += 1;
                            last_error = Some(GdtError(message));
                            continue;
                        }
                    },
                    // A portal that merely stalled is retried, not recorded as
                    // "no original": no file row is written for this invoice.
                    Err(error) => {
                        if stop.load(Ordering::Relaxed) {
                            break 'pending;
                        }
                        failed += 1;
                        last_error = Some(error);
                        continue;
                    }
                }
            };
            let file =
                self.files
                    .put(&company.id, side, invoice.issued_on, &invoice, kind, &bytes)?;
            self.repository.save_file(&InvoiceFile {
                invoice_id: invoice.invoice_id.clone(),
                company_id: company.id.clone(),
                side,
                kind: kind.into(),
                path: file.path,
                sha256: file.sha256,
                bytes: file.bytes as i64,
                at: now,
            })?;
            stored += 1;
            progress.add_detail();
            // One place paces the next request, whatever this one returned.
            std::thread::sleep(pause);
        }
        match last_error {
            // Nothing stored at all and the portal kept refusing: say so.
            Some(error) if stored == 0 => Err(RepositoryError(error.0)),
            // A partial pass is a failure, not "done": say how far it got and
            // the last reason so the rest can be retried.
            Some(error) if failed > 0 => Err(RepositoryError(format!(
                "Đã tải {stored}/{total} chi tiết; {failed} lỗi, lỗi cuối: {}",
                error.0
            ))),
            _ => Ok(stored),
        }
    }

    /// One invoice's detail, read again for the tab that shows it. The store's
    /// copy is replaced, so the next read of that tab — and the table's tick —
    /// sees the portal's answer.
    fn reload_detail(&self, company: &Company, invoice: &Invoice) -> RepositoryResult<()> {
        let account = &company.settings.invoices.account;
        let username = account.username.trim();
        let demo = mock::is_demo_account(username);
        if username.is_empty() || (!demo && account.password.is_empty()) {
            return Err(RepositoryError(
                "Chưa đặt tài khoản hoadondientu cho công ty này".into(),
            ));
        }
        // The detail endpoint is addressed by the invoice's identity, which the
        // row already carries — no store read, and it works for an invoice whose
        // files are all there.
        let row = PendingDetail {
            invoice_id: invoice.id.clone(),
            seller_tax_code: invoice.seller_tax_code.clone(),
            symbol: invoice.symbol.clone(),
            number: invoice.number.clone(),
            symbol_template: invoice.symbol_template.clone(),
            issued_on: invoice.issued_on,
            has_detail: true,
        };
        let source = GdtSource::of_symbol(&row.symbol);
        let fetch = |token: &str| {
            if demo {
                Ok(mock::detail(&invoice.id))
            } else {
                self.client.detail(token, source, &row, None)
            }
        };
        let token = if demo {
            String::new()
        } else {
            self.token(username, &account.password)?
        };
        let detail = match fetch(&token) {
            // A session can expire between two reads; one fresh login is enough.
            Err(error) if !demo && is_auth_error(&error.0) => {
                self.forget_token();
                let token = self.token(username, &account.password)?;
                fetch(&token)
            }
            other => other,
        }
        .map_err(|error| RepositoryError(error.0))?;
        self.repository
            .save_detail(&company.id, &invoice.id, &detail, Local::now().naive_local())
    }

    fn due(&self, company: &Company, now: NaiveDateTime) -> RepositoryResult<Vec<InvoiceSide>> {
        let settings = &company.settings.invoices;
        let minutes = settings.auto_sync_minutes;
        if minutes == 0 || settings.account.username.trim().is_empty() {
            return Ok(Vec::new());
        }
        let current = month_start(now.date());
        let month = DateRange::new(current, crate::domain::month_end(current));
        let mut due = Vec::new();
        for side in Self::sides(settings) {
            let coverage = self.repository.coverage_of(&company.id, side, month)?;
            let stale = match coverage.last_at {
                None => true,
                Some(at) => {
                    now.signed_duration_since(at) >= chrono::Duration::minutes(minutes as i64)
                }
            };
            if stale {
                due.push(side);
            }
        }
        Ok(due)
    }
}

impl GdtInvoiceSync {
    /// Reads one book of one range and writes the rows, returning how many were
    /// written.
    fn read(
        &self,
        company: &Company,
        side: InvoiceSide,
        range: DateRange,
        source: GdtSource,
        demo: bool,
        progress: &FetchProgress,
        stop: &AtomicBool,
    ) -> RepositoryResult<usize> {
        let account = &company.settings.invoices.account;
        let token = if demo {
            String::new()
        } else {
            self.token(account.username.trim(), &account.password)?
        };
        if stop.load(Ordering::Relaxed) {
            return Err(RepositoryError("Đã hủy".into()));
        }
        // The demo account reads generated rows instead of the portal, then
        // everything after this point is the same code.
        if demo {
            let rows = if source == GdtSource::Query {
                mock::invoices(&company.id, side, range, progress, stop)
            } else {
                Vec::new()
            };
            return self.repository.upsert_invoices(&company.id, &rows);
        }
        // Store each page as it arrives, so an open tab can show rows before
        // the whole month has finished downloading.
        let mut stored = 0usize;
        for chunk in source.ranges(range) {
            self.client
                .invoices(
                    &token,
                    &company.id,
                    side,
                    chunk,
                    source,
                    progress,
                    stop,
                    |page| {
                        stored += self
                            .repository
                            .upsert_invoices(&company.id, page)
                            .map_err(|error| GdtError(error.0))?;
                        Ok(())
                    },
                )
                .map_err(|error| RepositoryError(error.0))?;
        }
        Ok(stored)
    }
}

#[cfg(test)]
mod tests {
    use super::GdtInvoiceSync;
    use super::GdtError;
    use crate::application::{
        FetchProgress, InvoiceQuery, InvoiceRepository, InvoiceSync as _, RangeFetch,
    };
    use crate::domain::{Account, Company, DateRange, InvoiceSide, RangeCoverage, month_start};
    use std::sync::atomic::AtomicBool;
    use crate::infrastructure::SqliteRepository;
    use chrono::{NaiveDate, NaiveDateTime};

    struct TempDb {
        repository: SqliteRepository,
        files: crate::infrastructure::FileStore,
        path: std::path::PathBuf,
        files_root: std::path::PathBuf,
    }

    impl TempDb {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("kta-sync-{name}-{}.db", std::process::id()));
            let _ = std::fs::remove_file(&path);
            let files_root = path.with_extension("files");
            let _ = std::fs::remove_dir_all(&files_root);
            Self {
                repository: SqliteRepository::open(&path).expect("open database"),
                files: crate::infrastructure::FileStore::new(&files_root),
                path,
                files_root,
            }
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
            let _ = std::fs::remove_dir_all(&self.files_root);
            for suffix in ["-wal", "-shm"] {
                let _ = std::fs::remove_file(self.path.with_extension(format!("db{suffix}")));
            }
        }
    }

    fn demo_company(minutes: u32) -> Company {
        let mut company = Company::new("c1", "Công ty thử nghiệm");
        company.settings.invoices.account = Account {
            username: "demo".into(),
            // The demo account needs no password, because nothing logs in.
            password: String::new(),
        };
        company.settings.invoices.auto_sync_minutes = minutes;
        company
    }

    fn range(from: (i32, u32, u32), to: (i32, u32, u32)) -> DateRange {
        DateRange::new(
            NaiveDate::from_ymd_opt(from.0, from.1, from.2).unwrap(),
            NaiveDate::from_ymd_opt(to.0, to.1, to.2).unwrap(),
        )
    }

    fn time(day: u32, hour: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2025, 3, day)
            .unwrap()
            .and_hms_opt(hour, 0, 0)
            .unwrap()
    }

    #[test]
    fn settings_choose_sources_and_sides() {
        use super::GdtInvoiceSync;
        use crate::domain::{InvoiceSide, InvoiceSync as InvoiceSettings};
        use crate::infrastructure::gdt::GdtSource;

        let defaults = InvoiceSettings::default();
        assert_eq!(
            GdtInvoiceSync::sources(&defaults),
            vec![GdtSource::Query, GdtSource::ScoQuery],
            "both invoice sources are downloaded by default"
        );
        assert_eq!(
            GdtInvoiceSync::sides(&defaults),
            InvoiceSide::ALL.to_vec()
        );

        let mut only_pos = defaults.clone();
        only_pos.e_invoice = false;
        assert_eq!(
            GdtInvoiceSync::sources(&only_pos),
            vec![GdtSource::ScoQuery]
        );
        assert_eq!(GdtInvoiceSync::sides(&only_pos), InvoiceSide::ALL.to_vec());

        let mut only_e = defaults.clone();
        only_e.pos_invoice = false;
        assert_eq!(GdtInvoiceSync::sources(&only_e), vec![GdtSource::Query]);

        let mut none = defaults;
        none.e_invoice = false;
        none.pos_invoice = false;
        assert!(GdtInvoiceSync::sources(&none).is_empty());
        assert!(GdtInvoiceSync::sides(&none).is_empty());
    }

    #[test]
    fn a_detail_request_retries_overload_before_giving_up() {
        let db = TempDb::new("retry-detail");
        let sync = GdtInvoiceSync::new(db.repository.clone(), db.files.clone());
        let stop = AtomicBool::new(false);
        let mut token = "token".to_string();
        let attempts = std::sync::atomic::AtomicUsize::new(0);
        let result: Result<(), GdtError> = sync.call_with_retry(
            &mut token,
            "u",
            "p",
            &stop,
            |_| {
                let attempt = attempts.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if attempt < 6 {
                    Err(GdtError("429 Too Many Requests".into()))
                } else {
                    Ok(())
                }
            },
        );
        assert!(result.is_ok(), "the seventh attempt succeeds: {result:?}");
        assert_eq!(attempts.load(std::sync::atomic::Ordering::Relaxed), 7);
    }

    #[test]
    fn a_demo_range_is_read_and_recorded_day_by_day() {
        let db = TempDb::new("demo-range");
        let sync = GdtInvoiceSync::new(db.repository.clone(), db.files.clone());
        let company = demo_company(0);
        // A week of May: seven days, one of them carrying a second invoice.
        let week = range((2024, 5, 1), (2024, 5, 7));
        let progress = FetchProgress::default();

        let RangeFetch { rows: invoices, .. } = sync
            .fetch(
                &company,
                InvoiceSide::Purchase,
                week,
                &progress,
                &std::sync::atomic::AtomicBool::new(false),
            )
            .expect("demo range");
        assert_eq!(invoices, 8, "eight rows of one book");
        assert_eq!(progress.invoices(), 8, "the read says how far it got");
        assert_eq!(progress.pages(), 1, "eight rows fit in one page");

        let coverage = db
            .repository
            .coverage_of("c1", InvoiceSide::Purchase, week)
            .unwrap();
        assert!(coverage.is_complete(), "{coverage:?}");
        assert_eq!(coverage.days, 7);
        let may = range((2024, 5, 1), (2024, 5, 31));
        assert_eq!(
            db.repository
                .coverage_of("c1", InvoiceSide::Purchase, may)
                .unwrap()
                .covered,
            7
        );

        // Every row belongs to the range, and both sides are present.
        // Only the purchase book was written.
        let query = InvoiceQuery::range("c1", week);
        let page = db.repository.query(&query).expect("query");
        assert_eq!(page.total, 8, "both books, one of them empty");
        let mut sold = InvoiceQuery::range("c1", week);
        sold.sides = vec![InvoiceSide::Sold];
        assert_eq!(db.repository.query(&sold).unwrap().total, 0);

        // Reading it again updates the same rows instead of adding more.
        sync.fetch(
            &company,
            InvoiceSide::Purchase,
            week,
            &FetchProgress::default(),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("second read");
        assert_eq!(InvoiceRepository::count(&db.repository, "c1").unwrap(), 8);
    }

    #[test]
    fn a_handful_of_days_only_covers_those_days() {
        let db = TempDb::new("demo-days");
        let sync = GdtInvoiceSync::new(db.repository.clone(), db.files.clone());
        let company = demo_company(0);

        let three = range((2024, 5, 5), (2024, 5, 7));
        sync.fetch(
            &company,
            InvoiceSide::Purchase,
            three,
            &FetchProgress::default(),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("three days");

        let may = range((2024, 5, 1), (2024, 5, 31));
        let coverage = db
            .repository
            .coverage_of("c1", InvoiceSide::Purchase, may)
            .unwrap();
        assert_eq!(coverage.covered, 3);
        assert_eq!(coverage.missing(), 28);
        assert!(!coverage.is_complete());

        // A single day is answered exactly.
        let day = range((2024, 5, 6), (2024, 5, 6));
        assert!(
            db.repository
                .coverage_of("c1", InvoiceSide::Purchase, day)
                .unwrap()
                .is_complete()
        );
        let unread = range((2024, 5, 8), (2024, 5, 9));
        assert!(
            db.repository
                .coverage_of("c1", InvoiceSide::Purchase, unread)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_range_before_today_is_refused_outright_and_cut_at_today() {
        let db = TempDb::new("future");
        let sync = GdtInvoiceSync::new(db.repository.clone(), db.files.clone());
        let company = demo_company(0);
        let today = chrono::Local::now().date_naive();

        let future = DateRange::new(
            today.succ_opt().unwrap(),
            today.succ_opt().unwrap().succ_opt().unwrap(),
        );
        let error = sync
            .fetch(
                &company,
                InvoiceSide::Purchase,
                future,
                &FetchProgress::default(),
                &std::sync::atomic::AtomicBool::new(false),
            )
            .expect_err("future range");
        assert!(error.0.starts_with("Khoảng"), "{error}");
        assert!(
            db.repository
                .coverage_of("c1", InvoiceSide::Purchase, future)
                .unwrap()
                .is_empty()
        );

        // A range that runs into the future is cut at today, not refused.
        let into_future = DateRange::new(today, today.succ_opt().unwrap());
        let RangeFetch { .. } = sync
            .fetch(
                &company,
                InvoiceSide::Purchase,
                into_future,
                &FetchProgress::default(),
                &std::sync::atomic::AtomicBool::new(false),
            )
            .expect("cut at today");
        assert!(
            db.repository
                .coverage_of("c1", InvoiceSide::Purchase, into_future)
                .unwrap()
                .covered
                == 1,
            "only today was read"
        );
    }

    #[test]
    fn only_the_current_month_becomes_due_again() {
        let db = TempDb::new("due");
        let sync = GdtInvoiceSync::new(db.repository.clone(), db.files.clone());
        let company = demo_company(60);
        let now = time(5, 9);
        let current = month_start(now.date());
        let current_month = DateRange::new(current, crate::domain::month_end(current));

        // A new company reads both books; both are due.
        assert_eq!(
            sync.due(&company, now).unwrap(),
            InvoiceSide::ALL.to_vec(),
            "never read"
        );
        db.repository
            .record_coverage("c1", InvoiceSide::Sold, current_month, now)
            .unwrap();
        assert_eq!(
            sync.due(&company, now).unwrap(),
            vec![InvoiceSide::Purchase],
            "the sold book is fresh, the purchase book is not"
        );
        db.repository
            .record_coverage("c1", InvoiceSide::Purchase, current_month, now)
            .unwrap();
        assert!(sync.due(&company, now).unwrap().is_empty(), "both fresh");
        assert_eq!(
            sync.due(&company, now + chrono::Duration::minutes(61))
                .unwrap(),
            InvoiceSide::ALL.to_vec(),
            "cadence elapsed"
        );

        let off = demo_company(0);
        assert!(
            sync.due(&off, now).unwrap().is_empty(),
            "auto update is off"
        );

        // An old month's freshness has no say: only the current month is auto.
        let other = TempDb::new("due-old-month");
        let other_sync = GdtInvoiceSync::new(other.repository.clone(), other.files.clone());
        let long_ago = range((2024, 1, 1), (2024, 1, 31));
        other
            .repository
            .record_coverage("c1", InvoiceSide::Sold, long_ago, time(1, 9))
            .unwrap();
        assert_eq!(
            other_sync.due(&company, now).unwrap(),
            InvoiceSide::ALL.to_vec(),
            "an old month never satisfies the current month's cadence"
        );
        assert_eq!(RangeCoverage::default().covered, 0);
    }

    #[test]
    fn details_are_read_for_every_invoice_that_has_none() {
        let db = TempDb::new("details");
        let sync = GdtInvoiceSync::new(db.repository.clone(), db.files.clone());
        let company = demo_company(0);
        let week = range((2024, 5, 1), (2024, 5, 7));

        sync.fetch(
            &company,
            InvoiceSide::Purchase,
            week,
            &FetchProgress::default(),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("list read");

        let progress = FetchProgress::default();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let loaded = sync
            .fetch_details(
                &company,
                InvoiceSide::Purchase,
                week,
                None,
                &progress,
                &stop,
            )
            .expect("detail pass");
        assert_eq!(loaded, 8, "one detail per row of this book");
        assert_eq!(progress.details(), (8, 8));

        // Every row now carries its detail, and a second pass has nothing to do.
        let page = db
            .repository
            .query(&InvoiceQuery::range("c1", week))
            .expect("query");
        assert!(page.rows.iter().all(|invoice| invoice.detail_loaded));
        assert!(
            db.repository
                .detail("c1", &page.rows[0].id)
                .unwrap()
                .is_some_and(|detail| detail.contains("hdhhdvu"))
        );

        let again = FetchProgress::default();
        assert_eq!(
            sync.fetch_details(&company, InvoiceSide::Purchase, week, None, &again, &stop)
                .unwrap(),
            0
        );
        assert_eq!(again.details(), (0, 0), "nothing was queued");

        // Each row's original XML is on disk and indexed, not only in SQLite.
        let files = db.repository.files_of("c1").unwrap();
        assert_eq!(files.len(), 8);
        for file in &files {
            assert_eq!(file.kind, "xml");
            assert!(
                file.path.starts_with("c1/purchase/2024/05/xml/") && file.path.ends_with(".xml"),
                "{}",
                file.path
            );
            assert!(
                db.files.path_of(&file.company_id, &file.path).is_file(),
                "{}",
                file.path
            );
        }
    }

    #[test]
    fn a_reload_replaces_the_stored_detail_of_one_invoice() {
        let db = TempDb::new("details-reload");
        let sync = GdtInvoiceSync::new(db.repository.clone(), db.files.clone());
        let company = demo_company(0);
        let week = range((2024, 5, 1), (2024, 5, 7));
        sync.fetch(
            &company,
            InvoiceSide::Purchase,
            week,
            &FetchProgress::default(),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("list read");
        let invoice = db
            .repository
            .query(&InvoiceQuery::range("c1", week))
            .expect("query")
            .rows[0]
            .clone();

        // An invoice the store has stale detail for — and no file, so no pass
        // would ever look at it again.
        db.repository
            .save_detail(&company.id, &invoice.id, "{\"hdhhdvu\":[]}", time(1, 9))
            .unwrap();
        sync.reload_detail(&company, &invoice)
            .expect("the detail is read again");

        let stored = db.repository.detail(&invoice.company_id, &invoice.id).unwrap().unwrap();
        assert!(
            stored.contains("hdhhdvu") && stored != "{\"hdhhdvu\":[]}",
            "the portal's answer replaced the stored copy: {stored}"
        );
    }

    #[test]
    fn a_tab_asking_for_one_invoice_reads_only_that_one() {
        let db = TempDb::new("details-one");
        let sync = GdtInvoiceSync::new(db.repository.clone(), db.files.clone());
        let company = demo_company(0);
        let week = range((2024, 5, 1), (2024, 5, 7));
        sync.fetch(
            &company,
            InvoiceSide::Purchase,
            week,
            &FetchProgress::default(),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("list read");

        let id = db
            .repository
            .query(&InvoiceQuery::range("c1", week))
            .expect("query")
            .rows[0]
            .id
            .clone();
        let progress = FetchProgress::default();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let loaded = sync
            .fetch_details(
                &company,
                InvoiceSide::Purchase,
                week,
                Some(&id),
                &progress,
                &stop,
            )
            .expect("one detail");

        assert_eq!(loaded, 1);
        assert_eq!(
            progress.details(),
            (1, 1),
            "the rest of the week is not queued"
        );
        assert_eq!(db.repository.files_of("c1").unwrap().len(), 1);
        assert_eq!(
            db.repository
                .pending_files("c1", InvoiceSide::Purchase, week)
                .unwrap()
                .len(),
            7,
            "the other rows stay queued for the next pass"
        );
    }

    #[test]
    fn a_stopped_detail_pass_leaves_the_rest_queued() {
        let db = TempDb::new("details-stop");
        let sync = GdtInvoiceSync::new(db.repository.clone(), db.files.clone());
        let company = demo_company(0);
        let week = range((2024, 5, 1), (2024, 5, 7));
        sync.fetch(
            &company,
            InvoiceSide::Purchase,
            week,
            &FetchProgress::default(),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("list read");

        // Already stopped: nothing is read, everything stays pending.
        let stop = std::sync::atomic::AtomicBool::new(true);
        let progress = FetchProgress::default();
        assert_eq!(
            sync.fetch_details(
                &company,
                InvoiceSide::Purchase,
                week,
                None,
                &progress,
                &stop
            )
            .unwrap(),
            0
        );
        assert_eq!(progress.details(), (0, 8));
        assert_eq!(
            db.repository
                .pending_files("c1", InvoiceSide::Purchase, week)
                .unwrap()
                .len(),
            8
        );
    }

    #[test]
    fn a_cancelled_read_records_no_days() {
        let db = TempDb::new("cancelled");
        let sync = GdtInvoiceSync::new(db.repository.clone(), db.files.clone());
        let company = demo_company(0);
        let week = range((2024, 5, 1), (2024, 5, 7));

        // Already cancelled before it starts: nothing is written and no day is
        // marked as read, so the next attempt reads it again.
        let stop = std::sync::atomic::AtomicBool::new(true);
        let error = sync
            .fetch(
                &company,
                InvoiceSide::Purchase,
                week,
                &FetchProgress::default(),
                &stop,
            )
            .expect_err("cancelled");
        assert_eq!(error.0, "Đã hủy");
        assert!(
            db.repository
                .coverage_of("c1", InvoiceSide::Purchase, week)
                .unwrap()
                .is_empty()
        );
        assert_eq!(InvoiceRepository::count(&db.repository, "c1").unwrap(), 0);
    }

    #[test]
    fn a_company_without_an_account_is_refused() {
        let db = TempDb::new("no-account");
        let sync = GdtInvoiceSync::new(db.repository.clone(), db.files.clone());
        let company = Company::new("c1", "Chưa có tài khoản");
        let error = sync
            .fetch(
                &company,
                InvoiceSide::Purchase,
                range((2024, 5, 1), (2024, 5, 31)),
                &FetchProgress::default(),
                &std::sync::atomic::AtomicBool::new(false),
            )
            .expect_err("no account");
        assert!(error.0.starts_with("Chưa đặt tài khoản"), "{error}");
    }
}
