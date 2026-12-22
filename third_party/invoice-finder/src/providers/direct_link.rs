use super::prelude::*;

async fn download_direct_link(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let url = direct_download_url(invoice)
        .ok_or_else(|| Error::Provider("Direct link: no download URL in invoice data".into()))?;
    let referer = url::Url::parse(&url).ok().and_then(|u| {
        let host = u.host_str()?;
        Some(format!("{}//{}/", u.scheme(), host))
    });
    let bytes = ctx
        .get_bytes(
            &url,
            referer.as_deref(),
            Some("application/zip, application/pdf, application/octet-stream, */*"),
        )
        .await?;
    ensure_pdf(bytes, "direct link")
}

pub struct DirectLinkProvider;
impl InvoiceProvider for DirectLinkProvider {
    fn name(&self) -> &'static str {
        "Direct link"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        direct_download_url(invoice).is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        let url = direct_download_url(invoice).and_then(|url| {
            let parsed = url::Url::parse(&url).ok()?;
            Some(format!("{}://{}/", parsed.scheme(), parsed.host_str()?))
        });
        ProviderLookupInfo {
            url,
            code: None,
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
        Box::pin(download_direct_link(ctx, invoice))
    }
}
