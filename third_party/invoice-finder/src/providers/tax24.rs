use super::prelude::*;

async fn download_tax24(
    ctx: &DownloadContext,
    invoice: &Invoice,
    jwt: Option<&str>,
) -> Result<Vec<u8>> {
    let xml = ctx.xml_text(invoice, jwt).await?;
    let base = "https://tax24.com.vn/thuedientu";
    let page_url = format!("{base}/xac-minh-chu-ky-so");
    let _ = ctx
        .get_bytes(
            &page_url,
            None,
            Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        )
        .await?;

    let part = reqwest::multipart::Part::bytes(xml.into_bytes())
        .file_name("invoice.xml")
        .mime_str("application/xml")?;
    let form = reqwest::multipart::Form::new()
        .text("_action", "")
        .text("fileName", "invoice.xml")
        .part("file", part);
    let resp = ctx
        .client
        .post(format!("{base}/TVAN_WEB/uploadFile"))
        .header(USER_AGENT, UA_CHROME)
        .header(REFERER, &page_url)
        .multipart(form)
        .send()
        .await?;
    let _ = ctx.response_bytes(resp, "Tax24 upload").await?;

    let resp = ctx
        .client
        .post(&page_url)
        .header(USER_AGENT, UA_CHROME)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(ORIGIN, base)
        .header(REFERER, &page_url)
        .body("_action=verify&fileName=invoice.xml&file=invoice.xml")
        .send()
        .await?;
    let _ = ctx.response_bytes(resp, "Tax24 verify").await?;

    let resp = ctx
        .client
        .post(&page_url)
        .header(USER_AGENT, UA_CHROME)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(ORIGIN, base)
        .header(REFERER, &page_url)
        .body("_action=downloadPDF&fileName=&file=")
        .send()
        .await?;
    let bytes = ctx.response_bytes(resp, "Tax24 download").await?;
    ensure_pdf(bytes, "Tax24")
}

pub struct Tax24Provider;
impl InvoiceProvider for Tax24Provider {
    fn name(&self) -> &'static str {
        "Tax24"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0102454468" || invoice.tvandnkntt.trim() == "0102454468"
    }
    fn lookup_info(&self, _invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo::new().with_url("https://tax24.com.vn/thuedientu/xac-minh-chu-ky-so")
    }
    fn download<'a>(
        &'a self,
        ctx: &'a DownloadContext,
        invoice: &'a Invoice,
        jwt: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<u8>>> {
        Box::pin(download_tax24(ctx, invoice, jwt))
    }
}
