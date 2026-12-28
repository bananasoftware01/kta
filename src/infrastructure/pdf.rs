//! Original invoice PDFs, downloaded in-process with the vendored
//! `invoice-finder` crate. No HTTP service in the middle: a single invoice or a
//! whole period is fetched straight from the seller's provider, written beside
//! the invoice's other files and indexed, so the detail tab and exports find it
//! like any other file.
//!
//! A list or detail read never comes here: PDF providers are slow (some need a
//! captcha), so the user asks for one invoice or for the missing PDFs of a book.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use chrono::Local;
use invoice_finder::{Downloader, Invoice as FinderInvoice, RuntimeConfig};

use crate::application::{
    AppSettings, CaptchaSettings, FetchProgress, PdfSync, RepositoryError, RepositoryResult,
};
use crate::domain::{Company, DateRange, Invoice, InvoiceSide, KIND_PDF, KIND_XML};

use super::files::FileStore;
use super::mock;
use super::sqlite::{InvoiceFile, PendingDetail, SqliteRepository};

const PDF_PAUSE: Duration = Duration::from_millis(250);
/// Overall limit for one invoice PDF, so a stuck provider or captcha job fails
/// the row and leaves it retryable instead of spinning forever.
const PDF_TIMEOUT: Duration = Duration::from_secs(90);

/// Downloads original PDFs with the built-in provider registry.
pub struct InvoicePdfSync {
    repository: SqliteRepository,
    files: FileStore,
    /// Current runtime configuration (captcha, proxies, renderer URL). The
    /// settings window replaces this live, so the next download uses the new
    /// keys without a restart.
    runtime: Arc<RwLock<RuntimeConfig>>,
    /// A fixed downloader for tests or a custom provider registry; production
    /// builds one from the current runtime config for each pass.
    fixed_downloader: Option<Downloader>,
    timeout: Duration,
}

impl InvoicePdfSync {
    /// Environment-only configuration, kept for callers that do not read the
    /// settings file.
    pub fn from_env(repository: SqliteRepository, files: FileStore) -> RepositoryResult<Self> {
        Ok(Self {
            repository,
            files,
            runtime: Arc::new(RwLock::new(super::settings::runtime_config(
                &CaptchaSettings::default(),
            ))),
            fixed_downloader: None,
            timeout: PDF_TIMEOUT,
        })
    }

    /// Configured from the saved app settings, falling back to environment
    /// variables for any field the user left empty.
    pub fn from_settings(
        repository: SqliteRepository,
        files: FileStore,
        settings: &AppSettings,
    ) -> RepositoryResult<Self> {
        Ok(Self {
            repository,
            files,
            runtime: Arc::new(RwLock::new(super::settings::runtime_config(
                &settings.captcha,
            ))),
            fixed_downloader: None,
            timeout: PDF_TIMEOUT,
        })
    }

    /// For tests or a custom provider registry.
    pub fn with_downloader(
        repository: SqliteRepository,
        files: FileStore,
        downloader: Downloader,
    ) -> Self {
        Self {
            repository,
            files,
            runtime: Arc::new(RwLock::new(RuntimeConfig::default())),
            fixed_downloader: Some(downloader),
            timeout: PDF_TIMEOUT,
        }
    }

    #[cfg(test)]
    fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn downloader(&self) -> RepositoryResult<Downloader> {
        if let Some(downloader) = &self.fixed_downloader {
            return Ok(downloader.clone());
        }
        let runtime = self
            .runtime
            .read()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        Downloader::with_runtime_config(self.timeout, runtime)
            .map_err(|error| RepositoryError(format!("Không tạo được bộ tải PDF gốc: {error}")))
    }

