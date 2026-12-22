use super::prelude::*;

async fn download_viet_invoice(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let code = lookup_code(invoice)
        .or_else(|| find_extra(invoice, "matracuu"))
        .ok_or_else(|| Error::MissingLookupCode("VietInvoice".into()))?;
    let api_url = format!(
        "https://hoadondientu.vietinvoice.vn/api/v1/misc/export-by-lookup-code?lookupCode={}&typeWebsite=1",
        percent_encode(&code)
    );
    let resp = ctx
        .client
        .get(&api_url)
        .header(USER_AGENT, UA_CHROME)
        .header(ACCEPT, "application/json, text/plain, */*")
        .header(ORIGIN, "https://tracuuhoadon.vietinvoice.vn")
        .header(REFERER, "https://tracuuhoadon.vietinvoice.vn/")
        .header("x-domain", "tracuuhoadon.vietinvoice.vn")
        .send()
        .await?;
    let bytes = ctx.response_bytes(resp, "VietInvoice lookup").await?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|e| Error::UnexpectedResponse(format!("VietInvoice invalid JSON: {e}")))?;
    let file_url = value
        .get("fileURL")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            Error::Provider(format!(
                "VietInvoice: no fileURL in response: {}",
                preview_text(&bytes)
            ))
        })?;
    let pdf_url = if file_url.to_lowercase().starts_with("http") {
        file_url.to_string()
    } else if file_url.starts_with('/') {
        format!("https://hoadondientu.vietinvoice.vn{file_url}")
    } else {
        format!("https://hoadondientu.vietinvoice.vn/{file_url}")
    };
    let pdf = ctx
        .get_bytes(&pdf_url, None, Some("application/pdf,*/*"))
        .await?;
    ensure_pdf(pdf, "VietInvoice")
}

pub struct VietInvoiceProvider;
impl InvoiceProvider for VietInvoiceProvider {
    fn name(&self) -> &'static str {
        "VietInvoice"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0106870211"
            || find_extra(invoice, "trangtracuu")
                .map(|v| v.contains("vietinvoice.vn"))
                .unwrap_or(false)
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some("https://tracuu.vietinvoice.vn/#/".to_string()),
            code: find_extra(invoice, "matracuu").or_else(|| {
                let v = invoice.mhdon.trim();
                (!v.is_empty()).then(|| v.to_string())
            }),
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
        Box::pin(download_viet_invoice(ctx, invoice))
    }
}
