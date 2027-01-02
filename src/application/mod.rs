use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::NaiveDateTime;

use crate::domain::{
    Company, CompanyItem, CompanyItemKind, DateRange, Document, Invoice, InvoiceDetail,
    InvoiceSide, InvoiceStatus, RangeCoverage, ReportTemplate,
};

/// App-wide preferences kept in `<user data dir>/kta/settings.json`. Future
/// sections (shortcuts, provider overrides, ...) can be added with a defaulted
/// field so older files keep loading.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub captcha: CaptchaSettings,
}

/// Captcha solver credentials for original-PDF downloads. Empty fields fall back
/// to the matching environment variables that kta reads itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CaptchaSettings {
    /// HTTP OCR solver endpoint (`POST multipart image` -> JSON `{ "text": ... }`).
    pub ocr_endpoint: String,
    pub ocr_api_key: String,
    /// CapSolver API key (reCAPTCHA v2/v3, Turnstile).
    pub capsolver_key: String,
    /// One or more NopeCHA keys, separated by commas/newlines.
    pub nopecha_keys: String,
    /// Optional proxy for captcha-protected provider requests.
    pub proxy_url: String,
}

/// Why a port call failed. Adapters map their own errors into this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepositoryError(pub String);

impl std::fmt::Display for RepositoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub type RepositoryResult<T> = Result<T, RepositoryError>;

/// Port for reading and storing companies. Implemented by the infrastructure layer.
pub trait CompanyRepository {
    fn list(&self) -> RepositoryResult<Vec<Company>>;

    /// Stores a company, creating it when its id is empty, and returns what was
    /// stored so the caller gets the assigned id.
    fn save(&self, company: Company) -> RepositoryResult<Company>;

    /// Removes a company and everything stored for it. Files already on disk
    /// are left alone: they are the user's, and deleting a row should not
    /// delete a folder.
    fn delete(&self, company_id: &str) -> RepositoryResult<()>;
}

/// One column the invoice table can be ordered by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum InvoiceSortKey {
    #[default]
    IssuedOn,
    Number,
    Symbol,
    Partner,
    Total,
    Status,
}

impl InvoiceSortKey {
    /// The stored column, so the order is done by SQL over the whole filter
    /// instead of by the one page that happens to be loaded.
    pub fn column(self) -> &'static str {
        match self {
            Self::IssuedOn => "i.issued_on",
            Self::Number => "i.number",
            Self::Symbol => "i.symbol",
            Self::Partner => "i.partner_name COLLATE NOCASE",
            Self::Total => "i.total_vnd",
            Self::Status => "i.status",
        }
    }
}

/// How the invoice table is ordered. The newest invoice first unless the user
/// clicked a column header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InvoiceSort {
    pub key: InvoiceSortKey,
    pub descending: bool,
}

impl Default for InvoiceSort {
    fn default() -> Self {
        Self {
            key: InvoiceSortKey::IssuedOn,
            descending: true,
        }
    }
}

/// What an invoice tab asks for. Filtering happens in the store, so a company
/// with a hundred thousand invoices never has to be loaded into memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvoiceQuery {
    pub company_id: String,
    /// The days to show, one day to one year.
    pub range: DateRange,
    /// Empty = both sides.
    pub sides: Vec<InvoiceSide>,
    /// Empty = every status.
    pub statuses: Vec<InvoiceStatus>,
    /// Matched against number, symbol, partner name and partner tax code.
    pub search: String,
    /// Rows to skip, so a tab reads one page at a time instead of the lot.
    pub offset: usize,
    /// The column and direction the rows are ordered by.
    pub sort: InvoiceSort,
}

impl InvoiceQuery {
    pub fn range(company_id: impl Into<String>, range: DateRange) -> Self {
        Self {
            company_id: company_id.into(),
            range,
            sides: Vec::new(),
            statuses: Vec::new(),
            search: String::new(),
            offset: 0,
            sort: InvoiceSort::default(),
        }
    }
}

/// One tab's worth of invoices: the rows to draw, plus the totals of everything
/// the filter matched (not just the rows that fit).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvoicePage {
    pub rows: Vec<Invoice>,
    /// How many invoices the filter matched.
    pub total: usize,
    /// Rows skipped: which page of `total` these rows are.
    pub offset: usize,
    /// Sum of every matched invoice, in whole đồng.
    pub total_vnd: u64,
    /// More rows match than this page holds, so there is a next page.
    pub truncated: bool,
    /// How much of the queried range the store has actually read.
    pub coverage: RangeCoverage,
    /// How much of that range's detail is on disk. Read once here, so the tab's
    /// header can say "còn 300 chi tiết" instead of guessing from the rows it
    /// happens to be drawing.
    pub details: DetailCoverage,
}

/// How many rows one page of the invoice table holds. A page is small enough
/// that a query is quick and the memory it takes is flat, and big enough that a
/// screen of scrolling does not keep asking the store for more — the table
/// itself is virtualized, so this is about the query, not the drawing.
pub const PAGE_SIZE: usize = 50;

