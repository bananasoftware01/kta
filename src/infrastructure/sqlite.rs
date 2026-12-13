//! The app's local store: one SQLite file in the user's data directory.
//!
//! Companies and their settings live as JSON in one column, so a settings field
//! can be added without a migration. Invoices, documents and month coverage are
//! typed columns because the tables filter, count and aggregate them.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{Local, NaiveDate, NaiveDateTime};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use crate::application::{
    CompanyRepository, DetailCoverage, DocumentRepository, InvoicePage, InvoiceQuery,
    InvoiceRepository, InvoiceSort, PAGE_SIZE, RepositoryError, RepositoryResult,
};
use crate::domain::{
    Company, DateRange, Document, DocumentStatus, DocumentType, Invoice, InvoiceSide,
    InvoiceStatus, RangeCoverage,
};

use super::files::FileStore;

/// Schema version. `PRAGMA user_version` tracks it, and `migrate` upgrades
/// what an older install left behind.
const SCHEMA_VERSION: i64 = 7;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS companies (
    id   TEXT PRIMARY KEY,
    data TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS invoices (
    id               TEXT PRIMARY KEY,
    company_id       TEXT NOT NULL,
    side             TEXT NOT NULL,
    number           TEXT NOT NULL,
    symbol           TEXT NOT NULL,
    symbol_template  TEXT NOT NULL,
    seller_tax_code  TEXT NOT NULL,
    issued_on        TEXT NOT NULL,
    partner_name     TEXT NOT NULL,
    partner_tax_code TEXT NOT NULL,
    status           TEXT NOT NULL,
    total_vnd        INTEGER NOT NULL,
    search_text      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS invoices_by_month ON invoices (company_id, issued_on DESC);
CREATE INDEX IF NOT EXISTS invoices_by_side ON invoices (company_id, side, issued_on DESC);
CREATE TABLE IF NOT EXISTS documents (
    id           TEXT PRIMARY KEY,
    company_id   TEXT NOT NULL,
    title        TEXT NOT NULL,
    doc_type     TEXT NOT NULL,
    created_at   TEXT NOT NULL,
    file_size_kb INTEGER NOT NULL,
    status       TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS documents_by_company ON documents (company_id, created_at DESC);
CREATE TABLE IF NOT EXISTS invoice_details (
    invoice_id TEXT PRIMARY KEY,
    data       TEXT NOT NULL,
    at         TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS invoice_files (
    invoice_id TEXT PRIMARY KEY,
    company_id TEXT NOT NULL,
    side       TEXT NOT NULL,
    kind       TEXT NOT NULL,
    path       TEXT NOT NULL,
    sha256     TEXT NOT NULL,
    bytes      INTEGER NOT NULL,
    at         TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS invoice_files_by_company ON invoice_files (company_id, side);
CREATE TABLE IF NOT EXISTS invoice_coverage (
    company_id TEXT NOT NULL,
    side       TEXT NOT NULL,
    day        TEXT NOT NULL,
    at         TEXT NOT NULL,
    PRIMARY KEY (company_id, side, day)
);
";

/// Timestamp format for stored dates, shared by every table.
const TIME: &str = "%Y-%m-%dT%H:%M:%S";

/// What the detail and XML endpoints need to identify one invoice again, plus
/// the facts the file layout needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingDetail {
    pub invoice_id: String,
    pub seller_tax_code: String,
    pub symbol: String,
    pub number: String,
    pub symbol_template: String,
    pub issued_on: NaiveDate,
    /// The portal's JSON detail is already stored for this row.
    pub has_detail: bool,
}

/// One row of the file index: where an invoice's bytes live and what they are.
#[derive(Clone, Debug)]
pub struct InvoiceFile {
    pub invoice_id: String,
    pub company_id: String,
    pub side: InvoiceSide,
    /// `xml` for the portal's original, `json` when the portal has no original
    /// and the JSON detail is the only record. Derived files are never indexed
    /// with either of those two.
    pub kind: String,
    /// Relative to the file store root.
    pub path: String,
    pub sha256: String,
    pub bytes: i64,
    pub at: NaiveDateTime,
}

#[derive(Clone)]
pub struct SqliteRepository {
    path: PathBuf,
}

impl SqliteRepository {
    /// Opens (creating when missing) the database at `path`.
    pub fn open(path: impl Into<PathBuf>) -> RepositoryResult<Self> {
        let path = path.into();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|error| {
                RepositoryError(format!("Không tạo được thư mục dữ liệu: {error}"))
            })?;
        }
        let repository = Self { path };
        let connection = repository.connection()?;
        // WAL lets the import thread write while the UI reads.
        connection
            .query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))
            .map_err(sql_error)?;
        repository.migrate(&connection)?;
        Ok(repository)
    }

    /// `<user data dir>/kta/kta.db`, the one database every install uses.
    pub fn in_data_dir() -> RepositoryResult<Self> {
        let dir = dirs::data_dir().ok_or_else(|| {
            RepositoryError("Không tìm thấy thư mục dữ liệu của người dùng".into())
        })?;
        Self::open(dir.join("kta").join("kta.db"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Stores or refreshes every invoice of a list, keyed by the portal id, so a
    /// status change updates the row instead of adding a duplicate.
    pub fn upsert_invoices(
        &self,
        company_id: &str,
        invoices: &[Invoice],
    ) -> RepositoryResult<usize> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction().map_err(sql_error)?;
        {
            let mut statement = transaction
                .prepare(
                    "INSERT INTO invoices (
                        id, company_id, side, number, symbol, symbol_template,
                        seller_tax_code, issued_on, partner_name, partner_tax_code, status,
                        total_vnd, search_text
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                     ON CONFLICT(id) DO UPDATE SET
                        side = excluded.side,
                        number = excluded.number,
                        symbol = excluded.symbol,
                        symbol_template = excluded.symbol_template,
                        seller_tax_code = excluded.seller_tax_code,
                        issued_on = excluded.issued_on,
                        partner_name = excluded.partner_name,
                        partner_tax_code = excluded.partner_tax_code,
                        status = excluded.status,
                        total_vnd = excluded.total_vnd,
                        search_text = excluded.search_text",
                )
                .map_err(sql_error)?;
            for invoice in invoices {
                statement
                    .execute(params![
                        invoice.id,
                        company_id,
                        invoice.side.as_str(),
                        invoice.number,
                        invoice.symbol,
                        invoice.symbol_template,
                        invoice.seller_tax_code,
                        invoice.issued_on.format("%Y-%m-%d").to_string(),
                        invoice.partner_name,
                        invoice.partner_tax_code,
                        invoice.status.as_str(),
                        invoice.total_vnd as i64,
                        search_text(invoice),
                    ])
                    .map_err(sql_error)?;
            }
        }
        transaction.commit().map_err(sql_error)?;
        Ok(invoices.len())
    }

    /// Records that every day of `range` has been read, replacing older reads.
    pub fn record_coverage(
        &self,
        company_id: &str,
        side: InvoiceSide,
        range: DateRange,
        at: NaiveDateTime,
    ) -> RepositoryResult<()> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction().map_err(sql_error)?;
        {
            let mut statement = transaction
                .prepare(
                    "INSERT INTO invoice_coverage (company_id, side, day, at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(company_id, side, day) DO UPDATE SET at = excluded.at",
                )
                .map_err(sql_error)?;
            let stored_at = at.format(TIME).to_string();
            let mut day = range.from;
            loop {
                statement
                    .execute(params![
                        company_id,
                        side.as_str(),
                        RangeCoverage::day_key(day),
                        stored_at,
                    ])
                    .map_err(sql_error)?;
                if day >= range.to {
                    break;
                }
                day = day.succ_opt().unwrap_or(range.to);
            }
        }
        transaction.commit().map_err(sql_error)?;
        Ok(())
    }

    /// Invoices of `range` with no file on disk yet, newest first. A row that
    /// has its JSON detail but no file only needs the XML.
    pub fn pending_files(
        &self,
        company_id: &str,
        side: InvoiceSide,
        range: DateRange,
    ) -> RepositoryResult<Vec<PendingDetail>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT i.id, i.seller_tax_code, i.symbol, i.number, i.symbol_template,
                        i.issued_on,
                        EXISTS (SELECT 1 FROM invoice_details d WHERE d.invoice_id = i.id)
                 FROM invoices i
                 WHERE i.company_id = ?1 AND i.side = ?2 AND i.issued_on BETWEEN ?3 AND ?4
                   AND NOT EXISTS (SELECT 1 FROM invoice_files f WHERE f.invoice_id = i.id)
                 ORDER BY i.issued_on DESC, i.rowid DESC",
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map(
                params![
                    company_id,
                    side.as_str(),
                    RangeCoverage::day_key(range.from),
                    RangeCoverage::day_key(range.to),
                ],
                |row| {
                    Ok(PendingDetail {
                        invoice_id: row.get(0)?,
                        seller_tax_code: row.get(1)?,
                        symbol: row.get(2)?,
                        number: row.get(3)?,
                        symbol_template: row.get(4)?,
                        issued_on: NaiveDate::parse_from_str(&row.get::<_, String>(5)?, "%Y-%m-%d")
                            .unwrap_or_default(),
                        has_detail: row.get(6)?,
                    })
                },
            )
            .map_err(sql_error)?;
        let mut pending = Vec::new();
        for row in rows {
            pending.push(row.map_err(sql_error)?);
        }
        Ok(pending)
    }

    /// Stores one invoice's detail as the portal sent it.
    pub fn save_detail(
        &self,
        invoice_id: &str,
        data: &str,
        at: NaiveDateTime,
    ) -> RepositoryResult<()> {
        self.connection()?
            .execute(
                "INSERT INTO invoice_details (invoice_id, data, at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(invoice_id) DO UPDATE SET data = excluded.data, at = excluded.at",
                params![invoice_id, data, at.format(TIME).to_string()],
            )
            .map_err(sql_error)?;
        Ok(())
    }

    /// Indexes one file. Writing it twice keeps one row.
    pub fn save_file(&self, file: &InvoiceFile) -> RepositoryResult<()> {
        self.connection()?
            .execute(
                "INSERT INTO invoice_files (invoice_id, company_id, side, kind, path, sha256, bytes, at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(invoice_id) DO UPDATE SET
                    kind = excluded.kind, path = excluded.path, sha256 = excluded.sha256,
                    bytes = excluded.bytes, at = excluded.at",
                params![
                    file.invoice_id,
                    file.company_id,
                    file.side.as_str(),
                    file.kind,
                    file.path,
                    file.sha256,
                    file.bytes,
                    file.at.format(TIME).to_string(),
                ],
            )
            .map_err(sql_error)?;
        Ok(())
    }

    /// The id of the invoice with this identity in one book, if the store has
    /// it. An import asks before it writes: the same invoice must not land twice.
    pub fn find_invoice(
        &self,
        company_id: &str,
        side: InvoiceSide,
        seller_tax_code: &str,
        symbol: &str,
        number: &str,
    ) -> RepositoryResult<Option<String>> {
        self.connection()?
            .query_row(
                "SELECT id FROM invoices
                 WHERE company_id = ?1 AND side = ?2 AND seller_tax_code = ?3
                   AND symbol = ?4 AND number = ?5",
                params![company_id, side.as_str(), seller_tax_code, symbol, number],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(sql_error)
    }

    /// One invoice as the table shows it, by id — what an import answers with.
    pub fn find_invoice_by_id(
        &self,
        company_id: &str,
        invoice_id: &str,
    ) -> RepositoryResult<Option<Invoice>> {
        Ok(self
            .select(
                "i.id = ?",
                vec![Value::Text(invoice_id.to_string())],
                company_id,
                InvoiceSort::default(),
                None,
            )?
            .into_iter()
            .next())
    }

    /// Every indexed file of one company, for the startup check.
    pub fn files_of(&self, company_id: &str) -> RepositoryResult<Vec<InvoiceFile>> {
        self.files(Some(company_id))
    }

    /// Drops index rows whose file is gone — deleted or moved by hand — so the
    /// invoice is read again instead of the table offering a file that is not
    /// there. Returns how many rows went.
    pub fn forget_missing_files(&self, store: &FileStore) -> RepositoryResult<usize> {
        let gone = store.missing(&self.files(None)?);
        let connection = self.connection()?;
        let mut removed = 0;
        for invoice_id in gone {
            removed += connection
                .execute(
                    "DELETE FROM invoice_files WHERE invoice_id = ?1",
                    params![invoice_id],
                )
                .map_err(sql_error)?;
        }
        Ok(removed)
    }

    fn files(&self, company_id: Option<&str>) -> RepositoryResult<Vec<InvoiceFile>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT invoice_id, company_id, side, kind, path, sha256, bytes, at
                 FROM invoice_files WHERE ?1 IS NULL OR company_id = ?1",
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map(params![company_id], |row| {
                Ok(InvoiceFile {
                    invoice_id: row.get(0)?,
                    company_id: row.get(1)?,
                    side: InvoiceSide::parse(&row.get::<_, String>(2)?)
                        .unwrap_or(InvoiceSide::Purchase),
                    kind: row.get(3)?,
                    path: row.get(4)?,
                    sha256: row.get(5)?,
                    bytes: row.get(6)?,
                    at: NaiveDateTime::parse_from_str(&row.get::<_, String>(7)?, TIME)
                        .unwrap_or_default(),
                })
            })
            .map_err(sql_error)?;
        let mut files = Vec::new();
        for row in rows {
            files.push(row.map_err(sql_error)?);
        }
        Ok(files)
    }

    pub fn detail_json(&self, invoice_id: &str) -> RepositoryResult<Option<String>> {
        self.connection()?
            .query_row(
                "SELECT data FROM invoice_details WHERE invoice_id = ?1",
                params![invoice_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql_error)
    }

    /// How much of `range` has been read, and when the newest day was read.
    pub fn coverage_of(
        &self,
        company_id: &str,
        side: InvoiceSide,
        range: DateRange,
    ) -> RepositoryResult<RangeCoverage> {
        let (covered, last_at): (i64, Option<String>) = self
            .connection()?
            .query_row(
                "SELECT COUNT(*), MAX(at) FROM invoice_coverage
                 WHERE company_id = ?1 AND side = ?2 AND day BETWEEN ?3 AND ?4",
                params![
                    company_id,
                    side.as_str(),
                    RangeCoverage::day_key(range.from),
                    RangeCoverage::day_key(range.to),
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(sql_error)?;
        Ok(RangeCoverage {
            covered: covered.max(0) as usize,
            days: range.days() as usize,
            last_at: last_at.and_then(|at| NaiveDateTime::parse_from_str(&at, TIME).ok()),
        })
    }

    /// How many of a range's invoices have their detail on disk. A tab is one
    /// book, so this is one row of work in practice; an empty side list (the
    /// export path) counts both books.
    fn detail_coverage(
        &self,
        company_id: &str,
        sides: &[InvoiceSide],
        range: DateRange,
    ) -> RepositoryResult<DetailCoverage> {
        let mut values = vec![
            Value::Text(company_id.to_string()),
            Value::Text(RangeCoverage::day_key(range.from)),
            Value::Text(RangeCoverage::day_key(range.to)),
        ];
        let mut side_clause = String::new();
        if !sides.is_empty() {
            side_clause = format!(" AND i.side IN ({})", placeholders(sides.len()));
            values.extend(
                sides
                    .iter()
                    .map(|side| Value::Text(side.as_str().to_string())),
            );
        }
        let (total, loaded): (i64, i64) = self
            .connection()?
            .query_row(
                &format!(
                    "SELECT COUNT(*),
                            COALESCE(SUM(CASE WHEN d.invoice_id IS NOT NULL THEN 1 ELSE 0 END), 0)
                     FROM invoices i
                     LEFT JOIN invoice_details d ON d.invoice_id = i.id
                     WHERE i.company_id = ? AND i.issued_on BETWEEN ? AND ?{side_clause}"
                ),
                params_from_iter(values),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(sql_error)?;
        Ok(DetailCoverage {
            loaded: loaded.max(0) as usize,
            total: total.max(0) as usize,
        })
    }

    fn migrate(&self, connection: &Connection) -> RepositoryResult<()> {
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(sql_error)?;
        if version < 2 && self.has_table(connection, "invoices")? {
            // Version 1 had no invoice side, no search text, and one last-run
            // stamp per company instead of per-month coverage.
            connection
                .execute_batch(
                    "ALTER TABLE invoices ADD COLUMN side TEXT NOT NULL DEFAULT 'Purchase';
                     ALTER TABLE invoices ADD COLUMN search_text TEXT NOT NULL DEFAULT '';
                     DROP TABLE IF EXISTS invoice_sync;
                     DROP TABLE IF EXISTS invoice_coverage;",
                )
                .map_err(sql_error)?;
        }
        if version < 4 {
            // Coverage only remembers which days were read, so rebuilding it is
            // safer than migrating an earlier shape of it.
            connection
                .execute_batch("DROP TABLE IF EXISTS invoice_coverage;")
                .map_err(sql_error)?;
        }
        if version < 6 {
            // Coverage is per book now; the table is only a record of what was
            // read, so rebuilding it is safer than migrating an earlier shape.
            connection
                .execute_batch("DROP TABLE IF EXISTS invoice_coverage;")
                .map_err(sql_error)?;
        }
        if version < 5 && self.has_table(connection, "invoices")? {
            // Version 5 keeps the two facts the detail endpoint identifies an
            // invoice by, and the details themselves.
            connection
                .execute_batch(
                    "ALTER TABLE invoices ADD COLUMN symbol_template TEXT NOT NULL DEFAULT '1';
                     ALTER TABLE invoices ADD COLUMN seller_tax_code TEXT NOT NULL DEFAULT '';",
                )
                .map_err(sql_error)?;
        }
        connection.execute_batch(SCHEMA).map_err(sql_error)?;
        if version < SCHEMA_VERSION {
            connection
                .execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}"))
                .map_err(sql_error)?;
        }
        Ok(())
    }

    fn has_table(&self, connection: &Connection, name: &str) -> RepositoryResult<bool> {
        let count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                params![name],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        Ok(count > 0)
    }

    fn connection(&self) -> RepositoryResult<Connection> {
        let connection = Connection::open(&self.path).map_err(sql_error)?;
        connection
            .busy_timeout(Duration::from_secs(5))
            .map_err(sql_error)?;
        Ok(connection)
    }

    /// One page of rows. `page` is `(limit, offset)`; `None` reads everything the
    /// filter matches, which is what an export asks for.
    fn select(
        &self,
        filter: &str,
        values: Vec<Value>,
        company_id: &str,
        sort: InvoiceSort,
        page: Option<(usize, usize)>,
    ) -> RepositoryResult<Vec<Invoice>> {
        let connection = self.connection()?;
        let limit = page
            .map(|(limit, offset)| format!(" LIMIT {limit} OFFSET {offset}"))
            .unwrap_or_default();
        let direction = if sort.descending { "DESC" } else { "ASC" };
        let mut statement = connection
            .prepare(&format!(
                "SELECT i.id, i.side, i.number, i.symbol, i.symbol_template, i.seller_tax_code,
                        i.issued_on, i.partner_name, i.partner_tax_code, i.status, i.total_vnd,
                        EXISTS (SELECT 1 FROM invoice_details d WHERE d.invoice_id = i.id),
                        f.path
                 FROM invoices i
                 LEFT JOIN invoice_files f ON f.invoice_id = i.id
                 WHERE {filter}
                 ORDER BY {} {direction}, i.rowid DESC{limit}",
                sort.key.column()
            ))
            .map_err(sql_error)?;
        let rows = statement
            .query_map(params_from_iter(values), |row| {
                Ok(RawInvoice {
                    id: row.get(0)?,
                    side: row.get(1)?,
                    number: row.get(2)?,
                    symbol: row.get(3)?,
                    symbol_template: row.get(4)?,
                    seller_tax_code: row.get(5)?,
                    issued_on: row.get(6)?,
                    partner_name: row.get(7)?,
                    partner_tax_code: row.get(8)?,
                    status: row.get(9)?,
                    total_vnd: row.get(10)?,
                    detail_loaded: row.get(11)?,
                    file_path: row.get(12)?,
                })
            })
            .map_err(sql_error)?;

        let mut invoices = Vec::new();
        for row in rows {
            let row = row.map_err(sql_error)?;
            invoices.push(Invoice {
                id: row.id,
                company_id: company_id.to_string(),
                side: InvoiceSide::parse(&row.side).unwrap_or(InvoiceSide::Purchase),
                number: row.number,
                symbol: row.symbol,
                symbol_template: row.symbol_template,
                seller_tax_code: row.seller_tax_code,
                issued_on: NaiveDate::parse_from_str(&row.issued_on, "%Y-%m-%d").map_err(
                    |error| RepositoryError(format!("Ngày lập hóa đơn không đọc được: {error}")),
                )?,
                partner_name: row.partner_name,
                partner_tax_code: row.partner_tax_code,
                status: InvoiceStatus::parse(&row.status).unwrap_or(InvoiceStatus::New),
                total_vnd: row.total_vnd.max(0) as u64,
                detail_loaded: row.detail_loaded,
                file_path: row.file_path,
            });
        }
        Ok(invoices)
    }
}

impl CompanyRepository for SqliteRepository {
    fn list(&self) -> RepositoryResult<Vec<Company>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare("SELECT data FROM companies ORDER BY id")
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sql_error)?;
        let mut companies = Vec::new();
        for stored in rows {
            let stored = stored.map_err(sql_error)?;
            companies.push(serde_json::from_str(&stored).map_err(|error| {
                RepositoryError(format!("Bản ghi công ty không đọc được: {error}"))
            })?);
        }
        Ok(companies)
    }

    fn save(&self, company: Company) -> RepositoryResult<Company> {
        let mut company = company;
        if company.id.trim().is_empty() {
            // Local rows only: a wall clock id is enough and needs no counter.
            company.id = format!("company-{}", Local::now().timestamp_millis());
        }
        let data = serde_json::to_string(&company)
            .map_err(|error| RepositoryError(format!("Không lưu được công ty: {error}")))?;
        self.connection()?
            .execute(
                "INSERT INTO companies (id, data) VALUES (?1, ?2)
                 ON CONFLICT(id) DO UPDATE SET data = excluded.data",
                params![company.id, data],
            )
            .map_err(sql_error)?;
        Ok(company)
    }

    /// Everything that points at the company, in one transaction, so a failure
    /// cannot leave invoices whose company is gone. Downloaded files stay.
    fn delete(&self, company_id: &str) -> RepositoryResult<()> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction().map_err(sql_error)?;
        let remove = [
            "DELETE FROM invoice_details WHERE invoice_id IN
                 (SELECT id FROM invoices WHERE company_id = ?1)",
            "DELETE FROM invoice_files WHERE company_id = ?1",
            "DELETE FROM invoices WHERE company_id = ?1",
            "DELETE FROM documents WHERE company_id = ?1",
            "DELETE FROM invoice_coverage WHERE company_id = ?1",
            "DELETE FROM companies WHERE id = ?1",
        ];
        for statement in remove {
            transaction
                .execute(statement, params![company_id])
                .map_err(sql_error)?;
        }
        transaction.commit().map_err(sql_error)?;
        Ok(())
    }
}

