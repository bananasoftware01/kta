use crate::catalog::{common_public_portal_url, get_provider_detail, ProviderInfo};
use crate::error::Result;
use crate::model::{ExtraField, Invoice};
use crate::providers::{builtin_registry, provider_status, ProviderStatus};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LookupCandidate {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LookupInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lookup_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lookup_code: Option<String>,
    pub lookup_candidates: Vec<LookupCandidate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_download_url: Option<String>,
    pub download_supported: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_reason: Option<String>,
    /// Optional provider-specific lookup hint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info: Option<String>,
    /// Optional URL the browser / client extension can use to download the original PDF.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub browser_download_url: Option<String>,
}

fn fold_char(c: char) -> char {
    match c {
        'a' | 'à' | 'á' | 'ạ' | 'ả' | 'ã' | 'â' | 'ầ' | 'ấ' | 'ậ' | 'ẩ' | 'ẫ' | 'ă' | 'ằ' | 'ắ'
        | 'ặ' | 'ẳ' | 'ẵ' => 'a',
        'e' | 'è' | 'é' | 'ẹ' | 'ẻ' | 'ẽ' | 'ê' | 'ề' | 'ế' | 'ệ' | 'ể' | 'ễ' => {
            'e'
        }
        'i' | 'ì' | 'í' | 'ị' | 'ỉ' | 'ĩ' => 'i',
        'o' | 'ò' | 'ó' | 'ọ' | 'ỏ' | 'õ' | 'ô' | 'ồ' | 'ố' | 'ộ' | 'ổ' | 'ỗ' | 'ơ' | 'ờ' | 'ớ'
        | 'ợ' | 'ở' | 'ỡ' => 'o',
        'u' | 'ù' | 'ú' | 'ụ' | 'ủ' | 'ũ' | 'ư' | 'ừ' | 'ứ' | 'ự' | 'ử' | 'ữ' => {
            'u'
        }
        'y' | 'ỳ' | 'ý' | 'ỵ' | 'ỷ' | 'ỹ' => 'y',
        'd' => 'd',
        _ => c,
    }
}

/// Approximate hddt `normalizeFieldKey`: remove Vietnamese diacritics and punctuation, lowercase.
pub fn normalize_key(value: &str) -> String {
    let mut out = String::new();
    for ch in value.to_lowercase().chars() {
        let ch = if ch == 'đ' { 'd' } else { fold_char(ch) };
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        }
    }
    out
}

fn all_extra_fields(invoice: &Invoice) -> impl Iterator<Item = &ExtraField> {
    invoice
        .cttkhac
        .iter()
        .chain(invoice.ttkhac.iter())
        .chain(invoice.ttttkhac.iter())
        .chain(invoice.nmttkhac.iter())
        .chain(invoice.nbttkhac.iter())
}

pub(crate) fn find_extra(invoice: &Invoice, normalized_key: &str) -> Option<String> {
    all_extra_fields(invoice)
        .filter(|field| normalize_key(&field.ttruong) == normalized_key)
        .map(|field| field.dlieu.trim())
        .find(|value| {
            !value.is_empty()
                && !matches!(
                    value.to_lowercase().as_str(),
                    "null" | "undefined" | "[]" | "{}" | "none" | "n/a"
                )
        })
        .map(|value| value.to_string())
}

fn is_valid_lookup_code_value(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    if matches!(
        trimmed.to_lowercase().as_str(),
        "null" | "undefined" | "[]" | "{}" | "\"\"" | "none" | "n/a"
    ) {
        return false;
    }
    !trimmed.to_lowercase().starts_with("http://")
        && !trimmed.to_lowercase().starts_with("https://")
}

fn clean_lookup_code(value: &str) -> String {
    let trimmed = value.trim();
    let prefix_re = regex::Regex::new(
        r"(?i)^(?:mã\s*tra\s*cứu|ma_?tra_?cuu|mã\s*số\s*bí\s*mật|ma_?so_?bi_?mat|fkey|searchkey)[\s:=]+",
    )
    .expect("valid regex");
    let cleaned = prefix_re.replace(trimmed, "");
    cleaned
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim()
        .to_string()
}

fn extract_code_from_string(value: &str) -> Option<String> {
    let re = regex::Regex::new(
        r"(?i)(?:mã\s*(?:số\s*)?(?:tra\s*cứu|nhận\s*h[oó]a\s*đơn|bảo\s*mật)|số\s*bảo\s*mật|ma_?tra_?cuu|fkey|searchkey)[\s:=]+([a-zA-Z0-9_\-\.%]+)",
    )
    .expect("valid regex");
    let captures = re.captures(value)?;
    let candidate = captures.get(1)?.as_str().trim();
    if is_valid_lookup_code_value(candidate) {
        Some(clean_lookup_code(candidate))
    } else {
        None
    }
}

