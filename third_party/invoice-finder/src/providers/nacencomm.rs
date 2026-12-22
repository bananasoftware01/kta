use super::prelude::*;

async fn download_nacencomm(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let code = lookup_code(invoice)
        .or_else(|| find_extra(invoice, "mtcuu"))
        .ok_or_else(|| Error::MissingLookupCode("Nacencomm".into()))?;
    let search_url = format!(
        "https://ca2einv.nacencomm.vn/api/hoa-don/ma-tra-cuu/{}",
        percent_encode(&code)
    );
    let resp = ctx
        .client
        .get(&search_url)
        .header(USER_AGENT, UA_CHROME)
        .header(ACCEPT, "application/json, text/plain, */*")
        .header("Authorization", "Bearer undefined")
        .header(REFERER, "https://ca2einv.nacencomm.vn/tra-cuu")
        .send()
        .await?;
    let bytes = ctx.response_bytes(resp, "Nacencomm lookup").await?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|e| Error::UnexpectedResponse(format!("Nacencomm invalid JSON: {e}")))?;
    let success = value
        .get("is_success")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let invoice_id = value.get("data").and_then(json_id_string);
    if !success || invoice_id.is_none() {
        let msg = value
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("invoice not found");
        return Err(Error::Provider(format!("Nacencomm lookup failed: {msg}")));
    }
    let invoice_id = invoice_id.unwrap_or_default();
    let pdf_url = format!(
        "https://ca2einv.nacencomm.vn/api/hoa-don/{}/pdf?page_size=10&",
        percent_encode(&invoice_id)
    );
    let bytes = ctx
        .get_bytes(
            &pdf_url,
            Some("https://ca2einv.nacencomm.vn/tra-cuu"),
            Some("application/pdf, */*"),
        )
        .await?;
    ensure_pdf(bytes, "Nacencomm")
}

pub struct NacencommProvider;
impl InvoiceProvider for NacencommProvider {
    fn name(&self) -> &'static str {
        "Nacencomm"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        is_nacencomm(invoice)
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        lookup_code(invoice).is_some() || find_extra(invoice, "mtcuu").is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        let url = if invoice.query_type() == "sco-query" {
            "https://ca2einv.nacencomm.vn/tra-cuu"
        } else {
            "https://hoadon78ca2.nacencomm.vn/tracuuhd.aspx"
        };
        ProviderLookupInfo {
            url: Some(url.to_string()),
            code: find_extra(invoice, "mtcuu").or_else(|| lookup_code(invoice)),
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
        Box::pin(download_nacencomm(ctx, invoice))
    }
}

fn is_nacencomm(invoice: &Invoice) -> bool {
    let mst = invoice.provider_mst();
    if mst == "0103930279" || invoice.tvandnkntt.trim() == "0103930279" {
        return true;
    }
    if invoice.provider.to_lowercase() == "nacencomm" {
        return true;
    }
    if invoice.provider_lookup_url.contains("nacencomm.vn") {
        return true;
    }
    find_extra(invoice, "trangtracuu")
        .map(|url| url.contains("nacencomm.vn"))
        .unwrap_or(false)
}
