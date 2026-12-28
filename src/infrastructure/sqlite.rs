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
    CompanyRepository, DetailCoverage, DocumentPage, DocumentQuery, DocumentRepository,
    InvoicePage, InvoiceQuery, InvoiceRepository, InvoiceSort, PAGE_SIZE, RepositoryError,
    RepositoryResult,
};
use crate::domain::{
    Company, DateRange, Document, DocumentSource, Invoice, InvoiceSide, InvoiceStatus,
    RangeCoverage, RelatedInvoice,
};

use super::files::FileStore;

/// Schema version. `PRAGMA user_version` tracks it, and `migrate` upgrades
/// what an older install left behind.
const SCHEMA_VERSION: i64 = 11;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS companies (
    id   TEXT PRIMARY KEY,
    data TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS invoices (
    id               TEXT NOT NULL,
    company_id       TEXT NOT NULL,
    side             TEXT NOT NULL,
    number           TEXT NOT NULL,
    symbol           TEXT NOT NULL,
    symbol_template  TEXT NOT NULL,
    seller_tax_code  TEXT NOT NULL,
    issued_on        TEXT NOT NULL,
    partner_name     TEXT NOT NULL,
    partner_tax_code TEXT NOT NULL,
    related          TEXT NOT NULL DEFAULT '',
    status           TEXT NOT NULL,
    total_vnd        INTEGER NOT NULL,
    search_text      TEXT NOT NULL,
    PRIMARY KEY (company_id, id)
);
CREATE INDEX IF NOT EXISTS invoices_by_month ON invoices (company_id, issued_on DESC);
CREATE INDEX IF NOT EXISTS invoices_by_side ON invoices (company_id, side, issued_on DESC);
CREATE TABLE IF NOT EXISTS documents (
    id            TEXT PRIMARY KEY,
    company_id    TEXT NOT NULL,
    source        TEXT NOT NULL,
    title         TEXT NOT NULL,
    ten_tthc      TEXT NOT NULL,
    ky_tinh_thue  TEXT NOT NULL,
    loai_to_khai  TEXT NOT NULL,
    lan_nop       TEXT NOT NULL,
    lan_bo_sung   TEXT NOT NULL,
    submitted_on  TEXT NOT NULL,
    submitted_at  TEXT NOT NULL,
    status        TEXT NOT NULL,
    has_xml       INTEGER NOT NULL DEFAULT 0,
    downloaded    INTEGER NOT NULL DEFAULT 0,
    search_text   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS documents_by_company ON documents (company_id, submitted_on DESC);
CREATE TABLE IF NOT EXISTS document_files (
    document_id TEXT NOT NULL,
    company_id  TEXT NOT NULL,
    name        TEXT NOT NULL,
    path        TEXT NOT NULL,
    sha256      TEXT NOT NULL,
    bytes       INTEGER NOT NULL,
    at          TEXT NOT NULL,
    PRIMARY KEY (document_id, name)
);
CREATE INDEX IF NOT EXISTS document_files_by_company ON document_files (company_id);
CREATE TABLE IF NOT EXISTS document_coverage (
    company_id TEXT NOT NULL,
    day        TEXT NOT NULL,
    at         TEXT NOT NULL,
    PRIMARY KEY (company_id, day)
);
CREATE TABLE IF NOT EXISTS invoice_details (
    company_id TEXT NOT NULL,
    invoice_id TEXT NOT NULL,
    data       TEXT NOT NULL,
    at         TEXT NOT NULL,
    PRIMARY KEY (company_id, invoice_id)
);
CREATE TABLE IF NOT EXISTS invoice_files (
    invoice_id TEXT NOT NULL,
    company_id TEXT NOT NULL,
    side       TEXT NOT NULL,
    kind       TEXT NOT NULL,
    path       TEXT NOT NULL,
    sha256     TEXT NOT NULL,
    bytes      INTEGER NOT NULL,
    at         TEXT NOT NULL,
    PRIMARY KEY (company_id, invoice_id, kind)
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

/// One file of a submitted declaration, indexed so the table knows how many
/// files are on disk and what they weigh.
#[derive(Clone, Debug)]
pub struct DocumentFile {
    pub document_id: String,
    pub company_id: String,
    /// Name inside the declaration's folder (`ToKhai.xml`, `thong_bao/TB1.xml`).
    pub name: String,
    /// Relative to the file store root.
    pub path: String,
    pub sha256: String,
    pub bytes: i64,
    pub at: NaiveDateTime,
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
                        seller_tax_code, issued_on, partner_name, partner_tax_code, related, status,
                        total_vnd, search_text
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                     ON CONFLICT(company_id, id) DO UPDATE SET
                        side = excluded.side,
                        number = excluded.number,
                        symbol = excluded.symbol,
                        symbol_template = excluded.symbol_template,
                        seller_tax_code = excluded.seller_tax_code,
                        issued_on = excluded.issued_on,
                        partner_name = excluded.partner_name,
                        partner_tax_code = excluded.partner_tax_code,
                        related = excluded.related,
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
                        invoice.related.to_storage(),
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
                        EXISTS (SELECT 1 FROM invoice_details d
                                WHERE d.company_id = i.company_id AND d.invoice_id = i.id)
                 FROM invoices i
                 WHERE i.company_id = ?1 AND i.side = ?2 AND i.issued_on BETWEEN ?3 AND ?4
                   AND NOT EXISTS (
                       SELECT 1 FROM invoice_files f
                       WHERE f.company_id = i.company_id AND f.invoice_id = i.id AND f.kind = 'xml'
                   )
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

    /// Invoices of `range` with no original PDF indexed yet, newest first. The
    /// PDF pass filters out any file the user already dropped in beside the XML.
    pub fn pending_pdfs(
        &self,
        company_id: &str,
        side: InvoiceSide,
        range: DateRange,
    ) -> RepositoryResult<Vec<Invoice>> {
        self.select(
            "i.company_id = ? AND i.side = ? AND i.issued_on BETWEEN ? AND ? \
             AND NOT EXISTS (
                 SELECT 1 FROM invoice_files f
                 WHERE f.company_id = i.company_id AND f.invoice_id = i.id AND f.kind = 'pdf'
             )",
            vec![
                Value::Text(company_id.to_string()),
                Value::Text(side.as_str().to_string()),
                Value::Text(RangeCoverage::day_key(range.from)),
                Value::Text(RangeCoverage::day_key(range.to)),
            ],
            company_id,
            InvoiceSort::default(),
            None,
        )
    }

    /// Where one file of `kind` for an invoice sits, relative to the store root.
    pub fn file_path_of(
        &self,
        company_id: &str,
        invoice_id: &str,
        kind: &str,
    ) -> RepositoryResult<Option<String>> {
        self.connection()?
            .query_row(
                "SELECT path FROM invoice_files
                 WHERE company_id = ?1 AND invoice_id = ?2 AND kind = ?3",
                params![company_id, invoice_id, kind],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql_error)
    }

    /// How many invoices of one book and range still have no original PDF indexed.
    pub fn pdf_missing(
        &self,
        company_id: &str,
        side: InvoiceSide,
        range: DateRange,
    ) -> RepositoryResult<usize> {
        let count: i64 = self
            .connection()?
            .query_row(
                "SELECT COUNT(*) FROM invoices i
                 WHERE i.company_id = ?1 AND i.side = ?2 AND i.issued_on BETWEEN ?3 AND ?4
                   AND NOT EXISTS (
                       SELECT 1 FROM invoice_files f
                       WHERE f.company_id = i.company_id AND f.invoice_id = i.id AND f.kind = 'pdf'
                   )",
                params![
                    company_id,
                    side.as_str(),
                    RangeCoverage::day_key(range.from),
                    RangeCoverage::day_key(range.to),
                ],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        Ok(count.max(0) as usize)
    }

    /// Stores one invoice's detail as the portal sent it.
    pub fn save_detail(
        &self,
        company_id: &str,
        invoice_id: &str,
        data: &str,
        at: NaiveDateTime,
    ) -> RepositoryResult<()> {
        self.connection()?
            .execute(
                "INSERT INTO invoice_details (company_id, invoice_id, data, at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(company_id, invoice_id)
                 DO UPDATE SET data = excluded.data, at = excluded.at",
                params![
                    company_id,
                    invoice_id,
                    data,
                    at.format(TIME).to_string()
                ],
            )
            .map_err(sql_error)?;
        Ok(())
    }

    /// Indexes one file. Writing it twice keeps one row. Saving the XML record
    /// drops any earlier JSON-only record for the same invoice, so queries that
    /// join the record file never see both.
    pub fn save_file(&self, file: &InvoiceFile) -> RepositoryResult<()> {
        let connection = self.connection()?;
        connection
            .execute(
                "INSERT INTO invoice_files (invoice_id, company_id, side, kind, path, sha256, bytes, at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(company_id, invoice_id, kind) DO UPDATE SET
                    side = excluded.side,
                    path = excluded.path, sha256 = excluded.sha256,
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
        if file.kind == "xml" {
            connection
                .execute(
                    "DELETE FROM invoice_files
                     WHERE company_id = ?1 AND invoice_id = ?2 AND kind = 'json'",
                    params![file.company_id, file.invoice_id],
                )
                .map_err(sql_error)?;
        }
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
        for (company_id, invoice_id, kind) in gone {
            removed += connection
                .execute(
                    "DELETE FROM invoice_files
                     WHERE company_id = ?1 AND invoice_id = ?2 AND kind = ?3",
                    params![company_id, invoice_id, kind],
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

    pub fn detail_json(
        &self,
        company_id: &str,
        invoice_id: &str,
    ) -> RepositoryResult<Option<String>> {
        self.connection()?
            .query_row(
                "SELECT data FROM invoice_details WHERE company_id = ?1 AND invoice_id = ?2",
                params![company_id, invoice_id],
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
                     LEFT JOIN invoice_details d
                       ON d.company_id = i.company_id AND d.invoice_id = i.id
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
        if version < 8 {
            // Version 7 had a placeholder `documents` table (title/category)
            // from before the dichvucong import existed. The real declaration
            // rows have their own shape, and there was nothing to keep, so the
            // table is rebuilt instead of migrated column by column.
            connection
                .execute_batch(
                    "DROP TABLE IF EXISTS documents;
                     DROP TABLE IF EXISTS document_files;
                     DROP TABLE IF EXISTS document_coverage;",
                )
                .map_err(sql_error)?;
        }
        if version < 10 && self.has_table(connection, "invoices")? {
            // Version 10 keeps the related/original invoice fields on the row so
            // the list and the export can show them without loading details.
            connection
                .execute_batch("ALTER TABLE invoices ADD COLUMN related TEXT NOT NULL DEFAULT '';")
                .map_err(sql_error)?;
        }
        if version < 9 && self.has_table(connection, "invoice_files")? {
            // Version 9 lets one invoice keep both its XML/JSON record and its
            // original PDF: the old table keyed a row by invoice id alone.
            connection
                .execute_batch(
                    "DROP INDEX IF EXISTS invoice_files_by_company;
                     ALTER TABLE invoice_files RENAME TO invoice_files_v8;",
                )
                .map_err(sql_error)?;
            connection.execute_batch(SCHEMA).map_err(sql_error)?;
            connection
                .execute_batch(
                    "INSERT OR REPLACE INTO invoice_files
                        (invoice_id, company_id, side, kind, path, sha256, bytes, at)
                     SELECT invoice_id, company_id, side, kind, path, sha256, bytes, at
                     FROM invoice_files_v8;
                     DROP TABLE invoice_files_v8;",
                )
                .map_err(sql_error)?;
        }
        if version < 11 && self.has_table(connection, "invoices")? {
            // Version 11 scopes invoice rows, details and files by company. The
            // portal's invoice id is the same record when a user keeps both the
            // seller's and the buyer's company, so a global id key overwrote one
            // company's row with the other's.
            connection
                .execute_batch(
                    "DROP INDEX IF EXISTS invoices_by_month;
                     DROP INDEX IF EXISTS invoices_by_side;
                     DROP INDEX IF EXISTS invoice_files_by_company;
                     ALTER TABLE invoices RENAME TO invoices_v10;
                     ALTER TABLE invoice_details RENAME TO invoice_details_v10;
                     ALTER TABLE invoice_files RENAME TO invoice_files_v10;",
                )
                .map_err(sql_error)?;
            connection.execute_batch(SCHEMA).map_err(sql_error)?;
            connection
                .execute_batch(
                    "INSERT INTO invoices
                        (id, company_id, side, number, symbol, symbol_template,
                         seller_tax_code, issued_on, partner_name, partner_tax_code, related,
                         status, total_vnd, search_text)
                     SELECT id, company_id, side, number, symbol, symbol_template,
                            seller_tax_code, issued_on, partner_name, partner_tax_code, related,
                            status, total_vnd, search_text
                     FROM invoices_v10;
                     INSERT OR REPLACE INTO invoice_details (company_id, invoice_id, data, at)
                     SELECT i.company_id, d.invoice_id, d.data, d.at
                     FROM invoice_details_v10 d
                     JOIN invoices_v10 i ON i.id = d.invoice_id;
                     INSERT OR REPLACE INTO invoice_files
                        (invoice_id, company_id, side, kind, path, sha256, bytes, at)
                     SELECT invoice_id, company_id, side, kind, path, sha256, bytes, at
                     FROM invoice_files_v10;
                     DROP TABLE invoice_details_v10;
                     DROP TABLE invoice_files_v10;
                     DROP TABLE invoices_v10;",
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
                        i.issued_on, i.partner_name, i.partner_tax_code, i.related, i.status, i.total_vnd,
                        EXISTS (SELECT 1 FROM invoice_details d
                                WHERE d.company_id = i.company_id AND d.invoice_id = i.id),
                        f.path
                 FROM invoices i
                 LEFT JOIN invoice_files f
                   ON f.company_id = i.company_id AND f.invoice_id = i.id
                  AND f.kind IN ('xml', 'json')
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
                    related: row.get(9)?,
                    status: row.get(10)?,
                    total_vnd: row.get(11)?,
                    detail_loaded: row.get(12)?,
                    file_path: row.get(13)?,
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
                related: RelatedInvoice::from_storage(&row.related),
                status: InvoiceStatus::parse(&row.status).unwrap_or(InvoiceStatus::New),
                total_vnd: row.total_vnd.max(0) as u64,
                detail_loaded: row.detail_loaded,
                file_path: row.file_path,
            });
        }
        Ok(invoices)
    }
}

impl SqliteRepository {
    /// Stores or refreshes the declarations of one read, keyed by mã hồ sơ.
    /// Metadata follows the portal; the downloaded flags and file index are
    /// left alone, because re-reading a range does not delete files on disk.
    pub fn upsert_documents(
        &self,
        company_id: &str,
        documents: &[Document],
    ) -> RepositoryResult<usize> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction().map_err(sql_error)?;
        {
            let mut statement = transaction
                .prepare(
                    "INSERT INTO documents (
                        id, company_id, source, title, ten_tthc, ky_tinh_thue,
                        loai_to_khai, lan_nop, lan_bo_sung, submitted_on, submitted_at,
                        status, has_xml, downloaded, search_text
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 0, 0, ?13)
                     ON CONFLICT(id) DO UPDATE SET
                        company_id = excluded.company_id,
                        source = excluded.source,
                        title = excluded.title,
                        ten_tthc = excluded.ten_tthc,
                        ky_tinh_thue = excluded.ky_tinh_thue,
                        loai_to_khai = excluded.loai_to_khai,
                        lan_nop = excluded.lan_nop,
                        lan_bo_sung = excluded.lan_bo_sung,
                        submitted_on = excluded.submitted_on,
                        submitted_at = excluded.submitted_at,
                        status = excluded.status,
                        search_text = excluded.search_text",
                )
                .map_err(sql_error)?;
            for document in documents {
                statement
                    .execute(params![
                        document.id,
                        company_id,
                        document.source.as_str(),
                        document.title,
                        document.ten_tthc,
                        document.ky_tinh_thue,
                        document.loai_to_khai,
                        document.lan_nop,
                        document.lan_bo_sung,
                        document.submitted_on.format("%Y-%m-%d").to_string(),
                        document.submitted_at,
                        document.status,
                        document_search_text(document),
                    ])
                    .map_err(sql_error)?;
            }
        }
        transaction.commit().map_err(sql_error)?;
        Ok(documents.len())
    }

    /// Records that every day of `range` has been read for declarations.
    pub fn record_document_coverage(
        &self,
        company_id: &str,
        range: DateRange,
        at: NaiveDateTime,
    ) -> RepositoryResult<()> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction().map_err(sql_error)?;
        {
            let mut statement = transaction
                .prepare(
                    "INSERT INTO document_coverage (company_id, day, at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(company_id, day) DO UPDATE SET at = excluded.at",
                )
                .map_err(sql_error)?;
            let stored_at = at.format(TIME).to_string();
            let mut day = range.from;
            loop {
                statement
                    .execute(params![company_id, RangeCoverage::day_key(day), stored_at])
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

    /// How much of `range` has been read for declarations.
    pub fn document_coverage_of(
        &self,
        company_id: &str,
        range: DateRange,
    ) -> RepositoryResult<RangeCoverage> {
        let (covered, last_at): (i64, Option<String>) = self
            .connection()?
            .query_row(
                "SELECT COUNT(*), MAX(at) FROM document_coverage
                 WHERE company_id = ?1 AND day BETWEEN ?2 AND ?3",
                params![
                    company_id,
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

    /// Declarations of `range` whose files have not been downloaded yet,
    /// newest first.
    pub fn pending_document_files(
        &self,
        company_id: &str,
        range: DateRange,
    ) -> RepositoryResult<Vec<Document>> {
        self.select_documents(
            "d.company_id = ?1 AND d.submitted_on BETWEEN ?2 AND ?3 \
             AND (d.downloaded = 0 OR d.has_xml = 0)",
            vec![
                Value::Text(company_id.to_string()),
                Value::Text(RangeCoverage::day_key(range.from)),
                Value::Text(RangeCoverage::day_key(range.to)),
            ],
            company_id,
        )
    }

    /// Indexes one file of a declaration. Re-downloading the same name keeps
    /// one row.
    pub fn save_document_file(&self, file: &DocumentFile) -> RepositoryResult<()> {
        self.connection()?
            .execute(
                "INSERT INTO document_files (document_id, company_id, name, path, sha256, bytes, at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(document_id, name) DO UPDATE SET
                    path = excluded.path, sha256 = excluded.sha256,
                    bytes = excluded.bytes, at = excluded.at",
                params![
                    file.document_id,
                    file.company_id,
                    file.name,
                    file.path,
                    file.sha256,
                    file.bytes,
                    file.at.format(TIME).to_string(),
                ],
            )
            .map_err(sql_error)?;
        Ok(())
    }

    /// Marks a declaration's file pass complete, recording whether the original
    /// XML was among the files.
    pub fn mark_document_downloaded(
        &self,
        document_id: &str,
        has_xml: bool,
    ) -> RepositoryResult<()> {
        self.connection()?
            .execute(
                "UPDATE documents SET downloaded = 1, has_xml = ?2 WHERE id = ?1",
                params![document_id, has_xml],
            )
            .map_err(sql_error)?;
        Ok(())
    }

    /// Every indexed declaration file of one company (or all when `None`).
    pub fn document_files_of(&self, company_id: &str) -> RepositoryResult<Vec<DocumentFile>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT document_id, company_id, name, path, sha256, bytes, at
                 FROM document_files WHERE company_id = ?1
                 ORDER BY document_id, name",
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map(params![company_id], |row| {
                Ok(DocumentFile {
                    document_id: row.get(0)?,
                    company_id: row.get(1)?,
                    name: row.get(2)?,
                    path: row.get(3)?,
                    sha256: row.get(4)?,
                    bytes: row.get(5)?,
                    at: NaiveDateTime::parse_from_str(&row.get::<_, String>(6)?, TIME)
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

    /// Drops declaration file rows whose file is gone and marks those
    /// declarations undownloaded, so the next file pass reads them again.
    pub fn forget_missing_document_files(&self, store: &FileStore) -> RepositoryResult<usize> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare("SELECT document_id, company_id, path FROM document_files")
            .map_err(sql_error)?;
        let rows: Vec<(String, String, String)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .map_err(sql_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        drop(statement);
        let mut removed = 0;
        for (document_id, company_id, path) in rows {
            if store.path_of(&company_id, &path).is_file() {
                continue;
            }
            removed += connection
                .execute(
                    "DELETE FROM document_files WHERE document_id = ?1 AND path = ?2",
                    params![document_id, path],
                )
                .map_err(sql_error)?;
            let remaining: i64 = connection
                .query_row(
                    "SELECT COUNT(*) FROM document_files WHERE document_id = ?1",
                    params![document_id],
                    |row| row.get(0),
                )
                .map_err(sql_error)?;
            if remaining == 0 {
                connection
                    .execute(
                        "UPDATE documents SET downloaded = 0, has_xml = 0 WHERE id = ?1",
                        params![document_id],
                    )
                    .map_err(sql_error)?;
            }
        }
        Ok(removed)
    }

    fn select_documents(
        &self,
        filter: &str,
        values: Vec<Value>,
        company_id: &str,
    ) -> RepositoryResult<Vec<Document>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(&format!(
                "SELECT d.id, d.source, d.title, d.ten_tthc, d.ky_tinh_thue,
                        d.loai_to_khai, d.lan_nop, d.lan_bo_sung, d.submitted_on,
                        d.submitted_at, d.status, d.has_xml, d.downloaded,
                        (SELECT COUNT(*) FROM document_files f WHERE f.document_id = d.id),
                        COALESCE((SELECT SUM(f.bytes) FROM document_files f
                                  WHERE f.document_id = d.id), 0)
                 FROM documents d
                 WHERE {filter}
                 ORDER BY d.submitted_on DESC, d.rowid DESC"
            ))
            .map_err(sql_error)?;
        let rows = statement
            .query_map(params_from_iter(values), |row| {
                Ok(RawDocument {
                    id: row.get(0)?,
                    source: row.get(1)?,
                    title: row.get(2)?,
                    ten_tthc: row.get(3)?,
                    ky_tinh_thue: row.get(4)?,
                    loai_to_khai: row.get(5)?,
                    lan_nop: row.get(6)?,
                    lan_bo_sung: row.get(7)?,
                    submitted_on: row.get(8)?,
                    submitted_at: row.get(9)?,
                    status: row.get(10)?,
                    has_xml: row.get(11)?,
                    downloaded: row.get(12)?,
                    file_count: row.get(13)?,
                    file_bytes: row.get(14)?,
                })
            })
            .map_err(sql_error)?;
        let mut documents = Vec::new();
        for row in rows {
            let row = row.map_err(sql_error)?;
            documents.push(Document {
                id: row.id,
                company_id: company_id.to_string(),
                source: DocumentSource::parse(&row.source).unwrap_or(DocumentSource::DichVuCong),
                title: row.title,
                ten_tthc: row.ten_tthc,
                ky_tinh_thue: row.ky_tinh_thue,
                loai_to_khai: row.loai_to_khai,
                lan_nop: row.lan_nop,
                lan_bo_sung: row.lan_bo_sung,
                submitted_on: NaiveDate::parse_from_str(&row.submitted_on, "%Y-%m-%d").map_err(
                    |error| RepositoryError(format!("Ngày nộp chứng từ không đọc được: {error}")),
                )?,
                submitted_at: row.submitted_at,
                status: row.status,
                has_xml: row.has_xml,
                file_count: row.file_count.max(0) as u32,
                file_bytes: row.file_bytes.max(0) as u64,
                downloaded: row.downloaded,
            });
        }
        Ok(documents)
    }
}

/// One declaration row as SQLite hands it back before the company id and
/// checked source/flags are attached.
struct RawDocument {
    id: String,
    source: String,
    title: String,
    ten_tthc: String,
    ky_tinh_thue: String,
    loai_to_khai: String,
    lan_nop: String,
    lan_bo_sung: String,
    submitted_on: String,
    submitted_at: String,
    status: String,
    has_xml: bool,
    downloaded: bool,
    file_count: i64,
    file_bytes: i64,
}

/// The lowercased text the declaration search matches against.
fn document_search_text(document: &Document) -> String {
    [
        document.id.as_str(),
        document.title.as_str(),
        document.ten_tthc.as_str(),
        document.ky_tinh_thue.as_str(),
        document.loai_to_khai.as_str(),
        document.status.as_str(),
        document.source.as_str(),
    ]
    .join(" ")
    .to_lowercase()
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
            "DELETE FROM invoice_details WHERE company_id = ?1",
            "DELETE FROM invoice_files WHERE company_id = ?1",
            "DELETE FROM invoices WHERE company_id = ?1",
            "DELETE FROM document_files WHERE company_id = ?1",
            "DELETE FROM documents WHERE company_id = ?1",
            "DELETE FROM document_coverage WHERE company_id = ?1",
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

    fn pdf_missing(
        &self,
        company_id: &str,
        side: InvoiceSide,
        range: DateRange,
    ) -> RepositoryResult<usize> {
        SqliteRepository::pdf_missing(self, company_id, side, range)
    }

    fn pending_pdfs(
        &self,
        company_id: &str,
        side: InvoiceSide,
        range: DateRange,
    ) -> RepositoryResult<Vec<Invoice>> {
        SqliteRepository::pending_pdfs(self, company_id, side, range)
    }

    fn detail(&self, company_id: &str, invoice_id: &str) -> RepositoryResult<Option<String>> {
        self.detail_json(company_id, invoice_id)
    }

    fn find_related(
        &self,
        company_id: &str,
        side: InvoiceSide,
        seller_tax_code: &str,
        symbol: &str,
        number: &str,
    ) -> RepositoryResult<Option<Invoice>> {
        let filter = "i.company_id = ? AND i.side = ? AND i.seller_tax_code = ? \
                      AND (? = '' OR i.symbol = ?) \
                      AND (i.number = ? OR ltrim(i.number, '0') = ltrim(?, '0'))";
        let values = vec![
            Value::Text(company_id.to_string()),
            Value::Text(side.as_str().to_string()),
            Value::Text(seller_tax_code.to_string()),
            Value::Text(symbol.to_string()),
            Value::Text(symbol.to_string()),
            Value::Text(number.to_string()),
            Value::Text(number.to_string()),
        ];
        Ok(self
            .select(filter, values, company_id, InvoiceSort::default(), None)?
            .into_iter()
            .next())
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
        let coverage_range = query.range.clip_to(Local::now().date_naive());
        Ok(InvoicePage {
            truncated: total > offset + invoices.len(),
            offset,
            total,
            total_vnd: total_vnd.max(0) as u64,
            coverage: match (query.sides.first(), coverage_range) {
                (Some(side), Some(range)) => {
                    self.coverage_of(&query.company_id, *side, range)?
                }
                _ => RangeCoverage::default(),
            },
            // Deliberately not filtered: the header's point is how much of the
            // *range* is on disk, not how much of the current search.
            details: self.detail_coverage(&query.company_id, &query.sides, query.range)?,
            rows: invoices,
        })
    }
}

impl DocumentRepository for SqliteRepository {
    fn count_documents(&self, company_id: &str) -> RepositoryResult<usize> {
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

    fn list_documents(&self, company_id: &str) -> RepositoryResult<Vec<Document>> {
        self.select_documents(
            "d.company_id = ?1",
            vec![Value::Text(company_id.to_string())],
            company_id,
        )
    }

    fn query_documents(&self, query: &DocumentQuery) -> RepositoryResult<DocumentPage> {
        let connection = self.connection()?;
        let mut conditions = vec![
            "d.company_id = ?1".to_string(),
            "d.submitted_on BETWEEN ?2 AND ?3".to_string(),
        ];
        let mut values = vec![
            Value::Text(query.company_id.clone()),
            Value::Text(RangeCoverage::day_key(query.range.from)),
            Value::Text(RangeCoverage::day_key(query.range.to)),
        ];
        let search = query.search.trim().to_lowercase();
        if !search.is_empty() {
            conditions.push("d.search_text LIKE ?".to_string());
            values.push(Value::Text(format!("%{search}%")));
        }
        let filter = conditions.join(" AND ");
        let total: i64 = connection
            .query_row(
                &format!("SELECT COUNT(*) FROM documents d WHERE {filter}"),
                params_from_iter(values.clone()),
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        let rows = self.select_documents(&filter, values, &query.company_id)?;
        let coverage = self.document_coverage_of(&query.company_id, query.range)?;
        // The file progress covers the whole range, like the invoice header's
        // detail count: it answers "how much of this period is on disk?" not
        // "how much of this search?".
        let (loaded, all): (i64, i64) = connection
            .query_row(
                "SELECT COALESCE(SUM(CASE WHEN downloaded = 1 THEN 1 ELSE 0 END), 0),
                        COUNT(*)
                 FROM documents
                 WHERE company_id = ?1 AND submitted_on BETWEEN ?2 AND ?3",
                params![
                    query.company_id,
                    RangeCoverage::day_key(query.range.from),
                    RangeCoverage::day_key(query.range.to),
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(sql_error)?;
        let total = total.max(0) as usize;
        Ok(DocumentPage {
            rows,
            total,
            coverage,
            files: DetailCoverage {
                loaded: loaded.max(0) as usize,
                total: all.max(0) as usize,
            },
        })
    }

    fn files_missing(&self, company_id: &str, range: DateRange) -> RepositoryResult<usize> {
        let count: i64 = self
            .connection()?
            .query_row(
                "SELECT COUNT(*) FROM documents
                 WHERE company_id = ?1 AND submitted_on BETWEEN ?2 AND ?3
                   AND (downloaded = 0 OR has_xml = 0)",
                params![
                    company_id,
                    RangeCoverage::day_key(range.from),
                    RangeCoverage::day_key(range.to),
                ],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        Ok(count.max(0) as usize)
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
        "{} {} {} {} {}",
        invoice.number,
        invoice.symbol,
        invoice.partner_name,
        invoice.partner_tax_code,
        invoice.related.display()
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
    related: String,
    status: String,
    total_vnd: i64,
    detail_loaded: bool,
    file_path: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::{DocumentFile, InvoiceFile, SqliteRepository};
    use crate::application::{
        CompanyRepository, DocumentQuery, DocumentRepository, InvoiceQuery, InvoiceRepository,
        InvoiceSort, InvoiceSortKey, PAGE_SIZE, Workspace,
    };
    use crate::domain::{
        Company, DateRange, Document, DocumentSource, Invoice, InvoiceSide, InvoiceStatus,
    };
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
            related: Default::default(),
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
        company.settings.documents.auto_sync_minutes = 60;
        company.settings.documents.account.username = "dvc-user".into();

        let stored = db.repository.save(company).expect("saved");
        assert!(!stored.id.is_empty(), "a new company gets an id");

        let companies = CompanyRepository::list(&db.repository).expect("listed");
        assert_eq!(companies, vec![stored.clone()]);
        assert_eq!(companies[0].settings.invoices.auto_sync_minutes, 1440);
        assert_eq!(companies[0].settings.documents.auto_sync_minutes, 60);
        assert_eq!(companies[0].settings.documents.account.username, "dvc-user");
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
    fn a_related_invoice_round_trips_and_is_found_by_identity() {
        let db = TempDb::new("related");
        let mut original = invoice("orig", 10, InvoiceSide::Purchase, InvoiceStatus::Replaced, 100);
        original.number = "0100".into();
        let mut replacement = invoice("rep", 11, InvoiceSide::Purchase, InvoiceStatus::Replacement, 200);
        replacement.number = "0200".into();
        replacement.related = crate::domain::RelatedInvoice {
            template: "1".into(),
            symbol: "K25THA".into(),
            number: "100".into(),
            ..Default::default()
        };
        db.repository
            .upsert_invoices("c1", &[original, replacement.clone()])
            .expect("seed");

        let page = db
            .repository
            .query(&InvoiceQuery::range("c1", march()))
            .expect("query");
        let stored = page
            .rows
            .iter()
            .find(|row| row.id == "rep")
            .expect("replacement row");
        assert_eq!(stored.related.number, "100");
        assert_eq!(stored.related.symbol, "K25THA");

        let found = db
            .repository
            .find_related("c1", InvoiceSide::Purchase, "0109744141", "K25THA", "100")
            .expect("lookup")
            .expect("original found despite the leading zero");
        assert_eq!(found.id, "orig");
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
                "c1",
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
        assert_eq!(db.repository.detail_json("c1", &invoice_id).unwrap(), None);
    }

    #[test]
    fn the_same_portal_invoice_id_belongs_to_both_companies() {
        let db = TempDb::new("shared-id");
        let mut first = invoice("shared", 10, InvoiceSide::Sold, InvoiceStatus::New, 100);
        first.company_id = "c1".into();
        let mut second = invoice("shared", 10, InvoiceSide::Purchase, InvoiceStatus::New, 100);
        second.company_id = "c2".into();
        db.repository
            .upsert_invoices("c1", std::slice::from_ref(&first))
            .expect("first company row");
        db.repository
            .upsert_invoices("c2", std::slice::from_ref(&second))
            .expect("second company row");

        assert_eq!(InvoiceRepository::count(&db.repository, "c1").unwrap(), 1);
        assert_eq!(InvoiceRepository::count(&db.repository, "c2").unwrap(), 1);
        let c1 = db
            .repository
            .query(&InvoiceQuery::range("c1", march()))
            .unwrap();
        let c2 = db
            .repository
            .query(&InvoiceQuery::range("c2", march()))
            .unwrap();
        assert_eq!(c1.rows[0].side, InvoiceSide::Sold);
        assert_eq!(c2.rows[0].side, InvoiceSide::Purchase);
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
                "c1",
                &first.invoice_id,
                "{\"hdhhdvu\":[]}",
                date(3).and_hms_opt(9, 0, 0).unwrap(),
            )
            .expect("detail saved");
        assert_eq!(
            db.repository
                .detail_json("c1", &first.invoice_id)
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
            .save_detail("c1", "a", "{\"id\":\"a\"}", at)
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

    fn document(id: &str, day: u32, source: DocumentSource, title: &str) -> Document {
        Document {
            id: id.into(),
            company_id: "c1".into(),
            source,
            title: title.into(),
            ten_tthc: "Thủ tục hành chính".into(),
            ky_tinh_thue: "2025".into(),
            loai_to_khai: "Chính thức".into(),
            lan_nop: "1".into(),
            lan_bo_sung: "0".into(),
            submitted_on: date(day),
            submitted_at: format!("09:00 {day:02}/03/2025"),
            status: "Đã chấp nhận".into(),
            has_xml: false,
            file_count: 0,
            file_bytes: 0,
            downloaded: false,
        }
    }

    #[test]
    fn declarations_round_trip_with_range_search_coverage_and_files() {
        let db = TempDb::new("documents");
        let first = document("hs-1", 10, DocumentSource::DichVuCong, "01/GTGT");
        let second = document("hs-2", 11, DocumentSource::ThueDienTu, "03/TNDN");
        db.repository
            .upsert_documents("c1", &[first.clone(), second.clone()])
            .expect("seed");
        db.repository
            .record_document_coverage(
                "c1",
                DateRange::new(date(1), date(15)),
                date(20).and_hms_opt(9, 0, 0).unwrap(),
            )
            .expect("coverage");

        let page = db
            .repository
            .query_documents(&DocumentQuery::range("c1", march()))
            .expect("query");
        assert_eq!(page.total, 2);
        assert_eq!(page.rows[0].id, "hs-2", "newest first");
        assert_eq!(page.rows[0].source, DocumentSource::ThueDienTu);
        assert_eq!(page.coverage.covered, 15);
        assert_eq!(page.files.total, 2);
        assert_eq!(page.files.loaded, 0);

        // Search is case-insensitive and covers mã, tờ khai, kỳ, trạng thái.
        for needle in ["HS-1", "01/gtgt", "dvc"] {
            let mut query = DocumentQuery::range("c1", march());
            query.search = needle.into();
            assert_eq!(
                db.repository.query_documents(&query).expect("search").total,
                1,
                "{needle}"
            );
        }
        let mut common = DocumentQuery::range("c1", march());
        common.search = "chính thức".into();
        assert_eq!(
            db.repository
                .query_documents(&common)
                .expect("search")
                .total,
            2,
            "both declarations are official"
        );
        let outside = DocumentQuery::range(
            "c1",
            DateRange::new(
                NaiveDate::from_ymd_opt(2025, 4, 1).unwrap(),
                NaiveDate::from_ymd_opt(2025, 4, 30).unwrap(),
            ),
        );
        assert_eq!(db.repository.query_documents(&outside).unwrap().total, 0);

        // Re-reading metadata updates the row but never clears files.
        let mut updated = first.clone();
        updated.status = "Không chấp nhận".into();
        db.repository
            .upsert_documents("c1", &[updated.clone()])
            .expect("upsert");
        let at = date(20).and_hms_opt(10, 0, 0).unwrap();
        db.repository
            .save_document_file(&DocumentFile {
                document_id: "hs-1".into(),
                company_id: "c1".into(),
                name: "ToKhai.xml".into(),
                path: "c1/chungtu/2025/03/hs-1/ToKhai.xml".into(),
                sha256: "abc".into(),
                bytes: 10,
                at,
            })
            .expect("file");
        db.repository
            .mark_document_downloaded("hs-1", true)
            .expect("mark");
        db.repository
            .upsert_documents("c1", &[updated])
            .expect("re-upsert");
        let page = db
            .repository
            .query_documents(&DocumentQuery::range("c1", march()))
            .expect("query");
        let stored = page.rows.iter().find(|row| row.id == "hs-1").expect("hs-1");
        assert_eq!(stored.status, "Không chấp nhận");
        assert!(stored.downloaded && stored.has_xml);
        assert_eq!(stored.file_count, 1);
        assert_eq!(stored.file_bytes, 10);
        assert_eq!(page.files.loaded, 1);
        assert_eq!(page.files.missing(), 1);
        assert_eq!(db.repository.files_missing("c1", march()).unwrap(), 1);
        assert_eq!(
            db.repository
                .pending_document_files("c1", march())
                .unwrap()
                .len(),
            1
        );

        // A company deletion drops its declarations, file index and coverage.
        db.repository.delete("c1").expect("delete");
        assert_eq!(db.repository.list_documents("c1").unwrap().len(), 0);
        assert_eq!(db.repository.document_files_of("c1").unwrap().len(), 0);
        assert!(
            db.repository
                .document_coverage_of("c1", march())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_document_file_missing_from_disk_is_forgotten() {
        let db = TempDb::new("document-files-gone");
        let root = std::env::temp_dir().join(format!("kta-doc-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = FileStore::new(&root);
        let doc = document("hs-1", 10, DocumentSource::DichVuCong, "01/GTGT");
        db.repository.upsert_documents("c1", &[doc]).unwrap();
        let stored = store
            .put_document_file("c1", date(10), "hs-1", "ToKhai.xml", b"<xml/>")
            .expect("put file");
        db.repository
            .save_document_file(&DocumentFile {
                document_id: "hs-1".into(),
                company_id: "c1".into(),
                name: "ToKhai.xml".into(),
                path: stored.path.clone(),
                sha256: stored.sha256,
                bytes: stored.bytes as i64,
                at: date(10).and_hms_opt(9, 0, 0).unwrap(),
            })
            .unwrap();
        db.repository
            .mark_document_downloaded("hs-1", true)
            .unwrap();

        // Still on disk: nothing is forgotten.
        assert_eq!(
            db.repository.forget_missing_document_files(&store).unwrap(),
            0
        );
        // Deleted by hand: index row goes and the declaration needs a re-read.
        std::fs::remove_file(store.path_of("c1", &stored.path)).unwrap();
        assert_eq!(
            db.repository.forget_missing_document_files(&store).unwrap(),
            1
        );
        assert!(db.repository.document_files_of("c1").unwrap().is_empty());
        let page = db
            .repository
            .query_documents(&DocumentQuery::range("c1", march()))
            .unwrap();
        assert!(!page.rows[0].downloaded);
        assert!(!page.rows[0].has_xml);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_invoice_keeps_its_xml_and_its_pdf_in_the_file_index() {
        let db = TempDb::new("pdf-index");
        seed(&db.repository);
        let at = date(3).and_hms_opt(9, 0, 0).unwrap();
        for (kind, path) in [
            ("xml", "c1/sold/2025/03/xml/a.xml"),
            ("pdf", "c1/sold/2025/03/pdf/a.pdf"),
        ] {
            db.repository
                .save_file(&InvoiceFile {
                    invoice_id: "a".into(),
                    company_id: "c1".into(),
                    side: InvoiceSide::Sold,
                    kind: kind.into(),
                    path: path.into(),
                    sha256: "00".into(),
                    bytes: 42,
                    at,
                })
                .expect("file indexed");
        }

        // Both kinds exist, and the table still returns one row for the invoice
        // with the original XML as its file path.
        assert_eq!(db.repository.files_of("c1").unwrap().len(), 2);
        let page = db
            .repository
            .query(&InvoiceQuery::range("c1", march()))
            .expect("query");
        assert_eq!(page.total, 2);
        let sold = page
            .rows
            .iter()
            .find(|invoice| invoice.id == "a")
            .expect("sold row");
        assert_eq!(sold.file_path.as_deref(), Some("c1/sold/2025/03/xml/a.xml"));

        // Having the PDF does not make the XML/detail pass queue it again, and
        // having the XML does not make the PDF pass queue it again.
        assert!(
            db.repository
                .pending_files("c1", InvoiceSide::Sold, march())
                .unwrap()
                .is_empty()
        );
        assert!(
            db.repository
                .pending_pdfs("c1", InvoiceSide::Sold, march())
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            db.repository
                .pdf_missing("c1", InvoiceSide::Sold, march())
                .unwrap(),
            0
        );
        assert_eq!(
            db.repository
                .pdf_missing("c1", InvoiceSide::Purchase, march())
                .unwrap(),
            1
        );
    }

    #[test]
    fn a_v8_file_index_migrates_to_per_kind_rows() {
        let path = std::env::temp_dir().join(format!(
            "kta-test-v8-migrate-{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        {
            let connection = rusqlite::Connection::open(&path).expect("old db");
            connection
                .execute_batch(
                    "CREATE TABLE invoice_files (
                        invoice_id TEXT PRIMARY KEY, company_id TEXT NOT NULL,
                        side TEXT NOT NULL, kind TEXT NOT NULL, path TEXT NOT NULL,
                        sha256 TEXT NOT NULL, bytes INTEGER NOT NULL, at TEXT NOT NULL
                     );
                     INSERT INTO invoice_files VALUES
                        ('a', 'c1', 'Sold', 'xml', 'c1/sold/2025/03/xml/a.xml', '00', 42,
                         '2025-03-03T09:00:00');
                     PRAGMA user_version = 8;",
                )
                .expect("old schema");
        }
        let repository = SqliteRepository::open(&path).expect("migrated");
        let files = repository.files_of("c1").unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].kind, "xml");

        // The migrated table accepts a second kind for the same invoice.
        repository
            .save_file(&InvoiceFile {
                invoice_id: "a".into(),
                company_id: "c1".into(),
                side: InvoiceSide::Sold,
                kind: "pdf".into(),
                path: "c1/sold/2025/03/pdf/a.pdf".into(),
                sha256: "11".into(),
                bytes: 43,
                at: date(3).and_hms_opt(9, 0, 0).unwrap(),
            })
            .expect("pdf row");
        assert_eq!(repository.files_of("c1").unwrap().len(), 2);
        let _ = std::fs::remove_file(&path);
    }
}
