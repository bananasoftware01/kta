use super::prelude::*;

async fn download_giaothongso(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let code = find_extra(invoice, "masobimat")
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("Giaothongso".into()))?;
    let lookup_url = format!("https://giaothongso.com.vn/tra-cuu-hoa-don-mtc/{code}/");
    let bytes = ctx
        .get_bytes(
            &lookup_url,
            None,
            Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        )
        .await?;
    let html = String::from_utf8_lossy(&bytes);
    let re = regex::Regex::new(r#"(?i)PDFObject\.embed\(\s*["']([^"']+)["']"#).expect("regex");
    let captures = re.captures(&html).ok_or_else(|| {
        Error::Provider("Giaothongso: PDF link not found in response HTML".into())
    })?;
    let pdf_url = url::Url::parse(&lookup_url)?.join(&captures[1])?;
    let pdf_bytes = ctx
        .get_bytes(
            pdf_url.as_str(),
            Some(&lookup_url),
            Some("application/pdf,*/*"),
        )
        .await?;
    ensure_pdf(pdf_bytes, "Giaothongso")
}

pub struct GiaothongsoProvider;
impl InvoiceProvider for GiaothongsoProvider {
    fn name(&self) -> &'static str {
        "Giao thong so"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.nbmst.trim() == "0109266456"
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        let url = match find_extra(invoice, "masobimat").or_else(|| lookup_code(invoice)) {
            Some(code) => format!("https://giaothongso.com.vn/tra-cuu-hoa-don-mtc/{code}/"),
            None => "https://giaothongso.com.vn/tra-cuu-hoa-don-mtc/".to_string(),
        };
        ProviderLookupInfo {
            url: Some(url),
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
        Box::pin(download_giaothongso(ctx, invoice))
    }
}
