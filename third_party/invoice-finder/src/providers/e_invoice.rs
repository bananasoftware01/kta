use super::prelude::*;

const BASE_URL: &str = "https://einvoice.vn";
const LOOKUP_URL: &str = "https://einvoice.vn/tra-cuu";
const FALLBACK_BASE_URL: &str = "https://tracuutvan.einvoice.com.vn";
const FALLBACK_LOOKUP_URL: &str = "https://tracuutvan.einvoice.com.vn/tra-cuu-hoa-don";

fn einvoice_code(invoice: &Invoice) -> Option<String> {
    find_extra(invoice, "matc")
        .or_else(|| find_extra(invoice, "matracuu"))
        .or_else(|| {
            let v = invoice.provider_lookup_info.trim();
            (!v.is_empty()).then(|| v.to_string())
        })
        .or_else(|| lookup_code(invoice))
}

fn input_value_by_id_or_name(html: &str, name: &str) -> Option<String> {
    let input_re = regex::Regex::new(r"(?is)<input\b[^>]*>").expect("regex");
    for m in input_re.find_iter(html) {
        let tag = m.as_str();
        let matches_name = attr_value(tag, "name")
            .map(|v| v.eq_ignore_ascii_case(name))
            .unwrap_or(false);
        let matches_id = attr_value(tag, "id")
            .map(|v| v.eq_ignore_ascii_case(name))
            .unwrap_or(false);
        if matches_name || matches_id {
            if let Some(value) = attr_value(tag, "value") {
                return Some(value);
            }
        }
    }
    None
}

fn find_img_src_by_id(html: &str, id: &str) -> Option<String> {
    let img_re = regex::Regex::new(r"(?is)<img\b[^>]*>").expect("regex");
    for m in img_re.find_iter(html) {
        let tag = m.as_str();
        if attr_value(tag, "id")
            .map(|v| v.eq_ignore_ascii_case(id))
            .unwrap_or(false)
        {
            if let Some(src) = attr_value(tag, "src") {
                if !src.trim().is_empty() {
                    return Some(src);
                }
            }
        }
    }
    None
}

fn resolve_url(base: &str, src: &str) -> String {
    if src.starts_with("http://") || src.starts_with("https://") {
        src.to_string()
    } else if src.starts_with('/') {
        format!("{base}{src}")
    } else {
        format!("{base}/{src}")
    }
}

fn is_captcha_error_html(html: &str) -> bool {
    let lower = html.to_lowercase();
    lower.contains("mã kiểm tra không đúng")
        || lower.contains("mã xác nhận không đúng")
        || lower.contains("mã captcha không đúng")
        || lower.contains("mã xác thực không")
        || lower.contains("mã xác thực không hợp lệ")
        || lower.contains("mã xác nhận không chính xác")
        || lower.contains("mã bảo mật không đúng")
        || lower.contains("sai mã xác thực")
}

fn extract_id_hoa_don(html: &str) -> Option<String> {
    let form_re = regex::Regex::new(
        r#"(?is)<form\b[^>]*action=["'][^"']*(?:Download|download)[^"']*["'][^>]*>(.*?)</form>"#,
    )
    .expect("regex");
    let input_re = regex::Regex::new(r"(?is)<input\b[^>]*>").expect("regex");
    let names = ["idHoaDon", "id", "Id", "idHiden", "hoaDonIdHidden", "ID"];
    let extract_from = |chunk: &str| -> Option<String> {
        let mut first: Option<String> = None;
        for m in input_re.find_iter(chunk) {
            let tag = m.as_str();
            let Some(name) = attr_value(tag, "name").or_else(|| attr_value(tag, "id")) else {
                continue;
            };
            if !names.iter().any(|n| name.eq_ignore_ascii_case(n)) {
                continue;
            }
            let Some(val) = attr_value(tag, "value") else {
                continue;
            };
            if val.is_empty() {
                continue;
            }
            if !val.chars().all(|c| c.is_ascii_digit()) || val.len() > 15 {
                return Some(val);
            }
            if first.is_none() {
                first = Some(val);
            }
        }
        first
    };
    if let Some(caps) = form_re.captures(html) {
        if let Some(id) = extract_from(caps.get(1).map(|m| m.as_str()).unwrap_or("")) {
            return Some(id);
        }
    }
    if let Some(id) = extract_from(html) {
        return Some(id);
    }
    let patterns = [
        r#"(?i)idHoaDon\s*=\s*['"]?([^'"&\s>]+)"#,
        r#"(?i)DownloadFile\?[^"']*id=([^'"&\s>]+)"#,
        r#"(?i)id=([a-f0-9\-]{10,})"#,
    ];
    for pattern in patterns {
        if let Ok(re) = regex::Regex::new(pattern) {
            if let Some(caps) = re.captures(html) {
                if let Some(m) = caps.get(1) {
                    let val = m.as_str().trim();
                    if !val.is_empty() {
                        return Some(val.to_string());
                    }
                }
            }
        }
    }
    None
}

