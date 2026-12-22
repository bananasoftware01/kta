use super::prelude::*;

async fn download_bkav(
    ctx: &DownloadContext,
    invoice: &Invoice,
    jwt: Option<&str>,
) -> Result<Vec<u8>> {
    let mut guid = invoice
        .dlhdon_id
        .clone()
        .or_else(|| invoice.xml.as_deref().and_then(extract_dlhdon_id));
    if guid.is_none() {
        let xml = ctx.xml_text(invoice, jwt).await?;
        guid = extract_dlhdon_id(&xml);
    }
    let guid = guid.ok_or_else(|| Error::Provider("BKAV: DLHDon Id not found in XML".into()))?;
    let base = "https://van.ehoadon.vn";
    let lookup_url = format!("{base}/Lookup?InvoiceGUID={}", percent_encode(&guid));
    let page = ctx
        .get_bytes(
            &lookup_url,
            None,
            Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        )
        .await?;
    let html = String::from_utf8_lossy(&page);
    if let Some(pdf_path) = extract_bkav_pdf_path(&html) {
        let url = format!(
            "{base}/DownloadFile?FilePath={}&BFType=1",
            percent_encode(&pdf_path)
        );
        let bytes = ctx
            .get_bytes(&url, Some(&lookup_url), Some("application/pdf,*/*"))
            .await?;
        return ensure_pdf(bytes, "BKAV");
    }
    let view_state = hidden_input(&html, "__VIEWSTATE")
        .ok_or_else(|| Error::Provider("BKAV: __VIEWSTATE not found".into()))?;
    let view_state_gen = hidden_input(&html, "__VIEWSTATEGENERATOR").unwrap_or_default();
    let view_state_enc = hidden_input(&html, "__VIEWSTATEENCRYPTED").unwrap_or_default();
    let resp = ctx
        .client
        .post(&lookup_url)
        .header(USER_AGENT, UA_FIREFOX)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(REFERER, &lookup_url)
        .form(&[
            ("__EVENTTARGET", "lbtDownloadAsPdf"),
            ("__EVENTARGUMENT", ""),
            ("__VIEWSTATE", view_state.as_str()),
            ("__VIEWSTATEGENERATOR", view_state_gen.as_str()),
            ("__VIEWSTATEENCRYPTED", view_state_enc.as_str()),
            ("UcHtmlPdfToolbar$txtKeyViewObj", ""),
            ("UcHtmlPdfToolbar$txtObjGUID", ""),
            ("UcHtmlPdfToolbar$txtIsToolbarDisplay", "True"),
            ("UcHtmlPdfToolbar$txtLastTimeDownload_Pre", ""),
            ("UcHtmlPdfToolbar$txtLastTimeDownload_Cur", ""),
            ("hdfIsClicked", ""),
        ])
        .send()
        .await?;
    let bytes = ctx.response_bytes(resp, "BKAV download").await?;
    ensure_pdf(bytes, "BKAV")
}

pub struct BkavProvider;
impl InvoiceProvider for BkavProvider {
    fn name(&self) -> &'static str {
        "BKAV (eHoadon)"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim().contains("0101360697") || invoice.tvandnkntt.trim() == "0101360697"
    }
    fn lookup_info(&self, _invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo::new().with_url("https://van.ehoadon.vn/Lookup")
    }
    fn download<'a>(
        &'a self,
        ctx: &'a DownloadContext,
        invoice: &'a Invoice,
        jwt: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<u8>>> {
        Box::pin(download_bkav(ctx, invoice, jwt))
    }
}

fn extract_bkav_pdf_path(html: &str) -> Option<String> {
    let re = regex::Regex::new(
        r#"(?is)id=["']spanContent["'][\s\S]*?<object[^>]*\sdata=["']([^"']+)["']"#,
    )
    .ok()?;
    let raw = re.captures(html)?.get(1)?.as_str();
    let mut path = raw.split('?').next().unwrap_or(raw).to_string();
    if let Some(stripped) = path.strip_prefix("/Invoice_View/") {
        path = stripped.to_string();
    } else {
        path = path.trim_start_matches('/').to_string();
    }
    if path.is_empty() {
        None
    } else {
        Some(path)
    }
}
