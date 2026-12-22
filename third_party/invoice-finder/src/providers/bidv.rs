use super::prelude::*;

const BASE_URL: &str = "https://einvoice.bidv.com.vn";

fn format_bidv_amount(value: &str) -> Option<String> {
    let mut cleaned: String = value
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-'))
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    let thousand_dot = regex::Regex::new(r"^-?\d{1,3}(\.\d{3})+$").ok()?;
    let thousand_comma = regex::Regex::new(r"^-?\d{1,3}(,\d{3})+$").ok()?;
    let decimal_comma = regex::Regex::new(r"^-?\d+,\d{1,2}$").ok()?;
    if thousand_dot.is_match(&cleaned) {
        cleaned = cleaned.replace('.', "");
    } else if thousand_comma.is_match(&cleaned) {
        cleaned = cleaned.replace(',', "");
    } else if decimal_comma.is_match(&cleaned) {
        cleaned = cleaned.replacen(',', ".", 1);
    }
    let num: f64 = cleaned.parse().ok()?;
    if !num.is_finite() {
        return None;
    }
    if num.fract() == 0.0 {
        Some(format!("{num:.0}"))
    } else {
        let s = format!("{num:.2}");
        Some(s.trim_end_matches('0').trim_end_matches('.').to_string())
    }
}

fn bidv_amount_candidates(invoice: &Invoice) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();
    let mut push = |raw: &str| {
        if let Some(formatted) = format_bidv_amount(raw) {
            if !candidates.contains(&formatted) {
                candidates.push(formatted.clone());
            }
            if let Ok(num) = formatted.parse::<f64>() {
                let rounded = format!("{:.0}", num.round());
                if rounded != "NaN" && !candidates.contains(&rounded) {
                    candidates.push(rounded);
                }
            }
        }
    };
    if let Some(total) = invoice.tgtttbso {
        push(&format!("{total}"));
    }
    let keys = [
        "tongtien", "tongcong", "ttoan", "amount", "total", "tgtttbso",
    ];
    for field in invoice.cttkhac.iter().chain(invoice.ttkhac.iter()) {
        let key = normalize_key(&field.ttruong);
        if keys.contains(&key.as_str()) && !field.dlieu.trim().is_empty() {
            push(field.dlieu.trim());
        }
    }
    candidates
}

