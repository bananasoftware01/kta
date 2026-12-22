use super::prelude::*;

async fn download_pvoil(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    const BASE: &str = "https://hoadon.pvoil.vn";
    let search_key = find_extra(invoice, "fkey")
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("PVOil".into()))?;
    let max_attempts = 6;
    for attempt in 1..=max_attempts {
        let result: Result<Vec<u8>> = async {
            let search_url = format!("{BASE}/Invoice/search");
            let _ = ctx
                .get_bytes(
                    &search_url,
                    None,
                    Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
                )
                .await?;
            let captcha_bytes = ctx
                .get_bytes(
                    &format!("{BASE}/Captcha/Show"),
                    Some(&search_url),
                    Some("image/*,*/*"),
                )
                .await?;
            let captcha = solve_text(&ctx.client, &ctx.captcha, &captcha_bytes).await?;
            let is_tt78 = invoice.khmshdon.trim().starts_with('1')
                || invoice.khmshdon.trim().starts_with('2')
                || invoice.khhdon.trim().chars().count() == 7;
            let mut form: Vec<(&str, &str)> = Vec::new();
            if is_tt78 {
                form.push(("TT78", "true"));
            }
            form.push(("TT78", "false"));
            form.push(("key", search_key.as_str()));
            form.push(("captch", captcha.as_str()));
            let resp = ctx
                .client
                .post(&search_url)
                .header(USER_AGENT, UA_CHROME)
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(ORIGIN, BASE)
                .header(REFERER, &search_url)
                .form(&form)
                .send()
                .await?;
            let bytes = ctx.response_bytes(resp, "PVOil search").await?;
            let html = String::from_utf8_lossy(&bytes).to_string();
            let lower = html.to_lowercase();
            if lower.contains("nhập sai mã capcha")
                || lower.contains("mã kiểm tra không chính xác")
                || lower.contains("mã xác thực không đúng")
            {
                return Err(Error::Captcha("PVOil incorrect captcha".into()));
            }
            let re = regex::Regex::new(r#"ajxCall4Portal\(\s*['"](\d+)['"]\s*,\s*['"](\d+)['"]"#)
                .expect("regex");
            let captures = re.captures(&html).ok_or_else(|| {
                if lower.contains("không tìm thấy") {
                    Error::Provider("PVOil: invoice not found".into())
                } else {
                    Error::Provider("PVOil: invoice details not found".into())
                }
            })?;
            let id = captures.get(1).map(|m| m.as_str()).unwrap_or("");
            let pattern = captures.get(2).map(|m| m.as_str()).unwrap_or("");
            let pdf_url = format!("{BASE}/Invoice/DownloadPDF?id={id}&pattern={pattern}");
            let pdf = ctx
                .get_bytes(&pdf_url, Some(&search_url), Some("application/pdf,*/*"))
                .await?;
            ensure_pdf(pdf, "PVOil")
        }
        .await;
        match result {
            Ok(pdf) => return Ok(pdf),
            Err(Error::Captcha(_)) if attempt < max_attempts => continue,
            Err(err) => return Err(err),
        }
    }
    Err(Error::Captcha("PVOil max captcha retries exceeded".into()))
}

pub struct PvoilProvider;
impl InvoiceProvider for PvoilProvider {
    fn name(&self) -> &'static str {
        "PVOIL"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0305795054" || invoice.tvandnkntt.trim() == "0305795054"
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        self.lookup_info(invoice).code.is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some("https://hoadon.pvoil.vn".to_string()),
            code: find_extra(invoice, "fkey").or_else(|| lookup_code(invoice)),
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
        Box::pin(download_pvoil(ctx, invoice))
    }
}
