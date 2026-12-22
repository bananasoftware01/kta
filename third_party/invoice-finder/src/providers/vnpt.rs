use super::prelude::*;

async fn download_vnpt(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let proxied = if ctx.proxies.vnpt_url().is_some() {
        ctx.with_proxied_client(ctx.proxies.vnpt_url())?
    } else {
        ctx.clone()
    };
    let ctx = &proxied;
    let mut candidate_fkeys: Vec<String> = Vec::new();
    let mhdon = invoice.mhdon.trim();
    if !mhdon.is_empty() && mhdon != "null" && mhdon != "undefined" {
        candidate_fkeys.push(mhdon.to_string());
    }
    if let Some(code) = lookup_code(invoice) {
        if !candidate_fkeys.contains(&code) {
            candidate_fkeys.push(code);
        }
    }
    if let Some(extra) = find_extra(invoice, "extra") {
        if !candidate_fkeys.contains(&extra) {
            candidate_fkeys.push(extra);
        }
    }
    let base = vnpt_lookup_base(invoice)
        .unwrap_or_else(|| "https://portal-hst.vnpt-invoice.com.vn".to_string());
    let base = base
        .trim_end_matches('/')
        .trim_end_matches("/Portal/Index")
        .to_string();

    let mut last_error: Option<Error> = None;
    for fkey in &candidate_fkeys {
        match vnpt_search_by_fkey(ctx, &base, fkey).await {
            Ok(pdf) => return Ok(pdf),
            Err(err) => last_error = Some(err),
        }
    }
    match vnpt_portal_flow(ctx, invoice, &base).await {
        Ok(pdf) => Ok(pdf),
        Err(err) => {
            if let Some(prev) = last_error {
                // Keep the portal-flow error because it handles invoices without fkey.
                let _ = prev;
            }
            Err(err)
        }
    }
}

async fn vnpt_search_by_fkey(ctx: &DownloadContext, base: &str, fkey: &str) -> Result<Vec<u8>> {
    let max_attempts = 3;
    for attempt in 1..=max_attempts {
        let result: Result<Vec<u8>> = async {
            let page = ctx
                .get_bytes(
                    base,
                    None,
                    Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
                )
                .await?;
            let page_html = String::from_utf8_lossy(&page);
            let token = hidden_input(&page_html, "__RequestVerificationToken")
                .ok_or_else(|| Error::Provider("VNPT: CSRF token not found".into()))?;
            let captcha_bytes = ctx
                .get_bytes(
                    &format!("{base}/Captcha/Show"),
                    Some(base),
                    Some("image/*,*/*"),
                )
                .await?;
            let captcha = solve_text(&ctx.client, &ctx.captcha, &captcha_bytes).await?;
            let resp = ctx
                .client
                .post(format!("{base}/HomeNoLogin/SearchByFkey"))
                .header(USER_AGENT, UA_CHROME)
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(REFERER, base)
                .form(&[
                    ("__RequestVerificationToken", token.as_str()),
                    ("isHomepage", "true"),
                    ("strFkey", fkey),
                    ("captch", captcha.as_str()),
                    ("submit", ""),
                ])
                .send()
                .await?;
            let bytes = ctx.response_bytes(resp, "VNPT SearchByFkey").await?;
            let html = String::from_utf8_lossy(&bytes).to_string();
            if html.contains("Mã xác thực không chính xác") {
                return Err(Error::Captcha("VNPT wrong captcha".into()));
            }
            let link = extract_href_containing(&html, "checkCode=")
                .or_else(|| extract_href_containing(&html, "downloadPDF"))
                .ok_or_else(|| Error::Provider("VNPT: download link not found".into()))?;
            let download_url = resolve_url(base, &link)?;
            let pdf = ctx
                .get_bytes(
                    &download_url,
                    Some(&format!("{base}/HomeNoLogin/SearchByFkey")),
                    Some("application/pdf,*/*"),
                )
                .await?;
            ensure_pdf(pdf, "VNPT")
        }
        .await;
        match result {
            Ok(pdf) => return Ok(pdf),
            Err(Error::Captcha(_)) if attempt < max_attempts => continue,
            Err(err) => return Err(err),
        }
    }
    Err(Error::Captcha("VNPT max captcha retries exceeded".into()))
}

