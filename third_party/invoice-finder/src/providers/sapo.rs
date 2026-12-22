use super::prelude::*;

async fn download_sapo(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let code = find_extra(invoice, "transactionid")
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("Sapo".into()))?;
    let resp = ctx
        .client
        .post("https://invoice.sapo.vn/api/invoices/look_up")
        .header(CONTENT_TYPE, "application/json")
        .header(ACCEPT, "*/*")
        .header(ORIGIN, "https://www.sapo.vn")
        .header(REFERER, "https://www.sapo.vn/")
        .json(&json!({"invoice": {"reference_code": code}}))
        .send()
        .await?;
    let bytes = ctx.response_bytes(resp, "Sapo lookup").await?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|e| Error::UnexpectedResponse(format!("Sapo invalid JSON: {e}")))?;
    let base64_zip = value
        .pointer("/invoice/base64_zip")
        .and_then(|v| v.as_str())
        .ok_or_else(|| Error::Provider("Sapo: invoice.base64_zip not found in response".into()))?;
    let zip_bytes = base64::engine::general_purpose::STANDARD
        .decode(base64_zip)
        .map_err(|e| Error::Provider(format!("Sapo: invalid base64_zip: {e}")))?;
    ensure_pdf(zip_bytes, "Sapo")
}

pub struct SapoProvider;
impl InvoiceProvider for SapoProvider {
    fn name(&self) -> &'static str {
        "Sapo"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim().starts_with("0103243195")
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some("https://www.sapo.vn/tra-cuu-sapo-invoice.html".to_string()),
            code: find_extra(invoice, "transactionid"),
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
        Box::pin(download_sapo(ctx, invoice))
    }
}
