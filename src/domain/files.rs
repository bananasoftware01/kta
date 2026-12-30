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

use super::{Company, DateRange, InvoiceSide};

/// The kinds of file an invoice has, and the folder each one lives in.
pub const KIND_XML: &str = "xml";
pub const KIND_HTML: &str = "html";
pub const KIND_PDF: &str = "pdf";
/// Batch export kind for the official tax-invoice rendition rendered as PDF.
pub const EXPORT_TAX_PDF: &str = "pdf-thue";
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

/// Legal-form wording dropped from the start of an exported company prefix,
/// longest first (the old app's `LEGAL_FORM_PREFIXES`).
const LEGAL_FORM_PREFIXES: [&str; 27] = [
    "cong_ty_tnhh_mtv",
    "cong_ty_co_phan",
    "cong_ty_hop_danh",
    "cong_ty_tnhh",
    "cong_ty_mtv",
    "cong_ty_cp",
    "cong_ty",
    "cty_tnhh",
    "cty_co_phan",
    "cty_cp",
    "cty_mtv",
    "cty",
    "tnhh_mtv",
    "tnhh",
    "co_phan",
    "doanh_nghiep_tu_nhan",
    "doanh_nghiep",
    "tong_cong_ty",
    "to_hop_tac_xa",
    "hop_tac_xa",
    "ho_kinh_doanh",
    "tap_doan",
    "chi_nhanh",
    "dntn",
    "hkd",
    "cp",
    "mtv",
];

/// The old app's `getCompanyFilePrefix`: readable ASCII company name without
/// legal-form wording, falling back to the base tax code in the login.
pub fn company_file_prefix(company: &Company) -> String {
    let slug = company_slug(&company.name);
    if !slug.is_empty() {
        return truncate_middle(&slug, 40);
    }
    let username = extract_base_tax_code(&company.settings.invoices.account.username);
    let tax_code: String = username
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if tax_code.is_empty() {
        "tai-hoa-don".into()
    } else {
        tax_code
    }
}

/// The old app's standalone Excel file name:
/// `<company>_<muaVao|banRa>_<dd-MM-yyyy>_<dd-MM-yyyy>.xlsx`.
pub fn excel_file_name(company: &Company, side: InvoiceSide, range: DateRange) -> String {
    let kind = match side {
        InvoiceSide::Purchase => "muaVao",
        InvoiceSide::Sold => "banRa",
    };
    format!(
        "{}_{}_{}_{}.xlsx",
        company_file_prefix(company),
        kind,
        range.from.format("%d-%m-%Y"),
        range.to.format("%d-%m-%Y"),
    )
}

fn company_slug(name: &str) -> String {
    let mut folded = String::new();
    for ch in name.trim().chars() {
        // A decomposed Vietnamese name carries combining marks; drop them so
        // the letter underneath survives.
        if ('\u{0300}'..='\u{036f}').contains(&ch) {
            continue;
        }
        let lower = ch.to_lowercase().next().unwrap_or(ch);
        let folded_char = match lower {
            'à' | 'á' | 'ạ' | 'ả' | 'ã' | 'â' | 'ầ' | 'ấ' | 'ậ' | 'ẩ' | 'ẫ' | 'ă' | 'ằ' | 'ắ'
            | 'ặ' | 'ẳ' | 'ẵ' => 'a',
            'è' | 'é' | 'ẹ' | 'ẻ' | 'ẽ' | 'ê' | 'ề' | 'ế' | 'ệ' | 'ể' | 'ễ' => 'e',
            'ì' | 'í' | 'ị' | 'ỉ' | 'ĩ' => 'i',
            'ò' | 'ó' | 'ọ' | 'ỏ' | 'õ' | 'ô' | 'ồ' | 'ố' | 'ộ' | 'ổ' | 'ỗ' | 'ơ' | 'ờ' | 'ớ'
            | 'ợ' | 'ở' | 'ỡ' => 'o',
            'ù' | 'ú' | 'ụ' | 'ủ' | 'ũ' | 'ư' | 'ừ' | 'ứ' | 'ự' | 'ử' | 'ữ' => 'u',
            'ỳ' | 'ý' | 'ỵ' | 'ỷ' | 'ỹ' => 'y',
            'đ' => 'd',
            other => other,
        };
        if !folded_char.is_ascii_alphanumeric() {
            folded.push('_');
        } else if ch.is_uppercase() {
            folded.push(folded_char.to_ascii_uppercase());
        } else {
            folded.push(folded_char);
        }
    }
    let collapsed = collapse_underscores(&folded);
    let trimmed = collapsed.trim_matches('_').to_string();
    strip_legal_form_prefix(&trimmed)
}