fn script_download_urls(html: &str, base: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let patterns = [
        r#"(?is)(?:window\.location\.href|location\.href)\s*=\s*["']([^"']+)["']"#,
        r#"(?is)["'](/tai-ve-hoa-don/[^"'\s]+)["']"#,
    ];
    for pattern in patterns {
        if let Ok(re) = regex::Regex::new(pattern) {
            for caps in re.captures_iter(html) {
                if let Some(m) = caps.get(1) {
                    let raw = m.as_str().trim();
                    if raw.contains("tai-ve-hoa-don")
                        || raw.contains("Download")
                        || raw.to_lowercase().contains("pdf")
                    {
                        let full = resolve_url(base, raw);
                        if !urls.contains(&full) {
                            urls.push(full);
                        }
                    }
                }
            }
        }
    }
    urls
}

async fn download_pdf_from_search(
    ctx: &DownloadContext,
    search_html: &str,
    base_url: &str,
    referer: &str,
) -> Result<Vec<u8>> {
    for url in script_download_urls(search_html, base_url) {
        if let Ok(bytes) = ctx
            .get_bytes(
                &url,
                Some(referer),
                Some("application/pdf, application/zip, */*"),
            )
            .await
        {
            if let Ok(pdf) = ensure_pdf(bytes, "E-Invoice") {
                return Ok(pdf);
            }
        }
    }

    let download_token =
        input_value_by_id_or_name(search_html, "__RequestVerificationToken").unwrap_or_default();
    if let Some(id_hoa_don) = extract_id_hoa_don(search_html) {
        let resp = ctx
            .client
            .post(format!("{base_url}/Download/DownloadFile"))
            .header(USER_AGENT, UA_CHROME)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(REFERER, referer)
            .form(&[
                ("__RequestVerificationToken", download_token.as_str()),
                ("idHoaDon", id_hoa_don.as_str()),
            ])
            .send()
            .await;
        if let Ok(resp) = resp {
            if let Ok(bytes) = ctx.response_bytes(resp, "E-Invoice download").await {
                if let Ok(pdf) = ensure_pdf(bytes, "E-Invoice") {
                    return Ok(pdf);
                }
            }
        }
    }

    let bytes = ctx
        .get_bytes(
            &format!("{base_url}/tra-cuu/tai-hoa-don-dien-tu?format=pdf"),
            Some(referer),
            Some("application/pdf, application/zip, */*"),
        )
        .await?;
    ensure_pdf(bytes, "E-Invoice")
}

