//! The invoice files on disk. The portal's exported XML is the source of truth
//! for an invoice's detail; SQLite only indexes these files, so the folder can
//! be rebuilt from and the index rebuilt from the folder.
//!
//! Layout: `<root>/<company>/<side>/<yyyy>/<mm>/<nbmst>-<khhdon>-<shdon>.<kind>`.
//! The four identifying fields are the ones the portal needs to find the
//! invoice again, so two invoices never share a file and the book is part of
//! the path (the same invoice can be both sold and bought).

use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use sha2::{Digest, Sha256};

use crate::application::{RepositoryError, RepositoryResult};
use crate::domain::{InvoiceSide, invoice_file_path};

use super::sqlite::{InvoiceFile, PendingDetail};

/// A file that is on disk and ready to be indexed.
pub struct StoredFile {
    /// Relative to the store root, so the folder can move without a rewrite.
    pub path: String,
    pub sha256: String,
    pub bytes: usize,
}

#[derive(Clone)]
pub struct FileStore {
    root: PathBuf,
}

impl FileStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `<user data dir>/kta/files`, next to the database.
    pub fn in_data_dir() -> RepositoryResult<Self> {
        let dir = dirs::data_dir().ok_or_else(|| {
            RepositoryError("Không tìm thấy thư mục dữ liệu của người dùng".into())
        })?;
        Ok(Self::new(dir.join("kta").join("files")))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path_of(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    /// Writes `bytes` for one invoice and returns where they landed and their
    /// hash. Temp file then rename, so a crash never leaves half an invoice
    /// where the app expects a whole one.
    pub fn put(
        &self,
        company_id: &str,
        side: InvoiceSide,
        issued_on: NaiveDate,
        invoice: &PendingDetail,
        kind: &str,
        bytes: &[u8],
    ) -> RepositoryResult<StoredFile> {
        let relative = invoice_file_path(
            company_id,
            side,
            issued_on,
            &invoice.seller_tax_code,
            &invoice.symbol,
            &invoice.number,
            kind,
        );
        let name = relative.rsplit('/').next().unwrap_or(&relative).to_string();
        let absolute = self.root.join(&relative);
        let dir = absolute
            .parent()
            .ok_or_else(|| RepositoryError(format!("Đường dẫn tệp không hợp lệ: {relative}")))?;
        std::fs::create_dir_all(dir).map_err(|error| {
            RepositoryError(format!("Không tạo được thư mục {}: {error}", dir.display()))
        })?;
        let temp = absolute.with_file_name(format!(".{name}.tmp"));
        std::fs::write(&temp, bytes).map_err(|error| {
            RepositoryError(format!("Không ghi được tệp {}: {error}", temp.display()))
        })?;
        std::fs::rename(&temp, &absolute).map_err(|error| {
            let _ = std::fs::remove_file(&temp);
            RepositoryError(format!(
                "Không đổi tên được tệp {}: {error}",
                absolute.display()
            ))
        })?;
        Ok(StoredFile {
            path: relative,
            sha256: hex(&Sha256::digest(bytes)),
            bytes: bytes.len(),
        })
    }

    /// Index rows whose file is gone (deleted or moved by the user), so startup
    /// can mark them and read them again.
    pub fn missing(&self, files: &[InvoiceFile]) -> Vec<String> {
        files
            .iter()
            .filter(|file| !self.path_of(&file.path).is_file())
            .map(|file| file.invoice_id.clone())
            .collect()
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invoice() -> PendingDetail {
        PendingDetail {
            invoice_id: "i1".into(),
            seller_tax_code: "0304043037".into(),
            symbol: "C25TAA/001".into(),
            number: "0001234".into(),
            symbol_template: "1".into(),
            issued_on: NaiveDate::from_ymd_opt(2025, 12, 3).unwrap(),
            has_detail: false,
        }
    }

    fn temp_store(name: &str) -> (FileStore, PathBuf) {
        let root = std::env::temp_dir().join(format!("kta-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        (FileStore::new(&root), root)
    }

    #[test]
    fn a_file_lands_in_the_book_s_month_folder_and_is_hashed() {
        let (store, root) = temp_store("put");
        let stored = store
            .put(
                "company-1",
                InvoiceSide::Purchase,
                invoice().issued_on,
                &invoice(),
                "xml",
                b"<HDon/>",
            )
            .expect("wrote");

        assert_eq!(
            stored.path,
            "company-1/purchase/2025/12/xml/2025-12-03_0304043037-C25TAA-001-0001234.xml"
        );
        assert_eq!(store.path_of(&stored.path), root.join(&stored.path));
        assert_eq!(
            std::fs::read_to_string(store.path_of(&stored.path)).unwrap(),
            "<HDon/>"
        );
        assert_eq!(stored.sha256, hex(&Sha256::digest(b"<HDon/>")));
        assert_eq!(stored.bytes, 7);

        // Writing the same invoice again replaces it and leaves no temp file.
        store
            .put(
                "company-1",
                InvoiceSide::Purchase,
                invoice().issued_on,
                &invoice(),
                "xml",
                b"<HDon>v2</HDon>",
            )
            .expect("rewrote");
        let entries = std::fs::read_dir(root.join("company-1/purchase/2025/12/xml"))
            .unwrap()
            .count();
        assert_eq!(entries, 1, "one file, no leftovers");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_two_books_never_share_a_file() {
        let (store, root) = temp_store("sides");
        let sold = store
            .put(
                "c1",
                InvoiceSide::Sold,
                invoice().issued_on,
                &invoice(),
                "xml",
                b"sold",
            )
            .unwrap();
        let bought = store
            .put(
                "c1",
                InvoiceSide::Purchase,
                invoice().issued_on,
                &invoice(),
                "xml",
                b"bought",
            )
            .unwrap();
        assert_ne!(sold.path, bought.path);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_deleted_file_is_reported_missing() {
        let (store, root) = temp_store("missing");
        let stored = store
            .put(
                "c1",
                InvoiceSide::Sold,
                invoice().issued_on,
                &invoice(),
                "json",
                b"{}",
            )
            .unwrap();
        let files = [InvoiceFile {
            invoice_id: "i1".into(),
            company_id: "c1".into(),
            side: InvoiceSide::Sold,
            kind: "json".into(),
            path: stored.path.clone(),
            sha256: stored.sha256.clone(),
            bytes: stored.bytes as i64,
            at: chrono::Local::now().naive_local(),
        }];
        assert!(store.missing(&files).is_empty());

        std::fs::remove_file(store.path_of(&stored.path)).unwrap();
        assert_eq!(store.missing(&files), vec!["i1".to_string()]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
