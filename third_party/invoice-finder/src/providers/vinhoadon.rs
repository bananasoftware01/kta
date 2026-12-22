use super::prelude::*;

const BASE_URL: &str = "https://tracuu.vin-hoadon.com";

async fn download_vinhoadon(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let code = find_extra(invoice, "quanlysobaomat")
        .or_else(|| find_extra(invoice, "sobaomat"))
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("Vin-hoadon".into()))?;
    let lookup_url = format!("{BASE_URL}/tracuuhoadon/tracuuxacthuc/tracuuhd");
    let max_attempts = 5;
    for attempt in 1..=max_attempts {
        let result: Result<Vec<u8>> = async {
            let refresh_resp = ctx
                .client
                .post(format!(
                    "{BASE_URL}/api/services/hddt/TraCuuHoaDon/RefreshCaptcha"
                ))
                .header(USER_AGENT, UA_CHROME)
                .header(CONTENT_TYPE, "application/json")
                .header(ACCEPT, "application/json")
                .header(REFERER, &lookup_url)
                .json(&json!({}))
                .send()
                .await?;
            let refresh_bytes = ctx
                .response_bytes(refresh_resp, "Vin-hoadon captcha")
                .await?;
            let refresh: Value = serde_json::from_slice(&refresh_bytes).map_err(|e| {
                Error::UnexpectedResponse(format!("Vin-hoadon captcha invalid JSON: {e}"))
            })?;
            let key = refresh
                .pointer("/result/key")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Provider("Vin-hoadon: captcha key missing".into()))?;
            let image = refresh
                .pointer("/result/image")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Provider("Vin-hoadon: captcha image missing".into()))?;
            let clean = image
                .split_once(";base64,")
                .map(|(_, b)| b)
                .unwrap_or(image);
            let image_bytes = base64::engine::general_purpose::STANDARD
                .decode(clean.trim())
                .map_err(|e| Error::Provider(format!("Vin-hoadon: invalid captcha base64: {e}")))?;
            let captcha = solve_text(&ctx.client, &ctx.captcha, &image_bytes).await?;

            let lookup_resp = ctx
                .client
                .post(format!("{BASE_URL}/api/services/hddt/TraCuuHoaDon/TraCuu"))
                .header(USER_AGENT, UA_CHROME)
                .header(CONTENT_TYPE, "application/json")
                .header(ACCEPT, "application/json")
                .header(REFERER, &lookup_url)
                .json(&json!({
                    "key": key,
                    "captcha": captcha.trim(),
                    "maSoBiMat": code,
                }))
                .send()
                .await?;
            let bytes = ctx.response_bytes(lookup_resp, "Vin-hoadon lookup").await?;
            let value: Value = serde_json::from_slice(&bytes)
                .map_err(|e| Error::UnexpectedResponse(format!("Vin-hoadon invalid JSON: {e}")))?;
            let success = value.get("success").and_then(Value::as_bool) == Some(true);
            let result = value.get("result").cloned().unwrap_or(Value::Null);
            if success {
                let status = result.get("status").and_then(Value::as_i64);
                if status == Some(1) {
                    if let Some(file_data) =
                        result.pointer("/filePdf/fileData").and_then(Value::as_str)
                    {
                        let pdf = base64::engine::general_purpose::STANDARD
                            .decode(file_data)
                            .map_err(|e| {
                                Error::Provider(format!("Vin-hoadon: invalid PDF base64: {e}"))
                            })?;
                        return ensure_pdf(pdf, "Vin-hoadon");
                    }
                }
                let message = result.get("message").and_then(Value::as_str).unwrap_or("");
                if status == Some(0)
                    || message.to_lowercase().contains("mã xác thực")
                    || message.to_lowercase().contains("captcha")
                {
                    return Err(Error::Captcha(if message.is_empty() {
                        "Vin-hoadon wrong captcha".to_string()
                    } else {
                        message.to_string()
                    }));
                }
                return Err(Error::Provider(if message.is_empty() {
                    "Vin-hoadon lookup failed".to_string()
                } else {
                    message.to_string()
                }));
            }
            let message = value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .or_else(|| result.get("message").and_then(Value::as_str))
                .unwrap_or("Vin-hoadon lookup failed");
            Err(Error::Provider(message.to_string()))
        }
        .await;
        match result {
            Ok(pdf) => return Ok(pdf),
            Err(Error::Captcha(_)) if attempt < max_attempts => {
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            }
            Err(err) => return Err(err),
        }
    }
    Err(Error::Captcha(
        "Vin-hoadon max captcha retries exceeded".into(),
    ))
}

pub struct VinhoadonProvider;
impl InvoiceProvider for VinhoadonProvider {
    fn name(&self) -> &'static str {
        "Vin-hoadon"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0401486901" || invoice.tvandnkntt.trim() == "0401486901"
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        find_extra(invoice, "quanlysobaomat").is_some()
            || find_extra(invoice, "sobaomat").is_some()
            || lookup_code(invoice).is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some(format!("{BASE_URL}/tracuuhoadon/tracuuxacthuc/tracuuhd")),
            code: find_extra(invoice, "quanlysobaomat")
                .or_else(|| find_extra(invoice, "sobaomat"))
                .or_else(|| lookup_code(invoice)),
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
        Box::pin(download_vinhoadon(ctx, invoice))
    }
}