/// How many invoices of a range have their detail (line items) on disk. The
/// second phase of a read fills these in behind the list, so this is the fact
/// that says whether a tab is finished or only half read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DetailCoverage {
    pub loaded: usize,
    pub total: usize,
}

impl DetailCoverage {
    pub fn complete(&self) -> bool {
        self.loaded >= self.total
    }

    /// Invoices still without a detail on disk.
    pub fn missing(&self) -> usize {
        self.total.saturating_sub(self.loaded)
    }
}

/// Port for reading a company's invoices. Queries run when a tab opens or its
/// filter changes.
pub trait InvoiceRepository {
    fn count(&self, company_id: &str) -> RepositoryResult<usize>;
    /// One book's size, for the explorer's two invoice rows.
    fn count_side(&self, company_id: &str, side: InvoiceSide) -> RepositoryResult<usize>;
    /// Rows, filtered totals, and how much of the range this book has locally.
    fn query(&self, query: &InvoiceQuery) -> RepositoryResult<InvoicePage>;
    /// One invoice's stored detail JSON, or `None` when it has not been read.
    fn detail(&self, company_id: &str, invoice_id: &str) -> RepositoryResult<Option<String>>;

    /// The stored invoice a replacement/adjustment points at, by its identity
    /// in one book.
    fn find_related(
        &self,
        _company_id: &str,
        _side: InvoiceSide,
        _seller_tax_code: &str,
        _symbol: &str,
        _number: &str,
    ) -> RepositoryResult<Option<Invoice>> {
        Ok(None)
    }
    /// How many of one book's invoices in a range have no detail yet — the
    /// question a detail pass asks before it makes a log line for itself.
    fn detail_missing(
        &self,
        company_id: &str,
        side: InvoiceSide,
        range: DateRange,
    ) -> RepositoryResult<usize>;
    /// Every row one filter matches, for an export. Unlike `query`, nothing is
    /// capped, so the file holds everything the tab's filter covers.
    fn all(&self, query: &InvoiceQuery) -> RepositoryResult<Vec<Invoice>>;

    /// Invoices of one book and range still without an original PDF on disk.
    fn pdf_missing(
        &self,
        _company_id: &str,
        _side: InvoiceSide,
        _range: DateRange,
    ) -> RepositoryResult<usize> {
        Ok(0)
    }

    /// Invoices of one book and range still without an original PDF indexed,
    /// newest first. The PDF pass asks for the next batch.
    fn pending_pdfs(
        &self,
        _company_id: &str,
        _side: InvoiceSide,
        _range: DateRange,
    ) -> RepositoryResult<Vec<Invoice>> {
        Ok(Vec::new())
    }
}

/// One sheet of an Excel export. The names are the old app's `excelOptions`,
/// kept in the same vocabulary so the two read the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportSheet {
    /// `Hoa don Chi tiet SP` — one row per invoice line.
    InvoiceDetail,
    /// `Tong Hop HD` — one row per invoice.
    InvoiceList,
    /// `DS san pham` — every line, invoice repeated.
    ProductList,
    /// `Bảng kê vat` — one row per invoice and tax rate.
    VatSummary,
}

impl ExportSheet {
    /// In the order the old app listed them.
    pub const ALL: [Self; 4] = [
        Self::InvoiceDetail,
        Self::InvoiceList,
        Self::ProductList,
        Self::VatSummary,
    ];

    /// The label the old app used, so the option reads the same here.
    pub fn label(self) -> &'static str {
        match self {
            Self::InvoiceDetail => "Hóa đơn kèm chi tiết SP",
            Self::InvoiceList => "DS hóa đơn",
            Self::ProductList => "DS sản phẩm",
            Self::VatSummary => "Bảng kê VAT",
        }
    }

    /// The sheet it writes.
    pub fn sheet_name(self) -> &'static str {
        match self {
            Self::InvoiceDetail => "Hoa don Chi tiet SP",
            Self::InvoiceList => "Tong Hop HD",
            Self::ProductList => "DS san pham",
            Self::VatSummary => "Bảng kê vat",
        }
    }

    /// Whether the sheet is empty without an invoice's stored detail, which is
    /// what the dialog warns about.
    pub fn needs_detail(self) -> bool {
        // `DS hóa đơn` writes the pre-tax, tax, discount and fee figures from
        // the stored detail; without it only the list row's total is available.
        true
    }
}

/// One generated report file (Excel or XML), ready to be written to disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedReportFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// One editable report field shown in the preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportField {
    pub key: String,
    pub label: String,
    pub value: String,
    pub hint: String,
}

/// What the report preview pane shows before any file is written: the computed
/// indicator values, editable fields, and the XML text for declarations that
/// have one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportPreview {
    pub summary: Vec<(String, String)>,
    pub fields: Vec<ReportField>,
    pub warnings: Vec<String>,
    pub xml: Option<String>,
}

