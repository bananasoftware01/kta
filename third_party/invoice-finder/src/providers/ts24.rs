use super::prelude::*;

async fn download_ts24(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let code = find_extra(invoice, "mnhdon")
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("TS24".into()))?;
    let url = format!(
        "https://tracuu.xuathoadon.vn/invoice/download/pdf/1/{}?status_image=true",
        percent_encode(&code)
    );
    let bytes = ctx
        .get_bytes(&url, None, Some("application/pdf, */*"))
        .await?;
    ensure_pdf(bytes, "TS24")
}

pub struct Ts24Provider;
impl InvoiceProvider for Ts24Provider {
    fn name(&self) -> &'static str {
        "TS24"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0309478306" || invoice.tvandnkntt.trim() == "0309478306"
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some("https://tracuu.xuathoadon.vn".to_string()),
            code: find_extra(invoice, "mnhdon"),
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
        Box::pin(download_ts24(ctx, invoice))
    }
}