fn extract_bidv_error(html: &str) -> Option<String> {
    let re =
        regex::Regex::new(r#"(?is)class=["'][^"']*errorbox[^"']*["'][^>]*>(.*?)</div>"#).ok()?;
    let raw = re.captures(html)?.get(1)?.as_str();
    let tag_re = regex::Regex::new(r"(?is)<[^>]+>").ok()?;
    let text = tag_re.replace_all(raw, " ").trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn extract_bidv_check_code(html: &str) -> Option<String> {
    let re =
        regex::Regex::new(r#"(?is)<a\b[^>]*href\s*=\s*["']([^"']*checkCode=[^"']*)["']"#).ok()?;
    let href = re.captures(html)?.get(1)?.as_str();
    let url = url::Url::parse("https://example.com")
        .ok()?
        .join(href)
        .ok()?;
    url.query_pairs()
        .find(|(k, _)| k == "checkCode")
        .map(|(_, v)| v.into_owned())
}

async fn download_bidv(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let nbmst = invoice.nbmst.trim();
    if nbmst.is_empty() {
        return Err(Error::MissingField("nbmst for BIDV"));
    }
    let index_url = format!("{BASE_URL}/SearchInvoicebycode/Index");
    let page = ctx
        .get_bytes(
            &index_url,
            None,
            Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        )
        .await?;
    let page_html = String::from_utf8_lossy(&page);
    if hidden_input(&page_html, "__RequestVerificationToken").is_none() {
        return Err(Error::Provider("BIDV: CSRF token not found".into()));
    }

    let pattern_resp = ctx
        .client
        .post(format!("{BASE_URL}/SearchInvoicebycode/getPattern/"))
        .header(USER_AGENT, UA_CHROME)
        .header(
            CONTENT_TYPE,
            "application/x-www-form-urlencoded; charset=UTF-8",
        )
        .header("X-Requested-With", "XMLHttpRequest")
        .header(ORIGIN, BASE_URL)
        .header(REFERER, &index_url)
        .form(&[("comtaxcode", nbmst)])
        .send()
        .await?;
    let pattern_bytes = ctx.response_bytes(pattern_resp, "BIDV patterns").await?;
    let pattern_value: Value = serde_json::from_slice(&pattern_bytes).unwrap_or_else(|_| json!({}));
    let mut patterns: Vec<String> = pattern_value
        .get("lstAllpattern")
        .or_else(|| pattern_value.get("lstpattern"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let resolved_khmshdon = {
        let kh = invoice.khmshdon.trim();
        if !kh.is_empty() {
            kh.to_string()
        } else if let Some(first) = invoice.khhdon.trim().chars().next() {
            format!("{first}/001")
        } else {
            "1/001".to_string()
        }
    };
    if patterns.is_empty() {
        patterns.push(resolved_khmshdon);
    } else if !invoice.khmshdon.trim().is_empty()
        && !patterns.iter().any(|p| p == invoice.khmshdon.trim())
    {
        patterns.insert(0, invoice.khmshdon.trim().to_string());
    }

    let is_specific_error = |err: &Error| -> bool {
        let msg = err.to_string();
        msg.contains("Search failed:") || msg.contains("Invoice not found")
    };
    let mut last_error: Option<Error> = None;
    for pattern in &patterns {
        for attempt in 1..=3 {
            let page_attempt = ctx
                .get_bytes(
                    &index_url,
                    None,
                    Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
                )
                .await?;
            let page_attempt_html = String::from_utf8_lossy(&page_attempt);
            let Some(token) = hidden_input(&page_attempt_html, "__RequestVerificationToken") else {
                return Err(Error::Provider("BIDV: CSRF token not found".into()));
            };
            match bidv_get_invoice_pdf(ctx, invoice, &token, pattern).await {
                Ok(pdf) => return Ok(pdf),
                Err(Error::Captcha(_)) if attempt < 3 => continue,
                Err(err) => {
                    let specific = is_specific_error(&err);
                    if specific {
                        if last_error
                            .as_ref()
                            .map(|prev| !is_specific_error(prev))
                            .unwrap_or(true)
                        {
                            last_error = Some(err);
                        }
                        break;
                    }
                    return Err(err);
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| Error::Provider("BIDV: download failed".into())))
}

async fn bidv_get_invoice_pdf(
    ctx: &DownloadContext,
    invoice: &Invoice,
    token: &str,
    pattern: &str,
) -> Result<Vec<u8>> {
    let base_url = BASE_URL;
    let index_url = format!("{base_url}/SearchInvoicebycode/Index");
    let inv_no = invoice.shdon.trim().trim_start_matches('0');
    let mut serial = invoice.khhdon.trim().to_string();
    if serial.chars().count() == 7
        && serial
            .chars()
            .next()
            .is_some_and(|c| ('1'..='6').contains(&c))
    {
        serial = serial.chars().skip(1).collect();
    }
    let mut amounts = bidv_amount_candidates(invoice);
    if amounts.is_empty() {
        amounts.push(String::new());
    }
    let mut search_html = String::new();
    let mut amount_error = String::new();
    for amount in &amounts {
        let captcha_bytes = ctx
            .get_bytes(
                &format!("{base_url}/Captcha/Show"),
                Some(&index_url),
                Some("image/*,*/*"),
            )
            .await?;
        let captcha = solve_text(&ctx.client, &ctx.captcha, &captcha_bytes).await?;
        let resp = ctx
            .client
            .post(&index_url)
            .header(USER_AGENT, UA_CHROME)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(ORIGIN, base_url)
            .header(REFERER, &index_url)
            .form(&[
                ("__RequestVerificationToken", token),
                ("Comtaxcode", invoice.nbmst.trim()),
                ("Pattern", pattern),
                ("Serial", serial.as_str()),
                ("SoHD", inv_no),
                ("strFkey", ""),
                ("tongTien", amount.as_str()),
                ("captch", captcha.trim()),
                ("submit", ""),
            ])
            .send()
            .await?;
        let bytes = ctx.response_bytes(resp, "BIDV search").await?;
        let html = String::from_utf8_lossy(&bytes).to_string();
        if html.contains("Mã xác thực không chính xác")
            || html.contains("Mã xác nhận không đúng")
            || html.contains("Mã xác nhận không chính xác")
            || html.contains("Mã bảo mật không đúng")
            || html.contains("Mã bảo mật không chính xác")
        {
            return Err(Error::Captcha("BIDV wrong captcha".into()));
        }
        if html.contains("Số tiền không đúng") {
            amount_error = "Số tiền không đúng!!!".to_string();
            continue;
        }
        search_html = html;
        break;
    }
    if search_html.is_empty() {
        return Err(Error::Provider(format!(
            "Search failed: {}",
            if amount_error.is_empty() {
                "Không tìm thấy hóa đơn"
            } else {
                amount_error.as_str()
            }
        )));
    }
    let re = regex::Regex::new(
        r"(?is)showDetailInv(?:oice)?\('([^']+)',\s*'([^']+)',\s*'([^']+)',\s*'([^']+)'\)",
    )
    .expect("regex");
    if let Some(captures) = re.captures(&search_html) {
        let id_invoice = captures.get(1).map(|m| m.as_str()).unwrap_or("");
        let res_pattern = captures.get(2).map(|m| m.as_str()).unwrap_or("");
        let com_id = captures.get(3).map(|m| m.as_str()).unwrap_or("");
        let preview_form: Vec<(&str, &str)> = vec![
            ("idInvoice", id_invoice),
            ("pattern", res_pattern),
            ("nameCus", invoice.nmten.trim()),
            ("comId", com_id),
        ];
        let mut check_code: Option<String> = None;
        let mut check_error = String::new();
        for endpoint in [
            format!("{base_url}/Share/ajxPreview"),
            format!("{base_url}/SearchInvoicebycode/ajxPreview"),
        ] {
            let resp = ctx
                .client
                .post(&endpoint)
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
                if let Ok(body) = ctx.response_bytes(resp, "BIDV preview").await {
                    if let Ok(value) = serde_json::from_slice::<Value>(&body) {
                        if let Some(code) = value.get("checkCode").and_then(Value::as_str) {
                            if !code.trim().is_empty() {
                                check_code = Some(code.to_string());
                                break;
                            }
                        }
                        check_error = preview_text(&body);
                    }
                }
            }
        }
        let check_code = check_code.ok_or_else(|| {
            Error::Provider(format!(
                "BIDV: failed to get checkCode from ajxPreview: {check_error}"
            ))
        })?;
        let query = format!(
            "pattern={}&comid={}&idInvoice={}",
            percent_encode(res_pattern),
            percent_encode(com_id),
            percent_encode(&check_code)
        );
        if let Ok(bytes) = ctx
            .get_bytes(
                &format!("{base_url}/Share/DownloadPDF?{query}"),
                Some(&index_url),
                Some("application/pdf,*/*"),
            )
            .await
        {
            if bytes.len() > 1000 {
                return ensure_pdf(bytes, "BIDV");
            }
        }
        let bytes = ctx
            .get_bytes(
                &format!("{base_url}/SearchInvoicebycode/DownloadPDF?{query}"),
                Some(&index_url),
                Some("application/pdf,*/*"),
            )
            .await?;
        return ensure_pdf(bytes, "BIDV");
    }

    if let Some(check_code) = extract_bidv_check_code(&search_html) {
        for download_path in [
            format!(
                "{base_url}/Invoice/Download?checkCode={}",
                percent_encode(&check_code)
            ),
            format!(
                "{base_url}/SearchInvoicebycode/DownloadXml?checkCode={}",
                percent_encode(&check_code)
            ),
        ] {
            if let Ok(bytes) = ctx
                .get_bytes(
                    &download_path,
                    Some(&index_url),
                    Some("application/pdf, application/zip, */*"),
                )
                .await
            {
                if let Ok(pdf) = ensure_pdf(bytes, "BIDV") {
                    return Ok(pdf);
                }
            }
        }
        let resp = ctx
            .client
            .post(format!("{base_url}/SearchInvoicebycode/ajxPreview"))
            .header(USER_AGENT, UA_CHROME)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(REFERER, &index_url)
            .form(&[("checkCode", check_code.as_str())])
            .send()
            .await?;
        let body = ctx.response_bytes(resp, "BIDV checkCode preview").await?;
        let value: Value = serde_json::from_slice(&body)
            .map_err(|e| Error::UnexpectedResponse(format!("BIDV preview invalid JSON: {e}")))?;
        if let Some(html) = value.get("str").and_then(Value::as_str) {
            if !html.trim().is_empty() {
                let pdf = ctx.render_html_to_pdf(html).await?;
                return ensure_pdf(pdf, "BIDV");
            }
        }
        return Err(Error::Provider(format!(
            "BIDV: preview did not contain HTML: {}",
            preview_text(&body)
        )));
    }

    if let Some(error_text) = extract_bidv_error(&search_html) {
        let lower = error_text.to_lowercase();
        if lower.contains("không tìm thấy") || lower.contains("không tồn tại") {
            return Err(Error::Provider("Invoice not found".into()));
        }
        return Err(Error::Provider(format!("Search failed: {error_text}")));
    }
    let lower = search_html.to_lowercase();
    if lower.contains("không tìm thấy thông tin hóa đơn") || lower.contains("không tồn tại")
    {
        return Err(Error::Provider("Invoice not found".into()));
    }
    Err(Error::Provider(
        "BIDV: could not find showDetailInv or checkCode link in response".into(),
    ))
}

pub struct BidvProvider;
impl InvoiceProvider for BidvProvider {
    fn name(&self) -> &'static str {
        "BIDV"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.nbmst.trim().starts_with("0100150619")
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some(BASE_URL.to_string()),
            code: {
                let v = invoice.mhdon.trim();
                (!v.is_empty()).then(|| v.to_string())
            },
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
        Box::pin(download_bidv(ctx, invoice))
    }
}
