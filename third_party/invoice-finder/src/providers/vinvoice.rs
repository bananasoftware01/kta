use super::prelude::*;

async fn download_vinvoice(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    const BASE: &str = "https://vinvoice.viettel.vn";
    let reservation_code = find_extra(invoice, "masobimat")
        .or_else(|| find_extra(invoice, "mabimat"))
        .or_else(|| find_extra(invoice, "bimat"))
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("Vinvoice".into()))?;
    let mut tax_codes: Vec<String> = Vec::new();
    let nbmst = invoice.nbmst.trim();
    if !nbmst.is_empty() {
        tax_codes.push(nbmst.to_string());
    }
    if let Some(cert_mst) = extract_cert_mst(&invoice.nbcks) {
        if !tax_codes.contains(&cert_mst) {
            tax_codes.push(cert_mst);
        }
    }
    if tax_codes.is_empty() {
        return Err(Error::MissingField("nbmst for Vinvoice"));
    }
    let mut last_error: Option<Error> = None;
    for attempt in 1..=3 {
        if attempt > 1 {
            tokio::time::sleep(Duration::from_millis(1000 * (attempt as u64 - 1))).await;
        }
        let result: Result<Vec<u8>> = async {
            let search_url = format!("{BASE}/utilities/invoice-search");
            let _ = ctx.get_bytes(
                    &search_url,
                    None,
                    Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
                )
                .await?;
            let captcha_resp = ctx.client
                .get(format!(
                    "{BASE}/api/services/einvoiceuaa/api/captcha/generate"
                ))
                .header(USER_AGENT, UA_CHROME)
                .header(ACCEPT, "application/json, text/plain, */*")
                .header(REFERER, &search_url)
                .send()
                .await?;
            let bytes = ctx.response_bytes(captcha_resp, "Vinvoice captcha").await?;
            let value: Value = serde_json::from_slice(&bytes)
                .map_err(|e| Error::UnexpectedResponse(format!("Vinvoice invalid JSON: {e}")))?;
            let captcha_token = value
                .get("token")
                .and_then(|v| v.as_str())
                .ok_or_else(|| Error::Provider("Vinvoice: captcha token missing".into()))?;
            let bg = value
                .get("backgroundUrl")
                .or_else(|| value.get("backgroundImage"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| Error::Provider("Vinvoice: captcha background missing".into()))?;
            let piece = value
                .get("puzzleUrl")
                .or_else(|| value.get("captchaImage"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| Error::Provider("Vinvoice: captcha piece missing".into()))?;
            let distance = solve_slider(&ctx.client, &ctx.captcha, piece, bg).await?;
            let verify_resp = ctx.client
                .post(format!(
                    "{BASE}/api/services/einvoiceuaa/api/captcha/verify"
                ))
                .header(USER_AGENT, UA_CHROME)
                .header(CONTENT_TYPE, "application/json")
                .header(ACCEPT, "application/json, text/plain, */*")
                .header(REFERER, &search_url)
                .json(&json!({ "token": captcha_token, "offsetX": distance }))
                .send()
                .await?;
            let verify_bytes = ctx.response_bytes(verify_resp, "Vinvoice captcha verify").await?;
            let verify_value: Value = serde_json::from_slice(&verify_bytes)
                .map_err(|e| Error::UnexpectedResponse(format!("Vinvoice verify invalid JSON: {e}")))?;
            if verify_value.get("success").and_then(|v| v.as_bool()) == Some(false) {
                return Err(Error::Captcha("Vinvoice captcha verification failed".into()));
            }
            let recaptcha_token = verify_value
                .get("token")
                .and_then(|v| v.as_str())
                .ok_or_else(|| Error::Captcha("Vinvoice captcha verify returned no token".into()))?;
            let mut post_error: Option<String> = None;
            for tax in &tax_codes {
                let urls = [
                    format!("{BASE}/api/services/einvoiceadminapplication/no-auth/invoice-v1/downloadPDF?taxCode={tax}"),
                    format!("{BASE}/api/services/einvoicequery/sync/utility/downloadPDF?taxCode={tax}"),
                ];
                for url in &urls {
                    let resp = ctx.client
                        .post(url)
                        .header(USER_AGENT, UA_CHROME)
                        .header(CONTENT_TYPE, "application/json")
                        .header(ACCEPT, "application/json, text/plain, */*")
                        .header(REFERER, &search_url)
                        .json(&json!({
                            "recaptcha": recaptcha_token,
                            "reservationCode": reservation_code,
                            "supplierTaxCode": tax,
                        }))
                        .send()
                        .await?;
                    let status = resp.status();
                    let body = resp.bytes().await?.to_vec();
                    if status.is_success() && body.starts_with(b"%PDF") {
                        return Ok(body);
                    }
                    post_error = Some(format!(
                        "HTTP {status}: {}",
                        preview_text(&body)
                    ));
                }
            }
            Err(Error::Provider(format!(
                "Vinvoice download failed: {}",
                post_error.unwrap_or_else(|| "no response".to_string())
            )))
        }
        .await;
        match result {
            Ok(pdf) => return Ok(pdf),
            Err(err @ Error::Captcha(_)) if attempt < 3 => {
                last_error = Some(err);
                continue;
            }
            Err(err) => return Err(err),
        }
    }
    Err(last_error.unwrap_or_else(|| Error::Captcha("Vinvoice captcha failed".into())))
}

pub struct VinvoiceProvider;
impl InvoiceProvider for VinvoiceProvider {
    fn name(&self) -> &'static str {
        "Vinvoice - Viettel"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        (invoice.msttcgp.trim() == "0100109106"
            || invoice.tvandnkntt.trim() == "0100109106"
            || invoice.msttcgp.trim().to_lowercase().contains("viettel"))
            && !invoice.nbmst.trim().starts_with("0100109106")
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        self.lookup_info(invoice).code.is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some("https://vinvoice.viettel.vn/utilities/invoice-search".to_string()),
            code: find_extra(invoice, "masobimat")
                .or_else(|| find_extra(invoice, "mabimat"))
                .or_else(|| find_extra(invoice, "bimat")),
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
        Box::pin(download_vinvoice(ctx, invoice))
    }
}

fn extract_cert_mst(nbcks: &str) -> Option<String> {
    let re = regex::Regex::new(
        r"(?i)(?:MST|UID=MST:?|OID\.0\.9\.2342\.19200300\.100\.1\.1=MST:?)\s*[:=]?\s*([0-9]{10,14}(?:-[0-9]{3})?)",
    )
    .ok()?;
    re.captures(nbcks).map(|c| c[1].trim().to_string())
}