/// Port for building the tax reports/documents from stored invoices. The
/// implementation owns the Excel and XML templates, so the UI only hands it the
/// range, company, already-loaded invoice details and any edited fields.
pub trait ReportExport: Send + Sync {
    fn preview(
        &self,
        company: &Company,
        range: DateRange,
        template: ReportTemplate,
        purchase: &[(Invoice, Option<InvoiceDetail>)],
        sold: &[(Invoice, Option<InvoiceDetail>)],
        edits: &HashMap<String, String>,
    ) -> RepositoryResult<ReportPreview>;

    fn generate(
        &self,
        company: &Company,
        range: DateRange,
        template: ReportTemplate,
        purchase: &[(Invoice, Option<InvoiceDetail>)],
        sold: &[(Invoice, Option<InvoiceDetail>)],
        edits: &HashMap<String, String>,
    ) -> RepositoryResult<Vec<GeneratedReportFile>>;
}

/// One XML file read from disk, before it belongs anywhere.
pub struct XmlInvoice {
    /// The file it came from.
    pub path: std::path::PathBuf,
    /// The row the list would show. `company_id` and `side` are empty/placeholder
    /// here: the invoice belongs to no company until it is imported into one.
    pub invoice: Invoice,
    /// What the file says, parsed the same way the detail view reads a stored
    /// invoice — so the tab is the real thing, not a summary.
    pub detail: InvoiceDetail,
    /// The same facts in the portal's JSON shape: what the official rendition
    /// generator reads, exactly as a stored invoice hands it.
    pub detail_json: String,
}

/// Port for taking an invoice from a file instead of the portal. `read` only
/// parses — a file can be viewed like any document, with no company in mind —
/// and `import` is where it has to prove it belongs to a company and a book.
pub trait XmlImport: Send + Sync {
    /// Reads one file. Nothing is validated against a company here, because
    /// there may not be one yet.
    fn read(&self, path: &std::path::Path) -> RepositoryResult<XmlInvoice>;
    /// Checks the file against `company` and `side`, then stores it: the XML in
    /// the file store, the row in the database, the parsed detail as the cache
    /// the detail view reads. Refuses a file that is not that company's invoice.
    fn import(
        &self,
        company: &Company,
        side: InvoiceSide,
        path: &std::path::Path,
    ) -> RepositoryResult<Invoice>;
}

/// Port for writing an Excel file. Implemented by the infrastructure layer, so
/// the presentation layer never touches a spreadsheet library.
pub trait ExcelExport: Send + Sync {
    /// The workbook for one filtered list, holding only `sheets`, with whatever
    /// details are stored for those invoices. The company is the invoice's own
    /// side: an invoice without a stored detail still knows who issued it.
    fn workbook(
        &self,
        invoices: &[(Invoice, Option<InvoiceDetail>)],
        range: DateRange,
        sheets: &[ExportSheet],
        company: &Company,
    ) -> RepositoryResult<Vec<u8>>;
}

/// What a "Chứng từ" tab asks for: the declarations of one day range, narrowed
/// by search text. The range is the unit, exactly as it is for invoices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentQuery {
    pub company_id: String,
    pub range: DateRange,
    /// Matched against mã hồ sơ, tờ khai, kỳ tính thuế, trạng thái and nguồn.
    pub search: String,
}

impl DocumentQuery {
    pub fn range(company_id: impl Into<String>, range: DateRange) -> Self {
        Self {
            company_id: company_id.into(),
            range,
            search: String::new(),
        }
    }
}

/// One tab's worth of declarations, plus what the store knows about the range:
/// which days were read and how many declarations already have files on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentPage {
    pub rows: Vec<Document>,
    /// How many declarations the filter matched.
    pub total: usize,
    /// Days of the range already read from the portal.
    pub coverage: RangeCoverage,
    /// Declarations of the whole range that have at least one file downloaded.
    pub files: DetailCoverage,
}

/// Port for a company's submitted declarations ("Chứng từ"). `list` is only
/// called when a tab opens; `query` runs when its period or search changes.
pub trait DocumentRepository {
    fn count_documents(&self, company_id: &str) -> RepositoryResult<usize>;
    fn list_documents(&self, company_id: &str) -> RepositoryResult<Vec<Document>>;
    fn query_documents(&self, query: &DocumentQuery) -> RepositoryResult<DocumentPage>;
    /// Declarations of the range still without files on disk — what the file
    /// pass queues.
    fn files_missing(&self, company_id: &str, range: DateRange) -> RepositoryResult<usize>;
}

/// Counters a read publishes while it runs.
///
/// Plain atomics: the portal is slow, so the tab polls these to show that
/// something is happening, and the read never waits on the UI to make progress.
#[derive(Debug, Default)]
pub struct FetchProgress {
    pages: AtomicUsize,
    invoices: AtomicUsize,
    details: AtomicUsize,
    details_total: AtomicUsize,
    /// Rows the portal says this range holds. Used for the progress bar only;
    /// paging never trusts it.
    expected: AtomicUsize,
    /// Portal ids already counted, so a row returned by both invoice sources
    /// (or two overlapping pages) is not counted twice in the read's total.
    seen: Mutex<HashSet<String>>,
}

