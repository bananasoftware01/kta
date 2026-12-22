use super::prelude::*;

async fn download_gsm(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let base = "https://gsm-einvoice.hilo.com.vn";
    let search_key = find_extra(invoice, "hilosearchkey")
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("GSM".into()))?;
    let home = ctx
        .get_bytes(
            base,
            None,
            Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        )
        .await?;
    let home_html = String::from_utf8_lossy(&home);
    let token = hidden_input(&home_html, "__RequestVerificationToken")
        .ok_or_else(|| Error::Provider("GSM: RequestVerificationToken not found".into()))?;
    let resp = ctx
        .client
        .post(base)
        .header(USER_AGENT, UA_CHROME)
        .header(REFERER, format!("{base}/"))
        .header(ORIGIN, base)
        .form(&[
            ("Filter.SearchKey", search_key.as_str()),
            ("__RequestVerificationToken", token.as_str()),
        ])
        .send()
        .await?;
    let search_bytes = ctx.response_bytes(resp, "GSM lookup").await?;
    let search_html = String::from_utf8_lossy(&search_bytes);
    let re = regex::Regex::new(r#"(?i)ShowInvTemplate\s*\(\s*['"]([^'"]+)['"]"#).expect("regex");
    let invoice_id = re
        .captures(&search_html)
        .map(|c| c[1].to_string())
        .ok_or_else(|| Error::Provider("GSM: invoice ID not found in search results".into()))?;
    let final_token = hidden_input(&search_html, "__RequestVerificationToken").unwrap_or(token);
    let pdf_url = format!("{base}/Inv/GetPdf?ID={}", percent_encode(&invoice_id));
    let resp = ctx
        .client
        .get(&pdf_url)
        .header(USER_AGENT, UA_CHROME)
        .header("hilo-crf-token", final_token)
        .header("hilo-web-key-header", "null")
        .header("hilo-web-driver-header", "false")
        .header("X-Requested-With", "XMLHttpRequest")
        .header(REFERER, format!("{base}/"))
        .header(ACCEPT, "*/*")
        .send()
        .await?;
    let bytes = ctx.response_bytes(resp, "GSM PDF").await?;
    ensure_pdf(bytes, "GSM")
}

pub struct GsmProvider;
impl InvoiceProvider for GsmProvider {
    fn name(&self) -> &'static str {
        "GSM"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.nbmst.trim().starts_with("0110269067")
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        find_extra(invoice, "hilosearchkey").is_some() || lookup_code(invoice).is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some("https://gsm-einvoice.hilo.com.vn/".to_string()),
            code: find_extra(invoice, "hilosearchkey"),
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
        Box::pin(download_gsm(ctx, invoice))
    }
}