    fn runtime() -> RepositoryResult<tokio::runtime::Runtime> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| RepositoryError(format!("Không chạy được bộ tải PDF gốc: {error}")))
    }

    /// The invoice-finder view of one stored invoice: its detail JSON/XML (where
    /// the provider, lookup code and extra fields live), completed by the row's
    /// own identity in case one of the files is missing.
    fn finder_invoice(&self, invoice: &Invoice) -> RepositoryResult<FinderInvoice> {
        let detail = self.repository.detail_json(&invoice.company_id, &invoice.id)?;
        let xml_path = self.repository.file_path_of(&invoice.company_id, &invoice.id, KIND_XML)?;
        let xml_bytes = xml_path.and_then(|relative| {
            std::fs::read(self.files.path_of(&invoice.company_id, &relative)).ok()
        });

        if detail.as_deref().is_none_or(|text| text.trim().is_empty()) && xml_bytes.is_none() {
            return Err(RepositoryError(
                "Chưa có chi tiết hóa đơn để tải PDF gốc — hãy tải chi tiết trước".into(),
            ));
        }

        let mut finder = FinderInvoice::default();
        if let Some(json) = detail.as_deref()
            && let Ok(parsed) = FinderInvoice::from_json_str(json)
        {
            finder = parsed;
        }
        if let Some(bytes) = &xml_bytes {
            if let Ok(parsed) = FinderInvoice::from_xml_bytes(bytes) {
                merge_finder(&mut finder, &parsed);
            }
            if finder.xml.is_none() {
                let text = String::from_utf8_lossy(bytes).to_string();
                if text.contains("<HDon") || text.contains("<DLHDon") {
                    finder.xml = Some(text);
                }
            }
        }

        // The row is the index's identity: the provider needs the seller MST,
        // symbol and number even if the cached files are thin.
        if !invoice.seller_tax_code.trim().is_empty() {
            finder.nbmst = invoice.seller_tax_code.trim().to_string();
        }
        if !invoice.symbol.trim().is_empty() {
            finder.khhdon = invoice.symbol.trim().to_string();
        }
        if !invoice.number.trim().is_empty() {
            finder.shdon = invoice.number.trim().to_string();
        }
        if finder.khmshdon.trim().is_empty() {
            finder.khmshdon = invoice.symbol_template.trim().to_string();
        }
        if finder.id.trim().is_empty() {
            finder.id = invoice.id.clone();
        }
        if finder.tdlap.trim().is_empty() {
            finder.tdlap = invoice.issued_on.format("%Y-%m-%d").to_string();
        }
        if finder.nbmst.trim().is_empty()
            || finder.khhdon.trim().is_empty()
            || finder.shdon.trim().is_empty()
        {
            return Err(RepositoryError(
                "Hóa đơn thiếu MST người bán, ký hiệu hoặc số hóa đơn để tìm PDF gốc".into(),
            ));
        }
        Ok(finder)
    }

    fn download_and_store(
        &self,
        company: &Company,
        invoice: &Invoice,
        runtime: &tokio::runtime::Runtime,
        downloader: &Downloader,
    ) -> RepositoryResult<()> {
        if mock::is_demo_account(&company.settings.invoices.account.username) {
            return store_pdf_file(&self.repository, &self.files, company, invoice, &mock::pdf(&invoice.id));
        }
        let finder = self.finder_invoice(invoice)?;
        let pdf = match runtime.block_on(async {
            tokio::time::timeout(self.timeout, downloader.download(&finder, None)).await
        }) {
            Ok(result) => result.map_err(download_error)?,
            Err(_) => {
                return Err(RepositoryError(format!(
                    "Quá thời gian tải PDF gốc (tối đa {}s) — thử lại sau",
                    self.timeout.as_secs()
                )));
            }
        };
        store_pdf_file(&self.repository, &self.files, company, invoice, pdf.as_bytes())
    }

}

/// Writes one invoice's PDF beside its other files and indexes it. Shared by
/// the provider downloader and the Gmail scan source.
pub(crate) fn store_pdf_file(
    repository: &SqliteRepository,
    files: &FileStore,
    company: &Company,
    invoice: &Invoice,
    bytes: &[u8],
) -> RepositoryResult<()> {
    let pending = PendingDetail {
        invoice_id: invoice.id.clone(),
        seller_tax_code: invoice.seller_tax_code.clone(),
        symbol: invoice.symbol.clone(),
        number: invoice.number.clone(),
        symbol_template: invoice.symbol_template.clone(),
        issued_on: invoice.issued_on,
        has_detail: true,
    };
    let stored = files.put(
        &company.id,
        invoice.side,
        invoice.issued_on,
        &pending,
        KIND_PDF,
        bytes,
    )?;
    repository.save_file(&InvoiceFile {
        invoice_id: invoice.id.clone(),
        company_id: company.id.clone(),
        side: invoice.side,
        kind: KIND_PDF.to_string(),
        path: stored.path,
        sha256: stored.sha256,
        bytes: stored.bytes as i64,
        at: Local::now().naive_local(),
    })
}

