use super::prelude::*;

pub(super) async fn download_portal_pdf(
    ctx: &DownloadContext,
    invoice: &Invoice,
    haravan: bool,
) -> Result<Vec<u8>> {
    let (host, site_key, min_score, poll_ms) = if haravan {
        (
            "https://e-invoices.haravan.app",
            "6Lf_m64rAAAAAGffcBmsYu9b09qsFR_r9uBz3qDM",
            0.3,
            1500u64,
        )
    } else {
        (
            "https://tracuuhddt78.hilo.com.vn",
            "6LfHwdgUAAAAAKlRAyTgGrmwwP9_eTaJldmyM3S9",
            0.7,
            1000u64,
        )
    };
    let search_url = format!("{host}/Invoice/search");
    let keys = portal_search_keys(invoice);
    if keys.is_empty() {
        return Err(Error::MissingLookupCode(
            if haravan { "Haravan" } else { "Hilo" }.into(),
        ));
    }
    let nbmst = invoice.nbmst.trim();
    let mut last_error: Option<Error> = None;
    for key in keys.iter().take(2) {
        for attempt in 1..=2 {
            let result: Result<Vec<u8>> = async {
                let _ = ctx.get_bytes(
                        &search_url,
                        None,
                        Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
                    )
                    .await?;
                let token = solve_recaptcha_v3(
                    &ctx.client,
                    &ctx.captcha,
                    &search_url,
                    site_key,
                    "SearchInvoiceByFkeyTaxCode",
                    min_score,
                    None,
                )
                .await?;
                let resp = ctx.client
                    .post(&search_url)
                    .header(USER_AGENT, UA_CHROME)
                    .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .header(REFERER, &search_url)
                    .form(&[
                        ("TokenReCaptcha", token.as_str()),
                        ("taxcode", nbmst),
                        ("key", key.as_str()),
                        ("Srid", "1"),
                    ])
                    .send()
                    .await?;
                let bytes = ctx.response_bytes(resp, "Hilo/Haravan search").await?;
                let html = String::from_utf8_lossy(&bytes).to_string();
                let re = regex::Regex::new(
                    r#"ajxCall4Portal\s*\(\s*['"]([^'"]*)['"]\s*,\s*['"]([^'"]*)['"]\s*,\s*['"]([^'"]*)['"]"#,
                )
                .expect("regex");
                let captures = re.captures(&html).ok_or_else(|| {
                    if html.contains("Sai mã xác thực")
                        || html.contains("Mã xác thực không đúng")
                        || html.contains("reCAPTCHA")
                        || html.contains("Không được để trống")
                    {
                        Error::Captcha("Hilo/Haravan captcha validation failed".into())
                    } else if html.contains("Không tìm thấy")
                        || html.contains("không có dữ liệu")
                        || html.contains("Không có dữ liệu")
                    {
                        Error::Provider(format!(
                            "{}: invoice not found for key '{key}'",
                            if haravan { "Haravan" } else { "Hilo" }
                        ))
                    } else {
                        Error::Provider(format!(
                            "{}: ajxCall4Portal not found in search result",
                            if haravan { "Haravan" } else { "Hilo" }
                        ))
                    }
                })?;
                let invid = captures.get(1).map(|m| m.as_str()).unwrap_or("");
                let pattern = captures.get(2).map(|m| m.as_str()).unwrap_or("");
                let serial = captures.get(3).map(|m| m.as_str()).unwrap_or("");
                let pdf_url = format!("{host}/Invoice/DownloadPDF");
                let payload = json!({
                    "Pattern": pattern,
                    "Serial": serial,
                    "TaxCode": nbmst,
                    "invIDs": invid,
                });
                let resp = ctx.client
                    .post(&pdf_url)
                    .header(USER_AGENT, UA_CHROME)
                    .header(CONTENT_TYPE, "application/json; charset=utf-8")
                    .header(REFERER, &search_url)
                    .json(&payload)
                    .send()
                    .await?;
                if resp.status().is_success() {
                    let body = resp.bytes().await?.to_vec();
                    if let Ok(value) = serde_json::from_slice::<Value>(&body) {
                        if value.get("Status").and_then(|v| v.as_bool()) == Some(true) {
                            if let Some(file_name) = value.get("FileName").and_then(|v| v.as_str()) {
                                for _ in 0..15 {
                                    tokio::time::sleep(Duration::from_millis(poll_ms)).await;
                                    let poll = ctx.client
                                        .post(format!("{host}/Invoice/isCreatedFile"))
                                        .header(USER_AGENT, UA_CHROME)
                                        .header(CONTENT_TYPE, "application/json; charset=utf-8")
                                        .header(REFERER, &search_url)
                                        .json(&json!({ "fileName": file_name }))
                                        .send()
                                        .await;
                                    let Ok(poll) = poll else { continue };
                                    let Ok(poll_bytes) = poll.bytes().await else { continue };
                                    let Ok(poll_value) = serde_json::from_slice::<Value>(&poll_bytes) else { continue };
                                    if poll_value.get("Success").and_then(|v| v.as_bool()) == Some(true) {
                                        let url = format!(
                                            "{host}/Invoice/DownloadFile?fileName={}",
                                            percent_encode(file_name)
                                        );
                                        let bytes = ctx.get_bytes(&url, Some(&search_url), Some("application/pdf,*/*"))
                                            .await?;
                                        if !bytes.is_empty() {
                                            return ensure_pdf(bytes, if haravan { "Haravan" } else { "Hilo" });
                                        }
                                        break;
                                    }
                                    if poll_value.get("Status").and_then(|v| v.as_str()) == Some("FAILED") {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                Err(Error::Provider(format!(
                    "{}: DownloadPDF endpoint failed (HTML-to-PDF fallback is not configured)",
                    if haravan { "Haravan" } else { "Hilo" }
                )))
            }
            .await;
            match result {
                Ok(pdf) => return Ok(pdf),
                Err(Error::Captcha(_)) if attempt < 2 => continue,
                Err(err) => {
                    last_error = Some(err);
                    break;
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| {
        Error::Provider(format!(
            "{}: failed to download invoice",
            if haravan { "Haravan" } else { "Hilo" }
        ))
    }))
}

pub(super) fn portal_search_keys(invoice: &Invoice) -> Vec<String> {
    let mut keys = Vec::new();
    let mut add = |raw: &str| {
        let value = raw.trim();
        if value.is_empty()
            || matches!(
                value.to_lowercase().as_str(),
                "null" | "undefined" | "[]" | "{}" | "none" | "n/a"
            )
        {
            return;
        }
        if !keys.iter().any(|k: &String| k == value) {
            keys.push(value.to_string());
        }
    };
    let allowed = ["fkey", "searchkey", "hilosearchkey", "matracuu"];
    for list in [&invoice.cttkhac, &invoice.ttkhac, &invoice.nbttkhac] {
        for field in list {
            if allowed.contains(&normalize_key(&field.ttruong).as_str()) {
                add(&field.dlieu);
            }
        }
    }
    add(&invoice.provider_lookup_info);
    add(&invoice.mhdon);
    keys
}
