use super::prelude::*;
use crate::vnpt_data::VNPT_LINKS;

const BASE_URL: &str = "https://hoadon.petrolimex.com.vn";

fn petrolimex_code(invoice: &Invoice) -> Option<String> {
    find_extra(invoice, "fkey")
        .or_else(|| find_extra(invoice, "matimkiem"))
        .or_else(|| lookup_code(invoice))
}

fn extract_check_code(html: &str) -> Option<String> {
    let re = regex::Regex::new(r#"(?is)<a\b[^>]*\bhref\s*=\s*(?:"([^"]*)"|'([^']*)')"#).ok()?;
    for caps in re.captures_iter(html) {
        let raw = caps.get(1).or_else(|| caps.get(2))?.as_str();
        let href = html_unescape(raw);
        if !href.contains("checkCode=") {
            continue;
        }
        let parsed = url::Url::parse("https://example.com")
            .ok()?
            .join(&href)
            .ok()?;
        if let Some((_, value)) = parsed.query_pairs().find(|(key, _)| key == "checkCode") {
            return Some(value.into_owned());
        }
    }
    None
}

async fn download_petrolimex(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let code =
        petrolimex_code(invoice).ok_or_else(|| Error::MissingLookupCode("Petrolimex".into()))?;
    let index_url = format!("{BASE_URL}/SearchInvoicebycode/Index");
    let max_attempts = 5;
    for attempt in 1..=max_attempts {
        let result: Result<Vec<u8>> = async {
            let page = ctx
                .get_bytes(
                    &index_url,
                    None,
                    Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
                )
                .await?;
            let page_html = String::from_utf8_lossy(&page);
            let token = hidden_input(&page_html, "__RequestVerificationToken")
                .ok_or_else(|| Error::Provider("Petrolimex: CSRF token not found".into()))?;
            let captcha_bytes = ctx
                .get_bytes(
                    &format!("{BASE_URL}/Captcha/Show"),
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
                .header(ORIGIN, BASE_URL)
                .header(REFERER, &index_url)
                .form(&[
                    ("__RequestVerificationToken", token.as_str()),
                    ("tab", "content1"),
                    ("strFkey", code.as_str()),
                    ("captch", captcha.trim()),
                    ("submit", "Tìm kiếm"),
                ])
                .send()
                .await?;
            let bytes = ctx.response_bytes(resp, "Petrolimex search").await?;
            let html = String::from_utf8_lossy(&bytes).to_string();
            if html.contains("Mã xác nhận không đúng")
                || html.contains("Mã xác thực không chính xác")
                || html.contains("Mã xác nhận không chính xác")
            {
                return Err(Error::Captcha("Petrolimex wrong captcha".into()));
            }
            let check_code = extract_check_code(&html).ok_or_else(|| {
                Error::Provider(format!(
                    "Petrolimex: checkCode not found in search response: {}",
                    preview_text(&bytes)
                ))
            })?;
            let resp = ctx
                .client
                .post(format!("{BASE_URL}/SearchInvoicebycode/ajxPreview"))
                .header(USER_AGENT, UA_CHROME)
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("X-Requested-With", "XMLHttpRequest")
                .header(ORIGIN, BASE_URL)
                .header(REFERER, &index_url)
                .form(&[("checkCode", check_code.as_str())])
                .send()
                .await?;
            let body = ctx.response_bytes(resp, "Petrolimex preview").await?;
            let value: Value = serde_json::from_slice(&body)
                .map_err(|e| Error::UnexpectedResponse(format!("Petrolimex invalid JSON: {e}")))?;
            let html = value
                .get("str")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    Error::Provider(format!(
                        "Petrolimex: preview did not contain HTML: {}",
                        preview_text(&body)
                    ))
                })?;
            let pdf = ctx.render_html_to_pdf(html).await?;
            ensure_pdf(pdf, "Petrolimex")
        }
        .await;
        match result {
            Ok(pdf) => return Ok(pdf),
            Err(Error::Captcha(_)) if attempt < max_attempts => continue,
            Err(err) => return Err(err),
        }
    }
    Err(Error::Captcha(
        "Petrolimex max captcha retries exceeded".into(),
    ))
}

fn is_petrolimex(invoice: &Invoice) -> bool {
    let provider = invoice.provider.trim().to_lowercase();
    if provider == "petrolimex" || provider.contains("petrolimex") {
        return true;
    }
    let msttcgp = invoice.msttcgp.trim();
    let tvandnkntt = invoice.tvandnkntt.trim();
    let is_vnpt =
        msttcgp.starts_with("0100684378") || tvandnkntt.starts_with("0100684378");
    if !is_vnpt {
        return false;
    }
    let nbmst = invoice.nbmst.trim();
    let parent: String = nbmst.chars().take(10).collect();
    let exclusive = [
        "2900428497",
        "3300338405",
        "0400332955",
        "0400332955-003",
    ];
    if exclusive
        .iter()
        .any(|mst| nbmst == *mst || parent == *mst)
    {
        return false;
    }
    let explicit = [
        "0700883181",
        "5700101690",
        "0300555450",
        "0100107370",
        "4200240380",
    ];
    if explicit
        .iter()
        .any(|mst| nbmst == *mst || parent == *mst)
    {
        return true;
    }
    let link = VNPT_LINKS
        .iter()
        .find(|(key, _)| *key == nbmst)
        .or_else(|| VNPT_LINKS.iter().find(|(key, _)| *key == parent))
        .map(|(_, value)| *value);
    if link.is_some_and(|value| value.contains("hoadon.petrolimex.com.vn")) {
        return true;
    }
    let nbten = invoice.nbten.to_uppercase();
    let nbcks = invoice.nbcks.to_uppercase();
    nbcks.contains("TẬP ĐOÀN XĂNG DẦU VIỆT NAM")
        || nbcks.contains("PETROLIMEX")
        || nbcks.contains("XĂNG DẦU KHU VỰC")
        || nbten.contains("TẬP ĐOÀN XĂNG DẦU VIỆT NAM")
        || nbten.contains("PETROLIMEX")
        || nbten.contains("XĂNG DẦU KHU VỰC")
}

pub struct PetrolimexProvider;
impl InvoiceProvider for PetrolimexProvider {
    fn name(&self) -> &'static str {
        "Petrolimex"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        is_petrolimex(invoice)
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        petrolimex_code(invoice).is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some(format!("{BASE_URL}/")),
            code: petrolimex_code(invoice),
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
        Box::pin(download_petrolimex(ctx, invoice))
    }
}
