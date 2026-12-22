use super::prelude::*;

const BASE_URL: &str = "https://tracuuhd.smartsign.com.vn";

fn strip_html_tags(html: &str) -> String {
    let re = regex::Regex::new(r"(?is)<[^>]+>").expect("regex");
    re.replace_all(html, " ").trim().to_string()
}

fn extract_error_text(html: &str) -> Option<String> {
    let re = regex::Regex::new(r#"(?is)id=["']ContentPlaceHolder1_tabErrContent["'][^>]*>(.*?)</"#)
        .ok()?;
    let raw = re.captures(html)?.get(1)?.as_str();
    let text = strip_html_tags(raw);
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn find_download_link(html: &str, base_url: &str) -> Option<String> {
    let re =
        regex::Regex::new(r#"(?is)<a\b[^>]*\bhref\s*=\s*(?:"([^"]*)"|'([^']*)')[^>]*>(.*?)</a>"#)
            .ok()?;
    for caps in re.captures_iter(html) {
        let href = caps.get(1).or_else(|| caps.get(2))?.as_str().trim();
        let text = strip_html_tags(caps.get(3).map(|m| m.as_str()).unwrap_or(""));
        if href.to_lowercase().contains("pages/homepage/download.aspx") {
            continue;
        }
        let looks_like_link =
            href.to_lowercase().contains("download.aspx") || text.to_lowercase() == "tải về";
        if !looks_like_link {
            continue;
        }
        let mut resolved = url::Url::parse(base_url).ok()?.join(href).ok()?;
        if let Ok(base) = url::Url::parse(base_url) {
            if resolved.query().is_none() && base.query().is_some() {
                resolved.set_query(base.query());
            }
        }
        return Some(resolved.to_string());
    }
    None
}

fn extract_form_fields(html: &str) -> Vec<(String, String)> {
    let input_re = regex::Regex::new(r"(?is)<input\b[^>]*>").expect("regex");
    let mut fields = Vec::new();
    for m in input_re.find_iter(html) {
        let tag = m.as_str();
        let Some(name) = attr_value(tag, "name") else {
            continue;
        };
        let kind = attr_value(tag, "type").unwrap_or_default();
        if kind.eq_ignore_ascii_case("file") || kind.eq_ignore_ascii_case("submit") {
            continue;
        }
        let value = attr_value(tag, "value").unwrap_or_default();
        fields.push((name, value));
    }
    fields
}

fn preprocess_captcha(image: &[u8]) -> Vec<u8> {
    let Ok(img) = image::load_from_memory(image) else {
        return image.to_vec();
    };
    let mut rgba = img.to_rgba8();
    for pixel in rgba.pixels_mut() {
        let [r, g, b, _a] = pixel.0;
        if r > 120 && g < 100 && b < 100 {
            *pixel = image::Rgba([255, 255, 255, 255]);
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    if image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 100)
        .encode_image(&rgba)
        .is_ok()
    {
        out.into_inner()
    } else {
        image.to_vec()
    }
}

async fn download_smartsign(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let code = find_extra(invoice, "matracuu")
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("Smartsign".into()))?;
    let max_attempts = 5;
    for attempt in 1..=max_attempts {
        let result: Result<Vec<u8>> = async {
            let home = ctx
                .get_bytes(
                    &format!("{BASE_URL}/"),
                    None,
                    Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
                )
                .await?;
            let home_html = String::from_utf8_lossy(&home);
            let view_state = hidden_input(&home_html, "__VIEWSTATE").unwrap_or_default();
            let view_state_gen =
                hidden_input(&home_html, "__VIEWSTATEGENERATOR").unwrap_or_default();
            let event_validation =
                hidden_input(&home_html, "__EVENTVALIDATION").unwrap_or_default();
            let view_state_encrypted = hidden_input(&home_html, "__VIEWSTATEENCRYPTED");

            let captcha_bytes = ctx
                .get_bytes(
                    &format!("{BASE_URL}/Pages/CImage.aspx"),
                    Some(&format!("{BASE_URL}/")),
                    Some("image/*,*/*"),
                )
                .await?;
            let captcha_bytes = preprocess_captcha(&captcha_bytes);
            let captcha = solve_text(&ctx.client, &ctx.captcha, &captcha_bytes).await?;
            let captcha_text: String = captcha.chars().filter(|c| !c.is_whitespace()).collect();
            tokio::time::sleep(Duration::from_millis(300)).await;

            let mut lookup_form: Vec<(&str, &str)> = vec![
                (
                    "ctl00$ScriptManager1",
                    "ctl00$ContentPlaceHolder1$UpdatePanel1|btnXML",
                ),
                ("__VIEWSTATE", view_state.as_str()),
                ("__VIEWSTATEGENERATOR", view_state_gen.as_str()),
                ("__EVENTVALIDATION", event_validation.as_str()),
            ];
            if let Some(encrypted) = view_state_encrypted.as_deref() {
                lookup_form.push(("__VIEWSTATEENCRYPTED", encrypted));
            }
            lookup_form.extend([
                ("__EVENTTARGET", ""),
                ("__EVENTARGUMENT", ""),
                ("ctl00$ContentPlaceHolder1$txtCode", code.as_str()),
                ("ctl00$ContentPlaceHolder1$txtCapcha", captcha_text.as_str()),
                ("Action", "SHOW_INVOICE"),
                ("Type", ""),
            ]);
            let lookup_resp = ctx
                .client
                .post(format!("{BASE_URL}/"))
                .header(USER_AGENT, UA_CHROME)
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(REFERER, format!("{BASE_URL}/"))
                .form(&lookup_form)
                .send()
                .await?;
            let final_url = lookup_resp.url().to_string();
            let lookup_bytes = ctx.response_bytes(lookup_resp, "Smartsign lookup").await?;
            let mut lookup_html = String::from_utf8_lossy(&lookup_bytes).to_string();
            let mut post_url = if final_url.is_empty() {
                format!("{BASE_URL}/")
            } else {
                final_url.clone()
            };

            if let Some(error) = extract_error_text(&lookup_html) {
                let lower = error.to_lowercase();
                let is_captcha = lower.contains("captcha")
                    || lower.contains("xác nhận")
                    || (lower.contains("mã")
                        && (lower.contains("không đúng") || lower.contains("không chính xác")));
                if is_captcha {
                    return Err(Error::Captcha(error));
                }
                return Err(Error::Provider(format!("Smartsign lookup failed: {error}")));
            }

            let has_link_button = lookup_html.contains("ContentPlaceHolder1_LinkButtonDownloadPDF");
            let has_button = lookup_html.contains("ContentPlaceHolder1_ButtonDownLoadPDF");
            if !has_link_button && !has_button {
                if let Some(link) = find_download_link(&lookup_html, &post_url) {
                    let download_page = ctx
                        .get_bytes(&link, Some(&post_url), Some("text/html,*/*"))
                        .await?;
                    lookup_html = String::from_utf8_lossy(&download_page).to_string();
                    post_url = link;
                }
            }
            let has_link_button = lookup_html.contains("ContentPlaceHolder1_LinkButtonDownloadPDF");
            let has_button = lookup_html.contains("ContentPlaceHolder1_ButtonDownLoadPDF");
            if !has_link_button && !has_button {
                return Err(Error::Provider(format!(
                    "Smartsign: download button not found at {} (len={}) html={}",
                    post_url,
                    lookup_html.len(),
                    preview_text(lookup_html.as_bytes())
                )));
            }

            let mut fields = extract_form_fields(&lookup_html);
            let set_field = |fields: &mut Vec<(String, String)>, name: &str, value: &str| {
                if let Some((_, v)) = fields.iter_mut().find(|(k, _)| k == name) {
                    *v = value.to_string();
                } else {
                    fields.push((name.to_string(), value.to_string()));
                }
            };
            if has_button {
                set_field(
                    &mut fields,
                    "ctl00$ContentPlaceHolder1$ButtonDownLoadPDF",
                    "Tải file PDF",
                );
                set_field(&mut fields, "__EVENTTARGET", "");
                set_field(&mut fields, "__EVENTARGUMENT", "");
            } else {
                set_field(
                    &mut fields,
                    "__EVENTTARGET",
                    "ctl00$ContentPlaceHolder1$LinkButtonDownloadPDF",
                );
                set_field(&mut fields, "__EVENTARGUMENT", "");
                fields.retain(|(k, _)| k != "ctl00$ContentPlaceHolder1$ButtonDownLoadPDF");
            }

            let mut form = reqwest::multipart::Form::new();
            for (name, value) in fields {
                form = form.text(name, value);
            }
            let empty_part = reqwest::multipart::Part::bytes(Vec::new())
                .file_name("")
                .mime_str("application/octet-stream")?;
            form = form.part("ctl00$ContentPlaceHolder1$fle", empty_part);
            let resp = ctx
                .client
                .post(&post_url)
                .header(USER_AGENT, UA_CHROME)
                .header(REFERER, &post_url)
                .multipart(form)
                .send()
                .await?;
            let bytes = ctx.response_bytes(resp, "Smartsign download").await?;
            if bytes.starts_with(b"%PDF") {
                return Ok(bytes);
            }
            let text = preview_text(&bytes);
            if text.contains("<html") || text.contains("<form") {
                return Err(Error::Provider(
                    "Smartsign: server returned HTML instead of PDF".into(),
                ));
            }
            ensure_pdf(bytes, "Smartsign")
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
        "Smartsign max captcha retries exceeded".into(),
    ))
}

pub struct SmartsignProvider;
impl InvoiceProvider for SmartsignProvider {
    fn name(&self) -> &'static str {
        "smartsign provider"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0309612872"
            || invoice.tvandnkntt.trim() == "0309612872"
            || find_extra(invoice, "trangtracuu")
                .map(|v| v.contains("smartsign.com.vn"))
                .unwrap_or(false)
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        find_extra(invoice, "matracuu").is_some() || lookup_code(invoice).is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some(format!("{BASE_URL}/")),
            code: find_extra(invoice, "matracuu"),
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
        Box::pin(download_smartsign(ctx, invoice))
    }
}
