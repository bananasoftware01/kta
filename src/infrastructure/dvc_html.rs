//! The HTML the Cổng DVC / Thuế điện tử pages answer with, read without a DOM.
//!
//! The portal returns server-rendered HTML partials (search tables, detail
//! pages with readonly inputs, notification links). The browser extension used
//! `DOMParser` for this; here a small tolerant tag scanner extracts the same
//! facts, and every parser is a pure function tested on real portal markup.

use base64::Engine as _;
use chrono::NaiveDate;
use serde_json::Value;

use crate::application::{RepositoryError, RepositoryResult};
use crate::domain::DocumentSource;

/// One opening tag with its attributes and inner HTML.
#[derive(Clone, Debug)]
pub(crate) struct Element {
    pub attrs: Vec<(String, String)>,
    pub inner: String,
    /// Byte offset of `<` in the cleaned document, for looking back at a title.
    pub start: usize,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn class_tokens(&self) -> impl Iterator<Item = &str> {
        self.attr("class")
            .unwrap_or("")
            .split_whitespace()
            .filter(|token| !token.is_empty())
    }

    pub fn has_class(&self, token: &str) -> bool {
        self.class_tokens().any(|class| class == token)
    }

    pub fn text(&self) -> String {
        strip_tags(&self.inner)
    }
}