impl FetchProgress {
    pub fn pages(&self) -> usize {
        self.pages.load(Ordering::Relaxed)
    }

    pub fn invoices(&self) -> usize {
        self.invoices.load(Ordering::Relaxed)
    }

    /// One page arrived, carrying `invoices` rows.
    pub fn add_page(&self, invoices: usize) {
        self.pages.fetch_add(1, Ordering::Relaxed);
        self.invoices.fetch_add(invoices, Ordering::Relaxed);
    }

    /// One portal page arrived, counting only invoices not seen before.
    pub fn add_invoices(&self, invoices: &[Invoice]) {
        self.pages.fetch_add(1, Ordering::Relaxed);
        let mut seen = self
            .seen
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let mut new = 0usize;
        for invoice in invoices {
            if seen.insert(invoice.id.clone()) {
                new += 1;
            }
        }
        self.invoices.fetch_add(new, Ordering::Relaxed);
    }

    /// How many rows the whole read expects, summed from each portal query
    /// (sources, chunks and months). `0` while unknown. A progress estimate,
    /// never a paging decision.
    pub fn expected(&self) -> usize {
        self.expected.load(Ordering::Relaxed)
    }

    /// Adds one portal answer's total to the expected count. Each source,
    /// chunk and month is its own answer, so the denominator covers the whole
    /// walk instead of only the last page's total.
    pub fn add_expected(&self, expected: usize) {
        self.expected.fetch_add(expected, Ordering::Relaxed);
    }

    /// How much of the list has arrived, when a denominator is known.
    pub fn list_fraction(&self) -> Option<f32> {
        let expected = self.expected();
        (expected > 0).then(|| (self.invoices() as f32 / expected as f32).min(1.0))
    }

    /// Details read so far, and how many the pass set out to read.
    pub fn details(&self) -> (usize, usize) {
        (
            self.details.load(Ordering::Relaxed),
            self.details_total.load(Ordering::Relaxed),
        )
    }

    pub fn set_details_total(&self, total: usize) {
        self.details_total.store(total, Ordering::Relaxed);
    }

    pub fn add_detail(&self) {
        self.details.fetch_add(1, Ordering::Relaxed);
    }
}

/// What reading one range did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RangeFetch {
    /// Rows written (new and updated).
    pub rows: usize,
    /// Local time of the read.
    pub at: NaiveDateTime,
}

/// Port that reads a company's invoices from the tax portal into the local store.
///
/// The unit is a day range: the portal accepts any `from..to`, so a single day, a
/// quarter or a year all cost the same kind of request.
pub trait InvoiceSync {
    /// Reads one book of one range, records the days it covered, and keeps
    /// `progress` moving while it works. `stop` is checked between pages, so
    /// cancelling does not wait for a whole range.
    ///
    /// One book per call: the two books of a tax account are separate tables and
    /// separate jobs, so a user who only needs sales does not pay for purchases.
    fn fetch(
        &self,
        company: &Company,
        side: InvoiceSide,
        range: DateRange,
        progress: &FetchProgress,
        stop: &std::sync::atomic::AtomicBool,
    ) -> RepositoryResult<RangeFetch>;

    /// Reads the details (line items) of one book's invoices in `range` that have
    /// none yet, or of the single invoice `only` names.
    ///
    /// One invoice at a time: the detail endpoint is the slowest one the portal
    /// serves. `stop` is checked between invoices, so a new read or a closed app
    /// ends the pass and the rest stays queued for next time.
    fn fetch_details(
        &self,
        company: &Company,
        side: InvoiceSide,
        range: DateRange,
        only: Option<&str>,
        progress: &FetchProgress,
        stop: &std::sync::atomic::AtomicBool,
    ) -> RepositoryResult<usize>;

    /// Reads one invoice's detail again, whatever the store already holds, and
    /// replaces it: the detail tab's reload. A sync with no portal behind it
    /// leaves the store as it is.
    fn reload_detail(&self, _company: &Company, _invoice: &Invoice) -> RepositoryResult<()> {
        Ok(())
    }

    /// The books whose current month is stale enough to read again by
    /// themselves. Only the current month is refreshed automatically: older
    /// months change rarely and are read on request.
    fn due(&self, company: &Company, now: NaiveDateTime) -> RepositoryResult<Vec<InvoiceSide>>;
}

/// Port for downloading original invoice PDFs from the seller's e-invoice
/// provider, straight inside the app. A list or detail read never calls this:
/// PDFs are only fetched when the user asks for one or for a whole period.
pub trait PdfSync: Send + Sync {
    /// Replaces the captcha and proxy credentials for subsequent downloads. A
    /// download already in flight keeps the configuration it started with.
    fn set_captcha(&self, _settings: &CaptchaSettings) {}

