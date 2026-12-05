//! The invoice files on disk. The portal's exported XML is the source of truth
//! for an invoice's detail; SQLite only indexes these files, so the folder can
//! be rebuilt from and the index rebuilt from the folder.
//!
//! Layout: `<root>/<company>/<side>/<yyyy>/<mm>/<kind>/<nbmst>-<khhdon>-<shdon>.<kind>`.
//! The four identifying fields are the ones the portal needs to find the
//! invoice again, so two invoices never share a file and the book is part of
//! the path (the same invoice can be both sold and bought).
//!
//! The root is `<user data dir>/kta/files` until the user picks another folder
//! from the status bar; that choice is one absolute path in `files-root`, beside
//! the database. Every path in the index is relative to the root, so moving the
//! folder (by the app, or by hand and then pointing the app at it) rewrites
//! nothing.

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
    /// `None` means the user's choice in the `files-root` file (or the default
    /// beside the database), read on every call so a change needs no restart
    /// and reaches the clones the importer already holds. Tests pass a folder
    /// and get a fixed one.
    root: Option<PathBuf>,
}

impl FileStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: Some(root.into()),
        }
    }

    /// The folder the user picked, or `<user data dir>/kta/files` beside the
    /// database.
    pub fn in_data_dir() -> RepositoryResult<Self> {
        data_dir()?;
        Ok(Self { root: None })
    }

    pub fn root(&self) -> PathBuf {
        self.root.clone().unwrap_or_else(default_root)
    }

    /// The folder the user pointed the app at, when it is not the default.
    pub fn configured_root() -> Option<PathBuf> {
        let config = config_file().ok()?;
        read_root(&config).filter(|root| root.is_absolute())
    }

    /// Points the store at `root`. The files already saved are moved into it
    /// when it is empty, so the index (relative paths) keeps resolving and no
    /// invoice has to be read again; a folder that already holds files is taken
    /// as it is.
    pub fn set_root(root: &Path) -> RepositoryResult<()> {
        let config = config_file()?;
        let current = read_root(&config).unwrap_or_else(default_root);
        relocate(&current, &config, root)
    }

    pub fn path_of(&self, relative: &str) -> PathBuf {
        self.root().join(relative)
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
        let absolute = self.root().join(&relative);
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

fn data_dir() -> RepositoryResult<PathBuf> {
    dirs::data_dir()
        .map(|dir| dir.join("kta"))
        .ok_or_else(|| RepositoryError("Không tìm thấy thư mục dữ liệu của người dùng".into()))
}

/// One absolute path, one line, beside the database — like the theme choice, so
/// the setting needs no table.
fn config_file() -> RepositoryResult<PathBuf> {
    Ok(data_dir()?.join("files-root"))
}

fn default_root() -> PathBuf {
    dirs::data_dir()
        .map(|dir| dir.join("kta").join("files"))
        .unwrap_or_else(|| PathBuf::from("kta").join("files"))
}

fn read_root(path: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(path).ok()?;
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(PathBuf::from(line))
}

fn write_root(path: &Path, root: &Path) -> RepositoryResult<()> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(path, format!("{}\n", root.display())).map_err(|error| {
        RepositoryError(format!(
            "Không lưu được thư mục tệp {}: {error}",
            path.display()
        ))
    })
}

/// Moves the store from `current` to `root` and remembers the choice. Split out
/// from `set_root` so both halves are testable without the real data dir.
///
/// A folder that already holds files is used as it is and nothing is moved: the
/// user may have moved the store there by hand, which is the one way to change
/// volumes by themselves. Nothing is ever deleted, so a wrong pick costs a
/// folder full of invoices, not one lost.
fn relocate(current: &Path, config: &Path, root: &Path) -> RepositoryResult<()> {
    if current == root {
        return Ok(());
    }
    std::fs::create_dir_all(root).map_err(|error| {
        RepositoryError(format!(
            "Không tạo được thư mục {}: {error}",
            root.display()
        ))
    })?;
    let empty = std::fs::read_dir(root)
        .map_err(|error| {
            RepositoryError(format!(
                "Không đọc được thư mục {}: {error}",
                root.display()
            ))
        })?
        .next()
        .is_none();
    if empty {
        move_contents(current, root)?;
    }
    write_root(config, root)
}