/// Where the invoice's PDF lives in the store, whether or not it is indexed.
pub(crate) fn pdf_on_disk(files: &FileStore, company: &Company, invoice: &Invoice) -> bool {
    let relative = crate::domain::invoice_file_path(
        &company.id,
        invoice.side,
        invoice.issued_on,
        &invoice.seller_tax_code,
        &invoice.symbol,
        &invoice.number,
        KIND_PDF,
    );
    files.path_of(&company.id, &relative).is_file()
}

impl PdfSync for InvoicePdfSync {
    fn set_captcha(&self, settings: &CaptchaSettings) {
        *self
            .runtime
            .write()
            .unwrap_or_else(|poison| poison.into_inner()) = super::settings::runtime_config(settings);
    }

    fn fetch_pdf(&self, company: &Company, invoice: &Invoice) -> RepositoryResult<()> {
        let runtime = Self::runtime()?;
        let downloader = self.downloader()?;
        self.download_and_store(company, invoice, &runtime, &downloader)
    }

    fn fetch_pdfs(
        &self,
        company: &Company,
        side: InvoiceSide,
        range: DateRange,
        only: Option<&str>,
        progress: &FetchProgress,
        stop: &AtomicBool,
    ) -> RepositoryResult<usize> {
        let mut pending = self.repository.pending_pdfs(&company.id, side, range)?;
        if let Some(only) = only {
            pending.retain(|invoice| invoice.id == only);
        }
        pending.retain(|invoice| !pdf_on_disk(&self.files, company, invoice));
        progress.set_details_total(pending.len());
        if pending.is_empty() {
            return Ok(0);
        }

        let runtime = Self::runtime()?;
        let downloader = self.downloader()?;
        let mut stored = 0;
        let mut last_error: Option<RepositoryError> = None;
        for invoice in pending {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            match self.download_and_store(company, &invoice, &runtime, &downloader) {
                Ok(()) => {
                    stored += 1;
                    progress.add_detail();
                }
                // One provider refusing an invoice must not end the whole
                // batch; the next pass tries the rest again.
                Err(error) => last_error = Some(error),
            }
            if !stop.load(Ordering::Relaxed) {
                std::thread::sleep(PDF_PAUSE);
            }
        }
        match last_error {
            Some(error) if stored == 0 => Err(error),
            _ => Ok(stored),
        }
    }

    fn fetch_gmail_pdfs(
        &self,
        company: &Company,
        side: InvoiceSide,
        range: DateRange,
        only: Option<&str>,
        progress: &FetchProgress,
        stop: &AtomicBool,
    ) -> RepositoryResult<usize> {
        super::gmail::fetch_gmail_pdfs(
            &self.repository,
            &self.files,
            company,
            side,
            range,
            only,
            progress,
            stop,
        )
    }
}

/// Turns invoice-finder's English provider/captcha errors into a message a user
/// can act on; the Turnstile/proxy one is the common trap.
fn download_error(error: invoice_finder::Error) -> RepositoryError {
    let raw = error.to_string();
    if raw.contains("Nopecha Turnstile requires a proxy") {
        return RepositoryError(
            "NopeCHA cần proxy để giải Turnstile — vào Cài đặt và nhập Proxy cho Turnstile \
             (hoặc đặt CAPTCHA_PROXY_URL)"
                .to_string(),
        );
    }
    RepositoryError(format!("Không tải được PDF gốc: {raw}"))
}

