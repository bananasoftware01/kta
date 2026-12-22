use super::prelude::*;

const UA_MEINVOICE: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

async fn meinvoice_get_bytes(
    client: &reqwest::Client,
    url: &str,
    referer: Option<&str>,
) -> Result<Vec<u8>> {
    let mut req = client.get(url).header(USER_AGENT, UA_MEINVOICE);
    if let Some(referer) = referer {
        req = req.header(REFERER, referer);
    }
    let resp = req.send().await?;
    let status = resp.status();
    let bytes = resp.bytes().await?.to_vec();
    if !status.is_success() {
        return Err(Error::Provider(format!(
            "Meinvoice GET HTTP {status}: {}",
            preview_text(&bytes)
        )));
    }
    Ok(bytes)
}

async fn download_meinvoice_once(
    invoice: &Invoice,
    client: &reqwest::Client,
) -> Result<Vec<u8>> {
    let code = find_extra(invoice, "transactionid")
        .or_else(|| {
            if !invoice.provider_lookup_info.trim().is_empty() {
                Some(invoice.provider_lookup_info.trim().to_string())
            } else {
                None
            }
        })
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("Meinvoice".into()))?;
    let encoded = percent_encode(&code);
    let variants = [
        format!("https://www.meinvoice.vn/tra-cuu/DownloadHandler.ashx?Type=pdf&Code={encoded}&Converter=s"),
        format!("https://www.meinvoice.vn/tra-cuu/DownloadHandler.ashx?Type=pdf&Code={encoded}"),
    ];
    let headers = [
        (
            ACCEPT,
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
        ),
        (REFERER, "https://www.meinvoice.vn/tra-cuu/"),
    ];
    for url in &variants {
        let mut req = client
            .get(url)
            .header(USER_AGENT, UA_MEINVOICE)
            .header("Accept-Language", "vi,en-US;q=0.9,en;q=0.8")
            .header("Upgrade-Insecure-Requests", "1")
            .header("Sec-Fetch-Dest", "document")
            .header("Sec-Fetch-Mode", "navigate")
            .header("Sec-Fetch-Site", "none")
            .header("Sec-Fetch-User", "?1");
        for (k, v) in &headers {
            req = req.header(k.clone(), *v);
        }
        let resp = req.send().await?;
        let status = resp.status();
        if status == StatusCode::FORBIDDEN || status == StatusCode::TOO_MANY_REQUESTS {
            return Err(Error::Provider(format!(
                "Meinvoice rate limited (HTTP {status})"
            )));
        }
        if status.is_success() {
            let bytes = resp.bytes().await?.to_vec();
            if bytes.starts_with(b"%PDF") {
                return Ok(bytes);
            }
        }
    }

    // Ask meInvoice for the viewer ext token, then download the PDF with it.
    let resp = client
        .post("https://www.meinvoice.vn/tra-cuu/GetInvoiceDataByTransactionID")
        .header(USER_AGENT, UA_CHROME)
        .header(
            CONTENT_TYPE,
            "application/x-www-form-urlencoded; charset=UTF-8",
        )
        .header("X-Requested-With", "XMLHttpRequest")
        .header(ORIGIN, "https://www.meinvoice.vn")
        .header(REFERER, "https://www.meinvoice.vn/tra-cuu/")
        .form(&[("transactionID", code.as_str())])
        .send()
        .await?;
    if resp.status().is_success() {
        let bytes = resp.bytes().await?.to_vec();
        if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
            if value.get("success").and_then(|v| v.as_bool()) == Some(true) {
                if let Some(ext) = value.get("customData").and_then(|v| v.as_str()) {
                    let url = format!(
                        "https://www.meinvoice.vn/tra-cuu/DownloadHandler.ashx?Type=pdf&Viewer=1&ext={}&Code={}",
                        percent_encode(ext),
                        encoded
                    );
                    if let Ok(bytes) = meinvoice_get_bytes(
                        client,
                        &url,
                        Some("https://www.meinvoice.vn/tra-cuu/"),
                    )
                    .await
                    {
                        if bytes.starts_with(b"%PDF") {
                            return Ok(bytes);
                        }
                    }
                }
            }
        }
    }

    let resp = client
        .post("https://www.meinvoice.vn/tra-cuu/ValidateTransactionID")
        .header(USER_AGENT, UA_CHROME)
        .header(
            CONTENT_TYPE,
            "application/x-www-form-urlencoded; charset=UTF-8",
        )
        .header("X-Requested-With", "XMLHttpRequest")
        .header(ORIGIN, "https://www.meinvoice.vn")
        .header(REFERER, "https://www.meinvoice.vn/tra-cuu/")
        .form(&[("sTransactionID", code.as_str())])
        .send()
        .await?;
    if resp.status().is_success() {
        let bytes = resp.bytes().await?.to_vec();
        if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
            if value.get("success").and_then(|v| v.as_bool()) == Some(true) {
                if let Some(ext) = value.get("customData").and_then(|v| v.as_str()) {
                    let url = format!(
                        "https://www.meinvoice.vn/tra-cuu/DownloadHandler.ashx?Type=pdf&Viewer=1&ext={}&Code={}",
                        percent_encode(ext),
                        encoded
                    );
                    if let Ok(bytes) = meinvoice_get_bytes(
                        client,
                        &url,
                        Some("https://www.meinvoice.vn/tra-cuu/"),
                    )
                    .await
                    {
                        if bytes.starts_with(b"%PDF") {
                            return Ok(bytes);
                        }
                    }
                }
            }
        }
    }

    Err(Error::Provider(
        "Meinvoice returned empty or invalid PDF response (invoice not found or code invalid)"
            .into(),
    ))
}