impl InvoiceRepository for SqliteRepository {
    fn count(&self, company_id: &str) -> RepositoryResult<usize> {
        let count: i64 = self
            .connection()?
            .query_row(
                "SELECT COUNT(*) FROM invoices WHERE company_id = ?1",
                params![company_id],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        Ok(count.max(0) as usize)
    }

    fn count_side(&self, company_id: &str, side: InvoiceSide) -> RepositoryResult<usize> {
        let count: i64 = self
            .connection()?
            .query_row(
                "SELECT COUNT(*) FROM invoices WHERE company_id = ?1 AND side = ?2",
                params![company_id, side.as_str()],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        Ok(count.max(0) as usize)
    }

    /// Filters in SQL: the totals cover every matching row, the rows themselves
    /// are one page of `PAGE_SIZE`.
    fn detail_missing(
        &self,
        company_id: &str,
        side: InvoiceSide,
        range: DateRange,
    ) -> RepositoryResult<usize> {
        Ok(self.detail_coverage(company_id, &[side], range)?.missing())
    }

    fn detail(&self, invoice_id: &str) -> RepositoryResult<Option<String>> {
        self.detail_json(invoice_id)
    }

    fn all(&self, query: &InvoiceQuery) -> RepositoryResult<Vec<Invoice>> {
        let (filter, values) = invoice_filter(query);
        self.select(
            &filter,
            values,
            &query.company_id,
            InvoiceSort::default(),
            None,
        )
    }

    fn query(&self, query: &InvoiceQuery) -> RepositoryResult<InvoicePage> {
        let connection = self.connection()?;
        let (filter, values) = invoice_filter(query);

        let (total, total_vnd) = connection
            .query_row(
                &format!(
                    "SELECT COUNT(*), COALESCE(SUM(i.total_vnd), 0) FROM invoices i WHERE {filter}"
                ),
                params_from_iter(values.clone()),
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )
            .map_err(sql_error)?;

        let offset = query.offset;
        let invoices = self.select(
            &filter,
            values,
            &query.company_id,
            query.sort,
            Some((PAGE_SIZE, offset)),
        )?;

        let total = total.max(0) as usize;
        Ok(InvoicePage {
            truncated: total > offset + invoices.len(),
            offset,
            total,
            total_vnd: total_vnd.max(0) as u64,
            coverage: match query.sides.first() {
                Some(side) => self.coverage_of(&query.company_id, *side, query.range)?,
                None => RangeCoverage::default(),
            },
            // Deliberately not filtered: the header's point is how much of the
            // *range* is on disk, not how much of the current search.
            details: self.detail_coverage(&query.company_id, &query.sides, query.range)?,
            rows: invoices,
        })
    }
}

impl DocumentRepository for SqliteRepository {
    fn count(&self, company_id: &str) -> RepositoryResult<usize> {
        let count: i64 = self
            .connection()?
            .query_row(
                "SELECT COUNT(*) FROM documents WHERE company_id = ?1",
                params![company_id],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        Ok(count.max(0) as usize)
    }

    fn list(&self, company_id: &str) -> RepositoryResult<Vec<Document>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT id, title, doc_type, created_at, file_size_kb, status
                 FROM documents WHERE company_id = ?1
                 ORDER BY created_at DESC, rowid DESC",
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map(params![company_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, String>(5)?,
                ))
            })
            .map_err(sql_error)?;

        let mut documents = Vec::new();
        for row in rows {
            let (id, title, doc_type, created_at, file_size_kb, status) = row.map_err(sql_error)?;
            documents.push(Document {
                id,
                company_id: company_id.to_string(),
                title,
                doc_type: DocumentType::parse(&doc_type).unwrap_or(DocumentType::Contract),
                created_at: NaiveDate::parse_from_str(&created_at, "%Y-%m-%d").map_err(
                    |error| RepositoryError(format!("Ngày chứng từ không đọc được: {error}")),
                )?,
                file_size_kb: file_size_kb.max(0) as u32,
                status: DocumentStatus::parse(&status).unwrap_or(DocumentStatus::Active),
            });
        }
        Ok(documents)
    }
}

