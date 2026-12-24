//! Where one invoice's files live. The XML is the record, the HTML is a
//! rendition of it, and a PDF — when one is dropped in or fetched later — sits
//! beside them. Each kind gets its own folder so a directory listing is
//! readable: `…/2026/08/pdf/` holds the PDFs of that month, nothing else.
//!
//! ```text
//! <root>/<company>/<book>/<yyyy>/<mm>/<kind>/<seller mst>-<symbol>-<number>.<kind>
//! ```
//!
//! The book is part of the path because the same invoice can be both sold and
//! bought; the four identity fields are the ones the portal needs to find the
//! invoice again, so two invoices never share a file.

use chrono::{Datelike, NaiveDate};

use super::{DateRange, InvoiceSide};

/// The kinds of file an invoice has, and the folder each one lives in.
pub const KIND_XML: &str = "xml";
pub const KIND_HTML: &str = "html";
pub const KIND_PDF: &str = "pdf";
/// Our own cache of the portal's detail JSON, not a document anyone reads.
pub const KIND_JSON: &str = "json";

/// Keeps a path component to characters every filesystem accepts. A symbol such
/// as `C25TAA/001` would otherwise create a directory.
pub fn part(value: &str) -> String {
    let cleaned: String = value
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "_".into()
    } else {
        cleaned
    }
}

/// One invoice's file of `kind`, relative to the store root.
#[allow(clippy::too_many_arguments)]
pub fn invoice_file_path(
    company_id: &str,
    side: InvoiceSide,
    issued_on: NaiveDate,
    seller_tax_code: &str,
    symbol: &str,
    number: &str,
    kind: &str,
) -> String {
    format!(
        "{}/{}/{:04}/{:02}/{kind}/{:04}-{:02}-{:02}_{}-{}-{}.{kind}",
        part(company_id),
        side.as_str().to_lowercase(),
        issued_on.year(),
        issued_on.month(),
        issued_on.year(),
        issued_on.month(),
        issued_on.day(),
        part(seller_tax_code),
        part(symbol),
        part(number),
    )
}

/// The folder one submitted declaration's files live in:
/// `<company>/chungtu/<yyyy>/<mm>/<ma ho so>`.
///
/// A declaration is a folder rather than one file: the portal answers with the
/// original XML, any notification XMLs and any attached documents, each with
/// its own name. Keeping them together makes "where are this filing's files?"
/// a single path, and opening the folder answers the rest.
pub fn document_folder(company_id: &str, submitted_on: NaiveDate, document_id: &str) -> String {
    format!(
        "{}/chungtu/{:04}/{:02}/{}",
        part(company_id),
        submitted_on.year(),
        submitted_on.month(),
        part(document_id)
    )
}

/// One file inside a declaration's folder. `name` may carry a sub-folder
/// (`thong_bao/TB1.xml`); every component is sanitized, so a name a portal or
/// an archive supplied can never escape the document's folder.
pub fn document_file_path(
    company_id: &str,
    submitted_on: NaiveDate,
    document_id: &str,
    name: &str,
) -> String {
    let safe: Vec<String> = name
        .split('/')
        .filter(|part_name| !part_name.is_empty() && *part_name != "." && *part_name != "..")
        .map(part)
        .collect();
    let name = if safe.is_empty() {
        "file".to_string()
    } else {
        safe.join("/")
    };
    format!(
        "{}/{name}",
        document_folder(company_id, submitted_on, document_id)
    )
}

/// The month folder one invoice's files live in.
pub fn invoice_folder(company_id: &str, side: InvoiceSide, issued_on: NaiveDate) -> String {
    format!(
        "{}/{}/{:04}/{:02}",
        part(company_id),
        side.as_str().to_lowercase(),
        issued_on.year(),
        issued_on.month(),
    )
}

/// The same invoice's folder for a whole range: the month when the range sits
/// inside one, otherwise the book's folder, which is where its months live.
pub fn range_folder(company_id: &str, side: InvoiceSide, range: DateRange) -> String {
    let month_start = |date: NaiveDate| date.with_day(1).unwrap_or(date);
    if month_start(range.from) == month_start(range.to) {
        invoice_folder(company_id, side, range.from)
    } else {
        format!("{}/{}", part(company_id), side.as_str().to_lowercase(),)
    }
}

/// The declarations folder for a whole range: the month when the range sits
/// inside one, otherwise the declarations root, which is where its months live.
pub fn document_range_folder(company_id: &str, range: DateRange) -> String {
    let month_start = |date: NaiveDate| date.with_day(1).unwrap_or(date);
    if month_start(range.from) == month_start(range.to) {
        format!(
            "{}/chungtu/{:04}/{:02}",
            part(company_id),
            range.from.year(),
            range.from.month()
        )
    } else {
        format!("{}/chungtu", part(company_id))
    }
}

