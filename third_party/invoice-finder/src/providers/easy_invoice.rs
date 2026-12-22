use super::prelude::*;

async fn download_easy_invoice(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let fkey = find_extra(invoice, "fkey")
        .or_else(|| find_extra(invoice, "matracuu"))
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("EasyInvoice".into()))?;
    let mst = invoice.nbmst.trim().to_string();
    let amount = invoice.tgtttbso.map(format_amount).unwrap_or_default();
    let base = easy_invoice_base(invoice);
    match easy_invoice_with_base(ctx, &fkey, &mst, &amount, &base).await {
        Ok(pdf) => Ok(pdf),
        Err(err) if base != "https://tracuu.easyinvoice.vn" => {
            easy_invoice_with_base(ctx, &fkey, &mst, &amount, "https://tracuu.easyinvoice.vn")
                .await
                .map_err(|_| err)
        }
        Err(err) => Err(err),
    }
}

async fn easy_invoice_with_base(
    ctx: &DownloadContext,
    fkey: &str,
    mst: &str,
    amount: &str,
    base: &str,
) -> Result<Vec<u8>> {
    let max_attempts = 5;
    let mut last_error: Option<Error> = None;
    for attempt in 1..=max_attempts {
        let result: Result<Vec<u8>> = async {
            let index_url = format!("{base}/Search/Index");
            let _ = ctx
                .get_bytes(
                    &index_url,
                    None,
                    Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
                )
                .await?;
            let captcha_bytes = ctx
                .get_bytes(
                    &format!("{base}/Captcha/Show"),
                    Some(&index_url),
                    Some("image/*,*/*"),
                )
                .await?;
            let raw = solve_text(&ctx.client, &ctx.captcha, &captcha_bytes).await?;
            let cleaned: String = raw
                .chars()
                .map(clean_digit_char)
                .filter(|c| c.is_ascii_digit())
                .collect();
            let captcha = if cleaned.len() == 4 {
                cleaned
            } else {
                raw.trim().to_string()
            };
            let is_seller_portal = base.contains("hd.easyinvoice.com.vn")
                || (base != "https://tracuu.easyinvoice.vn"
                    && !base.contains("tracuu.easyinvoice.vn"));
            let mut form: Vec<(&str, String)> = vec![
                ("typeSearch", String::new()),
                ("FKey", fkey.to_string()),
                ("Capcha", captcha),
            ];
            if !is_seller_portal {
                form.push(("TaxCode", mst.to_string()));
                if !amount.is_empty() {
                    form.push(("Amount", amount.to_string()));
                }
            }
            let resp = ctx
                .client
                .post(format!("{base}/Search/Search"))
                .header(USER_AGENT, UA_CHROME)
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(REFERER, &index_url)
                .form(&form)
                .send()
                .await?;
            let bytes = ctx.response_bytes(resp, "EasyInvoice search").await?;
            let html = String::from_utf8_lossy(&bytes).to_string();
            if is_wrong_captcha_easy(&html) {
                return Err(Error::Captcha("EasyInvoice wrong captcha".into()));
            }
            let token = extract_easy_pdf_token(&html).ok_or_else(|| {
                Error::Provider("EasyInvoice: invoice not found on this portal".into())
            })?;
            let referer = format!("{base}/Search/Search");
            if let Ok(resp) = ctx
                .client
                .get(format!(
                    "{base}/Invoice/DownloadPdfAndFileAttach?token={}",
                    percent_encode(&token)
                ))
                .header(USER_AGENT, UA_CHROME)
                .header(REFERER, &referer)
                .send()
                .await
            {
                if resp.status().is_success() {
                    let body = resp.bytes().await?.to_vec();
                    if let Ok(pdf) = ensure_pdf(body, "EasyInvoice direct") {
                        return Ok(pdf);
                    }
                }
            }
            let invoice_html = extract_easy_invoice_html(&html)?;
            let cleaned_html = clean_img_cancel(&invoice_html);
            let html_b64 =
                base64::engine::general_purpose::STANDARD.encode(cleaned_html.as_bytes());
            let resp = ctx
                .client
                .post(format!(
                    "{base}/Invoice/DownloadPdfAndFileAttachFromAvailableHtml"
                ))
                .header(USER_AGENT, UA_CHROME)
                .header(
                    CONTENT_TYPE,
                    "application/x-www-form-urlencoded; charset=UTF-8",
                )
                .header(REFERER, &referer)
                .form(&[("token", token.as_str()), ("html", html_b64.as_str())])
                .send()
                .await?;
            let body = ctx.response_bytes(resp, "EasyInvoice html-to-pdf").await?;
            let value: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
            if value.get("fileGuid").and_then(|v| v.as_str()).is_none() {
                if let Some(msg) = value.get("msg").and_then(|v| v.as_str()) {
                    return Err(Error::Provider(format!(
                        "EasyInvoice DownloadPdf error: {msg}"
                    )));
                }
                return Err(Error::Provider(
                    "EasyInvoice: fileGuid not found in DownloadPdf response".into(),
                ));
            }
            let file_guid = value.get("fileGuid").and_then(|v| v.as_str()).unwrap_or("");
            let file_name = value.get("fileName").and_then(|v| v.as_str()).unwrap_or("");
            let zip_bytes = ctx
                .get_bytes(
                    &format!(
                        "{base}/Invoice/Download?fileGuid={}&fileName={}",
                        percent_encode(file_guid),
                        percent_encode(file_name)
                    ),
                    Some(&referer),
                    Some("application/zip,*/*"),
                )
                .await?;
            ensure_pdf(zip_bytes, "EasyInvoice")
        }
        .await;
        match result {
            Ok(pdf) => return Ok(pdf),
            Err(Error::Captcha(_)) if attempt < max_attempts => {
                last_error = Some(Error::Captcha(
                    "EasyInvoice max captcha retries exceeded".into(),
                ));
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Err(err) => return Err(err),
        }
    }
    Err(last_error
        .unwrap_or_else(|| Error::Captcha("EasyInvoice max captcha retries exceeded".into())))
}

pub struct EasyInvoiceProvider;
impl InvoiceProvider for EasyInvoiceProvider {
    fn name(&self) -> &'static str {
        "Easy invoice"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        is_easy_invoice(invoice)
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        find_extra(invoice, "fkey").is_some()
            || find_extra(invoice, "matracuu").is_some()
            || lookup_code(invoice).is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some(format!("{}/Search/Index", easy_invoice_base(invoice))),
            code: find_extra(invoice, "fkey").or_else(|| find_extra(invoice, "matracuu")),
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
        Box::pin(download_easy_invoice(ctx, invoice))
    }
}