/// Remove HTML comments: the portal's templates keep entire inactive rows and
/// buttons commented out, and a scanner would otherwise read them.
pub(crate) fn strip_comments(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        match after.find("-->") {
            Some(end) => rest = &after[end + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn find_ci(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    let hay = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || from > hay.len() || hay.len() - from < needle.len() {
        return None;
    }
    (from..=hay.len() - needle.len()).find(|&index| {
        hay[index..index + needle.len()]
            .iter()
            .zip(needle)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
    })
}

fn is_tag_boundary(byte: Option<&u8>) -> bool {
    matches!(byte, Some(b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/'))
}

fn is_void_tag(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

/// `(lowercase name, attributes, self-closing, bytes consumed)`.
type ParsedTag = (String, Vec<(String, String)>, bool, usize);

/// Parses an opening tag starting right after `<`.
fn parse_open_tag(s: &str) -> Option<ParsedTag> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' && bytes[i] != b'/'
    {
        i += 1;
    }
    if i == 0 {
        return None;
    }
    let name = s[..i].to_ascii_lowercase();
    let mut attrs = Vec::new();
    let mut self_closing = false;
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        if bytes[i] == b'>' {
            i += 1;
            break;
        }
        if bytes[i] == b'/' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'>' {
                self_closing = true;
                i += 2;
                break;
            }
            i += 1;
            continue;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let attr_name = s[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() {
                let quote = bytes[i];
                if quote == b'"' || quote == b'\'' {
                    i += 1;
                    let value_start = i;
                    while i < bytes.len() && bytes[i] != quote {
                        i += 1;
                    }
                    value = decode_entities(&s[value_start..i]);
                    if i < bytes.len() {
                        i += 1;
                    }
                } else {
                    let value_start = i;
                    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                        i += 1;
                    }
                    value = decode_entities(&s[value_start..i]);
                }
            }
        }
        if !attr_name.is_empty() {
            attrs.push((attr_name, value));
        }
    }
    Some((name, attrs, self_closing, i))
}

fn find_open_tag(html: &str, tag: &str, from: usize) -> Option<usize> {
    let needle = format!("<{tag}");
    let mut cursor = from;
    while let Some(index) = find_ci(html, &needle, cursor) {
        let after = index + needle.len();
        if is_tag_boundary(html.as_bytes().get(after)) {
            return Some(index);
        }
        cursor = after;
    }
    None
}

fn find_close_tag(html: &str, tag: &str, from: usize) -> Option<usize> {
    let needle = format!("</{tag}");
    let mut cursor = from;
    while let Some(index) = find_ci(html, &needle, cursor) {
        let after = index + needle.len();
        if is_tag_boundary(html.as_bytes().get(after)) {
            return Some(index);
        }
        cursor = after;
    }
    None
}

/// Every `<tag>` element of the document, in order, with nested same-name tags
/// matched by depth. Comments are ignored.
pub(crate) fn find_elements(html: &str, tag: &str) -> Vec<Element> {
    let clean = strip_comments(html);
    find_elements_clean(&clean, tag)
}

fn find_elements_clean(html: &str, tag: &str) -> Vec<Element> {
    let lower = tag.to_ascii_lowercase();
    let mut elements = Vec::new();
    let mut cursor = 0;
    while let Some(start) = find_open_tag(html, &lower, cursor) {
        let Some((name, attrs, self_closing, open_len)) = parse_open_tag(&html[start + 1..]) else {
            cursor = start + 1;
            continue;
        };
        let open_end = start + 1 + open_len;
        if self_closing || is_void_tag(&name) {
            elements.push(Element {
                attrs,
                inner: String::new(),
                start,
            });
            cursor = open_end;
            continue;
        }
        let mut depth = 1usize;
        let mut scan = open_end;
        let mut content_end = html.len();
        let mut next_cursor = html.len();
        while depth > 0 {
            let next_open = find_open_tag(html, &name, scan);
            let next_close = find_close_tag(html, &name, scan);
            match (next_open, next_close) {
                (Some(open), Some(close)) if open < close => {
                    depth += 1;
                    scan = open + 1 + name.len();
                }
                (_, Some(close)) => {
                    depth -= 1;
                    let after_name = close + 2 + name.len();
                    let tag_end = html[after_name..]
                        .find('>')
                        .map(|offset| after_name + offset + 1)
                        .unwrap_or(html.len());
                    if depth == 0 {
                        content_end = close;
                        next_cursor = tag_end;
                        break;
                    }
                    scan = tag_end;
                }
                (Some(open), None) => {
                    depth += 1;
                    scan = open + 1 + name.len();
                }
                (None, None) => break,
            }
        }
        elements.push(Element {
            attrs,
            inner: html[open_end..content_end.min(html.len())].to_string(),
            start,
        });
        cursor = next_cursor.max(start + 1).min(html.len());
    }
    elements
}

/// Like [`find_elements_clean`], but visits elements nested inside other
/// elements too. Detail pages wrap their summary rows in layout containers, so
/// the outermost-div-only scan would skip every row.
fn find_nested_elements(html: &str, tag: &str) -> Vec<Element> {
    let lower = tag.to_ascii_lowercase();
    let mut elements = Vec::new();
    let mut cursor = 0;
    while let Some(start) = find_open_tag(html, &lower, cursor) {
        let Some((name, attrs, self_closing, open_len)) = parse_open_tag(&html[start + 1..]) else {
            cursor = start + 1;
            continue;
        };
        let open_end = start + 1 + open_len;
        cursor = open_end;
        if self_closing || is_void_tag(&name) {
            elements.push(Element {
                attrs,
                inner: String::new(),
                start,
            });
            continue;
        }
        let mut depth = 1usize;
        let mut scan = open_end;
        let mut content_end = html.len();
        while depth > 0 {
            let next_open = find_open_tag(html, &name, scan);
            let next_close = find_close_tag(html, &name, scan);
            match (next_open, next_close) {
                (Some(open), Some(close)) if open < close => {
                    depth += 1;
                    scan = open + 1 + name.len();
                }
                (_, Some(close)) => {
                    depth -= 1;
                    let after_name = close + 2 + name.len();
                    let tag_end = html[after_name..]
                        .find('>')
                        .map(|offset| after_name + offset + 1)
                        .unwrap_or(html.len());
                    if depth == 0 {
                        content_end = close;
                        break;
                    }
                    scan = tag_end;
                }
                (Some(open), None) => {
                    depth += 1;
                    scan = open + 1 + name.len();
                }
                (None, None) => break,
            }
        }
        elements.push(Element {
            attrs,
            inner: html[open_end..content_end.min(html.len())].to_string(),
            start,
        });
    }
    elements
}

/// Visible text of an HTML fragment: tags become spaces, entities are decoded
/// and whitespace is collapsed.
pub(crate) fn strip_tags(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                text.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    let decoded = decode_entities(&text);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Named and numeric HTML entities the portal's pages carry.
pub(crate) fn decode_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'&' {
            let ch = input[i..].chars().next().unwrap_or('\u{fffd}');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let Some(semi_offset) = input[i + 1..].find(';') else {
            out.push('&');
            i += 1;
            continue;
        };
        let entity = &input[i + 1..i + 1 + semi_offset];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => {
                entity[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
            i += 1 + semi_offset + 1;
        } else {
            out.push('&');
            i += 1;
        }
    }
    out
}

/// All values of one attribute in a fragment, without building the element
/// tree: used for `data-ma-ho-so` / `data-loai` lookups inside a table row.
fn attribute_values(html: &str, attr: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut cursor = 0;
    while let Some(index) = find_ci(html, attr, cursor) {
        let before = if index == 0 {
            None
        } else {
            html.as_bytes().get(index - 1).copied()
        };
        let valid_boundary = matches!(
            before,
            None | Some(b' ' | b'\t' | b'\r' | b'\n' | b'"' | b'\'' | b'<')
        );
        let after = index + attr.len();
        let next = html.as_bytes().get(after).copied();
        cursor = after;
        if !valid_boundary || !matches!(next, Some(b'=') | Some(b' ' | b'\t' | b'\r' | b'\n')) {
            continue;
        }
        let mut probe = after;
        let bytes = html.as_bytes();
        while probe < bytes.len() && bytes[probe].is_ascii_whitespace() {
            probe += 1;
        }
        if probe >= bytes.len() || bytes[probe] != b'=' {
            continue;
        }
        probe += 1;
        while probe < bytes.len() && bytes[probe].is_ascii_whitespace() {
            probe += 1;
        }
        if probe >= bytes.len() {
            break;
        }
        let value = if bytes[probe] == b'"' || bytes[probe] == b'\'' {
            let quote = bytes[probe];
            probe += 1;
            let start = probe;
            while probe < bytes.len() && bytes[probe] != quote {
                probe += 1;
            }
            &html[start..probe]
        } else {
            let start = probe;
            while probe < bytes.len() && !bytes[probe].is_ascii_whitespace() && bytes[probe] != b'>'
            {
                probe += 1;
            }
            &html[start..probe]
        };
        values.push(decode_entities(value));
    }
    values
}

/// One declaration row parsed from either search table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeclarationRow {
    pub id: String,
    pub source: DocumentSource,
    pub title: String,
    pub ten_tthc: String,
    pub ky_tinh_thue: String,
    pub loai_to_khai: String,
    pub lan_nop: String,
    pub lan_bo_sung: String,
    pub submitted_on: NaiveDate,
    pub submitted_at: String,
    pub status: String,
}

/// What one search response holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ParsedSearch {
    pub rows: Vec<DeclarationRow>,
    pub total_records: Option<usize>,
    pub total_pages: usize,
}

const CAPTCHA_ERRORS: [&str; 10] = [
    "mã xác nhận không đúng",
    "mã xác nhận không chính xác",
    "mã captcha không đúng",
    "mã captcha không chính xác",
    "captcha không đúng",
    "captcha không chính xác",
    "mã xác nhận sai",
    "sai mã xác nhận",
    "sai mã captcha",
    "captcha invalid",
];

pub(crate) fn is_captcha_error(text: &str) -> bool {
    let lower = text.to_lowercase();
    CAPTCHA_ERRORS.iter().any(|needle| lower.contains(needle))
}

/// Reads one search page. `default_source` is which portal endpoint answered
/// (Cổng DVC's own table or its Thuế điện tử bridge); a row's own `data-loai`
/// still wins when present.
pub(crate) fn parse_search(
    html: &str,
    default_source: DocumentSource,
) -> Result<ParsedSearch, String> {
    if is_captcha_error(html) {
        return Err("Mã xác nhận (Captcha) không chính xác. Vui lòng thử lại.".into());
    }
    let clean = strip_comments(html);
    let text = strip_tags(&clean);
    if let Some(error) = red_error(&clean) {
        return Err(error);
    }
    if let Some(alert) = alert_error(&clean) {
        return Err(alert);
    }
    let total_records = total_records(&text);
    let total_pages = total_pages(&clean).max(if total_records.is_some() { 1 } else { 0 });
    let tables = find_elements_clean(&clean, "table");
    // The portal draws no <table> when it found nothing: it says "Tổng số bản
    // ghi: 0" / "Không có dữ liệu" inside the container. That is a real empty
    // answer, not an outage; only a container with no such statement is.
    let explicitly_empty =
        total_records == Some(0) || text.to_lowercase().contains("không có dữ liệu");
    if tables.is_empty()
        && !explicitly_empty
        && (clean.to_lowercase().contains("table-container")
            || clean.to_lowercase().contains("bangketquatracuu_tdt"))
    {
        return Err(
            "Máy chủ trả về kết quả rỗng (chưa tải được bảng hồ sơ). Cần tra cứu lại.".into(),
        );
    }
    let mut best: Option<Vec<DeclarationRow>> = None;
    for table in &tables {
        let rows = parse_table(table, default_source);
        if best
            .as_ref()
            .is_none_or(|current| rows.len() > current.len())
        {
            best = Some(rows);
        }
    }
    Ok(ParsedSearch {
        rows: best.unwrap_or_default(),
        total_records,
        total_pages: total_pages.max(1),
    })
}

fn red_error(clean: &str) -> Option<String> {
    for p in find_elements(clean, "p") {
        let style = p.attr("style").unwrap_or("").to_lowercase();
        if style.replace(' ', "").contains("color:red") {
            let text = p.text();
            if !text.is_empty() {
                return Some(format!("Thuế điện tử: {text}"));
            }
        }
    }
    None
}

fn alert_error(clean: &str) -> Option<String> {
    for tag in ["div", "span"] {
        for element in find_elements_clean(clean, tag) {
            if element.has_class("alert-danger")
                || element.has_class("alert")
                || element.has_class("invalid-feedback")
            {
                let text = element.text();
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
    }
    None
}

fn total_records(text: &str) -> Option<usize> {
    let lower = text.to_lowercase();
    let needle = "tổng số bản ghi";
    let start = lower.find(needle)?;
    let rest = &lower[start + needle.len()..];
    let digits: String = rest
        .chars()
        .skip_while(|ch| !ch.is_ascii_digit())
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

fn total_pages(clean: &str) -> usize {
    for input in find_elements_clean(clean, "input") {
        let id = input.attr("id").unwrap_or("");
        if (id == "goToPage_tdt" || id == "gotoPageInput")
            && let Some(max) = input
                .attr("max")
                .and_then(|v| v.trim().parse::<usize>().ok())
            && max >= 1
        {
            return max;
        }
    }
    let text = strip_tags(clean);
    let lower = text.to_lowercase();
    let mut cursor = 0;
    while let Some(index) = lower[cursor..].find("trang") {
        let rest = &lower[cursor + index + "trang".len()..];
        let compact: String = rest.chars().filter(|ch| !ch.is_whitespace()).collect();
        let compact = compact.trim_start_matches([':', ' ']);
        if let Some((_, after)) = compact.split_once('/') {
            let digits: String = after.chars().take_while(|ch| ch.is_ascii_digit()).collect();
            if let Ok(pages) = digits.parse::<usize>()
                && pages >= 1
            {
                return pages;
            }
        }
        cursor += index + "trang".len();
    }
    1
}

#[derive(Clone, Copy, Debug, Default)]
struct Columns {
    ma_ho_so: Option<usize>,
    ten_tthc: Option<usize>,
    to_khai: Option<usize>,
    ky_tinh_thue: Option<usize>,
    loai_to_khai: Option<usize>,
    lan_nop: Option<usize>,
    lan_bo_sung: Option<usize>,
    ngay_nop: Option<usize>,
    trang_thai: Option<usize>,
}

impl Columns {
    fn from_headers(headers: &[String]) -> (Self, bool) {
        let mut cols = Self::default();
        let mut mapped_any = false;
        for (index, header) in headers.iter().enumerate() {
            let h = header.to_lowercase();
            let slot = if h.contains("mã hồ sơ") || h.contains("mã giao dịch") {
                Some(&mut cols.ma_ho_so)
            } else if h.contains("tthc") || h.contains("thủ tục") {
                Some(&mut cols.ten_tthc)
            } else if h.contains("kỳ tính thuế") || h.contains("kỳ kê khai") {
                Some(&mut cols.ky_tinh_thue)
            } else if h.contains("loại tờ khai") {
                Some(&mut cols.loai_to_khai)
            } else if h.contains("bổ sung") {
                Some(&mut cols.lan_bo_sung)
            } else if h.contains("lần nộp") || h.contains("file số") {
                Some(&mut cols.lan_nop)
            } else if h == "tờ khai"
                || (h.contains("tờ khai")
                    && !h.contains("loại")
                    && !h.contains("lần nộp")
                    && !h.contains("file số"))
            {
                Some(&mut cols.to_khai)
            } else if h.contains("ngày nộp") {
                Some(&mut cols.ngay_nop)
            } else if h.contains("trạng thái") || h.contains("tiến trình") {
                Some(&mut cols.trang_thai)
            } else {
                None
            };
            if let Some(slot) = slot {
                *slot = Some(index);
                mapped_any = true;
            }
        }
        (cols, mapped_any)
    }

    fn fallback(source: DocumentSource) -> Self {
        match source {
            DocumentSource::DichVuCong => Self {
                ma_ho_so: Some(2),
                ten_tthc: Some(3),
                to_khai: Some(4),
                ky_tinh_thue: Some(5),
                loai_to_khai: Some(6),
                lan_nop: Some(8),
                lan_bo_sung: Some(7),
                ngay_nop: Some(10),
                trang_thai: Some(11),
            },
            DocumentSource::ThueDienTu => Self {
                ma_ho_so: Some(1),
                ten_tthc: None,
                to_khai: Some(2),
                ky_tinh_thue: Some(3),
                loai_to_khai: Some(4),
                lan_nop: Some(5),
                lan_bo_sung: Some(6),
                ngay_nop: Some(7),
                trang_thai: Some(9),
            },
        }
    }
}

fn parse_table(table: &Element, default_source: DocumentSource) -> Vec<DeclarationRow> {
    let tbody = find_elements_clean(&table.inner, "tbody")
        .into_iter()
        .next();
    let header_row = find_elements_clean(&table.inner, "thead")
        .into_iter()
        .next()
        .and_then(|head| find_elements_clean(&head.inner, "tr").into_iter().next())
        .or_else(|| {
            find_elements_clean(&table.inner, "tr")
                .into_iter()
                .find(|tr| !find_elements_clean(&tr.inner, "th").is_empty())
        });
    let headers: Vec<String> = header_row
        .as_ref()
        .map(|row| {
            let mut headers = Vec::new();
            for tag in ["th", "td"] {
                for cell in find_elements_clean(&row.inner, tag) {
                    headers.push(cell.text());
                }
            }
            headers
        })
        .unwrap_or_default();
    let (mut cols, mapped) = Columns::from_headers(&headers);
    if !mapped {
        cols = Columns::fallback(default_source);
    }
    let rows = match tbody {
        Some(body) => find_elements_clean(&body.inner, "tr"),
        None => find_elements_clean(&table.inner, "tr")
            .into_iter()
            .filter(|tr| {
                header_row
                    .as_ref()
                    .is_none_or(|head| head.start != tr.start)
            })
            .collect(),
    };
    let mut parsed = Vec::new();
    for tr in rows {
        let cells: Vec<String> = find_elements_clean(&tr.inner, "td")
            .into_iter()
            .map(|cell| cell.text())
            .collect();
        if cells.len() < 2 {
            continue;
        }
        let get = |col: Option<usize>| -> String {
            col.and_then(|index| cells.get(index))
                .cloned()
                .unwrap_or_default()
        };
        let attr_ids = attribute_values(&tr.inner, "data-ma-ho-so");
        let mut id = attr_ids
            .iter()
            .find(|value| !value.trim().is_empty())
            .cloned()
            .unwrap_or_default();
        if id.is_empty() {
            id = get(cols.ma_ho_so);
        }
        let id = id.trim().to_string();
        if id.is_empty() {
            continue;
        }
        let source = attribute_values(&tr.inner, "data-loai")
            .into_iter()
            .find_map(|value| DocumentSource::parse(&value))
            .unwrap_or(default_source);
        let raw_date = get(cols.ngay_nop);
        let Some(submitted_on) = find_date(&raw_date) else {
            continue;
        };
        let submitted_at = if raw_date.trim().is_empty() {
            submitted_on.format("%d/%m/%Y").to_string()
        } else {
            raw_date.trim().to_string()
        };
        let title = get(cols.to_khai);
        let ten_tthc = get(cols.ten_tthc);
        parsed.push(DeclarationRow {
            id,
            source,
            title,
            ten_tthc,
            ky_tinh_thue: get(cols.ky_tinh_thue),
            loai_to_khai: get(cols.loai_to_khai),
            lan_nop: get(cols.lan_nop),
            lan_bo_sung: get(cols.lan_bo_sung),
            submitted_on,
            submitted_at,
            status: get(cols.trang_thai),
        });
    }
    parsed
}

/// The first `dd/mm/yyyy` (or `yyyy-mm-dd`) date in a portal string, which may
/// also carry a time before or after it.
pub(crate) fn find_date(text: &str) -> Option<NaiveDate> {
    let bytes = text.as_bytes();
    let read_digits = |start: usize, max: usize| -> Option<(u32, usize)> {
        let mut end = start;
        while end < bytes.len() && end - start < max && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end == start {
            return None;
        }
        text[start..end].parse().ok().map(|value| (value, end))
    };
    for start in 0..bytes.len() {
        if !bytes[start].is_ascii_digit() {
            continue;
        }
        if start > 0 && bytes[start - 1].is_ascii_digit() {
            continue;
        }
        if let Some((day, after_day)) = read_digits(start, 2)
            && bytes.get(after_day) == Some(&b'/')
            && let Some((month, after_month)) = read_digits(after_day + 1, 2)
            && bytes.get(after_month) == Some(&b'/')
            && let Some((year, _)) = read_digits(after_month + 1, 4)
            && (1000..=9999).contains(&year)
            && let Some(date) = NaiveDate::from_ymd_opt(year as i32, month, day)
        {
            return Some(date);
        }
        if start + 10 <= text.len()
            && let Some((year, after_year)) = read_digits(start, 4)
            && (1000..=9999).contains(&year)
            && bytes.get(after_year) == Some(&b'-')
            && let Some((month, after_month)) = read_digits(after_year + 1, 2)
            && bytes.get(after_month) == Some(&b'-')
            && let Some((day, _)) = read_digits(after_month + 1, 2)
            && let Some(date) = NaiveDate::from_ymd_opt(year as i32, month, day)
        {
            return Some(date);
        }
    }
    None
}

/// One notification download button on a declaration's detail page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NotificationLink {
    pub id: String,
    pub title: String,
}

/// What the detail page contributes: the CSRF header downloads need, the
/// metadata summary, the notifications and the declaration id the server wants.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DetailPage {
    pub csrf: String,
    pub summary: Vec<(String, String)>,
    pub notifications: Vec<NotificationLink>,
    pub target_id: String,
    pub is_etax: bool,
}

impl DetailPage {
    pub fn summary_value(&self, label: &str) -> Option<&str> {
        let wanted = label.to_lowercase();
        self.summary
            .iter()
            .find(|(name, _)| name.to_lowercase() == wanted)
            .or_else(|| {
                self.summary
                    .iter()
                    .find(|(name, _)| name.to_lowercase().contains(&wanted))
            })
            .map(|(_, value)| value.as_str())
            .filter(|value| !value.trim().is_empty())
    }
}

pub(crate) fn parse_detail(html: &str, document_id: &str) -> DetailPage {
    let clean = strip_comments(html);
    let mut detail = DetailPage {
        target_id: document_id.to_string(),
        ..DetailPage::default()
    };
    // CSRF: the meta tag is what the page's own JS reads; the hidden input is
    // the same token on older renders.
    for meta in find_elements_clean(&clean, "meta") {
        if meta
            .attr("name")
            .is_some_and(|name| name.eq_ignore_ascii_case("csrf-token"))
            && let Some(content) = meta.attr("content")
        {
            detail.csrf = content.trim().to_string();
        }
    }
    if detail.csrf.is_empty() {
        for input in find_elements_clean(&clean, "input") {
            let id = input.attr("id").unwrap_or("");
            let name = input.attr("name").unwrap_or("");
            if (id.eq_ignore_ascii_case("csrfToken") || name.eq_ignore_ascii_case("_csrf"))
                && let Some(value) = input.attr("value")
            {
                detail.csrf = value.trim().to_string();
                break;
            }
        }
    }
    // Summary rows: `.row.mb-3` pairs a label with the following readonly input.
    for row in find_nested_elements(&clean, "div") {
        if !row.has_class("row") || !row.has_class("mb-3") {
            continue;
        }
        let labels: Vec<String> = find_elements_clean(&row.inner, "label")
            .into_iter()
            .filter(|label| label.has_class("col-form-label-sm"))
            .map(|label| label.text())
            .filter(|text| !text.is_empty())
            .collect();
        let inputs: Vec<String> = find_elements_clean(&row.inner, "input")
            .into_iter()
            .filter(|input| input.attr("readonly").is_some())
            .filter_map(|input| input.attr("value").map(|value| value.trim().to_string()))
            .collect();
        for (label, value) in labels.iter().zip(inputs.iter()) {
            if !value.is_empty() {
                detail.summary.push((label.clone(), value.clone()));
            }
        }
    }
    // The download href carries the id the server's download endpoints check.
    for anchor in ["a", "button"] {
        for element in find_elements_clean(&clean, anchor) {
            let onclick = element.attr("onclick").unwrap_or("");
            if !onclick.contains("downloadHoSo") {
                continue;
            }
            if let Some(id) = element.attr("data-mahoso").or(element.attr("data-id"))
                && !id.trim().is_empty()
            {
                detail.target_id = id.trim().to_string();
            }
            if let Some(loai) = element.attr("data-loaitracuu") {
                detail.is_etax = loai.eq_ignore_ascii_case("ETAX");
            }
            if element
                .attr("data-is-thue-dien-tu")
                .is_some_and(|value| value.eq_ignore_ascii_case("true"))
            {
                detail.is_etax = true;
            }
        }
    }
    if !detail.is_etax {
        for value in attribute_values(&clean, "data-loaitracuu") {
            if value.eq_ignore_ascii_case("ETAX") {
                detail.is_etax = true;
                break;
            }
        }
    }
    // Notifications: each download link's block carries an `fw-bold` title
    // right before it.
    for anchor in find_elements_clean(&clean, "a") {
        let onclick = anchor.attr("onclick").unwrap_or("");
        if !onclick.contains("downloadThongBao") {
            continue;
        }
        let Some(id) = anchor
            .attr("data-id")
            .or(anchor.attr("data-mahoso"))
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        let title = title_before(&clean, anchor.start);
        detail.notifications.push(NotificationLink {
            id: id.to_string(),
            title,
        });
    }
    detail
}

fn title_before(clean: &str, anchor_start: usize) -> String {
    let prefix = &clean[..anchor_start.min(clean.len())];
    let Some(position) = prefix.to_lowercase().rfind("fw-bold") else {
        return String::new();
    };
    // Only a block close by belongs to this notification.
    if prefix.len() - position > 2000 {
        return String::new();
    }
    let Some(tag_start) = prefix[..position].rfind('<') else {
        return String::new();
    };
    let Some(open_end) = prefix[tag_start..]
        .find('>')
        .map(|offset| tag_start + offset + 1)
    else {
        return String::new();
    };
    let Some(close) = prefix[open_end..]
        .find("</div>")
        .map(|offset| open_end + offset)
    else {
        return String::new();
    };
    strip_tags(&prefix[open_end..close])
}

/// One downloaded body as the endpoints answer: raw bytes or the missing-file
/// verdict the portal reports for an archive it cannot serve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Payload {
    Bytes {
        data: Vec<u8>,
        server_name: Option<String>,
        content_type: String,
    },
    Missing(String),
}

/// Turns an endpoint response into file bytes. Ported from the extension's
/// `postDownload`: JSON answers carry the file base64-encoded under `content`
/// or `data.noiDungTep`; anything else is already the file.
pub(crate) fn decode_payload(
    status: u16,
    content_type: &str,
    content_disposition: &str,
    body: &[u8],
) -> RepositoryResult<Payload> {
    if !(200..300).contains(&status) {
        let text = String::from_utf8_lossy(body);
        if status == 429 {
            return Err(RepositoryError(
                "Máy chủ quá tải (HTTP 429). Vui lòng thử lại sau.".into(),
            ));
        }
        if matches!(status, 400 | 404 | 500) {
            if let Some(message) = json_error(&text)
                && !is_missing_message(&message)
            {
                return Err(RepositoryError(message));
            }
            let reason = if text.trim().is_empty() {
                format!("HTTP {status}")
            } else {
                let message = json_error(&text).unwrap_or_else(|| {
                    String::from_utf8_lossy(body)
                        .trim()
                        .chars()
                        .take(160)
                        .collect()
                });
                format!("HTTP {status}: {message}")
            };
            return Ok(Payload::Missing(reason));
        }
        return Err(RepositoryError(format!("HTTP {status} từ máy chủ thuế")));
    }
    let ct = content_type.to_lowercase();
    if ct.contains("json") {
        let text = String::from_utf8_lossy(body);
        if text.trim().is_empty() {
            return Ok(Payload::Missing("phản hồi rỗng".into()));
        }
        let json: Value = serde_json::from_str(&text)
            .map_err(|error| RepositoryError(format!("Lỗi đọc JSON máy chủ thuế: {error}")))?;
        if let Some(error) = json.get("error").and_then(Value::as_str) {
            if is_missing_message(error) {
                return Ok(Payload::Missing(error.to_string()));
            }
            if !error.trim().is_empty() {
                return Err(RepositoryError(error.to_string()));
            }
        }
        if let Some(content) = json.get("content").and_then(Value::as_str) {
            let data = decode_base64(content)?;
            return Ok(Payload::Bytes {
                data,
                server_name: json
                    .get("fileName")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                content_type: String::new(),
            });
        }
        if let Some(data) = json.get("data").and_then(Value::as_object)
            && let Some(content) = data.get("noiDungTep").and_then(Value::as_str)
        {
            {
                let decoded = decode_base64(content)?;
                let server_name = match (
                    data.get("tenTep").and_then(Value::as_str),
                    data.get("dinhDangTep").and_then(Value::as_str),
                ) {
                    (Some(name), Some(ext)) if !name.trim().is_empty() => {
                        let ext = ext.trim().trim_start_matches('.');
                        Some(if ext.is_empty() {
                            name.to_string()
                        } else {
                            format!("{name}.{ext}")
                        })
                    }
                    (Some(name), None) if !name.trim().is_empty() => Some(name.to_string()),
                    _ => json
                        .get("fileName")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                };
                return Ok(Payload::Bytes {
                    data: decoded,
                    server_name,
                    content_type: String::new(),
                });
            }
        }
        if json.get("content").is_some_and(Value::is_null)
            || json.get("data").is_some_and(Value::is_null)
            || json
                .get("data")
                .and_then(Value::as_object)
                .and_then(|data| data.get("noiDungTep"))
                .is_some_and(Value::is_null)
        {
            return Ok(Payload::Missing("không có nội dung tệp".into()));
        }
        return Err(RepositoryError(format!(
            "Định dạng JSON không nhận ra: {}",
            text.trim().chars().take(160).collect::<String>()
        )));
    }
    if body.is_empty() {
        return Ok(Payload::Missing("máy chủ trả về dữ liệu rỗng".into()));
    }
    Ok(Payload::Bytes {
        data: body.to_vec(),
        server_name: filename_from_disposition(content_disposition),
        content_type: content_type.to_string(),
    })
}

fn json_error(text: &str) -> Option<String> {
    let json: Value = serde_json::from_str(text).ok()?;
    for key in ["error", "message", "desc"] {
        if let Some(message) = json.get(key).and_then(Value::as_str)
            && !message.trim().is_empty()
        {
            return Some(message.trim().to_string());
        }
    }
    None
}

pub(crate) fn is_missing_message(message: &str) -> bool {
    let lower = message.to_lowercase();
    ["không tìm thấy", "thất bại", "không hợp lệ", "not found"]
        .iter()
        .any(|needle| lower.contains(needle))
}

fn decode_base64(value: &str) -> RepositoryResult<Vec<u8>> {
    let compact: String = value.chars().filter(|ch| !ch.is_whitespace()).collect();
    use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
    STANDARD
        .decode(&compact)
        .or_else(|_| STANDARD_NO_PAD.decode(compact.trim_end_matches('=')))
        .map_err(|error| RepositoryError(format!("Tệp base64 không đọc được: {error}")))
}

/// `filename` / `filename*=UTF-8''...` from a Content-Disposition value.
fn filename_from_disposition(value: &str) -> Option<String> {
    let lower = value.to_lowercase();
    if let Some(index) = lower.find("filename*=") {
        let raw = &value[index + "filename*=".len()..];
        let raw = raw.split(';').next().unwrap_or(raw).trim();
        let encoded = raw.split_once("''").map(|(_, rest)| rest).unwrap_or(raw);
        let decoded = percent_decode(encoded);
        let name = decoded
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&decoded)
            .trim();
        if !name.is_empty() {
            return Some(name.to_string());
        }
    }
    if let Some(index) = lower.find("filename=") {
        let raw = value[index + "filename=".len()..]
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('"')
            .trim_matches('\'');
        let name = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
        if !name.is_empty() {
            return Some(decode_entities(name));
        }
    }
    None
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = u8::from_str_radix(&value[i + 1..i + 3], 16)
        {
            out.push(hex);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A URL-safe name for a portal title: accents folded, separators collapsed.
pub(crate) fn file_slug(text: &str, max_len: usize) -> String {
    let trimmed = text.trim();
    let trimmed = trimmed
        .strip_prefix("V/v:")
        .or_else(|| trimmed.strip_prefix("v/v:"))
        .unwrap_or(trimmed)
        .trim();
    let mut out = String::new();
    let mut last_underscore = false;
    for ch in trimmed.chars() {
        let lower = ch.to_lowercase().next().unwrap_or(ch);
        let folded = match lower {
            'à' | 'á' | 'ạ' | 'ả' | 'ã' | 'â' | 'ầ' | 'ấ' | 'ậ' | 'ẩ' | 'ẫ' | 'ă' | 'ằ' | 'ắ'
            | 'ặ' | 'ẳ' | 'ẵ' => 'a',
            'è' | 'é' | 'ẹ' | 'ẻ' | 'ẽ' | 'ê' | 'ề' | 'ế' | 'ệ' | 'ể' | 'ễ' => {
                'e'
            }
            'ì' | 'í' | 'ị' | 'ỉ' | 'ĩ' => 'i',
            'ò' | 'ó' | 'ọ' | 'ỏ' | 'õ' | 'ô' | 'ồ' | 'ố' | 'ộ' | 'ổ' | 'ỗ' | 'ơ' | 'ờ' | 'ớ'
            | 'ợ' | 'ở' | 'ỡ' => 'o',
            'ù' | 'ú' | 'ụ' | 'ủ' | 'ũ' | 'ư' | 'ừ' | 'ứ' | 'ự' | 'ử' | 'ữ' => {
                'u'
            }
            'ỳ' | 'ý' | 'ỵ' | 'ỷ' | 'ỹ' => 'y',
            'đ' => 'd',
            other => other,
        };
        if folded.is_ascii_alphanumeric() {
            out.push(folded.to_ascii_lowercase());
            last_underscore = false;
        } else if !last_underscore && !out.is_empty() {
            out.push('_');
            last_underscore = true;
        }
    }
    let out = out.trim_matches('_');
    let clipped: String = out.chars().take(max_len).collect();
    let clipped = clipped.trim_matches('_').to_string();
    if clipped.is_empty() {
        "tep".into()
    } else {
        clipped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DVC_TABLE: &str = r#"
    <div id="table-container">
      <div class="d-flex align-items-center gap-2"><span class="fw-bold">
        Trang <input type="number" id="gotoPageInput" max="1"/> / <span id="totalPage">1</span> - Tổng số bản ghi: <span>1</span>
      </span></div>
      <table class="table">
        <thead>
          <tr class="header">
            <th>STT</th><th>Thao tác</th><th>Mã hồ sơ</th><th>Tên TTHC</th><th>Tờ khai</th>
            <th>Kỳ tính thuế</th><th>Loại tờ khai</th><th>Lần nộp bổ sung</th><th>Lần nộp</th>
            <th>Cơ quan thuế tiếp nhận</th><th>Ngày nộp</th><th>Trạng thái</th><th>Hồ sơ đính kèm</th>
          </tr>
        </thead>
        <tbody class="bg-white text-center">
          <tr>
            <td>1</td>
            <td><i class="bi bi-eye" onclick="viewDetail(this)" data-ma-ho-so="G12.18-260427-00162197"></i></td>
            <td>G12.18-260427-00162197</td>
            <td><a onclick="viewDetail(this)" data-ma-ho-so="G12.18-260427-00162197"><span>1.007014 - Khai thuế GTGT</span></a></td>
            <td>01/GTGT - TỜ KHAI THUẾ GIÁ TRỊ GIA TĂNG</td>
            <td>Q1/2026</td><td>Chính thức</td><td>0</td><td>1</td>
            <td>Thuế cơ sở 7 thành phố Đà Nẵng</td>
            <td>27/04/2026 20:40</td>
            <td><span class="badge bg-success">Đã chấp nhận</span></td>
            <td></td>
          </tr>
        </tbody>
      </table>
    </div>"#;

    const ETAX_TABLE: &str = r#"
    <div class="bangKetQuaTraCuu_tdt">
      <span class="fw-bold small">Trang <span>1</span>/<span>1</span> — Tổng số bản ghi: <span>2</span></span>
      <table class="table table-bordered table-hover">
        <thead class="table-primary text-center">
          <tr>
            <th>STT</th><th>Mã giao dịch</th><th>Tờ khai/Phụ lục</th><th>Kỳ tính thuế</th>
            <th>Loại tờ khai</th><th>Lần nộp</th><th>Lần bổ sung</th><th>Ngày nộp</th>
            <th>Nơi nộp</th><th>Tiến trình giải quyết hồ sơ (Trạng thái)</th><th>Thao tác</th>
          </tr>
        </thead>
        <tbody>
          <tr>
            <td>1</td><td>11320250308400389</td><td>Tờ khai quyết toán thuế TNDN (TT80/2021)</td>
            <td>2024</td><td>Chính thức</td><td>1</td><td>0</td>
            <td>28/03/2025 14:19:23</td><td>Thuế cơ sở 7 thành phố Đà Nẵng</td>
            <td>Cơ quan thuế chấp nhận hồ sơ khai thuế điện tử của NNT</td>
            <td><i class="bi bi-eye" onclick="viewDetail(this)" data-ma-ho-so="11320250308400389" data-loai="ETAX"></i></td>
          </tr>
          <tr>
            <td>2</td><td>11220250307980730</td><td>TỜ KHAI QUYẾT TOÁN THUẾ THU NHẬP CÁ NHÂN</td>
            <td>2024</td><td>Chính thức</td><td>1</td><td>0</td>
            <td>28/03/2025 08:32:24</td><td>Thuế cơ sở 7 thành phố Đà Nẵng</td>
            <td>Cơ quan thuế chấp nhận hồ sơ khai thuế điện tử của NNT</td>
            <td><i class="bi bi-eye" onclick="viewDetail(this)" data-ma-ho-so="11220250307980730" data-loai="ETAX"></i></td>
          </tr>
        </tbody>
      </table>
    </div>"#;

    const DETAIL: &str = r#"
    <head>
      <meta name="csrf-token" content="TOKEN-123"/>
    </head>
    <body>
      <div class="row mb-3 align-items-start">
        <div class="col-md-2"><label class="col-form-label-sm fw-bold">Thủ tục hành chính</label></div>
        <div class="col-md-4"><input class="form-control" readonly="" value="1.008346 - Khai quyết toán thuế TNDN" type="text"></div>
      </div>
      <div class="row mb-3 align-items-start">
        <label class="col-form-label-sm fw-bold">Tờ khai</label>
        <input class="form-control" readonly="" value="03/TNDN - Tờ khai quyết toán thuế TNDN" type="text">
      </div>
      <div class="row mb-3 align-items-start">
        <label class="col-form-label-sm fw-bold">Kỳ tính thuế</label>
        <input class="form-control" readonly="" value="2025" type="text">
      </div>
      <div class="row mb-3 align-items-start">
        <label class="col-form-label-sm fw-bold">Loại tờ khai</label>
        <input class="form-control" readonly="" value="Chính thức" type="text">
      </div>
      <div class="row mb-3 align-items-start">
        <label class="col-form-label-sm fw-bold">Lần nộp</label>
        <input class="form-control" readonly="" value="1" type="text">
      </div>
      <div class="row mb-3 align-items-start">
        <label class="col-form-label-sm fw-bold">Lần bổ sung</label>
        <input class="form-control" readonly="" value="0" type="text">
      </div>
      <div class="row mb-3 align-items-start">
        <label class="col-form-label-sm fw-bold">Trạng thái hiện tại</label>
        <input class="form-control" readonly="" value="Đã chấp nhận" type="text">
      </div>
      <div class="row mb-3 align-items-start">
        <label class="col-form-label-sm fw-bold">Mã hồ sơ</label>
        <input class="form-control" readonly="" value="000.501.18.G12-260330-25031100598441" type="text">
        <a onclick="downloadHoSo(this); return false;" data-mahoso="000.501.18.G12-260330-25031100598441" data-is-thue-dien-tu="false">Tải xuống</a>
      </div>
      <div class="modal-body row align-items-center">
        <div class="row">
          <div class="col-md-9 mb-3">
            <div class="fw-bold">V/v: Tiếp nhận hồ sơ thuế điện tử TT19</div>
            <div>22:13 30/03/2026</div>
          </div>
          <div class="col-md-3">
            <a onclick="downloadThongBao(this); return false;" data-id="10820260024087657">Tải xuống</a>
          </div>
        </div>
        <div class="row">
          <div class="col-md-9 mb-3">
            <div class="fw-bold">V/v: Xác nhận nộp hồ sơ thuế điện tử TT19</div>
            <div>05:36 31/03/2026</div>
          </div>
          <div class="col-md-3">
            <a onclick="downloadThongBao(this); return false;" data-id="10820260024310686">Tải xuống</a>
          </div>
        </div>
      </div>
      <!-- <a onclick="downloadThongBao(this)" data-id="commented-out">ignored</a> -->
    </body>"#;

    #[test]
    fn the_dvc_search_table_maps_by_its_headers() {
        let parsed = parse_search(DVC_TABLE, DocumentSource::DichVuCong).expect("parsed");
        assert_eq!(parsed.total_records, Some(1));
        assert_eq!(parsed.rows.len(), 1);
        let row = &parsed.rows[0];
        assert_eq!(row.id, "G12.18-260427-00162197");
        assert_eq!(row.source, DocumentSource::DichVuCong);
        assert_eq!(row.ten_tthc, "1.007014 - Khai thuế GTGT");
        assert!(row.title.contains("01/GTGT"));
        assert_eq!(row.ky_tinh_thue, "Q1/2026");
        assert_eq!(row.loai_to_khai, "Chính thức");
        assert_eq!(row.lan_nop, "1");
        assert_eq!(row.lan_bo_sung, "0");
        assert_eq!(
            row.submitted_on,
            NaiveDate::from_ymd_opt(2026, 4, 27).unwrap()
        );
        assert_eq!(row.status, "Đã chấp nhận");
    }

    #[test]
    fn the_etax_bridge_table_maps_by_its_own_headers_and_marks_rows_etax() {
        let parsed = parse_search(ETAX_TABLE, DocumentSource::DichVuCong).expect("parsed");
        assert_eq!(parsed.total_records, Some(2));
        assert_eq!(parsed.rows.len(), 2);
        let row = &parsed.rows[0];
        assert_eq!(row.id, "11320250308400389");
        assert_eq!(row.source, DocumentSource::ThueDienTu);
        assert_eq!(row.ky_tinh_thue, "2024");
        assert_eq!(row.lan_nop, "1");
        assert_eq!(row.lan_bo_sung, "0");
        assert_eq!(
            row.submitted_on,
            NaiveDate::from_ymd_opt(2025, 3, 28).unwrap()
        );
        assert!(row.status.contains("chấp nhận"));
        assert_eq!(
            parsed.rows[1].id, "11220250307980730",
            "the second row parsed too"
        );
    }

    #[test]
    fn a_captcha_rejection_and_a_red_server_error_are_reported() {
        let captcha = parse_search(
            "<div>Mã xác nhận không đúng. Vui lòng thử lại</div>",
            DocumentSource::DichVuCong,
        )
        .expect_err("captcha refused");
        assert!(captcha.contains("Captcha"), "{captcha}");

        let server = parse_search(
            r#"<p style="color: red">Hệ thống hiện không phản hồi</p>"#,
            DocumentSource::ThueDienTu,
        )
        .expect_err("server error");
        assert_eq!(server, "Thuế điện tử: Hệ thống hiện không phản hồi");

        let alert = parse_search(
            r#"<div class="alert alert-danger">Phiên làm việc hết hạn</div>"#,
            DocumentSource::DichVuCong,
        )
        .expect_err("alert");
        assert_eq!(alert, "Phiên làm việc hết hạn");

        // An empty partial without the result table is an outage, not "no rows".
        let empty = parse_search(
            r#"<div id="table-container">Đang tải...</div>"#,
            DocumentSource::DichVuCong,
        )
        .expect_err("no table");
        assert!(empty.contains("bảng hồ sơ"), "{empty}");
    }

    #[test]
    fn an_explicit_no_data_page_is_an_empty_result_not_an_outage() {
        let parsed = parse_search(
            r#"<div>
                <div id="table-container">
                  <div>Trang <input id="gotoPageInput" max="0"/> /<span id="totalPage">0</span>
                  - Tổng số bản ghi: <span>0</span></div>
                  <div class="text-center fw-bold">Không có dữ liệu</div>
                </div>
            </div>"#,
            DocumentSource::DichVuCong,
        )
        .expect("an empty answer is not an error");
        assert_eq!(parsed.rows.len(), 0);
        assert_eq!(parsed.total_records, Some(0));
        assert_eq!(parsed.total_pages, 1);
    }

    #[test]
    fn summary_rows_nested_in_layout_containers_are_read() {
        let html = r#"
        <div class="container">
          <div class="row mb-3 align-items-start">
            <div class="col-md-2"><label class="col-form-label-sm fw-bold">Mã số thuế</label></div>
            <div class="col-md-10"><input class="form-control" readonly value="3502411640" type="text"></div>
          </div>
        </div>"#;
        let detail = parse_detail(html, "fallback-id");
        assert_eq!(detail.summary_value("Mã số thuế"), Some("3502411640"));
    }

    #[test]
    fn the_detail_page_gives_csrf_summary_notifications_and_target_id() {
        let detail = parse_detail(DETAIL, "fallback-id");
        assert_eq!(detail.csrf, "TOKEN-123");
        assert_eq!(detail.target_id, "000.501.18.G12-260330-25031100598441");
        assert!(!detail.is_etax);
        assert_eq!(
            detail.summary_value("Tờ khai"),
            Some("03/TNDN - Tờ khai quyết toán thuế TNDN")
        );
        assert_eq!(detail.summary_value("Kỳ tính thuế"), Some("2025"));
        assert_eq!(detail.summary_value("Trạng thái"), Some("Đã chấp nhận"));
        assert_eq!(
            detail.notifications.len(),
            2,
            "the commented link is ignored"
        );
        assert_eq!(detail.notifications[0].id, "10820260024087657");
        assert_eq!(
            detail.notifications[0].title,
            "V/v: Tiếp nhận hồ sơ thuế điện tử TT19"
        );
        assert_eq!(detail.notifications[1].id, "10820260024310686");
    }

    #[test]
    fn an_etax_detail_marks_itself_and_keeps_the_id() {
        let html = r#"
        <input id="csrfToken" value="E-TAX-TOKEN" type="hidden"/>
        <div class="row mb-3">
          <label class="col-form-label-sm">Tờ khai</label>
          <input readonly value="03/TNDN">
        </div>
        <a onclick="downloadHoSo(this); return false;"
           data-mahoso="11320250308400389" data-loaitracuu="ETAX">Tải xuống</a>
        <a onclick="downloadThongBao(this); return false;"
           data-id="11320250308400389" data-loaitracuu="ETAX">Tải xuống</a>"#;
        let detail = parse_detail(html, "list-id");
        assert_eq!(detail.csrf, "E-TAX-TOKEN");
        assert_eq!(detail.target_id, "11320250308400389");
        assert!(detail.is_etax);
        assert_eq!(detail.notifications.len(), 1);
        assert_eq!(detail.notifications[0].title, "");
    }

    #[test]
    fn a_json_download_payload_is_decoded_from_either_shape() {
        // Shape from the portal's download-tai-lieu-dkem response.
        let nested = br#"{"status":"00","message":null,"data":{"maTep":null,"maHso":null,"tenTep":"BCTC","dinhDangTep":"xml","noiDungTep":"PHhtbD48L3htbD4="}}"#;
        let payload = decode_payload(200, "application/json", "", nested).expect("decoded");
        match payload {
            Payload::Bytes {
                data, server_name, ..
            } => {
                assert_eq!(data, b"<xml></xml>");
                assert_eq!(server_name.as_deref(), Some("BCTC.xml"));
            }
            other => panic!("expected bytes, got {other:?}"),
        }
        let flat = br#"{"content":"aGVsbG8=","fileName":"ToKhai.xml"}"#;
        let payload = decode_payload(200, "application/json; charset=utf-8", "", flat).unwrap();
        assert_eq!(
            payload,
            Payload::Bytes {
                data: b"hello".to_vec(),
                server_name: Some("ToKhai.xml".into()),
                content_type: String::new(),
            }
        );
        // An archive the portal has no bytes for is a Missing verdict, not an error.
        let missing = r#"{"error":"Không tìm thấy hồ sơ tương ứng!"}"#;
        assert!(matches!(
            decode_payload(500, "application/json", "", missing.as_bytes()).unwrap(),
            Payload::Missing(_)
        ));
    }

    #[test]
    fn a_raw_download_keeps_its_disposition_name() {
        let payload = decode_payload(
            200,
            "application/pdf",
            "attachment; filename=\"ToKhai.pdf\"",
            b"%PDF-1.4",
        )
        .unwrap();
        match payload {
            Payload::Bytes {
                data, server_name, ..
            } => {
                assert_eq!(data, b"%PDF-1.4");
                assert_eq!(server_name.as_deref(), Some("ToKhai.pdf"));
            }
            other => panic!("expected bytes, got {other:?}"),
        }
    }

    #[test]
    fn dates_are_found_in_portal_strings_and_junk() {
        assert_eq!(
            find_date("28/03/2025 14:19:23"),
            Some(NaiveDate::from_ymd_opt(2025, 3, 28).unwrap())
        );
        assert_eq!(
            find_date("22:13 30/03/2026"),
            Some(NaiveDate::from_ymd_opt(2026, 3, 30).unwrap())
        );
        assert_eq!(
            find_date("2026-04-27T20:40:00"),
            Some(NaiveDate::from_ymd_opt(2026, 4, 27).unwrap())
        );
        assert_eq!(find_date("không có ngày"), None);
        assert_eq!(find_date("31/02/2025"), None);
    }

    #[test]
    fn titles_become_ascii_file_names() {
        assert_eq!(
            file_slug("V/v: Tiếp nhận hồ sơ thuế điện tử TT19", 50),
            "tiep_nhan_ho_so_thue_dien_tu_tt19"
        );
        assert_eq!(file_slug("Đường/ dẫn .. xấu", 40), "duong_dan_xau");
        assert_eq!(file_slug("", 20), "tep");
    }
}