async fn vnpt_portal_flow(
    ctx: &DownloadContext,
    invoice: &Invoice,
    mapped_base: &str,
) -> Result<Vec<u8>> {
    let nbmst = invoice.nbmst.trim();
    if nbmst.is_empty() {
        return Err(Error::MissingField("nbmst for VNPT portal"));
    }
    let parent = parent_mst(nbmst);
    let mut candidates: Vec<String> = Vec::new();
    let mut push_candidate = |url: &str| {
        let cleaned = url
            .trim()
            .trim_end_matches('/')
            .trim_end_matches("/Portal/Index")
            .to_string();
        if !cleaned.is_empty() && !candidates.contains(&cleaned) {
            candidates.push(cleaned);
        }
    };
    push_candidate(mapped_base);
    push_candidate(&format!("https://{nbmst}-tt78.vnpt-invoice.com.vn"));
    if !parent.is_empty() {
        push_candidate(&format!("https://{parent}-tt78.vnpt-invoice.com.vn"));
    }

    let mut resolved_base = mapped_base.to_string();
    let mut resolved_tax = nbmst.to_string();
    let mut patterns: Vec<String> = Vec::new();
    'resolve: for base in &candidates {
        for tax in std::iter::once(nbmst.to_string())
            .chain((!parent.is_empty()).then(|| parent.to_string()))
        {
            let found = vnpt_fetch_patterns(ctx, base, &tax).await;
            if !found.is_empty() {
                resolved_base = base.clone();
                resolved_tax = tax;
                patterns = found;
                break 'resolve;
            }
        }
    }
    let base = resolved_base.trim_end_matches('/').to_string();
    let mut pattern_set = std::collections::HashSet::new();
    for p in patterns {
        let p = p.trim().to_string();
        if !p.is_empty() {
            pattern_set.insert(p);
        }
    }
    let khmshdon = invoice.khmshdon.trim();
    if khmshdon.contains('/') {
        pattern_set.insert(khmshdon.to_string());
    }
    if pattern_set.is_empty() {
        pattern_set.insert("1/001".to_string());
    }
    let mut patterns: Vec<String> = pattern_set.into_iter().collect();
    let mut cleaned_serial = invoice.khhdon.trim().to_string();
    if cleaned_serial.chars().count() == 7
        && cleaned_serial
            .chars()
            .next()
            .is_some_and(|c| ('1'..='6').contains(&c))
    {
        cleaned_serial = cleaned_serial.chars().skip(1).collect();
    }

    let mut pattern_serials: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    if !cleaned_serial.is_empty() && patterns.len() > 1 {
        for p in &patterns {
            let serials = vnpt_fetch_serials(ctx, &base, &resolved_tax, p).await;
            if !serials.is_empty() {
                pattern_serials.insert(p.clone(), serials);
            }
        }
    }
    let expected_type = if matches!(khmshdon, "1" | "2" | "3" | "4" | "5" | "6") {
        khmshdon.to_string()
    } else if invoice
        .khhdon
        .trim()
        .chars()
        .next()
        .is_some_and(|c| ('1'..='6').contains(&c))
    {
        invoice.khhdon.trim().chars().take(1).collect()
    } else {
        String::new()
    };
    let priority = |pattern: &String| -> i32 {
        let serials = pattern_serials.get(pattern);
        let matches_serial = !cleaned_serial.is_empty()
            && serials
                .map(|list| list.iter().any(|s| s == &cleaned_serial))
                .unwrap_or(false);
        if matches_serial && pattern.starts_with('1') {
            return -1;
        }
        if !khmshdon.is_empty() && pattern == khmshdon {
            return 0;
        }
        if pattern.starts_with('1') {
            return 1;
        }
        if matches_serial {
            return 2;
        }
        if !expected_type.is_empty() && pattern.starts_with(&expected_type) {
            return 3;
        }
        4
    };
    patterns.sort_by_key(priority);

    let mut attempts = 0;
    let mut last_error: Option<Error> = None;
    'pattern_loop: for pattern in patterns.iter().take(5) {
        let serials = vnpt_fetch_serials(ctx, &base, &resolved_tax, pattern).await;
        let mut serials_to_try = Vec::new();
        if !cleaned_serial.is_empty() {
            serials_to_try.push(cleaned_serial.clone());
            for s in serials
                .iter()
                .filter(|s| !s.is_empty() && **s != cleaned_serial)
                .take(2)
            {
                serials_to_try.push(s.clone());
            }
        } else {
            for s in serials.iter().filter(|s| !s.is_empty()).take(2) {
                serials_to_try.push(s.clone());
            }
        }
        if serials_to_try.is_empty() {
            serials_to_try.push(String::new());
        }
        for serial in serials_to_try {
            if attempts >= 8 {
                break 'pattern_loop;
            }
            attempts += 1;
            match vnpt_portal_search(ctx, invoice, &base, &resolved_tax, pattern, &serial).await {
                Ok(pdf) => return Ok(pdf),
                Err(err @ Error::Provider(_)) => {
                    last_error = Some(err);
                    continue;
                }
                Err(err) => {
                    last_error = Some(err);
                }
            }
        }
    }
    Err(last_error
        .unwrap_or_else(|| Error::Provider("VNPT: could not download invoice PDF".into())))
}