fn is_easy_invoice(invoice: &Invoice) -> bool {
    let mst = invoice.provider_mst();
    if mst == "0105987432" || invoice.tvandnkntt.trim() == "0105987432" {
        return true;
    }
    if invoice.tentvandnkntt.trim() == "tvan_softdreams" {
        return true;
    }
    find_extra(invoice, "portallink")
        .map(|v| v.to_lowercase().contains("easyinvoice."))
        .unwrap_or(false)
}

fn easy_invoice_base(invoice: &Invoice) -> String {
    if let Some(link) = find_extra(invoice, "portallink") {
        let trimmed = link.trim().trim_end_matches('/');
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            return trimmed.to_string();
        }
        return format!("http://{}", trimmed.trim_start_matches('/'));
    }
    "https://tracuu.easyinvoice.vn".to_string()
}

fn format_amount(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

fn clean_digit_char(c: char) -> char {
    match c {
        'o' | 'O' => '0',
        'l' | 'I' | 'i' | 'L' | '|' => '1',
        'z' | 'Z' => '2',
        'e' | 'E' => '3',
        'a' | 'A' => '4',
        's' | 'S' => '5',
        'b' | 'G' => '6',
        't' | 'T' => '7',
        'B' => '8',
        'g' | 'q' => '9',
        other => other,
    }
}

fn is_wrong_captcha_easy(html: &str) -> bool {
    [
        "Nhập đúng mã capcha",
        "Nhập đúng mã captcha",
        "Mã xác thực không chính xác",
        "Mã kiểm tra không đúng",
        "Mã Captcha không đúng",
        "Mã capcha không đúng",
    ]
    .iter()
    .any(|s| html.contains(s))
}

fn extract_easy_pdf_token(html: &str) -> Option<String> {
    let patterns = [
        r#"(?is)showInv\s*\([\s\S]*?,\s*['"]([A-Za-z0-9+/=]{20,})['"]\s*\)"#,
        r#"(?is)showInv\s*\([\s\S]*?\bmodel\s*,\s*'([^']*)'"#,
        r#"(?is)showInv\s*\([\s\S]*?,\s*'([A-Za-z0-9+/=]{30,})'"#,
    ];
    for pattern in patterns {
        if let Ok(re) = regex::Regex::new(pattern) {
            if let Some(caps) = re.captures(html) {
                if let Some(m) = caps.get(1) {
                    let value = m.as_str().trim();
                    if !value.is_empty() {
                        return Some(value.to_string());
                    }
                }
            }
        }
    }
    None
}

fn extract_easy_invoice_html(raw: &str) -> Result<String> {
    let input_re = regex::Regex::new(r"(?is)<input\b[^>]*>").expect("regex");
    for m in input_re.find_iter(raw) {
        let tag = m.as_str();
        if attr_value(tag, "id")
            .map(|v| v.eq_ignore_ascii_case("InvData"))
            .unwrap_or(false)
        {
            if let Some(value) = attr_value(tag, "value") {
                let decoded = html_unescape(&value);
                if let Ok(parsed) = serde_json::from_str::<Value>(&decoded) {
                    if let Some(s) = parsed.get("str").and_then(|v| v.as_str()) {
                        if !s.is_empty() {
                            return Ok(s.to_string());
                        }
                    }
                }
                if decoded.trim_start().starts_with('<') {
                    return Ok(decoded);
                }
            }
        }
    }
    if let Ok(re) =
        regex::Regex::new(r#"(?is)data\s*=\s*\{\s*['"]str['"]\s*:\s*['"]([\s\S]*?)['"]\s*[,}]"#)
    {
        if let Some(caps) = re.captures(raw) {
            let quoted = format!("\"{}\"", &caps[1]);
            if let Ok(s) = serde_json::from_str::<String>(&quoted) {
                return Ok(s);
            }
        }
    }
    if let Ok(re) = regex::Regex::new(r#"(?s)"str"\s*:\s*"((?:[^"\\]|\\.)*)""#) {
        if let Some(caps) = re.captures(raw) {
            let escaped = &caps[1];
            let quoted = format!("\"{escaped}\"");
            return Ok(
                serde_json::from_str::<String>(&quoted).unwrap_or_else(|_| escaped.to_string())
            );
        }
    }
    Err(Error::Provider("EasyInvoice: HTML string not found".into()))
}

fn clean_img_cancel(html: &str) -> String {
    let re = regex::Regex::new(r#"(?is)<img\b[^>]*id=["']imgCancel["'][^>]*>"#).expect("regex");
    re.replace_all(html, "").to_string()
}
