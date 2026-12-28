//! The invoice files on disk. The portal's exported XML is the source of truth
//! for an invoice's detail; SQLite only indexes these files, so the folder can
//! be rebuilt from and the index rebuilt from the folder.
//!
//! Layout: `<root>/<company>/<side>/<yyyy>/<mm>/<kind>/<nbmst>-<khhdon>-<shdon>.<kind>`.
//! The four identifying fields are the ones the portal needs to find the
//! invoice again, so two invoices never share a file and the book is part of
//! the path (the same invoice can be both sold and bought).
//!
//! The root is `<user data dir>/kta/files` until a company is pointed somewhere
//! else: one line per company in `files-roots` beside the database
//! (`<company id>\t<absolute path>`), so two companies can live on two disks.
//! Every path in the index is relative to the root *and* starts with the company
//! id, so a company's folder can move (by the app, or by hand and then pointing
//! the app at it) without a single row being rewritten.

use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use sha2::{Digest, Sha256};

use crate::application::{RepositoryError, RepositoryResult};
use crate::domain::{InvoiceSide, document_file_path, invoice_file_path};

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
    /// Tests pass a folder and get a fixed one. The app passes `None`, and every
    /// call resolves the company's root from `files-roots` (or the default), so
    /// a folder change needs no restart and reaches the clones the importer
    /// already holds.
    fixed: Option<PathBuf>,
}