/// `?` placeholders for an `IN` list.
/// The `WHERE` clause and its values for one tab's filter, shared by the paged
/// query and the export.
fn invoice_filter(query: &InvoiceQuery) -> (String, Vec<Value>) {
    let mut conditions = vec!["i.company_id = ?".to_string()];
    let mut values = vec![Value::Text(query.company_id.clone())];

    conditions.push("i.issued_on BETWEEN ? AND ?".into());
    values.push(Value::Text(RangeCoverage::day_key(query.range.from)));
    values.push(Value::Text(RangeCoverage::day_key(query.range.to)));
    if !query.sides.is_empty() {
        conditions.push(format!("i.side IN ({})", placeholders(query.sides.len())));
        values.extend(
            query
                .sides
                .iter()
                .map(|side| Value::Text(side.as_str().to_string())),
        );
    }
    if !query.statuses.is_empty() {
        conditions.push(format!(
            "status IN ({})",
            placeholders(query.statuses.len())
        ));
        values.extend(
            query
                .statuses
                .iter()
                .map(|status| Value::Text(status.as_str().to_string())),
        );
    }
    let search = query.search.trim().to_lowercase();
    if !search.is_empty() {
        conditions.push("i.search_text LIKE ?".into());
        values.push(Value::Text(format!("%{search}%")));
    }
    let filter = conditions.join(" AND ");
    (filter, values)
}