const LOOKUP_KEY_PRIORITY: &[&str] = &[
    "matracuu",
    "matracuuhdon",
    "tracuu",
    "mtcuu",
    "fkey",
    "searchkey",
    "hilosearchkey",
    "manhanhdon",
    "sobaomat",
    "sbmat",
    "mabaomat",
    "masobimat",
    "mabimat",
    "bimat",
    "invoicecode",
    "transactionid",
    "invoiceguid",
    "guid",
    "key",
    "mnhdon",
    "keysearch",
    "matc",
    "socqt",
    "sbm",
];

fn extra_candidates(invoice: &Invoice, limit: usize) -> Vec<LookupCandidate> {
    fn push(
        out: &mut Vec<LookupCandidate>,
        seen: &mut std::collections::HashSet<String>,
        limit: usize,
        label: String,
        raw: &str,
    ) {
        if out.len() >= limit || !is_valid_lookup_code_value(raw) {
            return;
        }
        let raw = raw.trim();
        if raw.chars().count() > 80 {
            return;
        }
        let value = extract_code_from_string(raw)
            .unwrap_or_else(|| clean_lookup_code(raw))
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if value.is_empty() || value.chars().count() > 80 {
            return;
        }
        if seen.insert(value.to_lowercase()) {
            out.push(LookupCandidate { label, value });
        }
    }

    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();

    if !invoice.lookup_code.trim().is_empty() {
        push(
            &mut out,
            &mut seen,
            limit,
            "Mã tra cứu".to_string(),
            &invoice.lookup_code,
        );
    }
    if !invoice.provider_lookup_info.trim().is_empty() {
        push(
            &mut out,
            &mut seen,
            limit,
            "Mã tra cứu".to_string(),
            &invoice.provider_lookup_info,
        );
    }

    for key in LOOKUP_KEY_PRIORITY {
        for field in all_extra_fields(invoice) {
            if out.len() >= limit {
                break;
            }
            if normalize_key(&field.ttruong) == *key {
                let label = if field.ttruong.trim().is_empty() {
                    "Mã tra cứu".to_string()
                } else {
                    field.ttruong.trim().to_string()
                };
                push(&mut out, &mut seen, limit, label, &field.dlieu);
            }
        }
    }

    for field in all_extra_fields(invoice) {
        if out.len() >= limit {
            break;
        }
        if normalize_key(&field.ttruong).contains("tracuu") {
            let label = if field.ttruong.trim().is_empty() {
                "Mã tra cứu".to_string()
            } else {
                field.ttruong.trim().to_string()
            };
            push(&mut out, &mut seen, limit, label, &field.dlieu);
        }
    }

    if !invoice.mhdon.trim().is_empty() {
        push(
            &mut out,
            &mut seen,
            limit,
            "Mã tra cứu".to_string(),
            &invoice.mhdon,
        );
    }
    if !invoice.gchu.trim().is_empty() {
        push(
            &mut out,
            &mut seen,
            limit,
            "Mã tra cứu".to_string(),
            &invoice.gchu,
        );
    }
    if !invoice.gchdgoc.trim().is_empty() {
        push(
            &mut out,
            &mut seen,
            limit,
            "Mã tra cứu".to_string(),
            &invoice.gchdgoc,
        );
    }
    out
}

pub fn lookup_candidates(invoice: &Invoice, limit: usize) -> Vec<LookupCandidate> {
    extra_candidates(invoice, limit)
}

/// Port of hddt `getInvoiceLookupCode`.
pub fn lookup_code(invoice: &Invoice) -> Option<String> {
    if is_valid_lookup_code_value(&invoice.lookup_code) {
        let code = clean_lookup_code(&invoice.lookup_code);
        if !code.is_empty() {
            return Some(code);
        }
    }
    if is_valid_lookup_code_value(&invoice.provider_lookup_info) {
        let code = clean_lookup_code(&invoice.provider_lookup_info);
        if !code.is_empty() {
            return Some(code);
        }
    }

    for key in LOOKUP_KEY_PRIORITY {
        for field in all_extra_fields(invoice) {
            if normalize_key(&field.ttruong) == *key && is_valid_lookup_code_value(&field.dlieu) {
                let code = clean_lookup_code(&field.dlieu);
                if !code.is_empty() {
                    return Some(code);
                }
            }
        }
    }

    for field in all_extra_fields(invoice) {
        if normalize_key(&field.ttruong).contains("tracuu")
            && is_valid_lookup_code_value(&field.dlieu)
        {
            let code = clean_lookup_code(&field.dlieu);
            if !code.is_empty() {
                return Some(code);
            }
        }
    }

    // Fields that carry a code inside free text.
    for field in all_extra_fields(invoice) {
        if let Some(code) = extract_code_from_string(&field.dlieu) {
            return Some(code);
        }
    }

    if is_valid_lookup_code_value(&invoice.mhdon) {
        let code = clean_lookup_code(&invoice.mhdon);
        if !code.is_empty() {
            return Some(code);
        }
    }
    if let Some(code) = extract_code_from_string(&invoice.gchu) {
        return Some(code);
    }
    if let Some(code) = extract_code_from_string(&invoice.gchdgoc) {
        return Some(code);
    }

    None
}

