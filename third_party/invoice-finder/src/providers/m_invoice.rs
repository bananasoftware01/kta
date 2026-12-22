use super::prelude::*;

async fn download_m_invoice(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    const BASE: &str = "https://tracuuhoadon.minvoice.com.vn";
    const DEFAULT_SITE_KEY: &str = "6LeM4QEuAAAAAMOqp_s37R43k8LVesV-8oLWm3Gs";
    let code = find_extra(invoice, "sobaomat")
        .or_else(|| find_extra(invoice, "matracuu"))
        .or_else(|| find_extra(invoice, "fkey"))
        .or_else(|| find_extra(invoice, "sbm"))
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("M-INVOICE".into()))?;
    let nbmst = invoice.nbmst.trim();
    if nbmst.is_empty() {
        return Err(Error::MissingField("nbmst for M-Invoice"));
    }
    let site_key = match ctx
        .get_bytes(
            &format!("{BASE}/api/Search/GetRecaptchaSiteKey"),
            None,
            Some("application/json,*/*"),
        )
        .await
    {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|v| {
                v.get("siteKey")
                    .and_then(|s| s.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| DEFAULT_SITE_KEY.to_string()),
        Err(_) => DEFAULT_SITE_KEY.to_string(),
    };
    let url = format!(
        "{BASE}/api/Search/SearchInvoiceCaptcha?masothue={}&sobaomat={}&type=PDF&inchuyendoi=false",
        percent_encode(nbmst),
        percent_encode(&code)
    );
    let mut last_error: Option<Error> = None;
    for attempt in 1..=2 {
        let token = solve_recaptcha_v3(
            &ctx.client,
            &ctx.captcha,
            &format!("{BASE}/tra-cuu-hoa-don"),
            &site_key,
            "search_invoice",
            0.3,
            None,
        )
        .await?;
        let resp = ctx
            .client
            .get(&url)
            .header(USER_AGENT, UA_CHROME)
            .header("X-Recaptcha-Token", token)
            .header(ACCEPT, "application/pdf, text/html, */*")
            .send()
            .await?;
        let status = resp.status();
        let bytes = resp.bytes().await?.to_vec();
        if status.is_success() && bytes.starts_with(b"%PDF") {
            return Ok(bytes);
        }
        let text = String::from_utf8_lossy(&bytes).to_string();
        let is_captcha = (status == StatusCode::BAD_REQUEST
            && (text.contains("reCAPTCHA") || text.to_lowercase().contains("token")))
            || text.contains("reCAPTCHA");
        if is_captcha && attempt < 2 {
            last_error = Some(Error::Captcha(format!(
                "M-Invoice reCAPTCHA rejected: {}",
                preview_text(&bytes)
            )));
            continue;
        }
        if !status.is_success() {
            return Err(Error::Provider(format!(
                "M-Invoice download failed (HTTP {status}): {}",
                preview_text(&bytes)
            )));
        }
        return Err(Error::Provider(format!(
            "M-Invoice expected PDF but got: {}",
            preview_text(&bytes)
        )));
    }
    Err(last_error.unwrap_or_else(|| Error::Captcha("M-Invoice captcha failed".into())))
}

pub struct MInvoiceProvider;
impl InvoiceProvider for MInvoiceProvider {
    fn name(&self) -> &'static str {
        "M-INVOICE"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        let mst = if invoice.msttcgp.trim().is_empty() {
            invoice.tvandnkntt.trim()
        } else {
            invoice.msttcgp.trim()
        };
        mst.contains("0106026495")
            || invoice.provider.to_uppercase().contains("M-INVOICE")
            || invoice.provider.to_uppercase().contains("MINVOICE")
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        !invoice.nbmst.trim().is_empty() && self.lookup_info(invoice).code.is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        let code = find_extra(invoice, "sobaomat")
            .or_else(|| find_extra(invoice, "matracuu"))
            .or_else(|| find_extra(invoice, "fkey"))
            .or_else(|| find_extra(invoice, "sbm"))
            .or_else(|| {
                let v = invoice.provider_lookup_info.trim();
                (!v.is_empty()).then(|| v.to_string())
            });
        ProviderLookupInfo {
            url: Some("https://tracuuhoadon.minvoice.com.vn/tra-cuu-hoa-don".to_string()),
            code,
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
        Box::pin(download_m_invoice(ctx, invoice))
    }
}