fn placeholders(count: usize) -> String {
    vec!["?"; count].join(", ")
}

/// Everything a search may match, lowercased once at write time: SQLite's
/// `lower()` only folds ASCII, so `CÔNG TY` would never match `công ty`.
///
/// shortcut: no accent folding, so `cong` does not find `công`; add a folded
/// column when search needs it.
fn search_text(invoice: &Invoice) -> String {
    format!(
        "{} {} {} {}",
        invoice.number, invoice.symbol, invoice.partner_name, invoice.partner_tax_code
    )
    .to_lowercase()
}

fn sql_error(error: rusqlite::Error) -> RepositoryError {
    RepositoryError(format!("Cơ sở dữ liệu: {error}"))
}

/// One invoice row as stored, before the typed fields are parsed.
struct RawInvoice {
    id: String,
    side: String,
    number: String,
    symbol: String,
    symbol_template: String,
    seller_tax_code: String,
    issued_on: String,
    partner_name: String,
    partner_tax_code: String,
    status: String,
    total_vnd: i64,
    detail_loaded: bool,
    file_path: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::{InvoiceFile, SqliteRepository};
    use crate::application::{
        CompanyRepository, InvoiceQuery, InvoiceRepository, InvoiceSort, InvoiceSortKey, PAGE_SIZE,
        Workspace,
    };
    use crate::domain::{Company, DateRange, DocumentType, Invoice, InvoiceSide, InvoiceStatus};
    use crate::infrastructure::FileStore;
    use chrono::NaiveDate;

