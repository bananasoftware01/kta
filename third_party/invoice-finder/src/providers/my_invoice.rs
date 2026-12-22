use super::prelude::*;

async fn download_my_invoice(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let code = if !invoice.mhdon.trim().is_empty() {
        invoice.mhdon.trim().to_string()
    } else {
        lookup_code(invoice).ok_or_else(|| Error::MissingLookupCode("MyInvoice".into()))?
    };
    let url = format!(
        "https://tracuu.myinvoice.vn/erp/rest/s1//iam-entry/invoices/{}/pdf",
        percent_encode(&code)
    );
    let bytes = ctx
        .get_bytes(&url, None, Some("application/pdf, */*"))
        .await?;
    ensure_pdf(bytes, "MyInvoice")
}

pub struct MyInvoiceProvider;
impl InvoiceProvider for MyInvoiceProvider {
    fn name(&self) -> &'static str {
        "SmartSign (MyInvoice)"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0108971656"
            || invoice.nbmst.trim() == "4300906811"
            || find_extra(invoice, "trangtracuu")
                .map(|v| v.contains("myinvoice.vn"))
                .unwrap_or(false)
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some("https://tracuu.myinvoice.vn/#/".to_string()),
            code: {
                let v = invoice.mhdon.trim();
                (!v.is_empty()).then(|| v.to_string())
            },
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
        Box::pin(download_my_invoice(ctx, invoice))
    }
}
