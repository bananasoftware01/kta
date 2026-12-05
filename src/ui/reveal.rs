//! Handing an invoice file, or the folder that holds it, to the OS. The app
//! never renders XML or PDF itself: Finder and the default app already do that,
//! and the file is the record, so opening it is the whole feature.
//!
//! shortcut: macOS `open`; add `xdg-open` when a Linux build ships.

use std::path::PathBuf;

use crate::domain::{
    Invoice, KIND_HTML, KIND_PDF, invoice_file_path, invoice_folder, sibling_path,
};

/// The file store root: the folder the user picked, or the default beside the
/// database (`infrastructure::FileStore` owns that choice). The panel is handed
/// rows, not the store, so the root is resolved here and read fresh each call,
/// which is what makes a folder change take effect without a restart.
pub fn root() -> Option<PathBuf> {
    let default = dirs::data_dir()?.join("kta").join("files");
    Some(crate::infrastructure::FileStore::configured_root().unwrap_or(default))
}

/// Opens the file with the default app.
pub fn open(relative: &str) {
    let Some(path) = absolute(relative) else {
        return;
    };
    if !path.is_file() {
        return;
    }
    let _ = std::process::Command::new("open").arg(path).spawn();
}

/// Shows it in Finder with the file selected.
pub fn reveal(relative: &str) {
    let Some(path) = absolute(relative) else {
        return;
    };
    if !path.is_file() {
        return;
    }
    let _ = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn();
}

/// Opens a folder in Finder — the month a tab shows, or the folder one file
/// lives in. A missing folder is created first, so "where do the files go?"
/// answers itself even before the first download.
pub fn open_folder(relative: &str) {
    let Some(path) = absolute(relative) else {
        return;
    };
    let _ = std::fs::create_dir_all(&path);
    let _ = std::process::Command::new("open").arg(path).spawn();
}

/// Opens the folder that holds one invoice's files.
pub fn open_invoice_folder(invoice: &Invoice) {
    let folder = match &invoice.file_path {
        Some(path) => parent_of(path),
        None => invoice_folder(&invoice.company_id, invoice.side, invoice.issued_on),
    };
    open_folder(&folder);
}

/// Opens — creating it first — the `pdf/` folder this invoice's PDF belongs in,
/// so a PDF the user saved (or printed from the HTML rendition) has a place to
/// go that the app already looks in.
pub fn open_pdf_folder(invoice: &Invoice) {
    let relative = match &invoice.file_path {
        Some(path) => sibling_path(path, KIND_PDF),
        None => side_sibling(invoice, KIND_PDF),
    };
    open_folder(&parent_of(&relative));
}

/// Whether a sibling file of another kind exists — a PDF someone dropped in
/// beside the XML, say.
pub fn has_sibling(invoice: &Invoice, kind: &str) -> bool {
    sibling(invoice, kind).is_some_and(|path| path.is_file())
}

/// Opens a sibling file of another kind, when it exists.
pub fn open_sibling(invoice: &Invoice, kind: &str) {
    if let Some(path) = sibling(invoice, kind) {
        let _ = std::process::Command::new("open").arg(path).spawn();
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
    let path = absolute(&relative)?;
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

/// Reveals a path that is not under the store root — an exported file, say.
pub fn reveal_path(path: &std::path::Path) {
    if !path.is_file() {
        return;
    }
    let _ = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn();
}

fn sibling(invoice: &Invoice, kind: &str) -> Option<PathBuf> {
    let relative = match &invoice.file_path {
        Some(path) => sibling_path(path, kind),
        None => side_sibling(invoice, kind),
    };
    let path = absolute(&relative)?;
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

fn absolute(relative: &str) -> Option<PathBuf> {
    root().map(|root| root.join(relative))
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
}