    /// Downloads and stores one invoice's original PDF. The PDF is written beside
    /// the invoice's XML/HTML files and indexed, so it can be opened from the
    /// detail tab and the row menu afterwards.
    fn fetch_pdf(&self, company: &Company, invoice: &Invoice) -> RepositoryResult<()>;

    /// Downloads the original PDFs of one book's invoices in `range` that have
    /// none yet, or of the single invoice `only` names. `progress` moves once
    /// per invoice stored; `stop` is checked between invoices.
    fn fetch_pdfs(
        &self,
        company: &Company,
        side: InvoiceSide,
        range: DateRange,
        only: Option<&str>,
        progress: &FetchProgress,
        stop: &std::sync::atomic::AtomicBool,
    ) -> RepositoryResult<usize>;

    /// Scans the company's Gmail mailbox for invoice PDF attachments and saves
    /// them beside the matching invoices. `only` limits it to one invoice.
    fn fetch_gmail_pdfs(
        &self,
        _company: &Company,
        _side: InvoiceSide,
        _range: DateRange,
        _only: Option<&str>,
        _progress: &FetchProgress,
        _stop: &std::sync::atomic::AtomicBool,
    ) -> RepositoryResult<usize> {
        Err(RepositoryError("Chưa hỗ trợ quét Gmail".into()))
    }
}

/// One captcha the user has to read: the image the portal served and the line
/// that explains what it is for. The image is PNG bytes; the UI writes it to a
/// temp file and shows it beside an input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptchaChallenge {
    pub image_png: Vec<u8>,
    pub title: String,
    pub description: String,
}

/// Port that reads submitted declarations ("Chứng từ") from Cổng DVC and the
/// old Thuế điện tử (eTax) system into the local store and its file folder.
///
/// The two portals need a session before anything can be read: `login_challenge`
/// and `login` establish it with a captcha the user reads, exactly as the old
/// browser extension asked for. A pre-01/07/2025 range additionally needs one
/// search captcha, fetched with `search_challenge` and passed to `fetch`.
pub trait DocumentSync: Send + Sync {
    /// Whether a live Cổng DVC session is already held for this company.
    fn has_session(&self, company: &Company) -> bool;

    /// Fetches a login captcha image and primes a pending login for `company`.
    fn login_challenge(&self, company: &Company) -> RepositoryResult<CaptchaChallenge>;

    /// Completes the pending login with the captcha answer the user typed.
    fn login(&self, company: &Company, answer: &str) -> RepositoryResult<()>;

    /// Forgets the company's session, so the next read asks to log in again.
    fn logout(&self, company: &Company);

    /// Fetches the captcha needed to search ranges before 01/07/2025 through
    /// the Cổng DVC → Thuế điện tử bridge.
    fn search_challenge(&self, company: &Company) -> RepositoryResult<CaptchaChallenge>;

    /// Reads the declarations of `range`, writes the rows and records every day
    /// covered. `search_captcha` is required when the range reaches before
    /// 01/07/2025 (the Thuế điện tử half).
    fn fetch(
        &self,
        company: &Company,
        range: DateRange,
        search_captcha: Option<&str>,
        progress: &FetchProgress,
        stop: &std::sync::atomic::AtomicBool,
    ) -> RepositoryResult<RangeFetch>;

    /// Downloads the files (original XML, notifications, attachments) of the
    /// declarations in `range` that have none yet, or of the one `only` names.
    fn fetch_files(
        &self,
        company: &Company,
        range: DateRange,
        only: Option<&str>,
        progress: &FetchProgress,
        stop: &std::sync::atomic::AtomicBool,
    ) -> RepositoryResult<usize>;

    /// Whether the current month's declarations are stale enough to read on
    /// their own under the company's cadence.
    fn due(&self, company: &Company, now: NaiveDateTime) -> RepositoryResult<bool>;
}

/// An open tab in the database workspace representing an item (invoices or documents) of a company.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WorkspaceTab {
    pub company_id: String,
    pub company_name: String,
    pub item_kind: CompanyItemKind,
}

impl WorkspaceTab {
    pub fn new(
        company_id: impl Into<String>,
        company_name: impl Into<String>,
        item_kind: CompanyItemKind,
    ) -> Self {
        Self {
            company_id: company_id.into(),
            company_name: company_name.into(),
            item_kind,
        }
    }

    pub fn title(&self) -> String {
        format!("{} · {}", self.company_name, self.item_kind)
    }
}

/// Application state for the workspace: the company groups shown in the explorer
/// plus the ports used to load one company's items on demand.
///
/// Open tabs and their panels are the view's state; this type only knows what
/// the data source can answer.
pub struct Workspace {
    company_repo: Box<dyn CompanyRepository>,
    invoice_repo: Box<dyn InvoiceRepository>,
    document_repo: Box<dyn DocumentRepository>,
    groups: Vec<CompanyItem>,
    error: Option<RepositoryError>,
}

