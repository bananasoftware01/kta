use super::prelude::*;

async fn download_casta(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let code = if !invoice.mhdon.trim().is_empty() {
        invoice.mhdon.trim().to_string()
    } else {
        lookup_code(invoice).ok_or_else(|| Error::MissingLookupCode("Casta".into()))?
    };
    let base = "https://tracuu.homecasta.vn";
    let _ = ctx
        .get_bytes(
            &format!("{base}/"),
            None,
            Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        )
        .await?;
    let _ = ctx
        .get_bytes(
            &format!("{base}/api/rest/s1/iam-system/product-introduction/view"),
            Some(&format!("{base}/")),
            Some("application/json, text/plain, */*"),
        )
        .await?;
    let _ = ctx
        .get_bytes(
            &format!(
                "{base}/api/rest/s1/iam-entry/invoices/{}/header-info",
                percent_encode(&code)
            ),
            Some(&format!("{base}/")),
            Some("application/json, text/plain, */*"),
        )
        .await?;
    let bytes = ctx
        .get_bytes(
            &format!(
                "{base}/api/rest/s1//iam-entry/invoices/{}/pdf",
                percent_encode(&code)
            ),
            Some(&format!("{base}/")),
            Some("application/json, text/plain, */*"),
        )
        .await?;
    ensure_pdf(bytes, "Casta")
}

pub struct CastaProvider;
impl InvoiceProvider for CastaProvider {
    fn name(&self) -> &'static str {
        "Casta"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0201802839" || invoice.tvandnkntt.trim() == "0201802839"
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some("https://tracuu.homecasta.vn/#/".to_string()),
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
        Box::pin(download_casta(ctx, invoice))
    }
}
