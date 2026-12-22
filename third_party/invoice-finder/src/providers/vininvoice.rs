use super::prelude::*;

const BASE_URL: &str = "https://tracuu.vininvoice.vn";

fn vininvoice_code(invoice: &Invoice) -> Option<String> {
    let code = invoice.mccqt.trim();
    if !code.is_empty() {
        return Some(code.to_string());
    }
    find_extra(invoice, "mccqt").or_else(|| lookup_code(invoice))
}

async fn download_vininvoice(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let code =
        vininvoice_code(invoice).ok_or_else(|| Error::MissingLookupCode("VinInvoice".into()))?;
    let url = format!(
        "{BASE_URL}/erp/rest/s1/iam-entry/invoices/{}/pdf",
        percent_encode(&code)
    );
    let bytes = ctx
        .get_bytes(
            &url,
            Some(&format!("{BASE_URL}/")),
            Some("application/pdf,*/*"),
        )
        .await?;
    ensure_pdf(bytes, "VinInvoice")
}

pub struct VininvoiceProvider;
impl InvoiceProvider for VininvoiceProvider {
    fn name(&self) -> &'static str {
        "VinInvoice"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0109282176" || invoice.tvandnkntt.trim() == "0109282176"
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        vininvoice_code(invoice).is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some(format!("{BASE_URL}/#/")),
            code: vininvoice_code(invoice),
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
        Box::pin(download_vininvoice(ctx, invoice))
    }
}
