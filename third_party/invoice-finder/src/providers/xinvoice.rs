use super::prelude::*;

async fn download_xinvoice(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    const LOOKUP_URL: &str = "https://xinvoice.vn/tra-cuu-hoa-don/";
    const API_URL: &str = "https://api-app.xinvoice.vn/public/invoices/lookup";
    const SITE_KEY: &str = "0x4AAAAAAFOKgyJtAMc6oMsd";
    let code = find_extra(invoice, "masobimat")
        .or_else(|| find_extra(invoice, "matracuu"))
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("XInvoice".into()))?;
    for attempt in 0..2 {
        let token = solve_turnstile(
            &ctx.client,
            &ctx.captcha,
            LOOKUP_URL,
            SITE_KEY,
            Some("invoice_lookup"),
        )
        .await?;
        let resp = ctx
            .client
            .get(API_URL)
            .query(&[("code", code.as_str())])
            .header(USER_AGENT, UA_CHROME)
            .header(ACCEPT, "application/json")
            .header("X-Turnstile-Token", token)
            .header(ORIGIN, "https://xinvoice.vn")
            .header(REFERER, LOOKUP_URL)
            .send()
            .await?;
        let status = resp.status();
        if status == StatusCode::FORBIDDEN && attempt == 0 {
            continue;
        }
        if status == StatusCode::BAD_REQUEST {
            return Err(Error::Provider(format!(
                "XInvoice: lookup code '{code}' is invalid"
            )));
        }
        if status == StatusCode::NOT_FOUND {
            return Err(Error::Provider(format!(
                "XInvoice: invoice not found for code '{code}'"
            )));
        }
        if status == StatusCode::TOO_MANY_REQUESTS {
            return Err(Error::Provider(
                "XInvoice: portal rate limit exceeded, try again later".into(),
            ));
        }
        let bytes = ctx.response_bytes(resp, "XInvoice lookup").await?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|e| Error::UnexpectedResponse(format!("XInvoice invalid JSON: {e}")))?;
        let pdf_b64 = value
            .get("pdfBase64")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| Error::Provider("XInvoice: response missing pdfBase64".into()))?;
        let pdf = base64::engine::general_purpose::STANDARD
            .decode(pdf_b64)
            .map_err(|e| Error::Provider(format!("XInvoice: invalid pdfBase64: {e}")))?;
        return ensure_pdf(pdf, "XInvoice");
    }
    Err(Error::Captcha(
        "XInvoice Turnstile verification failed".into(),
    ))
}

pub struct XInvoiceProvider;
impl InvoiceProvider for XInvoiceProvider {
    fn name(&self) -> &'static str {
        "XInvoice"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0316794479" || invoice.tvandnkntt.trim() == "0316794479"
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        self.lookup_info(invoice).code.is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some("https://xinvoice.vn/tra-cuu-hoa-don/".to_string()),
            code: find_extra(invoice, "masobimat").or_else(|| find_extra(invoice, "matracuu")),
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
        Box::pin(download_xinvoice(ctx, invoice))
    }
}