/// Another kind of file for the same invoice: `…/08/xml/x.xml` → `…/08/pdf/x.pdf`.
///
/// A path from the older layout (`…/08/x.xml`, no kind folder) still resolves:
/// the kind folder is added beside the file rather than assuming one is there.
pub fn sibling_path(path: &str, kind: &str) -> String {
    let stem = path.rsplit('/').next().unwrap_or(path);
    let name = match stem.rsplit_once('.') {
        Some((name, _)) => name,
        None => stem,
    };
    let is_kind = |part: &str| [KIND_XML, KIND_HTML, KIND_PDF, KIND_JSON].contains(&part);
    match path.rsplit_once('/') {
        Some((parent, _)) => match parent.rsplit_once('/') {
            Some((head, last)) if is_kind(last) => format!("{head}/{kind}/{name}.{kind}"),
            _ => format!("{parent}/{kind}/{name}.{kind}"),
        },
        None => format!("{kind}/{name}.{kind}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        document_range_folder, invoice_file_path, invoice_folder, range_folder, sibling_path,
    };
    use crate::domain::{DateRange, InvoiceSide};
    use chrono::NaiveDate;

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 8, day).unwrap()
    }

    #[test]
    fn a_file_lands_under_its_book_month_and_kind() {
        assert_eq!(
            invoice_file_path(
                "c1",
                InvoiceSide::Purchase,
                date(14),
                "0106180909",
                "C26TLV/001",
                "783",
                "xml"
            ),
            "c1/purchase/2026/08/xml/2026-08-14_0106180909-C26TLV-001-783.xml"
        );
        assert_eq!(
            invoice_folder("c1", InvoiceSide::Sold, date(14)),
            "c1/sold/2026/08"
        );
    }

    #[test]
    fn a_sibling_swaps_only_the_kind_folder_and_extension() {
        let xml = "c1/purchase/2026/08/xml/2026-08-14_0106180909-C26TLV-783.xml";
        assert_eq!(
            sibling_path(xml, "pdf"),
            "c1/purchase/2026/08/pdf/2026-08-14_0106180909-C26TLV-783.pdf"
        );
        assert_eq!(
            sibling_path(xml, "html"),
            "c1/purchase/2026/08/html/2026-08-14_0106180909-C26TLV-783.html"
        );

        // A file from the older layout, with no kind folder, is still found.
        let legacy = "c1/purchase/2026/08/2026-08-14_0106180909-C26TLV-783.xml";
        assert_eq!(
            sibling_path(legacy, "html"),
            "c1/purchase/2026/08/html/2026-08-14_0106180909-C26TLV-783.html"
        );
    }

    #[test]
    fn a_declaration_keeps_its_files_together_and_inside_its_folder() {
        use super::{document_file_path, document_folder};
        assert_eq!(
            document_folder("c1", date(14), "000.501.18.G12-260330-25031100598441"),
            "c1/chungtu/2026/08/000.501.18.G12-260330-25031100598441"
        );
        assert_eq!(
            document_file_path("c1", date(14), "hs 1/2", "thong_bao/TB1.xml"),
            "c1/chungtu/2026/08/hs-1-2/thong_bao/TB1.xml"
        );
        // A name an archive supplied cannot walk out of the folder.
        assert_eq!(
            document_file_path("c1", date(14), "hs1", "../../etc/passwd"),
            "c1/chungtu/2026/08/hs1/etc/passwd"
        );
        assert_eq!(
            document_file_path("c1", date(14), "hs1", ""),
            "c1/chungtu/2026/08/hs1/file"
        );
    }

    #[test]
    fn a_range_opens_the_month_or_the_whole_book() {
        let month = DateRange::new(date(1), date(28));
        assert_eq!(
            range_folder("c1", InvoiceSide::Sold, month),
            "c1/sold/2026/08"
        );
        let quarter = DateRange::new(date(1), NaiveDate::from_ymd_opt(2026, 10, 31).unwrap());
        assert_eq!(range_folder("c1", InvoiceSide::Sold, quarter), "c1/sold");
    }

    #[test]
    fn a_document_range_opens_its_month_or_the_declarations_root() {
        let month = DateRange::new(date(1), date(31));
        assert_eq!(document_range_folder("c1", month), "c1/chungtu/2026/08");
        let quarter = DateRange::new(date(1), NaiveDate::from_ymd_opt(2026, 10, 31).unwrap());
        assert_eq!(document_range_folder("c1", quarter), "c1/chungtu");
    }
}