fn strip_legal_form_prefix(slug: &str) -> String {
    let mut out = slug.to_string();
    for _ in 0..4 {
        let lower = out.to_lowercase();
        let hit = LEGAL_FORM_PREFIXES.iter().find(|prefix| {
            lower.starts_with(&format!("{prefix}_")) && out.len() > prefix.len() + 1
        });
        let Some(prefix) = hit else { break };
        out = out[prefix.len() + 1..].to_string();
    }
    out
}

fn collapse_underscores(value: &str) -> String {
    let mut out = String::new();
    let mut previous = false;
    for ch in value.chars() {
        if ch == '_' {
            if !previous {
                out.push('_');
            }
            previous = true;
        } else {
            out.push(ch);
            previous = false;
        }
    }
    out
}

fn truncate_middle(value: &str, max_length: usize) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= max_length {
        return value.to_string();
    }
    let available = max_length - 1;
    let head_length = available.div_ceil(2);
    let tail_length = available / 2;
    let head: String = chars[..head_length].iter().collect();
    let tail: String = chars[chars.len() - tail_length..].iter().collect();
    let joined = collapse_underscores(&format!("{head}_{tail}"));
    joined.trim_matches('_').to_string()
}

/// The old app's `extractBaseTaxCode`: strips employee sub-account suffixes
/// while keeping real branch codes such as `0101234567-001`.
fn extract_base_tax_code(raw: &str) -> String {
    let trimmed = raw.trim();
    let is_digits = |value: &str, len: usize| {
        value.len() == len && value.chars().all(|c| c.is_ascii_digit())
    };
    let is_alnum = |value: &str| !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric());
    if let Some((head, rest)) = trimmed.split_once('-')
        && is_digits(head, 10)
        && let Some((branch, tail)) = rest.split_once('-')
        && is_digits(branch, 3)
        && is_alnum(tail)
    {
        return format!("{head}-{branch}");
    }
    if let Some((head, rest)) = trimmed.split_once('-')
        && is_digits(head, 10)
        && rest.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && is_alnum(rest)
    {
        return head.to_string();
    }
    if let Some((head, rest)) = trimmed.split_once('-')
        && is_digits(head, 12)
        && is_alnum(rest)
    {
        return head.to_string();
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::{
        company_file_prefix, document_range_folder, excel_file_name, invoice_file_path,
        invoice_folder, range_folder, sibling_path,
    };
    use crate::domain::{Company, DateRange, InvoiceSide};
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
    #[test]
    fn excel_file_name_follows_the_old_projects_rule() {
        let mut company = Company::new("c1", "Công ty ABC");
        company.settings.invoices.account.username = "2803238388-U001".into();
        let range = DateRange::new(
            chrono::NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
            chrono::NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
        );
        assert_eq!(
            excel_file_name(&company, InvoiceSide::Purchase, range),
            "ABC_muaVao_01-01-2025_31-12-2025.xlsx"
        );
        assert_eq!(
            excel_file_name(&company, InvoiceSide::Sold, range),
            "ABC_banRa_01-01-2025_31-12-2025.xlsx"
        );
        company.name = "CÔNG TY TNHH Đầu Tư (Việt Nam)".into();
        assert_eq!(company_file_prefix(&company), "Dau_Tu_Viet_Nam");
        company.name = "Hộ kinh doanh Nguyễn Văn A".into();
        assert_eq!(company_file_prefix(&company), "Nguyen_Van_A");
        company.name = "CÔNG TY TNHH".into();
        assert_eq!(company_file_prefix(&company), "TNHH");
        company.name.clear();
        assert_eq!(company_file_prefix(&company), "2803238388");
        company.settings.invoices.account.username.clear();
        assert_eq!(company_file_prefix(&company), "tai-hoa-don");
    }

    #[test]
    fn long_company_prefixes_are_truncated_in_the_middle() {
        let mut company = Company::new(
            "c1",
            "CÔNG TY TNHH Thương Mại Dịch Vụ Xuất Nhập Khẩu Rất Dài Và Nhiều Ký Tự Cuối",
        );
        let prefix = company_file_prefix(&company);
        assert!(prefix.chars().count() <= 40, "{prefix}");
        assert!(prefix.starts_with("Thuong_Mai_Dich_Vu"), "{prefix}");
        assert!(prefix.ends_with("_Tu_Cuoi"), "{prefix}");
        assert!(!prefix.contains("__") && !prefix.ends_with('_'), "{prefix}");
        company.name = "Công ty TNHH".into();
        assert_eq!(company_file_prefix(&company), "TNHH");
    }

}