async fn download_einvoice_central(
    ctx: &DownloadContext,
    invoice: &Invoice,
    code: &str,
) -> Result<Vec<u8>> {
    let page = ctx
        .get_bytes(
            LOOKUP_URL,
            None,
            Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        )
        .await?;
    let page_html = String::from_utf8_lossy(&page);
    let captcha_src = find_img_src_by_id(&page_html, "CaptchaImage")
        .ok_or_else(|| Error::Provider("E-Invoice: CaptchaImage not found".into()))?;
    let captcha_de_text = input_value_by_id_or_name(&page_html, "CaptchaDeText")
        .ok_or_else(|| Error::Provider("E-Invoice: CaptchaDeText not found".into()))?;
    let captcha_url = resolve_url(BASE_URL, &captcha_src);
    let captcha_bytes = ctx
        .get_bytes(&captcha_url, Some(LOOKUP_URL), Some("image/*"))
        .await?;
    let captcha = solve_text(&ctx.client, &ctx.captcha, &captcha_bytes).await?;

    let resp = ctx
        .client
        .post(LOOKUP_URL)
        .header(USER_AGENT, UA_CHROME)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(REFERER, LOOKUP_URL)
        .form(&[
            ("MaNhanHoaDon", code),
            ("masothue", invoice.nbmst.trim()),
            ("CaptchaInputText", captcha.trim()),
            ("CaptchaDeText", captcha_de_text.as_str()),
        ])
        .send()
        .await?;
    let bytes = ctx.response_bytes(resp, "E-Invoice search").await?;
    let search_html = String::from_utf8_lossy(&bytes).to_string();
    if is_captcha_error_html(&search_html) {
        return Err(Error::Captcha("E-Invoice wrong captcha".into()));
    }
    download_pdf_from_search(ctx, &search_html, BASE_URL, LOOKUP_URL).await
}

async fn download_tracutvan(
    ctx: &DownloadContext,
    invoice: &Invoice,
    code: &str,
) -> Result<Vec<u8>> {
    let page = ctx
        .get_bytes(
            FALLBACK_LOOKUP_URL,
            None,
            Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        )
        .await?;
    let page_html = String::from_utf8_lossy(&page);
    let captcha_src = find_img_src_by_id(&page_html, "CaptchaImage")
        .ok_or_else(|| Error::Provider("Tracutvan: CaptchaImage not found".into()))?;
    let captcha_de_text =
        input_value_by_id_or_name(&page_html, "CaptchaDeText").unwrap_or_default();
    let captcha_url = resolve_url(FALLBACK_BASE_URL, &captcha_src);
    let captcha_bytes = ctx
        .get_bytes(&captcha_url, Some(FALLBACK_LOOKUP_URL), Some("image/*"))
        .await?;
    let captcha = solve_text(&ctx.client, &ctx.captcha, &captcha_bytes).await?;

    let resp = ctx
        .client
        .post(format!("{FALLBACK_BASE_URL}/xem-hoa-don"))
        .header(USER_AGENT, UA_CHROME)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(ORIGIN, FALLBACK_BASE_URL)
        .header(REFERER, FALLBACK_LOOKUP_URL)
        .form(&[
            ("MA_DV", invoice.nbmst.trim()),
            ("MA_NHAN_HOA_DON", code.trim()),
            ("CaptchaInputText", captcha.trim()),
            ("CaptchaDeText", captcha_de_text.as_str()),
        ])
        .send()
        .await?;
    let bytes = ctx.response_bytes(resp, "Tracutvan search").await?;
    let search_html = String::from_utf8_lossy(&bytes).to_string();
    if is_captcha_error_html(&search_html) {
        return Err(Error::Captcha("Tracutvan wrong captcha".into()));
    }
    let referer = format!("{FALLBACK_BASE_URL}/xem-hoa-don");
    for url in script_download_urls(&search_html, FALLBACK_BASE_URL) {
        if let Ok(bytes) = ctx
            .get_bytes(
                &url,
                Some(&referer),
                Some("application/pdf, application/zip, */*"),
            )
            .await
        {
            if let Ok(pdf) = ensure_pdf(bytes, "E-Invoice") {
                return Ok(pdf);
            }
        }
    }

    let download_token =
        input_value_by_id_or_name(&search_html, "__RequestVerificationToken").unwrap_or_default();
    let id_hoa_don = extract_id_hoa_don(&search_html)
        .ok_or_else(|| Error::Provider("Tracutvan: invoice id not found".into()))?;
    let ma_don_vi = input_value_by_id_or_name(&search_html, "maDonViHidden")
        .unwrap_or_else(|| invoice.nbmst.trim().to_string());
    let direct_url = format!(
        "{FALLBACK_BASE_URL}/tai-ve-hoa-don/{}?maDonVi={}",
        percent_encode(&id_hoa_don),
        percent_encode(&ma_don_vi)
    );
    if let Ok(bytes) = ctx
        .get_bytes(
            &direct_url,
            Some(&referer),
            Some("application/pdf, application/zip, */*"),
        )
        .await
    {
        if let Ok(pdf) = ensure_pdf(bytes, "E-Invoice") {
            return Ok(pdf);
        }
    }
    for payload in [
        vec![
            ("__RequestVerificationToken", download_token.as_str()),
            ("idHoaDon", id_hoa_don.as_str()),
        ],
        vec![
            ("__RequestVerificationToken", download_token.as_str()),
            ("idHoaDon", id_hoa_don.as_str()),
            ("id", id_hoa_don.as_str()),
            ("benBanMaSoThue", invoice.nbmst.trim()),
            ("MA_DV", invoice.nbmst.trim()),
            ("MA_NHAN_HOA_DON", code),
        ],
    ] {
        let resp = ctx
            .client
            .post(format!("{FALLBACK_BASE_URL}/Download/DownloadFile"))
            .header(USER_AGENT, UA_CHROME)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(REFERER, &referer)
            .form(&payload)
            .send()
            .await;
        if let Ok(resp) = resp {
            if let Ok(bytes) = ctx.response_bytes(resp, "Tracutvan download").await {
                if let Ok(pdf) = ensure_pdf(bytes, "E-Invoice") {
                    return Ok(pdf);
                }
            }
        }
    }
    let resp = ctx
        .client
        .post(format!("{FALLBACK_BASE_URL}/tai-ve-hoa-don"))
        .header(USER_AGENT, UA_CHROME)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(REFERER, &referer)
        .form(&[
            ("idHoaDon", id_hoa_don.as_str()),
            ("benBanMaSoThue", invoice.nbmst.trim()),
            ("__RequestVerificationToken", download_token.as_str()),
        ])
        .send()
        .await?;
    let bytes = ctx.response_bytes(resp, "Tracutvan download").await?;
    ensure_pdf(bytes, "E-Invoice")
}

