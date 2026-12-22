use super::prelude::*;

const BASE_URL: &str = "https://tracuu.vinvoice.vn";

async fn download_megabiz(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let search_key = find_extra(invoice, "searchkey")
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("Vinvoice Megabiz".into()))?;
    let search_url = format!("{BASE_URL}/Invoice/SearchTaxInv");
    let max_attempts = 5;
    for attempt in 1..=max_attempts {
        let result: Result<Vec<u8>> = async {
            let page = ctx
                .get_bytes(
                    &search_url,
                    None,
                    Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
                )
                .await?;
            let page_html = String::from_utf8_lossy(&page);
            let img_re = regex::Regex::new(r"(?is)<img\b[^>]*>").expect("regex");
            let mut captcha_src: Option<String> = None;
            for m in img_re.find_iter(&page_html) {
                let tag = m.as_str();
                let src = attr_value(tag, "src");
                let id = attr_value(tag, "id").unwrap_or_default();
                let src_ok = src
                    .as_deref()
                    .map(|s| s.to_ascii_lowercase().contains("captcha"))
                    .unwrap_or(false);
                let id_ok = id.to_ascii_lowercase().contains("captcha");
                if (src_ok || id_ok) && src.is_some() {
                    captcha_src = src;
                    break;
                }
            }
            let captcha_src = captcha_src.ok_or_else(|| {
                Error::Provider("Vinvoice Megabiz: captcha image not found".into())
            })?;
            let captcha_url =
                if captcha_src.starts_with("http://") || captcha_src.starts_with("https://") {
                    captcha_src
                } else if captcha_src.starts_with('/') {
                    format!("{BASE_URL}{captcha_src}")
                } else {
                    format!("{BASE_URL}/{captcha_src}")
                };
            let captcha_bytes = ctx
                .get_bytes(&captcha_url, Some(&search_url), Some("image/*,*/*"))
                .await?;
            let captcha = solve_text(&ctx.client, &ctx.captcha, &captcha_bytes).await?;

            let search_resp = ctx
                .client
                .post(&search_url)
                .header(USER_AGENT, UA_CHROME)
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(ORIGIN, BASE_URL)
                .header(REFERER, &search_url)
                .form(&[("key", search_key.as_str()), ("captch", captcha.trim())])
                .send()
                .await?;
            let search_bytes = ctx
                .response_bytes(search_resp, "Vinvoice Megabiz search")
                .await?;
            let search_html = String::from_utf8_lossy(&search_bytes);
            if search_html.contains("Mã xác thực không đúng")
                || search_html.contains("mã xác thực không hợp lệ")
                || search_html.contains("captcha không đúng")
            {
                return Err(Error::Captcha("Vinvoice Megabiz wrong captcha".into()));
            }
            let info_re = regex::Regex::new(r"ajxCallTax4Portal\('(\d+)','([^']+)','([^']+)'")
                .expect("regex");
            let captures = info_re.captures(&search_html).ok_or_else(|| {
                Error::Provider(
                    "Vinvoice Megabiz: invoice info not found in search response".into(),
                )
            })?;
            let inv_id = captures.get(1).map(|m| m.as_str()).unwrap_or("");
            let pattern = captures.get(2).map(|m| m.as_str()).unwrap_or("");
            let serial = captures.get(3).map(|m| m.as_str()).unwrap_or("");

            let _ = ctx
                .client
                .post(format!("{BASE_URL}/Invoice/InvPreview/"))
                .header(USER_AGENT, UA_CHROME)
                .header(
                    CONTENT_TYPE,
                    "application/x-www-form-urlencoded; charset=UTF-8",
                )
                .header("X-Requested-With", "XMLHttpRequest")
                .header(REFERER, &search_url)
                .form(&[("invid", inv_id), ("pattern", pattern), ("serial", serial)])
                .send()
                .await?;

            let zip_bytes = ctx
                .get_bytes(
                    &format!(
                        "{BASE_URL}/Invoice/DownloadTaxInv?id={}",
                        percent_encode(inv_id)
                    ),
                    Some(&search_url),
                    Some("application/zip,*/*"),
                )
                .await?;
            ensure_pdf(zip_bytes, "Vinvoice Megabiz")
        }
        .await;
        match result {
            Ok(pdf) => return Ok(pdf),
            Err(Error::Captcha(_)) if attempt < max_attempts => {
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            }
            Err(err) => return Err(err),
        }
    }
    Err(Error::Captcha(
        "Vinvoice Megabiz max captcha retries exceeded".into(),
    ))
}

pub struct MegabizProvider;
impl InvoiceProvider for MegabizProvider {
    fn name(&self) -> &'static str {
        "Vinvoice - Megabiz"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0105844836" || invoice.tvandnkntt.trim() == "0105844836"
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        find_extra(invoice, "searchkey").is_some() || lookup_code(invoice).is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some(format!("{BASE_URL}/Invoice/SearchTaxInv")),
            code: find_extra(invoice, "searchkey"),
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
        Box::pin(download_megabiz(ctx, invoice))
    }
}