async fn vnpt_fetch_patterns(ctx: &DownloadContext, base: &str, tax_code: &str) -> Vec<String> {
    let resp = ctx
        .client
        .post(format!("{base}/Portal/GetPatternAndSerial/"))
        .header(USER_AGENT, UA_CHROME)
        .header(
            CONTENT_TYPE,
            "application/x-www-form-urlencoded; charset=UTF-8",
        )
        .header("X-Requested-With", "XMLHttpRequest")
        .header(ORIGIN, base)
        .header(REFERER, format!("{base}/Portal/Index"))
        .form(&[("TaxCode", tax_code)])
        .send()
        .await;
    let Ok(resp) = resp else { return Vec::new() };
    let Ok(bytes) = resp.bytes().await else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    value
        .get("lstpattern")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

async fn vnpt_fetch_serials(
    ctx: &DownloadContext,
    base: &str,
    tax_code: &str,
    pattern: &str,
) -> Vec<String> {
    let resp = ctx
        .client
        .post(format!("{base}/Portal/GetSerial/"))
        .header(USER_AGENT, UA_CHROME)
        .header(
            CONTENT_TYPE,
            "application/x-www-form-urlencoded; charset=UTF-8",
        )
        .header("X-Requested-With", "XMLHttpRequest")
        .header(ORIGIN, base)
        .header(REFERER, format!("{base}/Portal/Index"))
        .form(&[("ComTaxCode", tax_code), ("Pattern", pattern)])
        .send()
        .await;
    let Ok(resp) = resp else { return Vec::new() };
    let Ok(bytes) = resp.bytes().await else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    value
        .get("lstserial")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

async fn vnpt_portal_search(
    ctx: &DownloadContext,
    invoice: &Invoice,
    base: &str,
    code_tax: &str,
    pattern: &str,
    serial: &str,
) -> Result<Vec<u8>> {
    let max_attempts = 2;
    for attempt in 1..=max_attempts {
        let result: Result<Vec<u8>> = async {
            let index_url = format!("{base}/Portal/Index");
            let page = ctx.get_bytes(
                    &index_url,
                    None,
                    Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
                )
                .await?;
            let page_html = String::from_utf8_lossy(&page);
            let token = hidden_input(&page_html, "__RequestVerificationToken").ok_or_else(
                || Error::Provider("VNPT: CSRF token not found".into()),
            )?;
            let captcha_bytes = ctx.get_bytes(
                    &format!("{base}/Captcha/Show"),
                    Some(&index_url),
                    Some("image/*,*/*"),
                )
                .await?;
            let captcha = solve_text(&ctx.client, &ctx.captcha, &captcha_bytes).await?;
            let inv_no = invoice.shdon.trim().trim_start_matches('0');
            let customer_name = if !invoice.nmmst.trim().is_empty() {
                invoice.nmmst.trim().to_string()
            } else if !invoice.nmten.trim().is_empty() {
                invoice.nmten.trim().to_string()
            } else if !invoice.nmtnmua.trim().is_empty() {
                invoice.nmtnmua.trim().to_string()
            } else {
                find_extra(invoice, "tenkhachhang")
                    .or_else(|| find_extra(invoice, "tên khách hàng"))
                    .unwrap_or_else(|| "Khách hàng".to_string())
            };
            let resp = ctx.client
                .post(&index_url)
                .header(USER_AGENT, UA_CHROME)
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(ORIGIN, base)
                .header(REFERER, &index_url)
                .form(&[
                    ("__RequestVerificationToken", token.as_str()),
                    ("slTracuu", "1"),
                    ("Fkey", ""),
                    ("CodeTax", code_tax),
                    ("Pattern", pattern),
                    ("Serial", serial),
                    ("InvNo", inv_no),
                    ("nameCus", customer_name.as_str()),
                    ("captch", captcha.as_str()),
                    ("checkInvType", "0"),
                ])
                .send()
                .await?;
            let bytes = ctx.response_bytes(resp, "VNPT Portal search").await?;
            let html = String::from_utf8_lossy(&bytes).to_string();
            if html.contains("Mã xác thực không chính xác")
                || html.contains("Mã bảo mật")
                || html.contains("mã xác thực")
            {
                return Err(Error::Captcha("VNPT wrong captcha".into()));
            }
            let re = regex::Regex::new(
                r#"(?:showDetailInv|ajxCallv2|ajxCallToken|ajxCall)\('([^']+)',\s*'([^']+)',\s*'([^']+)'(?:,\s*'([^']*)')?\)"#,
            )
            .expect("regex");
            let captures = re.captures(&html).ok_or_else(|| {
                let lower = html.to_lowercase();
                if lower.contains("không tìm thấy") || lower.contains("không tồn tại") {
                    Error::Provider(format!(
                        "VNPT: invoice not found (pattern={pattern}, serial={serial})"
                    ))
                } else {
                    Error::Provider(format!(
                        "VNPT: invoice detail not found in search response: {}",
                        preview_text(html.as_bytes())
                    ))
                }
            })?;
            let raw_id = captures.get(1).map(|m| m.as_str()).unwrap_or("");
            let res_pattern = captures.get(2).map(|m| m.as_str()).unwrap_or("");
            let com_id = captures.get(3).map(|m| m.as_str()).unwrap_or("");
            let fkey = captures.get(4).map(|m| m.as_str()).unwrap_or("");
            let id_invoice = percent_decode(raw_id);
            let preview_form: Vec<(&str, String)> = vec![
                ("idInvoice", id_invoice),
                ("pattern", res_pattern.to_string()),
                ("nameCus", customer_name.clone()),
                ("comId", com_id.to_string()),
            ]
            .into_iter()
            .chain(
                (!fkey.is_empty()).then(|| ("fkey", fkey.to_string())),
            )
            .collect();
            let mut check_code: Option<String> = None;
            for endpoint in ["ajxPreview", "ajxPreviewv2"] {
                let resp = ctx.client
                    .post(format!("{base}/Share/{endpoint}"))
                    .header(USER_AGENT, UA_CHROME)
                    .header(
                        CONTENT_TYPE,
                        "application/x-www-form-urlencoded; charset=UTF-8",
                    )
                    .header("X-Requested-With", "XMLHttpRequest")
                    .header(REFERER, &index_url)
                    .form(&preview_form)
                    .send()
                    .await;
                if let Ok(resp) = resp {
                    if let Ok(body) = resp.bytes().await {
                        if let Ok(value) = serde_json::from_slice::<Value>(&body) {
                            if let Some(code) = value.get("checkCode").and_then(|v| v.as_str()) {
                                if !code.trim().is_empty() {
                                    check_code = Some(code.to_string());
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            if check_code.is_none() {
                check_code = vnpt_row_hidden_check_code(&html);
            }
            let check_code = check_code.ok_or_else(|| {
                Error::Provider("VNPT: failed to get checkCode from ajxPreview".into())
            })?;
            let download_url = format!(
                "{base}/Share/DownloadPDF?pattern={}&comid={}&idInvoice={}",
                percent_encode(res_pattern),
                percent_encode(com_id),
                percent_encode(&check_code)
            );
            let resp = ctx.client
                .get(&download_url)
                .header(USER_AGENT, UA_CHROME)
                .header(REFERER, &index_url)
                .send()
                .await?;
            let bytes = ctx.response_bytes(resp, "VNPT Portal download").await?;
            let is_html_or_empty = bytes.is_empty()
                || (bytes.len() < 500 && bytes.first() == Some(&b'<'));
            if is_html_or_empty && !fkey.is_empty() {
                let url = format!(
                    "{base}/HomeNoLogin/downloadPDF?checkCode={}&fkey={}",
                    percent_encode(&check_code),
                    percent_encode(fkey)
                );
                let bytes = ctx.get_bytes(&url, Some(&index_url), Some("application/pdf,*/*"))
                    .await?;
                return ensure_pdf(bytes, "VNPT");
            }
            ensure_pdf(bytes, "VNPT")
        }
        .await;
        match result {
            Ok(pdf) => return Ok(pdf),
            Err(Error::Captcha(_)) if attempt < max_attempts => continue,
            Err(err) => return Err(err),
        }
    }
    Err(Error::Captcha("VNPT max captcha retries exceeded".into()))
}

pub struct VnptProvider;
impl InvoiceProvider for VnptProvider {
    fn name(&self) -> &'static str {
        "VNPT"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        if invoice.msttcgp.trim().starts_with("0100684378")
            || invoice.tvandnkntt.trim().starts_with("0100684378")
            || invoice.provider.to_lowercase().contains("vnpt")
            || invoice.provider_lookup_url.contains("vnpt-invoice")
        {
            return true;
        }
        if invoice.msttcgp.trim().is_empty() && invoice.tvandnkntt.trim().is_empty() {
            return vnpt_seller_mapping(invoice.nbmst.trim());
        }
        false
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        !invoice.nbmst.trim().is_empty()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        let url = vnpt_lookup_base(invoice)
            .unwrap_or_else(|| "https://portal-hst.vnpt-invoice.com.vn".to_string());
        let mhdon = invoice.mhdon.trim();
        let code = if !mhdon.is_empty() && mhdon != "null" && mhdon != "undefined" {
            Some(mhdon.to_string())
        } else {
            find_extra(invoice, "extra").or_else(|| lookup_code(invoice))
        };
        ProviderLookupInfo {
            url: Some(url),
            code,
            info: None,
            browser_download_url: None,
        }
    }
    fn download<'a>(
        &'a self,
        ctx: &'a DownloadContext,
        invoice: &'a Invoice,
        _jwt: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<u8>>> {
        Box::pin(download_vnpt(ctx, invoice))
    }
}

fn vnpt_seller_mapping(nbmst: &str) -> bool {
    use crate::vnpt_data::{
        find_matching_mst, VNPT_LINKS, VNPT_MST_MAP, VNPT_PREFIX_MAP, VNPT_TIER1_MAP,
    };
    !nbmst.is_empty()
        && (find_matching_mst(VNPT_MST_MAP, nbmst).is_some()
            || find_matching_mst(VNPT_LINKS, nbmst).is_some()
            || find_matching_mst(VNPT_PREFIX_MAP, nbmst).is_some()
            || find_matching_mst(VNPT_TIER1_MAP, nbmst).is_some())
}

fn vnpt_lookup_base(invoice: &Invoice) -> Option<String> {
    use crate::vnpt_data::{
        find_matching_mst, VNPT_LINKS, VNPT_MST_MAP, VNPT_PREFIX_MAP, VNPT_TIER1_MAP,
    };
    let nbmst = invoice.nbmst.trim();
    if let Some((_, value)) = find_matching_mst(VNPT_MST_MAP, nbmst) {
        if value.starts_with("http") {
            return Some(value.to_string());
        }
        return Some(format!("https://{value}-tt78.vnpt-invoice.com.vn"));
    }
    if let Some((_, link)) = find_matching_mst(VNPT_LINKS, nbmst) {
        return Some(link.to_string());
    }
    if let Some((_, value)) = find_matching_mst(VNPT_PREFIX_MAP, nbmst) {
        if value.starts_with("http") {
            return Some(value.to_string());
        }
        return Some(format!("https://{value}-tt78.vnpt-invoice.com.vn"));
    }
    if let Some((_, prefix)) = find_matching_mst(VNPT_TIER1_MAP, nbmst) {
        if prefix.starts_with("http") {
            return Some(prefix.to_string());
        }
        return Some(format!("https://{prefix}-tt78.vnpt-invoice.com.vn"));
    }
    if !nbmst.is_empty() {
        return Some(format!("https://{nbmst}-tt78.vnpt-invoice.com.vn"));
    }
    None
}

fn vnpt_row_hidden_check_code(html: &str) -> Option<String> {
    let tr_re = regex::Regex::new(r"(?is)<tr\b[^>]*>[\s\S]*?</tr>").ok()?;
    let input_re = regex::Regex::new(r"(?is)<input\b[^>]*>").ok()?;
    for row in tr_re.find_iter(html) {
        for input in input_re.find_iter(row.as_str()) {
            let tag = input.as_str();
            let is_hidden = attr_value(tag, "type")
                .map(|v| v.eq_ignore_ascii_case("hidden"))
                .unwrap_or(false);
            if !is_hidden {
                continue;
            }
            if let Some(value) = attr_value(tag, "value") {
                if value.len() > 20 {
                    return Some(value);
                }
            }
        }
    }
    None
}

fn extract_href_containing(html: &str, needle: &str) -> Option<String> {
    let re = regex::Regex::new(r#"(?is)<a\b[^>]*\bhref\s*=\s*(?:"([^"]*)"|'([^']*)')"#).ok()?;
    for caps in re.captures_iter(html) {
        let raw = caps.get(1).or_else(|| caps.get(2))?.as_str();
        let href = html_unescape(raw);
        if href.contains(needle) {
            return Some(href);
        }
    }
    None
}

fn resolve_url(base: &str, href: &str) -> Result<String> {
    if href.starts_with("http://") || href.starts_with("https://") {
        return Ok(href.to_string());
    }
    let base_url = url::Url::parse(base)?;
    Ok(base_url.join(href)?.to_string())
}

fn parent_mst(mst: &str) -> String {
    let re = regex::Regex::new(r"^(\d{10})-\d{3}$").expect("regex");
    re.captures(mst.trim())
        .map(|c| c[1].to_string())
        .unwrap_or_default()
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