impl FileStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            fixed: Some(root.into()),
        }
    }

    /// Default root `<user data dir>/kta/files` beside the database, or whatever
    /// each company was pointed at.
    pub fn in_data_dir() -> RepositoryResult<Self> {
        data_dir()?;
        Ok(Self { fixed: None })
    }

    fn root(&self, company_id: &str) -> PathBuf {
        self.fixed.clone().unwrap_or_else(|| root_for(company_id))
    }

    /// Where one company's files are rooted, as a fresh read of `files-roots` —
    /// for the UI, which hands paths to the OS but owns no store.
    pub fn company_root(company_id: &str) -> PathBuf {
        self::root_for(company_id)
    }

    /// The folder a company uses until it is pointed elsewhere — what "Mặc định"
    /// in the settings goes back to.
    pub fn default_root_path() -> PathBuf {
        default_root()
    }

    /// Points one company at `root`. Its files are moved into it when the target
    /// is empty, so the index (relative paths) keeps resolving and no invoice
    /// has to be read again; a folder that already holds files is taken as it is
    /// (the user moved it there by hand).
    pub fn set_root(company_id: &str, root: &Path) -> RepositoryResult<()> {
        let config = config_file()?;
        let current = root_for(company_id);
        relocate(company_id, &current, &config, root)
    }

    pub fn path_of(&self, company_id: &str, relative: &str) -> PathBuf {
        self.root(company_id).join(relative)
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
        self.write_relative(company_id, &relative, bytes)
    }

    /// Writes one relative path for `company_id`: temp file then rename, so a
    /// crash never leaves half a file where the app expects a whole one.
    fn write_relative(
        &self,
        company_id: &str,
        relative: &str,
        bytes: &[u8],
    ) -> RepositoryResult<StoredFile> {
        let name = relative.rsplit('/').next().unwrap_or(relative).to_string();
        let absolute = self.root(company_id).join(relative);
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
        if let Err(error) = std::fs::rename(&temp, &absolute) {
            // Windows refuses to rename over an existing file (re-importing an
            // invoice); copy overwrites it instead.
            let copied = std::fs::copy(&temp, &absolute).map(|_| ());
            let _ = std::fs::remove_file(&temp);
            copied.map_err(|_| {
                RepositoryError(format!(
                    "Không đổi tên được tệp {}: {error}",
                    absolute.display()
                ))
            })?;
        }
        Ok(StoredFile {
            path: relative.to_string(),
            sha256: hex(&Sha256::digest(bytes)),
            bytes: bytes.len(),
        })
    }

    /// Writes one file of a submitted declaration into its folder and returns
    /// where it landed and its hash. The folder is the declaration's own, so
    /// the XML, the notifications and the attachments sit together.
    pub fn put_document_file(
        &self,
        company_id: &str,
        submitted_on: NaiveDate,
        document_id: &str,
        name: &str,
        bytes: &[u8],
    ) -> RepositoryResult<StoredFile> {
        let relative = document_file_path(company_id, submitted_on, document_id, name);
        self.write_relative(company_id, &relative, bytes)
    }

    /// Index rows whose file is gone (deleted or moved by the user), as
    /// `(company_id, invoice_id, kind)` so only that kind is dropped and read again.
    pub fn missing(&self, files: &[InvoiceFile]) -> Vec<(String, String, String)> {
        files
            .iter()
            .filter(|file| !self.path_of(&file.company_id, &file.path).is_file())
            .map(|file| {
                (
                    file.company_id.clone(),
                    file.invoice_id.clone(),
                    file.kind.clone(),
                )
            })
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

/// One line per company that was pointed elsewhere, beside the database — like
/// the theme choice, so the setting needs no table.
fn config_file() -> RepositoryResult<PathBuf> {
    Ok(data_dir()?.join("files-roots"))
}

fn default_root() -> PathBuf {
    dirs::data_dir()
        .map(|dir| dir.join("kta").join("files"))
        .unwrap_or_else(|| PathBuf::from("kta").join("files"))
}

/// The root one company's files live under: its own line, the app-wide folder an
/// earlier build offered, or the default.
fn root_for(company_id: &str) -> PathBuf {
    config_file()
        .ok()
        .and_then(|config| read_roots(&config))
        .and_then(|roots| configured_root(&roots, company_id))
        .or_else(legacy_root)
        .unwrap_or_else(default_root)
}

/// `files-root` was one folder for the whole app before roots went per company.
/// It is still honoured as the default root, so an install that used it keeps
/// finding its files; the line disappears the first time anyone picks a folder
/// (only `files-roots` is written from then on).
fn legacy_root() -> Option<PathBuf> {
    read_legacy(&data_dir().ok()?.join("files-root"))
}

fn read_legacy(path: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(path).ok()?;
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(PathBuf::from(line)).filter(|root| root.is_absolute())
}

/// `id<TAB>path` lines, read once.
fn read_roots(config: &Path) -> Option<Vec<(String, PathBuf)>> {
    let text = std::fs::read_to_string(config).ok()?;
    Some(
        text.lines()
            .filter_map(|line| {
                let (company_id, root) = line.split_once('\t')?;
                Some((company_id.trim().to_string(), PathBuf::from(root.trim())))
            })
            .filter(|(company_id, root)| !company_id.is_empty() && root.is_absolute())
            .collect(),
    )
}

fn configured_root(roots: &[(String, PathBuf)], company_id: &str) -> Option<PathBuf> {
    roots
        .iter()
        .find(|(id, _)| id == company_id)
        .map(|(_, root)| root.clone())
}

/// Writes one company's choice, keeping the other companies' lines.
fn write_root(config: &Path, company_id: &str, root: &Path) -> RepositoryResult<()> {
    if let Some(dir) = config.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut roots = read_roots(config).unwrap_or_default();
    match roots.iter_mut().find(|(id, _)| id == company_id) {
        Some(entry) => entry.1 = root.to_path_buf(),
        None => roots.push((company_id.to_string(), root.to_path_buf())),
    }
    roots.sort();
    let text: String = roots
        .iter()
        .map(|(id, root)| format!("{id}\t{}\n", root.display()))
        .collect();
    std::fs::write(config, text).map_err(|error| {
        RepositoryError(format!(
            "Không lưu được thư mục tệp {}: {error}",
            config.display()
        ))
    })
}

/// Moves one company's folder to `root` and remembers the choice. Split out from
/// `set_root` so both halves are testable without the real data dir.
///
/// Only that company moves: the other companies keep their roots, which is the
/// whole point of the setting. A target that already holds the company's files is
/// used as it is and nothing is moved — the user may have moved it there by hand.
/// Nothing is ever deleted, so a wrong pick costs a folder full of invoices, not
/// one lost.
fn relocate(company_id: &str, current: &Path, config: &Path, root: &Path) -> RepositoryResult<()> {
    if current == root {
        return Ok(());
    }
    let from = current.join(company_id);
    let to = root.join(company_id);
    std::fs::create_dir_all(&to).map_err(|error| {
        RepositoryError(format!("Không tạo được thư mục {}: {error}", to.display()))
    })?;
    let empty = std::fs::read_dir(&to)
        .map_err(|error| {
            RepositoryError(format!("Không đọc được thư mục {}: {error}", to.display()))
        })?
        .next()
        .is_none();
    if empty {
        move_contents(&from, &to)?;
        // The company's old folder, now empty, goes; the root and the other
        // companies stay.
        let _ = std::fs::remove_dir(&from);
    }
    write_root(config, company_id, root)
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
                    let _ = move_path(&target, &source);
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
    move_path(&source, &target).map_err(|error| {
        RepositoryError(format!(
            "Không chuyển được {} sang {}: {error}",
            source.display(),
            target.display()
        ))
    })?;
    Ok((target, source))
}

/// Moves a file or folder, falling back to copy-then-delete when a rename
/// cannot cross volumes (a company folder pointed at another Windows drive).
fn move_path(source: &Path, target: &Path) -> std::io::Result<()> {
    if std::fs::rename(source, target).is_ok() {
        return Ok(());
    }
    if source.is_dir() {
        std::fs::create_dir_all(target)?;
        for entry in std::fs::read_dir(source)? {
            let entry = entry?;
            move_path(&entry.path(), &target.join(entry.file_name()))?;
        }
        std::fs::remove_dir(source)
    } else {
        std::fs::copy(source, target)?;
        std::fs::remove_file(source)
    }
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
        assert_eq!(
            store.path_of("company-1", &stored.path),
            root.join(&stored.path)
        );
        assert_eq!(
            std::fs::read_to_string(store.path_of("company-1", &stored.path)).unwrap(),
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

        std::fs::remove_file(store.path_of("c1", &stored.path)).unwrap();
        assert_eq!(
            store.missing(&files),
            vec![(
                "c1".to_string(),
                "i1".to_string(),
                "json".to_string()
            )]
        );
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
    fn moving_one_company_takes_its_files_and_remembers_the_choice() {
        let dir = temp_dir("move");
        let old = dir.join("old");
        let new = dir.join("new");
        let config = dir.join("files-roots");
        std::fs::create_dir_all(old.join("c1/sold/2025/12/xml")).unwrap();
        std::fs::create_dir_all(old.join("c2/sold/2025/12/xml")).unwrap();
        std::fs::write(old.join("c1/sold/2025/12/xml/a.xml"), "<HDon/>").unwrap();
        std::fs::write(old.join("c2/sold/2025/12/xml/b.xml"), "<HDon/>").unwrap();
        std::fs::create_dir_all(&new).unwrap();

        relocate("c1", &old, &config, &new).expect("moved");

        // Relative paths (the index) still resolve, under the new root…
        assert!(new.join("c1/sold/2025/12/xml/a.xml").is_file());
        assert!(!old.join("c1").exists(), "the old company folder went");
        // …and the other company did not move an inch.
        assert!(old.join("c2/sold/2025/12/xml/b.xml").is_file());
        assert!(!new.join("c2").exists());
        assert_eq!(
            read_roots(&config)
                .and_then(|roots| configured_root(&roots, "c1"))
                .as_deref(),
            Some(new.as_path())
        );
        assert_eq!(
            read_roots(&config).and_then(|roots| configured_root(&roots, "c2")),
            None,
            "c2 still uses the default root"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_that_already_holds_the_company_is_pointed_at_and_left_alone() {
        let dir = temp_dir("keep");
        let old = dir.join("old");
        let new = dir.join("new");
        let config = dir.join("files-roots");
        std::fs::create_dir_all(old.join("c1")).unwrap();
        std::fs::create_dir_all(new.join("c1")).unwrap();
        std::fs::write(new.join("c1/keep.xml"), "x").unwrap();

        // The user moved the company's folder by hand: nothing is merged or
        // overwritten.
        relocate("c1", &old, &config, &new).expect("pointed at");
        assert!(old.join("c1").is_dir(), "the old folder was not touched");
        assert!(
            new.join("c1/keep.xml").is_file(),
            "the user's folder was not touched"
        );
        assert_eq!(
            read_roots(&config)
                .and_then(|roots| configured_root(&roots, "c1"))
                .as_deref(),
            Some(new.as_path())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A target the process cannot write to: the move fails on the entry it
    /// tries, and everything already moved has to come back.
    #[cfg(unix)]
    #[test]
    fn a_move_that_fails_leaves_the_company_in_one_piece() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("rollback");
        let old = dir.join("old");
        let new = dir.join("new");
        let config = dir.join("files-roots");
        std::fs::create_dir_all(old.join("c1/sold")).unwrap();
        std::fs::write(old.join("c1/sold/a.xml"), "x").unwrap();
        std::fs::write(old.join("c1/sold/b.xml"), "y").unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o500)).unwrap();

        assert!(relocate("c1", &old, &config, &new).is_err());
        assert!(old.join("c1/sold/a.xml").is_file());
        assert!(old.join("c1/sold/b.xml").is_file());
        assert_eq!(read_roots(&config), None, "a failed move is not remembered");

        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o700)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The one-folder-for-everything setting of the earlier build is still
    /// honoured as the default root, so an install that used it does not lose
    /// sight of its files.
    #[test]
    fn an_old_app_wide_root_still_reads_back_as_the_default() {
        let dir = temp_dir("legacy");
        let config = dir.join("files-root");
        assert_eq!(read_legacy(&config), None, "no file, no root");

        std::fs::write(&config, "/Volumes/Backup/kta-files\n").unwrap();
        assert_eq!(
            read_legacy(&config),
            Some(PathBuf::from("/Volumes/Backup/kta-files"))
        );

        // A relative path was never valid for a store root.
        std::fs::write(&config, "kta/files\n").unwrap();
        assert_eq!(read_legacy(&config), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_roots_file_keeps_one_line_per_company() {
        let dir = temp_dir("roots");
        let config = dir.join("files-roots");
        write_root(&config, "c1", &dir.join("one")).unwrap();
        write_root(&config, "c2", &dir.join("two")).unwrap();
        write_root(&config, "c1", &dir.join("three")).unwrap();

        let roots = read_roots(&config).expect("roots");
        assert_eq!(roots.len(), 2, "c1 is replaced, not appended");
        assert_eq!(
            configured_root(&roots, "c1"),
            Some(dir.join("three")),
            "the last pick wins"
        );
        assert_eq!(configured_root(&roots, "c2"), Some(dir.join("two")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
