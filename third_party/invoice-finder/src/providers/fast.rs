use super::prelude::*;

async fn download_fast(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let code = find_extra(invoice, "keysearch")
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("Fast V2".into()))?;
    let base = "https://einvoice.fast.com.vn";
    let m_val = (invoice.nbmst.trim() == "0309300418").then_some("005934");
    let append_m = |url: &str| -> String {
        match m_val {
            Some(m) if url.contains('?') => format!("{url}&m={m}"),
            Some(m) => format!("{url}?m={m}"),
            None => url.to_string(),
        }
    };
    let referer = m_val
        .map(|m| format!("{base}/?m={m}"))
        .unwrap_or_else(|| format!("{base}/"));
    let p = base64::engine::general_purpose::STANDARD.encode(code.as_bytes());
    let max_tries = 14;
    let mut last_error: Option<Error> = None;
    for attempt in 1..=max_tries {
        let result: Result<Vec<u8>> = async {
            let index_url = append_m(&format!("{base}/index.aspx"));
            let _ = ctx
                .get_bytes(
                    &index_url,
                    Some(&referer),
                    Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
                )
                .await?;

            let captcha_resp = ctx
                .client
                .post(format!("{base}/index.aspx/GetData"))
                .header(USER_AGENT, UA_CHROME)
                .header(CONTENT_TYPE, "application/json; charset=UTF-8")
                .header(ACCEPT, "application/json, text/javascript, */*; q=0.01")
                .header("X-Requested-With", "XMLHttpRequest")
                .header(REFERER, &referer)
                .json(&json!({}))
                .send()
                .await?;
            let captcha_bytes = ctx.response_bytes(captcha_resp, "Fast captcha").await?;
            let captcha_value: Value = serde_json::from_slice(&captcha_bytes).map_err(|e| {
                Error::UnexpectedResponse(format!("Fast captcha invalid JSON: {e}"))
            })?;
            let captcha_b64 = captcha_value
                .get("d")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Provider("Fast: captcha image missing".into()))?;
            let clean = captcha_b64
                .split_once(";base64,")
                .map(|(_, b)| b)
                .unwrap_or(captcha_b64);
            let captcha_image = base64::engine::general_purpose::STANDARD
                .decode(clean.trim())
                .map_err(|e| Error::Provider(format!("Fast: invalid captcha base64: {e}")))?;
            let captcha = solve_text(&ctx.client, &ctx.captcha, &captcha_image).await?;

            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let query_url = append_m(&format!(
                "{base}/AppHandler/EInvoiceQuery.ashx?p={}&t=2&c={}&r={ts}",
                percent_encode(&p),
                percent_encode(captcha.trim())
            ));
            let query_resp = ctx
                .client
                .post(&query_url)
                .header(USER_AGENT, UA_CHROME)
                .header(ACCEPT, "*/*")
                .header(ORIGIN, base)
                .header(REFERER, &referer)
                .header("Content-Length", "0")
                .body(Vec::new())
                .send()
                .await?;
            let query_bytes = ctx.response_bytes(query_resp, "Fast query").await?;
            let data: Value = serde_json::from_slice(&query_bytes).map_err(|e| {
                Error::UnexpectedResponse(format!(
                    "Fast query invalid JSON: {e}: {}",
                    preview_text(&query_bytes)
                ))
            })?;
            let result = match data {
                Value::Array(mut arr) => {
                    if arr.is_empty() {
                        return Err(Error::Captcha("Fast wrong captcha (empty response)".into()));
                    }
                    arr.remove(0)
                }
                Value::Object(_) => data,
                _ => {
                    return Err(Error::UnexpectedResponse(
                        "Fast query returned unexpected JSON".into(),
                    ))
                }
            };
            let invoice_id = result
                .get("invoice")
                .and_then(json_id_string)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| Error::Captcha("Fast wrong captcha".into()))?;
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let pdf_url = append_m(&format!(
                "{base}/AppHandler/EInvoiceQuery.ashx?p={}&t=4&c={}&n={}&r={ts}",
                percent_encode(&p),
                percent_encode(captcha.trim()),
                percent_encode(&invoice_id)
            ));
            let pdf = ctx
                .get_bytes(&pdf_url, Some(&referer), Some("application/pdf, */*"))
                .await?;
            ensure_pdf(pdf, "Fast V2")
        }
        .await;
        match result {
            Ok(pdf) => return Ok(pdf),
            Err(err) => {
                last_error = Some(err);
                if attempt < max_tries {
                    tokio::time::sleep(Duration::from_millis(1000)).await;
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| Error::Provider("Fast V2: failed to download PDF".into())))
}

pub struct FastProvider;
impl InvoiceProvider for FastProvider {
    fn name(&self) -> &'static str {
        "Fast V2"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0100727825" || invoice.tvandnkntt.trim() == "0100727825"
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some("https://einvoice.fast.com.vn/".to_string()),
            code: find_extra(invoice, "keysearch"),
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
        Box::pin(download_fast(ctx, invoice))
    }
}