/// Fill what the JSON/XML pair did not have; the detail JSON usually carries the
/// provider lookup fields, the XML the original `DLHDon Id` and raw document.
fn merge_finder(dst: &mut FinderInvoice, src: &FinderInvoice) {
    macro_rules! fill {
        ($($field:ident),* $(,)?) => {
            $(
                if dst.$field.trim().is_empty() && !src.$field.trim().is_empty() {
                    dst.$field = src.$field.clone();
                }
            )*
        };
    }
    fill!(
        id,
        khmshdon,
        khhdon,
        shdon,
        tdlap,
        thdon,
        dvtte,
        htttoan,
        msttcgp,
        tvandnkntt,
        tentvandnkntt,
        mhdon,
        nbmst,
        nbten,
        nbdchi,
        nbsdthoai,
        nbdctdtu,
        nbstknhang,
        nbtnhang,
        nmmst,
        nmten,
        nmdchi,
        nmsdthoai,
        nmdctdtu,
        nmtnmua,
        tgtttbchu,
        nbcks,
        provider,
        provider_lookup_info,
        provider_lookup_url,
        lookup_code,
        query_type,
        gchu,
        gchdgoc,
    );
    if dst.tgtcthue.is_none() {
        dst.tgtcthue = src.tgtcthue;
    }
    if dst.tgtthue.is_none() {
        dst.tgtthue = src.tgtthue;
    }
    if dst.tgtttbso.is_none() {
        dst.tgtttbso = src.tgtttbso;
    }
    if dst.items.is_empty() {
        dst.items = src.items.clone();
    }
    if dst.ttkhac.is_empty() {
        dst.ttkhac = src.ttkhac.clone();
    }
    if dst.cttkhac.is_empty() {
        dst.cttkhac = src.cttkhac.clone();
    }
    if dst.ttttkhac.is_empty() {
        dst.ttttkhac = src.ttttkhac.clone();
    }
    if dst.nmttkhac.is_empty() {
        dst.nmttkhac = src.nmttkhac.clone();
    }
    if dst.nbttkhac.is_empty() {
        dst.nbttkhac = src.nbttkhac.clone();
    }
    if dst.dlhdon_id.is_none() {
        dst.dlhdon_id = src.dlhdon_id.clone();
    }
    if dst.xml.is_none() {
        dst.xml = src.xml.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::InvoicePdfSync;
    use crate::application::{FetchProgress, PdfSync};
    use crate::domain::{
        Account, Company, DateRange, Invoice, InvoiceSide, InvoiceStatus, KIND_PDF, KIND_XML,
    };
    use crate::infrastructure::FileStore;
    use crate::infrastructure::SqliteRepository;
    use invoice_finder::{CaptchaConfig, Downloader};
    use chrono::NaiveDate;
    use std::io::{Read, Write};
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    struct TempDb {
        repository: SqliteRepository,
        files: FileStore,
        files_root: std::path::PathBuf,
        db_path: std::path::PathBuf,
    }

    impl TempDb {
        fn new(name: &str) -> Self {
            let db_path =
                std::env::temp_dir().join(format!("kta-pdf-{name}-{}.db", std::process::id()));
            let _ = std::fs::remove_file(&db_path);
            let files_root = db_path.with_extension("files");
            let _ = std::fs::remove_dir_all(&files_root);
            Self {
                repository: SqliteRepository::open(&db_path).expect("open database"),
                files: FileStore::new(&files_root),
                files_root,
                db_path,
            }
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.db_path);
            let _ = std::fs::remove_dir_all(&self.files_root);
        }
    }

    fn invoice(id: &str, number: &str) -> Invoice {
        Invoice {
            id: id.into(),
            company_id: "c1".into(),
            side: InvoiceSide::Purchase,
            number: number.into(),
            symbol: "1C25TAA".into(),
            symbol_template: "1".into(),
            seller_tax_code: "0101248141".into(),
            issued_on: NaiveDate::from_ymd_opt(2025, 3, 10).unwrap(),
            partner_name: "Bên bán".into(),
            partner_tax_code: "0101248141".into(),
            related: Default::default(),
            status: InvoiceStatus::New,
            total_vnd: 110,
            detail_loaded: true,
            file_path: None,
        }
    }

    fn company() -> Company {
        Company::new("c1", "Acme")
    }

    fn direct_link_xml(url: &str) -> String {
        format!(
            r#"<HDon><DLHDon Id="Id-1"><TTChung>
            <KHMSHDon>1</KHMSHDon><KHHDon>1C25TAA</KHHDon><SHDon>1000</SHDon>
            <NLap>2025-03-10</NLap><MSTTCGP>0100107370</MSTTCGP>
            </TTChung><NDHDon>
            <NBan><Ten>Bên bán</Ten><MST>0101248141</MST></NBan>
            <NMua><Ten>Bên mua</Ten><MST>0304043037</MST></NMua>
            <DSHHDVu><HHDVu><STT>1</STT><THHDVu>SP</THHDVu><ThTien>100</ThTien></HHDVu></DSHHDVu>
            <TToan><TgTCThue>100</TgTCThue><TgTThue>10</TgTThue><TgTTTBSo>110</TgTTTBSo>
            <CTTKhac><TTin><TTruong>downloadpdf</TTruong><KDLieu>String</KDLieu>
            <DLieu>{url}</DLieu></TTin></CTTKhac></TToan></NDHDon></DLHDon></HDon>"#
        )
    }

    #[test]
    fn one_invoice_pdf_is_fetched_directly_and_indexed_beside_its_xml() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let body = b"%PDF-1.4\ninvoice body";
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/pdf\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).expect("write head");
            stream.write_all(body).expect("write body");
            let _ = stream.flush();
        });

        let db = TempDb::new("single");
        let invoice = invoice("i1", "1000");
        db.repository
            .upsert_invoices("c1", std::slice::from_ref(&invoice))
            .expect("invoice");
        let xml = direct_link_xml(&format!("http://{addr}/invoice.pdf"));
        let pending = crate::infrastructure::sqlite::PendingDetail {
            invoice_id: invoice.id.clone(),
            seller_tax_code: invoice.seller_tax_code.clone(),
            symbol: invoice.symbol.clone(),
            number: invoice.number.clone(),
            symbol_template: invoice.symbol_template.clone(),
            issued_on: invoice.issued_on,
            has_detail: true,
        };
        let stored = db
            .files
            .put("c1", invoice.side, invoice.issued_on, &pending, KIND_XML, xml.as_bytes())
            .expect("xml stored");
        db.repository
            .save_file(&crate::infrastructure::sqlite::InvoiceFile {
                invoice_id: invoice.id.clone(),
                company_id: "c1".into(),
                side: invoice.side,
                kind: KIND_XML.into(),
                path: stored.path,
                sha256: stored.sha256,
                bytes: stored.bytes as i64,
                at: chrono::Local::now().naive_local(),
            })
            .expect("xml indexed");

        let downloader =
            Downloader::with_captcha(CaptchaConfig::default()).expect("downloader");
        let sync = InvoicePdfSync::with_downloader(
            db.repository.clone(),
            db.files.clone(),
            downloader,
        );
        sync.fetch_pdf(&company(), &invoice).expect("pdf fetched");
        server.join().ok();

        let pdf_relative = crate::domain::invoice_file_path(
            "c1",
            invoice.side,
            invoice.issued_on,
            &invoice.seller_tax_code,
            &invoice.symbol,
            &invoice.number,
            KIND_PDF,
        );
        let pdf_path = db.files.path_of("c1", &pdf_relative);
        assert_eq!(std::fs::read(&pdf_path).unwrap(), b"%PDF-1.4\ninvoice body");
        let files = db.repository.files_of("c1").unwrap();
        assert_eq!(files.len(), 2, "xml and pdf both indexed");
        assert!(files.iter().any(|file| file.kind == KIND_PDF));
        assert!(
            db.repository
                .pending_pdfs("c1", InvoiceSide::Purchase, DateRange::new(invoice.issued_on, invoice.issued_on))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn the_demo_account_gets_a_mock_pdf_and_bulk_counts_it() {
        let db = TempDb::new("demo");
        let mut demo = company();
        demo.settings.invoices.account = Account {
            username: "demo".into(),
            password: String::new(),
        };
        let invoice = invoice("mock-1", "1000");
        db.repository
            .upsert_invoices("c1", std::slice::from_ref(&invoice))
            .expect("invoice");
        let downloader =
            Downloader::with_captcha(CaptchaConfig::default()).expect("downloader");
        let sync = InvoicePdfSync::with_downloader(
            db.repository.clone(),
            db.files.clone(),
            downloader,
        );
        let progress = FetchProgress::default();
        let stop = AtomicBool::new(false);
        let range = DateRange::new(invoice.issued_on, invoice.issued_on);
        let stored = sync
            .fetch_pdfs(&demo, InvoiceSide::Purchase, range, None, &progress, &stop)
            .expect("bulk demo pdf");
        assert_eq!(stored, 1);
        assert_eq!(progress.details(), (1, 1));
        let pdf_relative = crate::domain::invoice_file_path(
            "c1",
            invoice.side,
            invoice.issued_on,
            &invoice.seller_tax_code,
            &invoice.symbol,
            &invoice.number,
            KIND_PDF,
        );
        let pdf_path = db.files.path_of("c1", &pdf_relative);
        assert!(std::fs::read(pdf_path).unwrap().starts_with(b"%PDF"));
    }

    #[test]
    fn the_turnstile_proxy_error_tells_the_user_where_to_fix_it() {
        let error = invoice_finder::Error::Captcha(
            "Nopecha Turnstile requires a proxy (set CAPTCHA_PROXY_URL or provide CAP_SOLVER_KEY)"
                .into(),
        );
        let message = super::download_error(error).to_string();
        assert!(message.contains("Cài đặt"), "{message}");
        assert!(message.contains("Proxy cho Turnstile"), "{message}");
        assert!(!message.contains("CAP_SOLVER_KEY"), "{message}");
    }

    /// A provider that never answers must hit the per-invoice timeout instead of
    /// leaving the detail tab spinner up forever.
    #[test]
    fn a_stuck_provider_times_out_instead_of_hanging() {
        use invoice_finder::{
            BoxFuture, CaptchaConfig, DownloadContext, Downloader, InvoiceProvider,
            ProviderLookupInfo, ProviderRegistry, Result as FinderResult,
        };

        struct StuckProvider;
        impl InvoiceProvider for StuckProvider {
            fn name(&self) -> &'static str {
                "Stuck"
            }
            fn detect(&self, _: &invoice_finder::Invoice) -> bool {
                true
            }
            fn lookup_info(&self, _: &invoice_finder::Invoice) -> ProviderLookupInfo {
                ProviderLookupInfo::default()
            }
            fn download<'a>(
                &'a self,
                _: &'a DownloadContext,
                _: &'a invoice_finder::Invoice,
                _: Option<&'a str>,
            ) -> BoxFuture<'a, FinderResult<Vec<u8>>> {
                Box::pin(async {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    Ok(b"%PDF-1.4\nlate".to_vec())
                })
            }
        }

        let db = TempDb::new("timeout");
        let invoice = invoice("i1", "1000");
        db.repository
            .upsert_invoices("c1", std::slice::from_ref(&invoice))
            .expect("invoice");
        db.repository
            .save_detail(
                "c1",
                "i1",
                r#"{"nbmst":"0101248141","khhdon":"1C25TAA","shdon":"1000"}"#,
                chrono::Local::now().naive_local(),
            )
            .expect("detail");
        let downloader = Downloader::with_captcha(CaptchaConfig::default())
            .expect("downloader")
            .with_registry(ProviderRegistry::empty().with(StuckProvider));
        let sync = InvoicePdfSync::with_downloader(
            db.repository.clone(),
            db.files.clone(),
            downloader,
        )
        .with_timeout(Duration::from_millis(50));

        let error = sync
            .fetch_pdf(&company(), &invoice)
            .expect_err("must time out");
        assert!(error.0.contains("Quá thời gian tải PDF gốc"), "{}", error.0);
    }
}