/// Moves one folder's entries into another, one at a time: the two may sit on
/// different volumes, where a whole-folder rename does not work. A failure part
/// way puts back what already moved, so a store is never split between folders.
fn move_contents(from: &Path, to: &Path) -> RepositoryResult<()> {
    let entries = match std::fs::read_dir(from) {
        Ok(entries) => entries,
        // Nothing saved yet: there is nothing to move.
        Err(_) => return Ok(()),
    };
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for entry in entries {
        let moved_to = move_entry(entry, from, to);
        match moved_to {
            Ok(pair) => moved.push(pair),
            Err(error) => {
                for (target, source) in moved.into_iter().rev() {
                    let _ = std::fs::rename(target, source);
                }
                return Err(error);
            }
        }
    }
    // Best effort: a leftover empty folder costs nothing.
    let _ = std::fs::remove_dir(from);
    Ok(())
}

fn move_entry(
    entry: std::io::Result<std::fs::DirEntry>,
    from: &Path,
    to: &Path,
) -> RepositoryResult<(PathBuf, PathBuf)> {
    let entry = entry
        .map_err(|error| RepositoryError(format!("Không đọc được {}: {error}", from.display())))?;
    let source = entry.path();
    let target = to.join(entry.file_name());
    std::fs::rename(&source, &target).map_err(|error| {
        RepositoryError(format!(
            "Không chuyển được {} sang {}: {error}",
            source.display(),
            target.display()
        ))
    })?;
    Ok((target, source))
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

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kta-files-root-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn moving_the_store_takes_the_files_and_remembers_the_choice() {
        let dir = temp_dir("move");
        let old = dir.join("old");
        let new = dir.join("new");
        let config = dir.join("files-root");
        std::fs::create_dir_all(old.join("c1/sold/2025/12/xml")).unwrap();
        std::fs::write(old.join("c1/sold/2025/12/xml/a.xml"), "<HDon/>").unwrap();
        std::fs::create_dir_all(&new).unwrap();

        relocate(&old, &config, &new).expect("moved");

        // Relative paths (the index) still resolve, under the new root.
        assert!(new.join("c1/sold/2025/12/xml/a.xml").is_file());
        assert!(!old.exists());
        assert_eq!(read_root(&config), Some(new.clone()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_that_already_holds_files_is_pointed_at_and_left_alone() {
        let dir = temp_dir("keep");
        let old = dir.join("old");
        let new = dir.join("new");
        let config = dir.join("files-root");
        std::fs::create_dir_all(old.join("c1")).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join("keep.xml"), "x").unwrap();

        // The user moved the store by hand: nothing is merged or overwritten.
        relocate(&old, &config, &new).expect("pointed at");
        assert_eq!(read_root(&config), Some(new.clone()));
        assert!(old.join("c1").is_dir(), "the old folder was not touched");
        assert!(
            new.join("keep.xml").is_file(),
            "the user's folder was not touched"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A target the process cannot write to: the move fails on the entry it
    /// tries, and everything already moved has to come back.
    #[cfg(unix)]
    #[test]
    fn a_move_that_fails_leaves_the_store_in_one_piece() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("rollback");
        let old = dir.join("old");
        let new = dir.join("new");
        let config = dir.join("files-root");
        std::fs::create_dir_all(old.join("c1")).unwrap();
        std::fs::write(old.join("c1/a.xml"), "x").unwrap();
        std::fs::write(old.join("c1/b.xml"), "y").unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o500)).unwrap();

        assert!(relocate(&old, &config, &new).is_err());
        assert!(old.join("c1/a.xml").is_file());
        assert!(old.join("c1/b.xml").is_file());
        assert_eq!(read_root(&config), None, "a failed move is not remembered");

        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o700)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