const DIRECT_LINK_KEYS: &[&str] = &[
    "downloadpdf",
    "downloadpdfurl",
    "linkpdf",
    "linktaipdf",
    "urldownloadpdf",
    "downloadlink",
];

/// Port of hddt DirectLinkProvider: find an original-file link embedded in invoice extra fields.
pub fn direct_download_url(invoice: &Invoice) -> Option<String> {
    for field in all_extra_fields(invoice) {
        let key = normalize_key(&field.ttruong);
        if !DIRECT_LINK_KEYS.contains(&key.as_str()) {
            continue;
        }
        let raw = field
            .dlieu
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .trim();
        if raw.is_empty() || raw.chars().any(char::is_whitespace) {
            continue;
        }
        let candidate = if raw.to_lowercase().starts_with("http://")
            || raw.to_lowercase().starts_with("https://")
        {
            raw.to_string()
        } else {
            format!("https://{raw}")
        };
        // Port of hddt: '+' in unencoded base64 tokens is decoded as space by some portals.
        let candidate = candidate.replace('+', "%2B");
        if let Ok(parsed) = url::Url::parse(&candidate) {
            if let Some(host) = parsed.host_str() {
                if host.contains('.') {
                    return Some(parsed.to_string());
                }
            }
        }
    }
    None
}

/// Resolve provider, lookup URL/code and download support from invoice data.
pub fn lookup_info(invoice: &Invoice) -> LookupInfo {
    let status = provider_status(invoice);
    let provider = get_provider_detail(invoice).cloned();
    let handler = builtin_registry().find(invoice);
    let provider_lookup = handler.map(|p| p.lookup_info(invoice)).unwrap_or_default();
    let provider_name = match &status {
        ProviderStatus::Supported { name } => (*name).to_string(),
        _ => provider
            .as_ref()
            .map(|p| p.name.to_string())
            .unwrap_or_default(),
    };
    let lookup_url = common_public_portal_url(invoice, &provider_name)
        .or_else(|| provider_lookup.url.clone())
        .or_else(|| {
            provider.as_ref().and_then(|p| {
                let lookup = p.lookup.trim();
                if lookup.is_empty() {
                    None
                } else if lookup.contains("vnpt-invoice") {
                    Some("https://portal-hst.vnpt-invoice.com.vn".to_string())
                } else {
                    Some(lookup.to_string())
                }
            })
        })
        .or_else(|| {
            let own = invoice.provider_lookup_url.trim();
            (!own.is_empty()).then(|| own.to_string())
        });
    let code = provider_lookup.code.or_else(|| lookup_code(invoice));
    let provider_info = provider_lookup.info;
    let browser_download_url = provider_lookup.browser_download_url;
    let candidates = lookup_candidates(invoice, 6);
    let direct = direct_download_url(invoice);

    let (download_provider, download_supported, download_reason) = match status {
        ProviderStatus::Supported { name } => (Some(name.to_string()), true, None),
        ProviderStatus::Blocked => (
            None,
            false,
            Some("this seller is blocked from direct original-PDF download".to_string()),
        ),
        ProviderStatus::Unsupported(reason) => (None, false, Some(reason)),
    };

    LookupInfo {
        provider,
        download_provider,
        lookup_url,
        lookup_code: code,
        lookup_candidates: candidates,
        direct_download_url: direct,
        download_supported,
        download_reason,
        info: provider_info,
        browser_download_url,
    }
}

/// Parse XML and return its lookup information in one call.
pub fn lookup_info_from_xml(xml: &str) -> Result<LookupInfo> {
    let invoice = Invoice::from_xml(xml)?;
    Ok(lookup_info(&invoice))
}

/// Parse XML (raw or GDT ZIP archive) and return its lookup information.
pub fn lookup_info_from_xml_bytes(bytes: &[u8]) -> Result<LookupInfo> {
    let invoice = Invoice::from_xml_bytes(bytes)?;
    Ok(lookup_info(&invoice))
}