impl Workspace {
    pub fn new(
        company_repo: Box<dyn CompanyRepository>,
        invoice_repo: Box<dyn InvoiceRepository>,
        document_repo: Box<dyn DocumentRepository>,
    ) -> Self {
        match company_repo.list() {
            Ok(companies) => Self {
                groups: CompanyItem::build_groups(
                    &companies,
                    // Badges are cosmetic: a failed count shows 0. The table
                    // reports the real error when the tab is opened.
                    |company_id| {
                        invoice_repo
                            .count_side(company_id, InvoiceSide::Sold)
                            .unwrap_or(0)
                    },
                    |company_id| {
                        invoice_repo
                            .count_side(company_id, InvoiceSide::Purchase)
                            .unwrap_or(0)
                    },
                    |company_id| document_repo.count_documents(company_id).unwrap_or(0),
                ),
                company_repo,
                invoice_repo,
                document_repo,
                error: None,
            },
            Err(error) => Self {
                groups: Vec::new(),
                company_repo,
                invoice_repo,
                document_repo,
                error: Some(error),
            },
        }
    }

    /// Stores a company (new or renamed, with its settings) and keeps the
    /// explorer snapshot in step.
    pub fn save_company(&mut self, company: Company) -> RepositoryResult<Company> {
        let stored = self.company_repo.save(company)?;
        match self
            .groups
            .iter_mut()
            .find(|group| group.company.id == stored.id)
        {
            Some(group) => group.company = stored.clone(),
            None => self.groups.push(CompanyItem {
                company: stored.clone(),
                sold_count: self
                    .invoice_repo
                    .count_side(&stored.id, InvoiceSide::Sold)
                    .unwrap_or(0),
                purchase_count: self
                    .invoice_repo
                    .count_side(&stored.id, InvoiceSide::Purchase)
                    .unwrap_or(0),
                document_count: self.document_repo.count_documents(&stored.id).unwrap_or(0),
            }),
        }
        Ok(stored)
    }

    pub fn groups(&self) -> &[CompanyItem] {
        &self.groups
    }

    /// Removes a company and its stored rows, and drops it from the sidebar.
    pub fn delete_company(&mut self, company_id: &str) -> RepositoryResult<()> {
        self.company_repo.delete(company_id)?;
        self.groups.retain(|group| group.company.id != company_id);
        Ok(())
    }

    pub fn company(&self, company_id: &str) -> Option<&Company> {
        self.groups
            .iter()
            .find(|group| group.company.id == company_id)
            .map(|group| &group.company)
    }

    /// Re-reads the sidebar counts, so a company's badges follow an import.
    pub fn refresh_counts(&mut self) {
        for group in &mut self.groups {
            group.sold_count = self
                .invoice_repo
                .count_side(&group.company.id, InvoiceSide::Sold)
                .unwrap_or(0);
            group.purchase_count = self
                .invoice_repo
                .count_side(&group.company.id, InvoiceSide::Purchase)
                .unwrap_or(0);
            group.document_count = self
                .document_repo
                .count_documents(&group.company.id)
                .unwrap_or(0);
        }
    }

    /// Set when the company list could not be read at startup.
    pub fn error(&self) -> Option<&RepositoryError> {
        self.error.as_ref()
    }

    /// One invoice's stored detail, for the detail view.
    pub fn invoice_detail(
        &self,
        company_id: &str,
        invoice_id: &str,
    ) -> RepositoryResult<Option<String>> {
        self.invoice_repo.detail(company_id, invoice_id)
    }

    /// The stored invoice a replacement/adjustment points at.
    pub fn find_related(
        &self,
        company_id: &str,
        side: InvoiceSide,
        seller_tax_code: &str,
        symbol: &str,
        number: &str,
    ) -> RepositoryResult<Option<Invoice>> {
        self.invoice_repo
            .find_related(company_id, side, seller_tax_code, symbol, number)
    }

    /// Every row one filter matches, for an export.
    pub fn all_invoices(&self, query: &InvoiceQuery) -> RepositoryResult<Vec<Invoice>> {
        self.invoice_repo.all(query)
    }

    /// Invoices of one book and range still without a detail on disk.
    pub fn detail_missing(
        &self,
        company_id: &str,
        side: InvoiceSide,
        range: DateRange,
    ) -> RepositoryResult<usize> {
        self.invoice_repo.detail_missing(company_id, side, range)
    }

    /// Invoices of one book and range still without their original PDF.
    pub fn pdf_missing(
        &self,
        company_id: &str,
        side: InvoiceSide,
        range: DateRange,
    ) -> RepositoryResult<usize> {
        self.invoice_repo.pdf_missing(company_id, side, range)
    }

    /// The stored details of `invoices`, parsed and keyed by invoice id.
    pub fn invoice_details(&self, invoices: &[Invoice]) -> HashMap<String, InvoiceDetail> {
        invoices
            .iter()
            .filter_map(|invoice| {
                self.invoice_repo
                    .detail(&invoice.company_id, &invoice.id)
                    .ok()
                    .flatten()
                    .and_then(|json| InvoiceDetail::from_json(&json))
                    .map(|detail| (invoice.id.clone(), detail))
            })
            .collect()
    }

