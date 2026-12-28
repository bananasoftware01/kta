//! Taking an invoice from a file instead of the portal.
//!
//! The XML is the record — the same document `query/invoices/export-xml` hands
//! back — so an import does exactly what a detail read does: the file in the file
//! store, the row in the database, the parsed detail as the cache the detail view
//! and the export read. What differs is where the facts come from, and the
//! validation in front of them: a file can be any invoice in the world, so it has
//! to prove it belongs to the company and the book it is being dropped into.

use std::path::Path;

use chrono::Local;

use crate::application::{RepositoryError, RepositoryResult, XmlImport, XmlInvoice};
use crate::domain::{
    Company, Invoice, InvoiceDetail, InvoiceSide, InvoiceStatus, KIND_XML, ParsedInvoice,
    parse_invoice_xml,
};

use super::files::FileStore;
use super::sqlite::{PendingDetail, SqliteRepository};

pub struct XmlImporter {
    repository: SqliteRepository,
    files: FileStore,
}

impl XmlImporter {
    pub fn new(repository: SqliteRepository, files: FileStore) -> Self {
        Self { repository, files }
    }

    /// Reads one file into the row the tab shows. Nothing is checked against a
    /// company here: a file can be opened and read with no company in mind, the
    /// way an editor opens any document.
    fn parse(
        &self,
        path: &Path,
    ) -> RepositoryResult<(Vec<u8>, ParsedInvoice, Invoice, InvoiceDetail)> {
        let bytes = std::fs::read(path).map_err(|error| {
            RepositoryError(format!("Không đọc được {}: {error}", path.display()))
        })?;
        let parsed = parse_invoice_xml(&bytes)
            .map_err(|error| RepositoryError(format!("{}: {error}", file_name(path))))?;
        let detail = InvoiceDetail::from_json(&parsed.detail_json).ok_or_else(|| {
            RepositoryError(format!(
                "{}: đọc được XML nhưng không dựng được chi tiết hóa đơn",
                file_name(path)
            ))
        })?;
        // The identity an import would give it, so the id is the same before and
        // after; the company and the side arrive with the import itself.
        let invoice = Invoice {
            id: format!(
                "{}-{}-{}",
                parsed.seller_tax_code, parsed.symbol, parsed.number
            ),
            company_id: String::new(),
            side: InvoiceSide::Sold,
            number: parsed.number.clone(),
            symbol: parsed.symbol.clone(),
            symbol_template: parsed.symbol_template.clone(),
            seller_tax_code: parsed.seller_tax_code.clone(),
            issued_on: parsed.issued_on,
            partner_name: parsed.buyer_name.clone(),
            partner_tax_code: parsed.buyer_tax_code.clone(),
            related: Default::default(),
            status: InvoiceStatus::New,
            total_vnd: parsed.total_vnd,
            detail_loaded: false,
            file_path: None,
        };
        Ok((bytes, parsed, invoice, detail))
    }

    /// The validation an import owes: the company must be checkable, and the
    /// file must be *its* invoice on the side the row will be filed under.
    fn validate(
        &self,
        company: &Company,
        side: InvoiceSide,
        parsed: &ParsedInvoice,
    ) -> RepositoryResult<()> {
        let company_tax_code = digits(&company.settings.tax_code);
        if company_tax_code.is_empty() {
            return Err(RepositoryError(format!(
                "Công ty {} chưa có mã số thuế, nên không kiểm tra được hóa đơn có thuộc công ty này không",
                company.name
            )));
        }
        // A book is a side of the trade: the company issued a sold invoice, and
        // is the buyer on a purchase one. The other side's tax code must not
        // match, or the file belongs to a different company's book.
        let ours = match side {
            InvoiceSide::Sold => digits(&parsed.seller_tax_code),
            InvoiceSide::Purchase => digits(&parsed.buyer_tax_code),
        };
        if ours != company_tax_code {
            let whose = match side {
                InvoiceSide::Sold => "người bán",
                InvoiceSide::Purchase => "người mua",
            };
            return Err(RepositoryError(format!(
                "Không thuộc công ty này: {whose} MST {}, công ty {} ({})",
                or_unknown(&parsed.seller_tax_code, &parsed.buyer_tax_code, side),
                company.name,
                company.settings.tax_code
            )));
        }
        Ok(())
    }
}