async fn download_einvoice(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let code =
        einvoice_code(invoice).ok_or_else(|| Error::MissingLookupCode("E-Invoice".into()))?;
    let max_attempts = 3;
    let mut last_error: Option<Error> = None;
    for attempt in 1..=max_attempts {
        match download_einvoice_central(ctx, invoice, &code).await {
            Ok(pdf) => return Ok(pdf),
            Err(Error::Captcha(_)) if attempt < max_attempts => {
                last_error = Some(Error::Captcha("E-Invoice wrong captcha".into()));
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            }
            Err(Error::Captcha(err)) => {
                last_error = Some(Error::Captcha(err));
            }
            Err(_central_err) => match download_tracutvan(ctx, invoice, &code).await {
                Ok(pdf) => return Ok(pdf),
                Err(Error::Captcha(_)) if attempt < max_attempts => {
                    last_error = Some(Error::Captcha("Tracutvan wrong captcha".into()));
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    continue;
                }
                Err(err) => return Err(err),
            },
        }
    }
    Err(last_error
        .unwrap_or_else(|| Error::Captcha("E-Invoice max captcha retries exceeded".into())))
}

pub struct EInvoiceProvider;
impl InvoiceProvider for EInvoiceProvider {
    fn name(&self) -> &'static str {
        "E-Invoice"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0101300842"
            || invoice.tvandnkntt.trim() == "0101300842"
            || invoice.provider.to_lowercase().contains("e-invoice")
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        einvoice_code(invoice).is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some(LOOKUP_URL.to_string()),
            code: einvoice_code(invoice),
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
        Box::pin(download_einvoice(ctx, invoice))
    }
}
