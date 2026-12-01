//! Invoice import: read a day range of a company's invoices from hoadondientu
//! with the company's account, write the rows into the local database, and record
//! which days that covered.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{Local, NaiveDateTime};

use crate::application::{
    FetchProgress, InvoiceSync, RangeFetch, RepositoryError, RepositoryResult,
};
use crate::domain::{Company, DateRange, InvoiceSide, InvoiceSync as InvoiceSettings, month_start};

use super::gdt::{GdtClient, is_auth_error};
use super::mock;
use super::sqlite::SqliteRepository;

/// Pause between details. The detail endpoint is the portal's slowest, and the
/// old app paced it at roughly one request every 1.7s.
const DETAIL_PAUSE: std::time::Duration = std::time::Duration::from_millis(700);

pub struct GdtInvoiceSync {
    client: GdtClient,
    repository: SqliteRepository,
    /// The last session token, so reading a quarter does not solve four captchas.
    /// Keyed by username; cleared when the portal rejects it.
    session: Mutex<Option<(String, String)>>,
}

impl GdtInvoiceSync {
    pub fn new(repository: SqliteRepository) -> Self {
        Self {
            client: GdtClient::default(),
            repository,
            session: Mutex::new(None),
        }
    }

    /// The sides this company's settings ask for.
    ///
    /// shortcut: cash-register (POS) invoices need the old app's Chrome
    /// extension, so only e-invoices are read; add that bridge if users read
    /// POS invoices.
    fn sides(settings: &InvoiceSettings) -> Vec<InvoiceSide> {
        if !settings.e_invoice {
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

        let read = |progress: &FetchProgress| self.read(company, side, range, demo, progress, stop);
        let invoices = match read(progress) {
            // A session can expire mid-read; one fresh login is enough to finish.
            Err(error) if !demo && is_auth_error(&error.0) => {
                self.forget_token();
                read(progress)?
            }
            other => other?,
        };
        self.repository
            .record_coverage(&company.id, side, range, now)?;
        Ok(RangeFetch { invoices, at: now })
    }

    fn fetch_details(
        &self,
        company: &Company,
        side: InvoiceSide,
        range: DateRange,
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

        let pending = self.repository.pending_details(&company.id, side, range)?;
        progress.set_details_total(pending.len());
        if pending.is_empty() {
            return Ok(0);
        }

        let mut token = if demo {
            String::new()
        } else {
            self.token(username, &account.password)?
        };
        let now = Local::now().naive_local();
        let mut loaded = 0;
        let mut last_error = None;
        for invoice in pending {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let (detail, pause) = if demo {
                (
                    Ok(mock::detail(&invoice.invoice_id)),
                    mock::DEMO_DETAIL_PAUSE,
                )
            } else {
                (self.client.detail(&token, &invoice), DETAIL_PAUSE)
            };
            match detail {
                Ok(detail) => {
                    self.repository
                        .save_detail(&invoice.invoice_id, &detail, now)?;
                    loaded += 1;
                    progress.add_detail();
                }
                // One invoice the portal will not answer must not end the pass:
                // skip it and retry it on the next one.
                Err(error) => {
                    if is_auth_error(&error.0) {
                        self.forget_token();
                        token = self.token(username, &account.password)?;
                    }
                    last_error = Some(error);
                }
            }
            // One place paces the next request, whatever this one returned.
            std::thread::sleep(pause);
        }
        match last_error {
            // Nothing loaded at all and the portal kept refusing: say so.
            Some(error) if loaded == 0 => Err(RepositoryError(error.0)),
            _ => Ok(loaded),
        }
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
        let rows = if demo {
            mock::invoices(&company.id, side, range, progress, stop)
        } else {
            self.client
                .invoices(&token, &company.id, side, range, progress, stop)
                .map_err(|error| RepositoryError(error.0))?
        };
        self.repository.upsert_invoices(&company.id, &rows)
    }
}

#[cfg(test)]
mod tests {
    use super::GdtInvoiceSync;
    use crate::application::{
        FetchProgress, InvoiceQuery, InvoiceRepository, InvoiceSync as _, RangeFetch,
    };
    use crate::domain::{Account, Company, DateRange, InvoiceSide, RangeCoverage, month_start};
    use crate::infrastructure::SqliteRepository;
    use chrono::{NaiveDate, NaiveDateTime};

    struct TempDb {
        repository: SqliteRepository,
        path: std::path::PathBuf,
    }

    impl TempDb {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("kta-sync-{name}-{}.db", std::process::id()));
            let _ = std::fs::remove_file(&path);
            Self {
                repository: SqliteRepository::open(&path).expect("open database"),
                path,
            }
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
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
    fn a_demo_range_is_read_and_recorded_day_by_day() {
        let db = TempDb::new("demo-range");
        let sync = GdtInvoiceSync::new(db.repository.clone());
        let company = demo_company(0);
        // A week of May: seven days, one of them carrying a second invoice.
        let week = range((2024, 5, 1), (2024, 5, 7));
        let progress = FetchProgress::default();

        let RangeFetch { invoices, .. } = sync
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
        let sync = GdtInvoiceSync::new(db.repository.clone());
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
        let sync = GdtInvoiceSync::new(db.repository.clone());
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
        let sync = GdtInvoiceSync::new(db.repository.clone());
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
        let other_sync = GdtInvoiceSync::new(other.repository.clone());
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
        let sync = GdtInvoiceSync::new(db.repository.clone());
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
            .fetch_details(&company, InvoiceSide::Purchase, week, &progress, &stop)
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
                .detail(&page.rows[0].id)
                .unwrap()
                .is_some_and(|detail| detail.contains("hdhhdvu"))
        );

        let again = FetchProgress::default();
        assert_eq!(
            sync.fetch_details(&company, InvoiceSide::Purchase, week, &again, &stop)
                .unwrap(),
            0
        );
        assert_eq!(again.details(), (0, 0), "nothing was queued");
    }

    #[test]
    fn a_stopped_detail_pass_leaves_the_rest_queued() {
        let db = TempDb::new("details-stop");
        let sync = GdtInvoiceSync::new(db.repository.clone());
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
            sync.fetch_details(&company, InvoiceSide::Purchase, week, &progress, &stop)
                .unwrap(),
            0
        );
        assert_eq!(progress.details(), (0, 8));
        assert_eq!(
            db.repository
                .pending_details("c1", InvoiceSide::Purchase, week)
                .unwrap()
                .len(),
            8
        );
    }

    #[test]
    fn a_cancelled_read_records_no_days() {
        let db = TempDb::new("cancelled");
        let sync = GdtInvoiceSync::new(db.repository.clone());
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
        let sync = GdtInvoiceSync::new(db.repository.clone());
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
