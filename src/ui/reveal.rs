//! Handing an invoice file, or the folder that holds it, to the OS. The app
//! never renders XML or PDF itself: Explorer/Finder and the default app already
//! do that, and the file is the record, so opening it is the whole feature.

use std::path::{Path, PathBuf};

use crate::domain::{
    Document, Invoice, KIND_HTML, KIND_PDF, document_folder, invoice_file_path, invoice_folder,
    sibling_path,
};

/// The root one company's files live under — its own folder when it was pointed
/// somewhere, the default beside the database otherwise. The panel is handed
/// rows, not the store, so the root is resolved here and read fresh each call,
/// which is what makes a folder change take effect without a restart.
pub fn root(company_id: &str) -> PathBuf {
    crate::infrastructure::FileStore::company_root(company_id)
}

/// Opens the file with the default app.
pub fn open(company_id: &str, relative: &str) {
    let path = root(company_id).join(relative);
    if !path.is_file() {
        return;
    }
    open_path(&path);
}

/// Shows it in the file manager with the file selected.
pub fn reveal(company_id: &str, relative: &str) {
    let path = root(company_id).join(relative);
    if !path.is_file() {
        return;
    }
    reveal_path(&path);
}

/// Opens a folder in the file manager — the month a tab shows, or the folder one
/// file lives in. A missing folder is created first, so "where do the files go?"
/// answers itself even before the first download.
pub fn open_folder(company_id: &str, relative: &str) {
    let path = root(company_id).join(relative);
    let _ = std::fs::create_dir_all(&path);
    open_path(&path);
}

/// Opens the folder that holds one submitted declaration's files.
pub fn open_document_folder(document: &Document) {
    let folder = document_folder(&document.company_id, document.submitted_on, &document.id);
    open_folder(&document.company_id, &folder);
}

/// Opens a declaration's original XML, when it was downloaded.
pub fn open_document_xml(document: &Document) {
    let folder = document_folder(&document.company_id, document.submitted_on, &document.id);
    open(&document.company_id, &format!("{folder}/ToKhai.xml"));
}

/// Opens the folder that holds one invoice's files.
pub fn open_invoice_folder(invoice: &Invoice) {
    let folder = match &invoice.file_path {
        Some(path) => parent_of(path),
        None => invoice_folder(&invoice.company_id, invoice.side, invoice.issued_on),
    };
    open_folder(&invoice.company_id, &folder);
}

/// Opens — creating it first — the `pdf/` folder this invoice's PDF belongs in,
/// so a PDF the user saved (or printed from the HTML rendition) has a place to
/// go that the app already looks in.
pub fn open_pdf_folder(invoice: &Invoice) {
    let relative = match &invoice.file_path {
        Some(path) => sibling_path(path, KIND_PDF),
        None => side_sibling(invoice, KIND_PDF),
    };
    open_folder(&invoice.company_id, &parent_of(&relative));
}

/// Whether a sibling file of another kind exists — a PDF someone dropped in
/// beside the XML, say.
pub fn has_sibling(invoice: &Invoice, kind: &str) -> bool {
    sibling(invoice, kind).is_some_and(|path| path.is_file())
}

/// Opens a sibling file of another kind, when it exists.
pub fn open_sibling(invoice: &Invoice, kind: &str) {
    if let Some(path) = sibling(invoice, kind) {
        open_path(&path);
    }
}

/// Writes a derived file — the HTML rendition today — in its own folder beside
/// the original: `…/08/xml/a.xml` → `…/08/html/a.html`. Derived files are never
/// indexed, because they can always be rebuilt from the detail.
pub fn write_derived(invoice: &Invoice, kind: &str, contents: &str) -> Option<String> {
    let relative = match &invoice.file_path {
        Some(path) => sibling_path(path, kind),
        None => invoice_file_path(
            &invoice.company_id,
            invoice.side,
            invoice.issued_on,
            &invoice.seller_tax_code,
            &invoice.symbol,
            &invoice.number,
            kind,
        ),
    };
    let path = root(&invoice.company_id).join(&relative);
    std::fs::create_dir_all(path.parent()?).ok()?;
    std::fs::write(&path, contents).ok()?;
    Some(relative)
}

/// The HTML rendition's path for this invoice, if one was written.
pub fn has_html(invoice: &Invoice) -> bool {
    has_sibling(invoice, KIND_HTML)
}