    /// A repository over a file no other test touches, removed when dropped.
    struct TempDb {
        repository: SqliteRepository,
        path: std::path::PathBuf,
    }

    impl TempDb {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("kta-test-{name}-{}.db", std::process::id()));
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

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2025, 3, day).expect("valid date")
    }

    /// The whole of March 2025.
    fn march() -> DateRange {
        DateRange::new(date(1), date(31))
    }

    fn invoice(
        id: &str,
        day: u32,
        side: InvoiceSide,
        status: InvoiceStatus,
        total: u64,
    ) -> Invoice {
        Invoice {
            id: id.into(),
            company_id: "c1".into(),
            side,
            number: "1000".into(),
            symbol: "K25THA".into(),
            symbol_template: "1".into(),
            seller_tax_code: "0109744141".into(),
            detail_loaded: false,
            file_path: None,
            issued_on: date(day),
            partner_name: "CÔNG TY BÁN".into(),
            partner_tax_code: "0101248141".into(),
            status,
            total_vnd: total,
        }
    }

    /// One month of rows on both sides, with two statuses and two partners.
    fn seed(repository: &SqliteRepository) {
        let mut sold = invoice("a", 10, InvoiceSide::Sold, InvoiceStatus::New, 1_100_000);
        sold.partner_name = "CÔNG TY MUA".into();
        sold.partner_tax_code = "0304043037".into();
        let mut adjusted = invoice(
            "b",
            11,
            InvoiceSide::Purchase,
            InvoiceStatus::Adjusted,
            2_200_000,
        );
        adjusted.number = "2000".into();
        repository
            .upsert_invoices("c1", &[sold, adjusted])
            .expect("seed");
    }

    #[test]
    fn a_company_round_trips_with_its_settings() {
        let db = TempDb::new("company");
        let mut company = Company::new("", "Acme Việt Nam");
        company.settings.tax_code = "0101248141".into();
        company.settings.invoices.account.username = "hddt-user".into();
        company.settings.invoices.account.password = "secret".into();
        company.settings.invoices.auto_sync_minutes = 1440;
        company.settings.documents.types = vec![DocumentType::TaxDocument];

        let stored = db.repository.save(company).expect("saved");
        assert!(!stored.id.is_empty(), "a new company gets an id");

        let companies = CompanyRepository::list(&db.repository).expect("listed");
        assert_eq!(companies, vec![stored.clone()]);
        assert_eq!(companies[0].settings.invoices.auto_sync_minutes, 1440);
        assert_eq!(
            companies[0].settings.documents.types,
            vec![DocumentType::TaxDocument]
        );
    }

    #[test]
    fn syncing_twice_updates_rows_instead_of_duplicating_them() {
        let db = TempDb::new("upsert");
        seed(&db.repository);
        db.repository
            .upsert_invoices(
                "c1",
                &[invoice(
                    "a",
                    10,
                    InvoiceSide::Sold,
                    InvoiceStatus::Replaced,
                    1_100_000,
                )],
            )
            .expect("second sync");

        let page = db
            .repository
            .query(&InvoiceQuery::range("c1", march()))
            .expect("queried");
        assert_eq!(page.total, 2);
        assert_eq!(page.rows[0].id, "b", "newest first");
        assert_eq!(page.rows[1].status, InvoiceStatus::Replaced);
        assert_eq!(page.total_vnd, 3_300_000);
        assert!(!page.truncated);
        assert_eq!(InvoiceRepository::count(&db.repository, "c1").unwrap(), 2);
        assert_eq!(
            InvoiceRepository::count(&db.repository, "other").unwrap(),
            0
        );
    }

    #[test]
    fn a_month_filter_never_leaks_a_neighbouring_month() {
        let db = TempDb::new("month");
        seed(&db.repository);
        db.repository
            .upsert_invoices(
                "c1",
                &[Invoice {
                    issued_on: NaiveDate::from_ymd_opt(2025, 2, 28).unwrap(),
                    id: "february".into(),
                    ..invoice("x", 1, InvoiceSide::Purchase, InvoiceStatus::New, 500)
                }],
            )
            .expect("february row");

        let march_page = db
            .repository
            .query(&InvoiceQuery::range("c1", march()))
            .expect("march");
        assert_eq!(march_page.total, 2);
        assert!(march_page.rows.iter().all(|row| row.id != "february"));

        let february = db
            .repository
            .query(&InvoiceQuery::range(
                "c1",
                DateRange::new(
                    NaiveDate::from_ymd_opt(2025, 2, 1).unwrap(),
                    NaiveDate::from_ymd_opt(2025, 2, 28).unwrap(),
                ),
            ))
            .expect("february");
        assert_eq!(february.total, 1);
    }

    #[test]
    fn side_status_and_search_filters_narrow_the_result_and_the_total() {
        let db = TempDb::new("filters");
        seed(&db.repository);

        let mut sold_only = InvoiceQuery::range("c1", march());
        sold_only.sides = vec![InvoiceSide::Sold];
        let page = db.repository.query(&sold_only).expect("sold");
        assert_eq!(page.total, 1);
        assert_eq!(page.rows[0].id, "a");
        assert_eq!(page.total_vnd, 1_100_000);

        let mut exceptions = InvoiceQuery::range("c1", march());
        exceptions.statuses = vec![InvoiceStatus::Adjusted, InvoiceStatus::Cancelled];
        let page = db.repository.query(&exceptions).expect("exceptions");
        assert_eq!(page.total, 1);
        assert_eq!(page.rows[0].id, "b");

        // Search is case-insensitive for Vietnamese, and matches the number too.
        for needle in ["công ty mua", "CÔNG TY MUA", "0304043037", "1000"] {
            let mut query = InvoiceQuery::range("c1", march());
            query.search = needle.to_string();
            let page = db.repository.query(&query).expect("search");
            assert_eq!(page.total, 1, "{needle}");
            assert_eq!(page.rows[0].id, "a", "{needle}");
        }

        let mut nothing = InvoiceQuery::range("c1", march());
        nothing.search = "không có gì".into();
        assert_eq!(db.repository.query(&nothing).expect("empty").total, 0);
    }

    #[test]
    fn a_column_sort_orders_every_matching_row_not_just_the_page() {
        let db = TempDb::new("sort");
        seed(&db.repository);
        // A third row, so the order cannot be the insertion order by accident.
        db.repository
            .upsert_invoices(
                "c1",
                &[invoice(
                    "c",
                    1,
                    InvoiceSide::Sold,
                    InvoiceStatus::New,
                    900_000,
                )],
            )
            .expect("third row");

        let mut query = InvoiceQuery::range("c1", march());
        query.sort = InvoiceSort {
            key: InvoiceSortKey::Total,
            descending: false,
        };
        let page = db.repository.query(&query).expect("total ascending");
        let order: Vec<&str> = page.rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(order, vec!["c", "a", "b"]);

        query.sort.descending = true;
        let page = db.repository.query(&query).expect("total descending");
        let order: Vec<&str> = page.rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(order, vec!["b", "a", "c"]);

        // The default is still newest first.
        query.sort = InvoiceSort::default();
        let page = db.repository.query(&query).expect("by date");
        let order: Vec<&str> = page.rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(order, vec!["b", "a", "c"]);
    }

    #[test]
    fn deleting_a_company_removes_its_rows_and_leaves_the_others() {
        let db = TempDb::new("delete");
        seed(&db.repository);
        let invoice_id = db
            .repository
            .query(&InvoiceQuery::range("c1", march()))
            .expect("seed query")
            .rows[0]
            .id
            .clone();
        db.repository
            .save_detail(
                &invoice_id,
                "{\"hdhhdvu\":[]}",
                date(3).and_hms_opt(9, 0, 0).unwrap(),
            )
            .expect("detail");

        db.repository
            .upsert_invoices(
                "c2",
                &[Invoice {
                    company_id: "c2".into(),
                    id: "other".into(),
                    ..invoice("x", 10, InvoiceSide::Sold, InvoiceStatus::New, 500)
                }],
            )
            .expect("other company");
        db.repository
            .save(Company::new("c2", "Beta"))
            .expect("second company");

        db.repository.delete("c1").expect("deleted");

        let companies = CompanyRepository::list(&db.repository).expect("listed");
        assert_eq!(
            companies
                .iter()
                .map(|company| company.id.as_str())
                .collect::<Vec<_>>(),
            vec!["c2"]
        );
        assert_eq!(InvoiceRepository::count(&db.repository, "c1").unwrap(), 0);
        assert_eq!(
            InvoiceRepository::count(&db.repository, "c2").unwrap(),
            1,
            "the other company keeps its rows"
        );
        assert_eq!(db.repository.detail_json(&invoice_id).unwrap(), None);
    }

    #[test]
    fn coverage_is_kept_per_day_so_any_range_can_be_answered() {
        let db = TempDb::new("coverage");
        let at = date(3).and_hms_opt(9, 30, 0).unwrap();
        let before = db
            .repository
            .coverage_of("c1", InvoiceSide::Sold, march())
            .unwrap();
        assert!(before.is_empty());
        assert_eq!(before.days, 31);

        // Reading three days of March covers exactly those three.
        db.repository
            .record_coverage(
                "c1",
                InvoiceSide::Sold,
                DateRange::new(date(5), date(7)),
                at,
            )
            .unwrap();
        let three = db
            .repository
            .coverage_of("c1", InvoiceSide::Sold, march())
            .unwrap();
        assert_eq!(three.covered, 3);
        assert_eq!(three.missing(), 28);
        assert_eq!(three.last_at, Some(at));
        assert!(!three.is_complete());

        // The same days recorded again replace the timestamp, they do not double.
        let later = date(4).and_hms_opt(15, 0, 0).unwrap();
        db.repository
            .record_coverage(
                "c1",
                InvoiceSide::Sold,
                DateRange::new(date(6), date(6)),
                later,
            )
            .unwrap();
        assert_eq!(
            db.repository
                .coverage_of("c1", InvoiceSide::Sold, march())
                .unwrap()
                .covered,
            3
        );

        // A single-day question is exact, in both directions.
        let day = db
            .repository
            .coverage_of("c1", InvoiceSide::Sold, DateRange::new(date(6), date(6)))
            .unwrap();
        assert!(day.is_complete());
        assert_eq!(day.last_at, Some(later));
        let unread = db
            .repository
            .coverage_of("c1", InvoiceSide::Sold, DateRange::new(date(8), date(9)))
            .unwrap();
        assert!(unread.is_empty());

        // A whole month read makes that month complete; another company stays empty.
        db.repository
            .record_coverage("c1", InvoiceSide::Sold, march(), at)
            .unwrap();
        assert!(
            db.repository
                .coverage_of("c1", InvoiceSide::Sold, march())
                .unwrap()
                .is_complete()
        );
        assert!(
            db.repository
                .coverage_of("c2", InvoiceSide::Sold, march())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_row_knows_whether_its_detail_is_on_disk() {
        let db = TempDb::new("details");
        seed(&db.repository);

        let pending = db
            .repository
            .pending_files("c1", InvoiceSide::Purchase, march())
            .expect("pending");
        assert_eq!(pending.len(), 1, "one book, one unanswered invoice");
        assert_eq!(
            db.repository
                .pending_files("c1", InvoiceSide::Sold, march())
                .unwrap()
                .len(),
            1,
            "the other book has its own"
        );
        let first = pending[0].clone();
        assert_eq!(first.symbol, "K25THA");
        assert_eq!(first.symbol_template, "1");
        assert!(!first.seller_tax_code.is_empty());

        // The query projects the detail state, so the table can show a tick.
        let page = db
            .repository
            .query(&InvoiceQuery::range("c1", march()))
            .expect("query");
        assert!(page.rows.iter().all(|invoice| !invoice.detail_loaded));

        db.repository
            .save_detail(
                &first.invoice_id,
                "{\"hdhhdvu\":[]}",
                date(3).and_hms_opt(9, 0, 0).unwrap(),
            )
            .expect("detail saved");
        assert_eq!(
            db.repository
                .detail_json(&first.invoice_id)
                .unwrap()
                .as_deref(),
            Some("{\"hdhhdvu\":[]}")
        );
        let page = db
            .repository
            .query(&InvoiceQuery::range("c1", march()))
            .expect("query");
        assert_eq!(
            page.rows
                .iter()
                .filter(|invoice| invoice.detail_loaded)
                .count(),
            1
        );

        // The JSON is stored, so only the file is still queued.
        let still_pending = db
            .repository
            .pending_files("c1", InvoiceSide::Purchase, march())
            .unwrap();
        assert_eq!(still_pending.len(), 1);
        assert!(still_pending[0].has_detail, "the JSON is already stored");

        // Once the file is indexed, the invoice is not queued again.
        db.repository
            .save_file(&InvoiceFile {
                invoice_id: first.invoice_id.clone(),
                company_id: "c1".into(),
                side: InvoiceSide::Purchase,
                kind: "xml".into(),
                path: "c1/purchase/2025/03/k25tha-1.xml".into(),
                sha256: "00".into(),
                bytes: 42,
                at: date(3).and_hms_opt(9, 0, 0).unwrap(),
            })
            .expect("file indexed");
        assert!(
            db.repository
                .pending_files("c1", InvoiceSide::Purchase, march())
                .unwrap()
                .is_empty()
        );
        let files = db.repository.files_of("c1").unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "c1/purchase/2025/03/k25tha-1.xml");

        // The table can reach the file: the path is a projection of the index,
        // and a row without one says so.
        let page = db
            .repository
            .query(&InvoiceQuery::range("c1", march()))
            .expect("query");
        assert_eq!(
            page.rows
                .iter()
                .find(|invoice| invoice.id == first.invoice_id)
                .and_then(|invoice| invoice.file_path.clone())
                .as_deref(),
            Some("c1/purchase/2025/03/k25tha-1.xml")
        );
        assert!(
            page.rows
                .iter()
                .filter(|invoice| invoice.id != first.invoice_id)
                .all(|invoice| invoice.file_path.is_none())
        );
    }

    #[test]
    fn a_file_deleted_by_hand_is_dropped_from_the_index_so_it_is_read_again() {
        let db = TempDb::new("prune");
        db.repository
            .save(Company::new("c1", "Acme"))
            .expect("saved");
        seed(&db.repository);
        let first = db
            .repository
            .pending_files("c1", InvoiceSide::Purchase, march())
            .expect("pending")
            .into_iter()
            .next()
            .expect("one invoice");

        let root = std::env::temp_dir().join(format!("kta-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = FileStore::new(&root);
        db.repository
            .save_file(&InvoiceFile {
                invoice_id: first.invoice_id.clone(),
                company_id: "c1".into(),
                side: InvoiceSide::Purchase,
                kind: "xml".into(),
                path: "c1/purchase/2025/03/k25tha-1.xml".into(),
                sha256: "00".into(),
                bytes: 42,
                at: date(3).and_hms_opt(9, 0, 0).unwrap(),
            })
            .expect("file indexed");

        // The index names a file the folder does not have: the row goes and the
        // invoice is queued again, instead of the table offering a dead path.
        assert_eq!(db.repository.forget_missing_files(&store).unwrap(), 1);
        assert!(db.repository.files_of("c1").unwrap().is_empty());
        assert!(
            db.repository
                .pending_files("c1", InvoiceSide::Purchase, march())
                .unwrap()
                .iter()
                .any(|invoice| invoice.invoice_id == first.invoice_id)
        );
    }

    #[test]
    fn a_tab_reads_one_page_at_a_time_and_still_knows_the_whole_total() {
        let db = TempDb::new("pages");
        db.repository
            .save(Company::new("c1", "Acme"))
            .expect("saved");
        // More rows than a page, so there is a second one.
        let invoices: Vec<Invoice> = (0..PAGE_SIZE + 37)
            .map(|index| {
                let mut invoice = invoice(
                    &format!("i{index}"),
                    (index % 28) as u32 + 1,
                    InvoiceSide::Purchase,
                    InvoiceStatus::New,
                    1_000,
                );
                invoice.number = format!("{index:08}");
                invoice
            })
            .collect();
        db.repository
            .upsert_invoices("c1", &invoices)
            .expect("invoices");

        let first = db
            .repository
            .query(&InvoiceQuery::range("c1", march()))
            .expect("query");
        assert_eq!(first.rows.len(), PAGE_SIZE, "one page of rows");
        assert_eq!(first.total, PAGE_SIZE + 37, "the total is every match");
        assert_eq!(first.offset, 0);
        assert!(first.truncated, "there is another page");

        let mut second_query = InvoiceQuery::range("c1", march());
        second_query.offset = PAGE_SIZE;
        let second = db.repository.query(&second_query).expect("query");
        assert_eq!(second.rows.len(), 37, "the tail of the list");
        assert_eq!(second.offset, PAGE_SIZE);
        assert_eq!(second.total, PAGE_SIZE + 37);
        assert!(!second.truncated, "nothing after the last page");

        // The two pages do not overlap: paging is a real skip, not a re-read.
        assert!(
            first
                .rows
                .iter()
                .all(|row| second.rows.iter().all(|other| other.id != row.id))
        );
    }

    #[test]
    fn the_page_says_how_many_of_the_range_have_their_detail_on_disk() {
        let db = TempDb::new("detail-coverage");
        db.repository
            .save(Company::new("c1", "Acme"))
            .expect("saved");
        seed(&db.repository);
        let at = date(3).and_hms_opt(9, 0, 0).unwrap();

        // One invoice of the range has its detail, the other does not.
        let page = db
            .repository
            .query(&InvoiceQuery::range("c1", march()))
            .expect("query");
        assert_eq!(page.total, 2);
        assert_eq!((page.details.loaded, page.details.total), (0, 2));

        db.repository
            .save_detail("a", "{\"id\":\"a\"}", at)
            .expect("detail");
        let page = db
            .repository
            .query(&InvoiceQuery::range("c1", march()))
            .expect("query");
        assert_eq!((page.details.loaded, page.details.total), (1, 2));
        assert_eq!(page.details.missing(), 1);
        assert!(!page.details.complete());

        // One book at a time: the sold invoice has its detail, the purchase one
        // does not, and that is the question a detail pass asks before it starts.
        assert_eq!(
            db.repository
                .detail_missing("c1", InvoiceSide::Sold, march())
                .unwrap(),
            0
        );
        assert_eq!(
            db.repository
                .detail_missing("c1", InvoiceSide::Purchase, march())
                .unwrap(),
            1
        );

        // The count is about the range, not the tab's search: a search that
        // matches one invoice does not turn the range into "complete".
        let mut searched = InvoiceQuery::range("c1", march());
        searched.search = "2000".into();
        let page = db.repository.query(&searched).expect("query");
        assert_eq!(page.total, 1, "the search narrowed the rows");
        assert_eq!(
            (page.details.loaded, page.details.total),
            (1, 2),
            "the detail count still describes the whole range"
        );

        // A range outside it holds nothing, so nothing is missing.
        let other = InvoiceQuery::range(
            "c1",
            DateRange::new(
                NaiveDate::from_ymd_opt(2025, 4, 1).unwrap(),
                NaiveDate::from_ymd_opt(2025, 4, 30).unwrap(),
            ),
        );
        let page = db.repository.query(&other).expect("query");
        assert_eq!((page.details.loaded, page.details.total), (0, 0));
        assert!(page.details.complete());
    }

    #[test]
    fn a_reopened_database_keeps_what_was_saved() {
        let db = TempDb::new("reopen");
        db.repository
            .save(Company::new("c1", "Acme"))
            .expect("saved");
        seed(&db.repository);

        let reopened = SqliteRepository::open(&db.path).expect("reopen");
        let workspace = Workspace::new(
            Box::new(reopened.clone()),
            Box::new(reopened.clone()),
            Box::new(reopened),
        );
        assert_eq!(workspace.groups().len(), 1);
        assert_eq!(workspace.groups()[0].invoice_count(), 2);
        assert_eq!(workspace.groups()[0].document_count, 0);
        assert_eq!(
            workspace
                .query_invoices(&InvoiceQuery::range("c1", march()))
                .unwrap()
                .total,
            2
        );
        assert!(workspace.documents_for_company("c1").unwrap().is_empty());
    }
}