impl XmlImport for XmlImporter {
    fn read(&self, path: &Path) -> RepositoryResult<XmlInvoice> {
        let (_, parsed, invoice, detail) = self.parse(path)?;
        Ok(XmlInvoice {
            path: path.to_path_buf(),
            invoice,
            detail,
            detail_json: parsed.detail_json,
        })
    }

    fn import(
        &self,
        company: &Company,
        side: InvoiceSide,
        path: &Path,
    ) -> RepositoryResult<Invoice> {
        let (bytes, parsed, mut invoice, _detail) = self.parse(path)?;
        self.validate(company, side, &parsed)?;
        // The same identity the portal's rows fall back to, so one invoice never
        // lands twice under two ids; an update keeps the id it already has.
        let existing = self.repository.find_invoice(
            &company.id,
            side,
            &parsed.seller_tax_code,
            &parsed.symbol,
            &parsed.number,
        )?;
        if let Some(id) = existing {
            invoice.id = id;
        }
        invoice.company_id = company.id.clone();
        invoice.side = side;
        let (partner_name, partner_tax_code) = match side {
            InvoiceSide::Sold => (parsed.buyer_name.clone(), parsed.buyer_tax_code.clone()),
            InvoiceSide::Purchase => (parsed.seller_name.clone(), parsed.seller_tax_code.clone()),
        };
        invoice.partner_name = partner_name;
        invoice.partner_tax_code = partner_tax_code;
        let pending = PendingDetail {
            invoice_id: invoice.id.clone(),
            seller_tax_code: parsed.seller_tax_code.clone(),
            symbol: parsed.symbol.clone(),
            number: parsed.number.clone(),
            symbol_template: parsed.symbol_template.clone(),
            issued_on: parsed.issued_on,
            has_detail: true,
        };
        // The file first: a row that points at bytes which are not there would be
        // worse than no row at all.
        let stored = self.files.put(
            &company.id,
            side,
            parsed.issued_on,
            &pending,
            KIND_XML,
            &bytes,
        )?;
        self.repository
            .upsert_invoices(&company.id, std::slice::from_ref(&invoice))?;
        self.repository
            .save_file(&crate::infrastructure::sqlite::InvoiceFile {
                invoice_id: invoice.id.clone(),
                company_id: company.id.clone(),
                side,
                kind: KIND_XML.to_string(),
                path: stored.path,
                sha256: stored.sha256,
                bytes: stored.bytes as i64,
                at: Local::now().naive_local(),
            })?;
        self.repository.save_detail(
            &company.id,
            &invoice.id,
            &parsed.detail_json,
            Local::now().naive_local(),
        )?;
        self.repository
            .find_invoice_by_id(&company.id, &invoice.id)?
            .ok_or_else(|| RepositoryError("Không lưu được hóa đơn vừa nhập".into()))
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

fn digits(value: &str) -> String {
    value.chars().filter(char::is_ascii_digit).collect()
}

/// The tax code that did not match, so the message names the right party.
fn or_unknown(seller: &str, buyer: &str, side: InvoiceSide) -> String {
    let value = match side {
        InvoiceSide::Sold => seller,
        InvoiceSide::Purchase => buyer,
    };
    if value.is_empty() {
        "(không có)".to_string()
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{CompanyRepository, InvoiceRepository, XmlImport};
    use crate::domain::Company;
    use crate::infrastructure::sqlite::SqliteRepository;

    /// A company whose tax code is the seller's on the sample invoice.
    fn company() -> Company {
        let mut company = Company::new("c1", "Acme");
        company.settings.tax_code = "0101248141".into();
        company
    }

    fn sample(seller: &str, buyer: &str) -> Vec<u8> {
        crate::domain::xml::SAMPLE_XML
            .replace("0101248141", seller)
            .replace("0304043037", buyer)
            .into_bytes()
    }

    fn temp(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("kta-xml-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (dir.join("kta.db"), dir.join("files"))
    }

    #[test]
    fn reading_a_file_needs_no_company() {
        let (db, files) = temp("read");
        let repository = SqliteRepository::open(&db).expect("db");
        let importer = XmlImporter::new(repository, FileStore::new(&files));
        let path = db.with_extension("invoice.xml");
        std::fs::write(&path, sample("0101248141", "0304043037")).unwrap();

        // A file is a document: it reads with no company and no book in mind.
        let preview = importer.read(&path).expect("read");
        assert_eq!(preview.invoice.number, "00000783");
        assert_eq!(preview.invoice.company_id, "");
        assert_eq!(preview.detail.items.len(), 1);
        // The same facts in the portal's shape: the official rendition generator
        // reads this, so a file can be rendered before it is imported.
        assert!(
            preview.detail_json.contains("shdon"),
            "{}",
            preview.detail_json
        );
        assert!(preview.invoice.file_path.is_none());
    }

    #[test]
    fn an_import_stores_the_file_the_row_and_the_detail() {
        let (db, files) = temp("import");
        let repository = SqliteRepository::open(&db).expect("db");
        repository.save(company()).expect("company");
        let importer = XmlImporter::new(repository.clone(), FileStore::new(&files));
        let path = db.with_extension("invoice.xml");
        std::fs::write(&path, sample("0101248141", "0304043037")).unwrap();

        let invoice = importer
            .import(&company(), InvoiceSide::Sold, &path)
            .expect("imported");
        assert_eq!(invoice.number, "00000783");
        assert_eq!(invoice.total_vnd, 1_100_000);
        // Sold: the partner is the buyer, and the row points at its file.
        assert_eq!(invoice.partner_name, "CÔNG TY MUA");
        assert!(invoice.file_path.is_some(), "the xml is indexed");
        let stored = invoice.file_path.clone().expect("path");
        assert!(files.join(&stored).is_file(), "the file is on disk");

        // The detail is the cache the detail view reads, and it says it came
        // from a file.
        let detail = repository
            .detail_json(&invoice.company_id, &invoice.id)
            .expect("detail")
            .expect("stored");
        let detail = crate::domain::InvoiceDetail::from_json(&detail).expect("parsed");
        assert_eq!(detail.source, crate::domain::InvoiceSource::File);

        // Importing the same file again updates one row instead of adding one.
        let again = importer
            .import(&company(), InvoiceSide::Sold, &path)
            .expect("re-imported");
        assert_eq!(again.id, invoice.id, "the same record");
        assert_eq!(
            repository
                .count_side("c1", InvoiceSide::Sold)
                .expect("count"),
            1
        );
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }

    #[test]
    fn a_file_of_another_company_is_refused_at_import_only() {
        let (db, files) = temp("refuse");
        let repository = SqliteRepository::open(&db).expect("db");
        repository.save(company()).expect("company");
        let importer = XmlImporter::new(repository, FileStore::new(&files));
        let path = db.with_extension("other.xml");
        std::fs::write(&path, sample("0109999999", "0304043037")).unwrap();

        // Reading it is fine: it is just a file.
        assert!(importer.read(&path).is_ok());

        // Importing it into the wrong company is not.
        let error = match importer.import(&company(), InvoiceSide::Sold, &path) {
            Ok(_) => panic!("a file of another company must be refused"),
            Err(error) => error,
        };
        assert!(error.0.contains("Không thuộc công ty này"), "{}", error.0);
        assert!(error.0.contains("0109999999"), "{}", error.0);

        // The same file is a purchase invoice only if the company is the buyer.
        let error = match importer.import(&company(), InvoiceSide::Purchase, &path) {
            Ok(_) => panic!("the wrong book must be refused"),
            Err(error) => error,
        };
        assert!(error.0.contains("người mua"), "{}", error.0);

        // A company with no tax code cannot check anything, and says so.
        let mut bare = Company::new("c2", "Bare");
        bare.settings.tax_code = String::new();
        let error = match importer.import(&bare, InvoiceSide::Sold, &path) {
            Ok(_) => panic!("a company with no tax code must be refused"),
            Err(error) => error,
        };
        assert!(error.0.contains("chưa có mã số thuế"), "{}", error.0);
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }

    #[test]
    fn a_file_that_is_not_an_invoice_names_itself() {
        let (db, files) = temp("notxml");
        let repository = SqliteRepository::open(&db).expect("db");
        let importer = XmlImporter::new(repository, FileStore::new(&files));
        let path = db.with_extension("bad.xml");
        std::fs::write(&path, b"khong phai hoa don").unwrap();

        let error = match importer.read(&path) {
            Ok(_) => panic!("a file that is not an invoice must be refused"),
            Err(error) => error,
        };
        assert!(error.0.contains("bad.xml"), "names the file: {}", error.0);
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }
}
