use crate::model::Invoice;
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn percent_encode(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::new();
    for b in value.as_bytes() {
        let keep = b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'~');
        if keep {
            out.push(*b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

pub(crate) fn resolve_khmshdon(invoice: &Invoice) -> String {
    let kh = invoice.khmshdon.trim();
    if !kh.is_empty() {
        return kh.to_string();
    }
    if let Some(first) = invoice.khhdon.trim().chars().next() {
        if ('1'..='6').contains(&first) {
            return first.to_string();
        }
    }
    "1".to_string()
}

pub(crate) fn pseudo_uuid() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
        .wrapping_add(
            COUNTER
                .fetch_add(1, Ordering::Relaxed)
                .wrapping_mul(0x9E3779B97F4A7C15),
        );
    format!(
        "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        (n >> 32) as u32,
        (n >> 16) as u16,
        (n >> 4) & 0x0fff,
        (n & 0x0fff),
        n & 0xffff_ffff_ffff
    )
}

pub(crate) fn hidden_input(html: &str, name: &str) -> Option<String> {
    let re = regex::Regex::new(r"(?is)<input\b[^>]*>").expect("regex");
    for m in re.find_iter(html) {
        let tag = m.as_str();
        if attr_value(tag, "name")
            .map(|v| v.eq_ignore_ascii_case(name))
            .unwrap_or(false)
        {
            return attr_value(tag, "value");
        }
    }
    None
}

pub(crate) fn attr_value(tag: &str, attr: &str) -> Option<String> {
    let re = regex::Regex::new(&format!(
        r#"(?is)\b{}\s*=\s*(?:"([^"]*)"|'([^']*)')"#,
        regex::escape(attr)
    ))
    .ok()?;
    let captures = re.captures(tag)?;
    let raw = captures
        .get(1)
        .or_else(|| captures.get(2))?
        .as_str()
        .to_string();
    Some(
        raw.replace("&amp;", "&")
            .replace("&quot;", "\"")
            .replace("&#39;", "'"),
    )
}

pub(crate) fn regex_first(pattern: &str, text: &str) -> Option<String> {
    let re = regex::Regex::new(pattern).ok()?;
    let captures = re.captures(text)?;
    captures.get(1).map(|m| m.as_str().trim().to_string())
}

pub(crate) fn extract_dlhdon_id(xml: &str) -> Option<String> {
    regex_first(r#"(?is)<DLHDon[^>]+\bId=["']([^"']+)["']"#, xml)
}

pub(crate) fn json_id_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub(crate) fn html_unescape(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}