    /// One filtered page of a company's invoices, with the coverage of its range.
    /// Called when a tab opens and again whenever its period or filter changes.
    pub fn query_invoices(&self, query: &InvoiceQuery) -> RepositoryResult<InvoicePage> {
        self.invoice_repo.query(query)
    }

    /// Fetch a company's documents. Called only when a tab is opened.
    pub fn documents_for_company(&self, company_id: &str) -> RepositoryResult<Vec<Document>> {
        self.document_repo.list_documents(company_id)
    }

    /// One filtered range of a company's declarations, with the range's
    /// coverage and file count.
    pub fn query_documents(&self, query: &DocumentQuery) -> RepositoryResult<DocumentPage> {
        self.document_repo.query_documents(query)
    }

    /// Declarations of a range still without files on disk.
    pub fn document_files_missing(
        &self,
        company_id: &str,
        range: DateRange,
    ) -> RepositoryResult<usize> {
        self.document_repo.files_missing(company_id, range)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    #[derive(Default, Clone)]
    struct MockRepo {
        invoice_loads: Rc<Cell<usize>>,
        document_loads: Rc<Cell<usize>>,
        fail: bool,
    }

    impl CompanyRepository for MockRepo {
        fn list(&self) -> RepositoryResult<Vec<Company>> {
            if self.fail {
                return Err(RepositoryError("db down".into()));
            }
            Ok(vec![Company::new("c1", "Acme"), Company::new("c2", "Beta")])
        }

        fn save(&self, company: Company) -> RepositoryResult<Company> {
            if self.fail {
                return Err(RepositoryError("db down".into()));
            }
            Ok(company)
        }

        fn delete(&self, _: &str) -> RepositoryResult<()> {
            if self.fail {
                return Err(RepositoryError("db down".into()));
            }
            Ok(())
        }
    }

    impl InvoiceRepository for MockRepo {
        fn count(&self, _: &str) -> RepositoryResult<usize> {
            Ok(0)
        }
        fn count_side(&self, _: &str, _: InvoiceSide) -> RepositoryResult<usize> {
            Ok(0)
        }
        fn detail(&self, _: &str, _: &str) -> RepositoryResult<Option<String>> {
            Ok(None)
        }
        fn detail_missing(&self, _: &str, _: InvoiceSide, _: DateRange) -> RepositoryResult<usize> {
            // The fake never claims to be complete, so a pass always runs.
            Ok(1)
        }
        fn all(&self, _: &InvoiceQuery) -> RepositoryResult<Vec<Invoice>> {
            Ok(Vec::new())
        }
        fn query(&self, _: &InvoiceQuery) -> RepositoryResult<InvoicePage> {
            if self.fail {
                return Err(RepositoryError("db down".into()));
            }
            self.invoice_loads.set(self.invoice_loads.get() + 1);
            Ok(InvoicePage {
                rows: Vec::new(),
                total: 0,
                offset: 0,
                total_vnd: 0,
                truncated: false,
                coverage: RangeCoverage::default(),
                details: DetailCoverage::default(),
            })
        }
    }

    impl DocumentRepository for MockRepo {
        fn count_documents(&self, _: &str) -> RepositoryResult<usize> {
            Ok(0)
        }
        fn list_documents(&self, _: &str) -> RepositoryResult<Vec<Document>> {
            if self.fail {
                return Err(RepositoryError("db down".into()));
            }
            self.document_loads.set(self.document_loads.get() + 1);
            Ok(vec![])
        }
        fn query_documents(&self, _: &DocumentQuery) -> RepositoryResult<DocumentPage> {
            if self.fail {
                return Err(RepositoryError("db down".into()));
            }
            self.document_loads.set(self.document_loads.get() + 1);
            Ok(DocumentPage {
                rows: Vec::new(),
                total: 0,
                coverage: RangeCoverage::default(),
                files: DetailCoverage::default(),
            })
        }
        fn files_missing(&self, _: &str, _: DateRange) -> RepositoryResult<usize> {
            if self.fail {
                return Err(RepositoryError("db down".into()));
            }
            Ok(0)
        }
    }

    /// A workspace over a mock repo, plus the counters that prove what got loaded.
    fn workspace() -> (Workspace, Rc<Cell<usize>>, Rc<Cell<usize>>) {
        let repo = MockRepo::default();
        let invoice_loads = repo.invoice_loads.clone();
        let document_loads = repo.document_loads.clone();
        let workspace = Workspace::new(
            Box::new(repo.clone()),
            Box::new(repo.clone()),
            Box::new(repo),
        );
        (workspace, invoice_loads, document_loads)
    }

    fn failing_workspace() -> Workspace {
        let repo = MockRepo {
            fail: true,
            ..MockRepo::default()
        };
        Workspace::new(
            Box::new(repo.clone()),
            Box::new(repo.clone()),
            Box::new(repo),
        )
    }

    #[test]
    fn startup_loads_companies_only() {
        let (workspace, invoice_loads, document_loads) = workspace();
        assert_eq!(workspace.groups().len(), 2);
        assert_eq!(workspace.error(), None);
        assert_eq!(invoice_loads.get(), 0);
        assert_eq!(document_loads.get(), 0);
    }

    #[test]
    fn deleting_a_company_drops_it_from_the_sidebar() {
        let (mut workspace, _, _) = workspace();
        workspace.delete_company("c1").expect("deleted");
        assert!(workspace.company("c1").is_none());
        assert_eq!(
            workspace
                .groups()
                .iter()
                .map(|group| group.company.id.as_str())
                .collect::<Vec<_>>(),
            vec!["c2"]
        );
    }

    #[test]
    fn progress_expected_sums_each_portal_answer() {
        let progress = FetchProgress::default();
        progress.add_expected(40);
        progress.add_expected(60);
        assert_eq!(progress.expected(), 100);
        progress.add_page(40);
        progress.add_page(60);
        assert_eq!(progress.invoices(), 100);
        assert_eq!(progress.list_fraction(), Some(1.0));
    }

    #[test]
    fn progress_counts_a_repeated_invoice_once() {
        let invoice = |id: &str| Invoice {
            id: id.into(),
            company_id: "c1".into(),
            side: InvoiceSide::Sold,
            number: "1".into(),
            symbol: "K25THA".into(),
            symbol_template: "1".into(),
            seller_tax_code: "0101248141".into(),
            issued_on: chrono::NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
            partner_name: String::new(),
            partner_tax_code: String::new(),
            related: Default::default(),
            status: InvoiceStatus::New,
            total_vnd: 0,
            detail_loaded: false,
            file_path: None,
        };
        let progress = FetchProgress::default();
        progress.add_invoices(&[invoice("a"), invoice("b")]);
        progress.add_invoices(&[invoice("b"), invoice("c")]);
        assert_eq!(progress.invoices(), 3);
        assert_eq!(progress.pages(), 2);
    }

    #[test]
    fn item_lists_load_only_when_requested() {
        let (workspace, invoice_loads, document_loads) = workspace();
        workspace
            .query_invoices(&InvoiceQuery::range(
                "c1",
                DateRange::new(
                    chrono::NaiveDate::from_ymd_opt(2025, 3, 1).unwrap(),
                    chrono::NaiveDate::from_ymd_opt(2025, 3, 31).unwrap(),
                ),
            ))
            .unwrap();
        assert_eq!(invoice_loads.get(), 1);
        assert_eq!(document_loads.get(), 0);
        workspace.documents_for_company("c1").unwrap();
        assert_eq!(document_loads.get(), 1);
    }

    #[test]
    fn company_failure_is_reported_instead_of_showing_an_empty_workspace() {
        let workspace = failing_workspace();
        assert_eq!(workspace.error(), Some(&RepositoryError("db down".into())));
        assert!(workspace.groups().is_empty());
    }

    #[test]
    fn saved_company_is_stored_and_the_explorer_snapshot_follows() {
        let (mut workspace, _, _) = workspace();

        let mut renamed = workspace.groups()[0].company.clone();
        renamed.name = "Acme Việt Nam".into();
        renamed.settings.tax_code = "0101248141".into();
        renamed.settings.invoices.account.username = "hddt-user".into();
        workspace.save_company(renamed).unwrap();
        assert_eq!(workspace.groups().len(), 2);
        assert_eq!(workspace.groups()[0].company.name, "Acme Việt Nam");
        assert_eq!(
            workspace.groups()[0].company.settings.tax_code,
            "0101248141"
        );
        assert_eq!(
            workspace.groups()[0]
                .company
                .settings
                .invoices
                .account
                .username,
            "hddt-user"
        );

        assert!(workspace.save_company(Company::new("c3", "Gamma")).is_ok());
        assert_eq!(workspace.groups().len(), 3);
        assert_eq!(workspace.groups()[2].company.name, "Gamma");
    }

    #[test]
    fn save_failure_is_returned_and_leaves_the_snapshot_alone() {
        let mut workspace = failing_workspace();
        assert!(workspace.save_company(Company::new("c1", "Acme")).is_err());
        assert!(workspace.groups().is_empty());
    }

    #[test]
    fn item_failure_is_returned_to_the_caller() {
        let workspace = failing_workspace();
        assert_eq!(
            workspace.query_invoices(&InvoiceQuery::range(
                "c1",
                DateRange::new(
                    chrono::NaiveDate::from_ymd_opt(2025, 3, 1).unwrap(),
                    chrono::NaiveDate::from_ymd_opt(2025, 3, 31).unwrap(),
                ),
            )),
            Err(RepositoryError("db down".into()))
        );
        assert_eq!(
            workspace.documents_for_company("c1"),
            Err(RepositoryError("db down".into()))
        );
    }
}