async fn download_meinvoice(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let proxied_client = ctx.client_with_proxy(&["PROXY_MEINVOICE", "PROXY_VNPT2"])?;
    let direct_client = ctx.client_with_proxy(&[])?;
    let mut last_error: Option<Error> = None;
    for attempt in 1..=3 {
        let result = download_meinvoice_once(invoice, &proxied_client).await;
        let err = match result {
            Ok(pdf) => {
                tokio::time::sleep(Duration::from_millis(500)).await;
                return Ok(pdf);
            }
            Err(err) => err,
        };
        let msg = err.to_string().to_lowercase();
        let rate_limited = msg.contains("rate limited")
            || msg.contains("429")
            || msg.contains("403")
            || msg.contains("too many");
        if rate_limited {
            // Shared VN proxy IP can be rate-limited by Cloudflare; the portal
            // still accepts direct requests, so retry direct once before sleeping.
            if let Ok(pdf) = download_meinvoice_once(invoice, &direct_client).await {
                tokio::time::sleep(Duration::from_millis(500)).await;
                return Ok(pdf);
            }
            if attempt < 3 {
                tokio::time::sleep(Duration::from_millis(2000 * attempt as u64)).await;
                last_error = Some(err);
                continue;
            }
        }
        return Err(err);
    }
    Err(last_error.unwrap_or_else(|| Error::Provider("Meinvoice download failed".into())))
}

pub struct MeinvoiceProvider;
impl InvoiceProvider for MeinvoiceProvider {
    fn name(&self) -> &'static str {
        "Meinvoice"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0101243150" || invoice.tvandnkntt.trim() == "0101243150"
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        find_extra(invoice, "transactionid").is_some() || lookup_code(invoice).is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        let code = find_extra(invoice, "transactionid").or_else(|| {
            let v = invoice.provider_lookup_info.trim();
            (!v.is_empty()).then(|| v.to_string())
        });
        let browser_download_url = code.as_ref().map(|code| {
            format!(
                "https://www.meinvoice.vn/tra-cuu/DownloadHandler.ashx?Type=pdf&Code={}&Converter=s",
                percent_encode(code)
            )
        });
        ProviderLookupInfo {
            url: Some("https://www.meinvoice.vn/tra-cuu/".to_string()),
            code,
            info: None,
            browser_download_url,
        }
    }
    fn download<'a>(
        &'a self,
        ctx: &'a DownloadContext,
        invoice: &'a Invoice,
        _jwt: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<u8>>> {
        Box::pin(download_meinvoice(ctx, invoice))
    }
}