pub fn has_pdf(invoice: &Invoice) -> bool {
    has_sibling(invoice, KIND_PDF)
}

/// The seller's PDF, when one was dropped beside the invoice.
pub fn pdf_path(invoice: &Invoice) -> Option<PathBuf> {
    sibling(invoice, KIND_PDF)
}

/// Opens a file or folder with the platform's default handler.
pub fn open_path(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(path).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        open_windows(path);
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

/// Opens a folder that is not under the store root — where an export landed.
pub fn open_dir(path: &Path) {
    open_path(path);
}

/// Reveals a path that is not under the store root — an exported file, say.
pub fn reveal_path(path: &Path) {
    if !path.is_file() {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn();
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;
        // `Command::arg` quotes the whole argument when the path has a space,
        // turning `/select,C:\...` into `"/select,C:\..."`; Explorer then
        // cannot parse the switch and opens Documents instead. Pass the
        // Explorer command line raw, quoting only the path.
        let _ = std::process::Command::new("explorer.exe")
            .raw_arg(explorer_select_argument(path))
            .spawn();
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Some(parent) = path.parent() {
            open_path(parent);
        }
    }
}

#[cfg(target_os = "windows")]
fn open_windows(path: &Path) {
    let path = native_path(path);
    if path.is_dir() {
        let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
    } else {
        // ShellExecute through the built-in handler: no cmd.exe quoting to get
        // wrong on a path with spaces or Vietnamese characters.
        let _ = std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler"])
            .arg(path)
            .spawn();
    }
}

/// Store paths use `/`; Explorer.exe can misread mixed separators and fall back
/// to the user's Documents folder, so hand Windows a native-separator path.
#[cfg(target_os = "windows")]
fn native_path(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().replace('/', "\\"))
}

/// The `/select` command line Explorer expects: the switch and path stay one
/// token, with only the path quoted so spaces survive.
#[cfg(any(target_os = "windows", test))]
fn explorer_select_argument(path: &Path) -> String {
    format!("/select,\"{}\"", path.to_string_lossy().replace('/', "\\"))
}

fn sibling(invoice: &Invoice, kind: &str) -> Option<PathBuf> {
    let relative = match &invoice.file_path {
        Some(path) => sibling_path(path, kind),
        None => side_sibling(invoice, kind),
    };
    let path = root(&invoice.company_id).join(&relative);
    path.is_file().then_some(path)
}

/// With no original indexed yet, a sibling can still be there if the user put it
/// there: the sale/purchase book's month folder is the same for every invoice of
/// that month, and the file name carries the invoice's identity.
fn side_sibling(invoice: &Invoice, kind: &str) -> String {
    invoice_file_path(
        &invoice.company_id,
        invoice.side,
        invoice.issued_on,
        &invoice.seller_tax_code,
        &invoice.symbol,
        &invoice.number,
        kind,
    )
}

fn parent_of(relative: &str) -> String {
    match relative.rsplit_once('/') {
        Some((parent, _)) => parent.to_string(),
        None => relative.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{parent_of, sibling_path};
    use crate::domain::sibling_path as domain_sibling;

    #[test]
    fn a_sibling_keeps_the_month_and_changes_the_kind_folder() {
        let xml = "c1/purchase/2026/08/xml/2026-08-14_0106180909-C26TLV-783.xml";
        assert_eq!(
            sibling_path(xml, "html"),
            "c1/purchase/2026/08/html/2026-08-14_0106180909-C26TLV-783.html"
        );
        assert_eq!(sibling_path(xml, "html"), domain_sibling(xml, "html"));
    }

    #[test]
    fn a_file_knows_its_month_folder() {
        let xml = "c1/purchase/2026/08/xml/2026-08-14_0106180909-C26TLV-783.xml";
        assert_eq!(parent_of(xml), "c1/purchase/2026/08/xml");
    }

    #[test]
    fn windows_select_quotes_only_the_path() {
        assert_eq!(
            super::explorer_select_argument(std::path::Path::new(
                r"C:\Users\Nguyen Van A\Downloads\bao-cao.xlsx"
            )),
            r#"/select,"C:\Users\Nguyen Van A\Downloads\bao-cao.xlsx""#
        );
    }
}
