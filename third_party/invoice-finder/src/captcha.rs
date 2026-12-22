use crate::error::{Error, Result};
use base64::Engine;
use reqwest::Client;
use serde_json::{json, Value};
use std::time::Duration;

pub const DEFAULT_CAPSOLVER_BASE: &str = "https://api.capsolver.com";
pub const DEFAULT_NOPECHA_BASE: &str = "https://api.nopecha.com";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptchaUsageUser {
    pub user_id: String,
    pub user_email: Option<String>,
}

/// Configuration for captcha solving.
///
/// Two backends are supported:
/// - OCR HTTP endpoint for image/text captchas (multipart `image` -> JSON `{ "text": "..." }`),
///   matching hddt's `https://orc.taihoadon.online/solve` service.
/// - NopeCHA API keys for text captcha, reCAPTCHA v2/v3, Turnstile and slider captcha.
/// - CapSolver API key for reCAPTCHA v2/v3 and Turnstile.
///
/// Use [`CaptchaConfig::from_env`] to configure from environment variables.
#[derive(Debug, Clone)]
pub struct CaptchaConfig {
    pub ocr_endpoint: Option<String>,
    pub ocr_api_key: Option<String>,
    pub capsolver_key: Option<String>,
    pub nopecha_keys: Vec<String>,
    pub capsolver_base_url: String,
    pub nopecha_base_url: String,
    pub nopecha_proxy: Option<String>,
    pub usage_user: Option<CaptchaUsageUser>,
}

impl Default for CaptchaConfig {
    fn default() -> Self {
        Self {
            ocr_endpoint: None,
            ocr_api_key: None,
            capsolver_key: None,
            nopecha_keys: Vec::new(),
            capsolver_base_url: DEFAULT_CAPSOLVER_BASE.to_string(),
            nopecha_base_url: DEFAULT_NOPECHA_BASE.to_string(),
            nopecha_proxy: None,
            usage_user: None,
        }
    }
}

impl CaptchaConfig {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_env() -> Self {
        fn env_any(names: &[&str]) -> Option<String> {
            names
                .iter()
                .find_map(|name| std::env::var(name).ok())
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        }

        let nopecha_raw = env_any(&["NOPECHA_KEYS", "NOPECHA_KEY"]).unwrap_or_default();
        let nopecha_keys = nopecha_raw
            .split(['\n', ',', ';'])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .collect();

        let mut config = Self {
            ocr_endpoint: env_any(&["CAPTCHA_OCR_ENDPOINT", "OCR_ENDPOINT"]),
            ocr_api_key: env_any(&["CAPTCHA_OCR_API_KEY", "OCR_API_KEY"]),
            capsolver_key: env_any(&["CAP_SOLVER_KEY", "CAPSOLVER_KEY"]),
            nopecha_keys,
            capsolver_base_url: env_any(&["CAPSOLVER_API_BASE"])
                .unwrap_or_else(|| DEFAULT_CAPSOLVER_BASE.to_string()),
            nopecha_base_url: env_any(&["NOPECHA_API_BASE"])
                .unwrap_or_else(|| DEFAULT_NOPECHA_BASE.to_string()),
            nopecha_proxy: env_any(&["CAPTCHA_PROXY_URL", "PROXY_VNPT2", "PROXY_MEINVOICE"]),
            usage_user: None,
        };
        if config.capsolver_base_url.is_empty() {
            config.capsolver_base_url = DEFAULT_CAPSOLVER_BASE.to_string();
        }
        if config.nopecha_base_url.is_empty() {
            config.nopecha_base_url = DEFAULT_NOPECHA_BASE.to_string();
        }
        config
    }

    pub fn with_ocr_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.ocr_endpoint = Some(endpoint.into());
        self
    }

    pub fn with_ocr_api_key(mut self, key: impl Into<String>) -> Self {
        self.ocr_api_key = Some(key.into());
        self
    }

    pub fn with_capsolver_key(mut self, key: impl Into<String>) -> Self {
        self.capsolver_key = Some(key.into());
        self
    }

    pub fn with_nopecha_key(mut self, key: impl Into<String>) -> Self {
        self.nopecha_keys.push(key.into());
        self
    }

    pub fn with_nopecha_proxy(mut self, proxy: impl Into<String>) -> Self {
        self.nopecha_proxy = Some(proxy.into());
        self
    }

    pub fn has_text_solver(&self) -> bool {
        self.ocr_endpoint.is_some() || !self.nopecha_keys.is_empty()
    }

    pub fn has_token_solver(&self) -> bool {
        self.capsolver_key.is_some() || !self.nopecha_keys.is_empty()
    }
}

fn nopecha_usage_config() -> Option<(String, String)> {
    fn env_nonempty(names: &[&str]) -> Option<String> {
        names
            .iter()
            .find_map(|name| std::env::var(name).ok())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    }
    let url = env_nonempty(&["NEXT_PUBLIC_SUPABASE_URL", "SUPABASE_URL"])?;
    let key = env_nonempty(&["SUPABASE_SECRET_KEY", "SUPABASE_SERVICE_ROLE_KEY"])?;
    Some((url, key))
}

async fn post_nopecha_usage(
    client: &Client,
    endpoint: &str,
    key: &str,
    user: &CaptchaUsageUser,
    usage_type: &str,
    cost: u32,
) {
    let _ = client
        .post(endpoint)
        .header("apikey", key)
        .header("Authorization", format!("Bearer {key}"))
        .json(&json!({
            "user_id": user.user_id,
            "user_email": user.user_email,
            "type": usage_type,
            "cost": cost,
        }))
        .send()
        .await;
}

fn log_nopecha_usage(client: &Client, config: &CaptchaConfig, usage_type: &str, cost: u32) {
    let Some(user) = config.usage_user.as_ref() else {
        return;
    };
    if user.user_id.trim().is_empty() {
        return;
    }
    let Some((base_url, key)) = nopecha_usage_config() else {
        return;
    };
    let endpoint = format!("{}/rest/v1/nopecha_usage", base_url.trim_end_matches('/'));
    let client = client.clone();
    let user = user.clone();
    let usage_type = usage_type.to_string();
    tokio::spawn(async move {
        post_nopecha_usage(&client, &endpoint, &key, &user, &usage_type, cost).await;
    });
}

pub(crate) async fn solve_text(
    client: &Client,
    config: &CaptchaConfig,
    image: &[u8],
) -> Result<String> {
    let mut last_error: Option<String> = None;

    if let Some(endpoint) = &config.ocr_endpoint {
        match solve_text_ocr(client, endpoint, config.ocr_api_key.as_deref(), image).await {
            Ok(text) if !text.trim().is_empty() => return Ok(text.trim().to_string()),
            Ok(_) => last_error = Some("OCR service returned empty text".to_string()),
            Err(err) => last_error = Some(err.to_string()),
        }
    }

    if !config.nopecha_keys.is_empty() {
        let base64 = base64::engine::general_purpose::STANDARD.encode(image);
        match nopecha_text_captcha(client, config, &base64).await {
            Ok(text) if !text.trim().is_empty() => {
                log_nopecha_usage(client, config, "textcaptcha", 1);
                return Ok(text.trim().to_string());
            }
            Ok(_) => last_error = Some("Nopecha returned empty text".to_string()),
            Err(err) => last_error = Some(err.to_string()),
        }
    }

    Err(Error::Captcha(last_error.unwrap_or_else(|| {
        "no text captcha solver configured (set CAPTCHA_OCR_ENDPOINT or NOPECHA_KEY)".to_string()
    })))
}

async fn solve_text_ocr(
    client: &Client,
    endpoint: &str,
    api_key: Option<&str>,
    image: &[u8],
) -> Result<String> {
    let part = reqwest::multipart::Part::bytes(image.to_vec())
        .file_name("captcha.png")
        .mime_str("image/png")?;
    let form = reqwest::multipart::Form::new().part("image", part);
    let mut request = client.post(endpoint).multipart(form);
    if let Some(key) = api_key.filter(|k| !k.trim().is_empty()) {
        request = request.header("x-api-key", key.trim());
    }
    let resp = request.send().await?;
    let status = resp.status();
    let bytes = resp.bytes().await?;
    if !status.is_success() {
        return Err(Error::Captcha(format!(
            "OCR service HTTP {status}: {}",
            String::from_utf8_lossy(&bytes[..bytes.len().min(200)])
        )));
    }
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|e| Error::Captcha(format!("OCR service invalid JSON: {e}")))?;
    value
        .get("text")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| Error::Captcha("OCR service response missing `text`".to_string()))
}

async fn nopecha_text_captcha(
    client: &Client,
    config: &CaptchaConfig,
    image_base64: &str,
) -> Result<String> {
    let mut last_error = String::new();
    for key in &config.nopecha_keys {
        let base = config.nopecha_base_url.trim_end_matches('/');
        let mut request = client.post(base).json(&json!({
            "key": key,
            "type": "textcaptcha",
            "image_data": [image_base64],
        }));
        if !key.is_empty() {
            request = request.header("Authorization", format!("Bearer {key}"));
        }
        let resp = match request.send().await {
            Ok(r) => r,
            Err(err) => {
                last_error = err.to_string();
                continue;
            }
        };
        let status = resp.status();
        let bytes = resp.bytes().await.unwrap_or_default();
        if !status.is_success() {
            last_error = format!(
                "Nopecha submit HTTP {status}: {}",
                String::from_utf8_lossy(&bytes[..bytes.len().min(200)])
            );
            continue;
        }
        let value: Value = match serde_json::from_slice(&bytes) {
            Ok(v) => v,
            Err(err) => {
                last_error = err.to_string();
                continue;
            }
        };
        if let Some(err) = value.get("error") {
            last_error = format!("Nopecha error: {err}");
            continue;
        }
        let job_id = match value.get("data").and_then(|v| v.as_str()) {
            Some(id) => id.to_string(),
            None => {
                last_error = "Nopecha response missing job id".to_string();
                continue;
            }
        };
        match poll_nopecha_recognition(client, config, key, &job_id).await {
            Ok(solution) => {
                if let Some(first) = solution.first() {
                    return Ok(match first {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    });
                }
                last_error = "Nopecha returned empty solution".to_string();
            }
            Err(err) => last_error = err.to_string(),
        }
    }
    Err(Error::Captcha(last_error))
}

async fn poll_nopecha_recognition(
    client: &Client,
    config: &CaptchaConfig,
    key: &str,
    job_id: &str,
) -> Result<Vec<Value>> {
    let base = config.nopecha_base_url.trim_end_matches('/');
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let url = format!(
            "{base}/?key={}&id={}",
            percent_encode(key),
            percent_encode(job_id)
        );
        let resp = match client.get(&url).send().await {
            Ok(r) => r,
            Err(_) => continue,
        };
        if !resp.status().is_success() {
            continue;
        }
        let value: Value = match resp.json().await {
            Ok(v) => v,
            Err(_) => continue,
        };
        if let Some(err) = value.get("error") {
            if err.as_i64() == Some(14) {
                continue;
            }
            return Err(Error::Captcha(format!(
                "Nopecha recognition error: {value}"
            )));
        }
        if let Some(data) = value.get("data").and_then(|v| v.as_array()) {
            return Ok(data.clone());
        }
    }
    Err(Error::Captcha(
        "timed out waiting for Nopecha recognition result".to_string(),
    ))
}

pub async fn solve_recaptcha_v2(
    client: &Client,
    config: &CaptchaConfig,
    website_url: &str,
    website_key: &str,
    user_agent: Option<&str>,
    is_invisible: bool,
) -> Result<String> {
    let mut last_error = String::new();
    if let Some(key) = config.capsolver_key.as_deref() {
        let mut task = json!({
            "type": "ReCaptchaV2TaskProxyLess",
            "websiteURL": website_url,
            "websiteKey": website_key,
            "isInvisible": is_invisible,
        });
        if let Some(ua) = user_agent {
            task["userAgent"] = json!(ua);
        }
        match capsolver_solve(client, config, key, task, 60, 1500).await {
            Ok(token) => return Ok(token),
            Err(err) => last_error = err.to_string(),
        }
    }
    if !config.nopecha_keys.is_empty() {
        for key in &config.nopecha_keys {
            let base = config.nopecha_base_url.trim_end_matches('/');
            let mut payload = json!({
                "key": key,
                "type": "recaptcha2",
                "sitekey": website_key,
                "url": website_url,
            });
            if let Some(ua) = user_agent {
                payload["useragent"] = json!(ua);
            }
            match nopecha_token(client, base, key, &payload).await {
                Ok(token) => {
                    log_nopecha_usage(client, config, "recaptcha2", 20);
                    return Ok(token);
                }
                Err(err) => last_error = err.to_string(),
            }
        }
    }
    Err(Error::Captcha(if last_error.is_empty() {
        "no reCAPTCHA v2 solver configured (set CAP_SOLVER_KEY or NOPECHA_KEY)".to_string()
    } else {
        last_error
    }))
}

pub(crate) async fn solve_recaptcha_v3(
    client: &Client,
    config: &CaptchaConfig,
    website_url: &str,
    website_key: &str,
    page_action: &str,
    min_score: f64,
    user_agent: Option<&str>,
) -> Result<String> {
    let mut last_error = String::new();
    if let Some(key) = config.capsolver_key.as_deref() {
        let mut task = json!({
            "type": "ReCaptchaV3TaskProxyLess",
            "websiteURL": website_url,
            "websiteKey": website_key,
            "pageAction": page_action,
            "minScore": min_score,
        });
        if let Some(ua) = user_agent {
            task["userAgent"] = json!(ua);
        }
        match capsolver_solve(client, config, key, task, 60, 2000).await {
            Ok(token) => return Ok(token),
            Err(err) => last_error = err.to_string(),
        }
    }
    if !config.nopecha_keys.is_empty() {
        for key in &config.nopecha_keys {
            let base = config.nopecha_base_url.trim_end_matches('/');
            let mut payload = json!({
                "key": key,
                "type": "recaptcha3",
                "sitekey": website_key,
                "url": website_url,
                "enterprise": false,
                "data": { "action": page_action },
            });
            if let Some(ua) = user_agent {
                payload["useragent"] = json!(ua);
            }
            match nopecha_token(client, base, key, &payload).await {
                Ok(token) => {
                    log_nopecha_usage(client, config, "recaptcha3", 20);
                    return Ok(token);
                }
                Err(err) => last_error = err.to_string(),
            }
        }
    }
    Err(Error::Captcha(if last_error.is_empty() {
        "no reCAPTCHA v3 solver configured (set CAP_SOLVER_KEY or NOPECHA_KEY)".to_string()
    } else {
        last_error
    }))
}

pub(crate) async fn solve_turnstile(
    client: &Client,
    config: &CaptchaConfig,
    website_url: &str,
    website_key: &str,
    action: Option<&str>,
) -> Result<String> {
    let mut last_error = String::new();
    if let Some(key) = config.capsolver_key.as_deref() {
        let mut task = json!({
            "type": "AntiTurnstileTaskProxyLess",
            "websiteURL": website_url,
            "websiteKey": website_key,
        });
        if let Some(action) = action {
            task["metadata"] = json!({ "action": action });
        }
        match capsolver_solve(client, config, key, task, 60, 1500).await {
            Ok(token) => return Ok(token),
            Err(err) => last_error = err.to_string(),
        }
    }
    if !config.nopecha_keys.is_empty() {
        let proxy = config
            .nopecha_proxy
            .as_deref()
            .map(str::trim)
            .filter(|proxy| !proxy.is_empty());
        let proxy_payload = match proxy {
            Some(raw) => Some(nopecha_proxy_payload(raw).ok_or_else(|| {
                Error::Captcha(format!("Proxy NopeCHA không hợp lệ: {raw}"))
            })?),
            None => None,
        };
        for key in &config.nopecha_keys {
            let base = config.nopecha_base_url.trim_end_matches('/');
            // With no proxy configured, try NopeCHA's direct connection instead
            // of refusing before the request.
            let mut payload = json!({
                "key": key,
                "type": "turnstile",
                "sitekey": website_key,
                "url": website_url,
            });
            if let Some(proxy) = &proxy_payload {
                payload["proxy"] = proxy.clone();
            }
            if let Some(action) = action {
                payload["data"] = json!({ "action": action });
            }
            match nopecha_token(client, base, key, &payload).await {
                Ok(token) => {
                    log_nopecha_usage(client, config, "turnstile", 20);
                    return Ok(token);
                }
                Err(err) => last_error = err.to_string(),
            }
        }
    }
    Err(Error::Captcha(if last_error.is_empty() {
        "no Turnstile solver configured (set CAP_SOLVER_KEY or NOPECHA_KEY)".to_string()
    } else {
        last_error
    }))
}

/// NopeCHA's Turnstile endpoint wants a structured proxy object, not a URL
/// string. Like the old hddt parser, a SOCKS proxy carrying credentials is sent
/// as HTTP CONNECT because the VN proxy accepts both and NopeCHA ignores SOCKS
/// auth.
fn nopecha_proxy_payload(raw: &str) -> Option<Value> {
    let cleaned = raw.trim();
    if cleaned.is_empty() {
        return None;
    }
    let source = if cleaned.contains("://") {
        cleaned.to_string()
    } else {
        format!("http://{cleaned}")
    };
    let parsed = url::Url::parse(&source).ok()?;
    let mut scheme = parsed.scheme().to_lowercase();
    let username = decode_url_component(parsed.username());
    let password = decode_url_component(parsed.password().unwrap_or(""));
    if matches!(scheme.as_str(), "socks" | "socks5" | "socks5h")
        && (!username.is_empty() || !password.is_empty())
    {
        scheme = "http".to_string();
    }
    let host = parsed.host_str()?.to_string();
    let port = parsed.port().or_else(|| match scheme.as_str() {
        "http" => Some(80),
        "https" => Some(443),
        "socks" | "socks5" | "socks5h" => Some(1080),
        _ => None,
    })?;
    let mut payload = json!({ "scheme": scheme, "host": host, "port": port });
    if !username.is_empty() {
        payload["username"] = json!(username);
    }
    if !password.is_empty() {
        payload["password"] = json!(password);
    }
    Some(payload)
}

fn decode_url_component(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(value) = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Solve a slider captcha using Nopecha's GeeTest API. Returns the X offset in pixels.
pub(crate) async fn solve_slider(
    client: &Client,
    config: &CaptchaConfig,
    piece_base64: &str,
    background_base64: &str,
) -> Result<u32> {
    let bg_clean = background_base64
        .split_once(";base64,")
        .map(|(_, b)| b)
        .unwrap_or(background_base64);
    let bg_bytes = base64::engine::general_purpose::STANDARD
        .decode(bg_clean)
        .map_err(|e| Error::Captcha(format!("invalid slider background base64: {e}")))?;
    let width = image_width(&bg_bytes).unwrap_or(280) as f64;
    let bg_data_url = if background_base64.starts_with("data:") {
        background_base64.to_string()
    } else {
        format!("data:image/png;base64,{background_base64}")
    };
    let piece_data_url = if piece_base64.starts_with("data:") {
        piece_base64.to_string()
    } else {
        format!("data:image/png;base64,{piece_base64}")
    };
    let mut last_error = String::new();
    for key in &config.nopecha_keys {
        let base = config.nopecha_base_url.trim_end_matches('/');
        let mut request = client.post(base).json(&json!({
            "key": key,
            "type": "geetest",
            "task": "Drag the slider to complete the puzzle",
            "image_data": [bg_data_url, piece_data_url],
        }));
        if !key.is_empty() {
            request = request.header("Authorization", format!("Bearer {key}"));
        }
        let resp = match request.send().await {
            Ok(r) => r,
            Err(err) => {
                last_error = err.to_string();
                continue;
            }
        };
        if !resp.status().is_success() {
            last_error = format!("Nopecha geetest HTTP {}", resp.status());
            continue;
        }
        let value: Value = match resp.json().await {
            Ok(v) => v,
            Err(err) => {
                last_error = err.to_string();
                continue;
            }
        };
        if value.get("error").is_some() {
            last_error = format!("Nopecha geetest error: {value}");
            continue;
        }
        let job_id = match value.get("data").and_then(|v| v.as_str()) {
            Some(v) => v.to_string(),
            None => {
                last_error = "Nopecha geetest missing job id".to_string();
                continue;
            }
        };
        match poll_nopecha_recognition(client, config, key, &job_id).await {
            Ok(solution) => {
                let first = solution.first();
                let percent = match first {
                    Some(Value::Number(n)) => n.as_f64(),
                    Some(Value::String(s)) => s.parse::<f64>().ok(),
                    _ => None,
                };
                if let Some(percent) = percent {
                    log_nopecha_usage(client, config, "slider", 5);
                    return Ok(((percent / 100.0) * width).round() as u32);
                }
                last_error = "Nopecha geetest returned invalid offset".to_string();
            }
            Err(err) => last_error = err.to_string(),
        }
    }
    if let Some(offset) = solve_slider_local(piece_base64, &bg_bytes) {
        return Ok(offset);
    }
    Err(Error::Captcha(if last_error.is_empty() {
        "no slider captcha solver configured (set NOPECHA_KEY)".to_string()
    } else {
        last_error
    }))
}

async fn capsolver_solve(
    client: &Client,
    config: &CaptchaConfig,
    api_key: &str,
    task: Value,
    timeout_secs: u64,
    poll_interval_ms: u64,
) -> Result<String> {
    let base = config.capsolver_base_url.trim_end_matches('/');
    let create_resp = client
        .post(format!("{base}/createTask"))
        .json(&json!({ "clientKey": api_key, "task": task }))
        .send()
        .await?;
    let status = create_resp.status();
    let bytes = create_resp.bytes().await?;
    if !status.is_success() {
        return Err(Error::Captcha(format!(
            "CapSolver createTask HTTP {status}: {}",
            String::from_utf8_lossy(&bytes[..bytes.len().min(200)])
        )));
    }
    let create: Value = serde_json::from_slice(&bytes)
        .map_err(|e| Error::Captcha(format!("CapSolver invalid JSON: {e}")))?;
    if create.get("errorId").and_then(|v| v.as_i64()).unwrap_or(0) != 0 {
        return Err(Error::Captcha(capsolver_error(&create, "createTask")));
    }
    let task_id = create
        .get("taskId")
        .and_then(|v| v.as_str())
        .ok_or_else(|| Error::Captcha("CapSolver createTask returned no taskId".to_string()))?;

    let started = tokio::time::Instant::now();
    let timeout = Duration::from_secs(timeout_secs);
    loop {
        if started.elapsed() >= timeout {
            return Err(Error::Captcha(format!(
                "CapSolver timed out after {timeout_secs}s"
            )));
        }
        tokio::time::sleep(Duration::from_millis(poll_interval_ms)).await;
        let resp = match client
            .post(format!("{base}/getTaskResult"))
            .json(&json!({ "clientKey": api_key, "taskId": task_id }))
            .send()
            .await
        {
            Ok(r) => r,
            Err(_) => continue,
        };
        if !resp.status().is_success() {
            continue;
        }
        let value: Value = match resp.json().await {
            Ok(v) => v,
            Err(_) => continue,
        };
        if value.get("errorId").and_then(|v| v.as_i64()).unwrap_or(0) != 0 {
            return Err(Error::Captcha(capsolver_error(&value, "getTaskResult")));
        }
        if value.get("status").and_then(|v| v.as_str()) == Some("ready") {
            let solution = value.get("solution");
            let token = solution
                .and_then(|s| {
                    s.get("gRecaptchaResponse")
                        .or_else(|| s.get("token"))
                        .and_then(|v| v.as_str())
                })
                .filter(|t| !t.trim().is_empty())
                .ok_or_else(|| Error::Captcha("CapSolver ready but missing token".to_string()))?;
            return Ok(token.to_string());
        }
    }
}

fn capsolver_error(value: &Value, stage: &str) -> String {
    let desc = value
        .get("errorDescription")
        .or_else(|| value.get("errorCode"))
        .and_then(|v| v.as_str())
        .unwrap_or("unknown error");
    format!("CapSolver {stage} error: {desc}")
}

async fn nopecha_token(client: &Client, base: &str, key: &str, payload: &Value) -> Result<String> {
    let mut request = client.post(format!("{base}/token")).json(payload);
    if !key.is_empty() {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let resp = request.send().await?;
    let status = resp.status();
    let bytes = resp.bytes().await?;
    if !status.is_success() {
        return Err(Error::Captcha(format!(
            "Nopecha token submit HTTP {status}: {}",
            String::from_utf8_lossy(&bytes[..bytes.len().min(200)])
        )));
    }
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|e| Error::Captcha(format!("Nopecha invalid JSON: {e}")))?;
    if let Some(err) = value.get("error") {
        return Err(Error::Captcha(format!(
            "Nopecha token error: {value} ({err})"
        )));
    }
    let job_id = value
        .get("data")
        .and_then(|v| v.as_str())
        .ok_or_else(|| Error::Captcha("Nopecha token response missing job id".to_string()))?;
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(3000)).await;
        let url = format!(
            "{base}/token?key={}&id={}",
            percent_encode(key),
            percent_encode(job_id)
        );
        let resp = match client.get(&url).send().await {
            Ok(r) => r,
            Err(_) => continue,
        };
        if !resp.status().is_success() {
            continue;
        }
        let value: Value = match resp.json().await {
            Ok(v) => v,
            Err(_) => continue,
        };
        if let Some(err) = value.get("error") {
            if err.as_i64() == Some(14) {
                continue;
            }
            return Err(Error::Captcha(format!("Nopecha token error: {value}")));
        }
        if let Some(token) = value.get("data").and_then(|v| v.as_str()) {
            if !token.trim().is_empty() {
                return Ok(token.to_string());
            }
        }
    }
    Err(Error::Captcha(
        "timed out waiting for Nopecha token result".to_string(),
    ))
}

fn percent_encode(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::new();
    for b in value.as_bytes() {
        let keep = b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'~');
        if keep {
            out.push(*b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

fn solve_slider_local(piece_base64: &str, bg_bytes: &[u8]) -> Option<u32> {
    let piece_clean = piece_base64
        .split_once(";base64,")
        .map(|(_, b)| b)
        .unwrap_or(piece_base64);
    let piece_bytes = base64::engine::general_purpose::STANDARD
        .decode(piece_clean.trim())
        .ok()?;
    let bg = image::load_from_memory(bg_bytes).ok()?.to_rgba8();
    let piece = image::load_from_memory(&piece_bytes).ok()?.to_rgba8();
    let (bg_w, bg_h) = bg.dimensions();
    let (piece_w, piece_h) = piece.dimensions();
    if piece_w == 0 || piece_h == 0 || piece_w > bg_w || piece_h > bg_h {
        return None;
    }
    let bg_raw = bg.as_raw();
    let piece_raw = piece.as_raw();
    let mut best_x = 0u32;
    let mut min_diff = f64::INFINITY;
    for y in 0..=(bg_h - piece_h) {
        for x in 0..=(bg_w - piece_w) {
            let mut diff = 0f64;
            let mut count = 0u32;
            let mut py = 0u32;
            while py < piece_h {
                let by = y + py;
                let mut px = 0u32;
                while px + 1 < piece_w {
                    let bx = x + px;
                    if bx + 1 >= bg_w {
                        break;
                    }
                    let p_idx = ((py * piece_w + px) * 4) as usize;
                    let p_next = ((py * piece_w + px + 1) * 4) as usize;
                    let alpha = piece_raw[p_idx + 3];
                    if alpha >= 100 {
                        let p_gray1 = 0.299 * piece_raw[p_idx] as f64
                            + 0.587 * piece_raw[p_idx + 1] as f64
                            + 0.114 * piece_raw[p_idx + 2] as f64;
                        let p_gray2 = 0.299 * piece_raw[p_next] as f64
                            + 0.587 * piece_raw[p_next + 1] as f64
                            + 0.114 * piece_raw[p_next + 2] as f64;
                        let p_grad = p_gray2 - p_gray1;
                        let b_idx = ((by * bg_w + bx) * 4) as usize;
                        let b_next = ((by * bg_w + bx + 1) * 4) as usize;
                        let b_gray1 = 0.299 * bg_raw[b_idx] as f64
                            + 0.587 * bg_raw[b_idx + 1] as f64
                            + 0.114 * bg_raw[b_idx + 2] as f64;
                        let b_gray2 = 0.299 * bg_raw[b_next] as f64
                            + 0.587 * bg_raw[b_next + 1] as f64
                            + 0.114 * bg_raw[b_next + 2] as f64;
                        let b_grad = b_gray2 - b_gray1;
                        diff += (p_grad - b_grad).abs();
                        count += 1;
                    }
                    px += 2;
                }
                py += 2;
            }
            if count > 0 {
                let avg = diff / count as f64;
                if avg < min_diff {
                    min_diff = avg;
                    best_x = x;
                }
            }
        }
    }
    Some(best_x)
}

fn image_width(buffer: &[u8]) -> Option<u32> {
    if buffer.len() >= 24
        && buffer[0] == 0x89
        && buffer[1] == 0x50
        && buffer[2] == 0x4e
        && buffer[3] == 0x47
    {
        return Some(u32::from_be_bytes([
            buffer[16], buffer[17], buffer[18], buffer[19],
        ]));
    }
    if buffer.len() >= 4 && buffer[0] == 0xff && buffer[1] == 0xd8 {
        let mut offset = 2usize;
        while offset + 8 < buffer.len() {
            if buffer[offset] != 0xff {
                break;
            }
            let marker = buffer[offset + 1];
            if marker == 0xd9 || marker == 0xda {
                break;
            }
            if (0xc0..=0xc3).contains(&marker)
                || (0xc5..=0xc7).contains(&marker)
                || (0xc9..=0xcb).contains(&marker)
                || (0xcd..=0xcf).contains(&marker)
            {
                return Some(u16::from_be_bytes([buffer[offset + 7], buffer[offset + 8]]) as u32);
            }
            let len = u16::from_be_bytes([buffer[offset + 2], buffer[offset + 3]]) as usize;
            if len < 2 {
                break;
            }
            offset += 2 + len;
        }
    }
    if buffer.len() >= 10 && &buffer[0..3] == b"GIF" {
        return Some(u16::from_le_bytes([buffer[6], buffer[7]]) as u32);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_server<F>(expected: usize, handler: F) -> String
    where
        F: Fn(&str, &str) -> (u16, String) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handler = std::sync::Arc::new(handler);
        tokio::spawn(async move {
            for _ in 0..expected {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("");
                let (status, body) = handler(method, path);
                let reason = if status == 200 { "OK" } else { "ERROR" };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn solves_text_captcha_via_ocr_endpoint() {
        let base = spawn_mock_server(1, |method, path| {
            assert_eq!(method, "POST");
            assert_eq!(path, "/solve");
            (200, r#"{"text":"AB12"}"#.to_string())
        })
        .await;
        let client = Client::new();
        let config = CaptchaConfig::new()
            .with_ocr_endpoint(format!("{base}/solve"))
            .with_ocr_api_key("test-key");
        let solved = solve_text(&client, &config, b"fake-image-bytes")
            .await
            .expect("solve text");
        assert_eq!(solved, "AB12");
    }

    #[tokio::test]
    async fn solve_text_logs_nopecha_usage_to_supabase() {
        let nopecha_base = spawn_mock_server(2, |method, path| match (method, path) {
            ("POST", "/") => (200, r#"{"data":"job-1"}"#.to_string()),
            ("GET", p) if p.starts_with("/?key=k1&id=job-1") => {
                (200, r#"{"data":["WXYZ"]}"#.to_string())
            }
            other => (404, format!("unexpected {other:?}")),
        })
        .await;

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (tx, rx) = std::sync::mpsc::channel();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 16384];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let response = "HTTP/1.1 201 Created\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
            let _ = tx.send(req);
        });

        std::env::set_var("NEXT_PUBLIC_SUPABASE_URL", format!("http://{addr}"));
        std::env::set_var("SUPABASE_SECRET_KEY", "secret-key");
        let client = Client::new();
        let config = CaptchaConfig {
            nopecha_keys: vec!["k1".to_string()],
            nopecha_base_url: nopecha_base,
            usage_user: Some(CaptchaUsageUser {
                user_id: "user-42".to_string(),
                user_email: Some("u@example.com".to_string()),
            }),
            ..CaptchaConfig::default()
        };
        let solved = solve_text(&client, &config, b"fake-image-bytes")
            .await
            .expect("solve text");
        assert_eq!(solved, "WXYZ");

        let req = tokio::task::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(2)))
            .await
            .expect("join")
            .expect("usage log request");
        std::env::remove_var("NEXT_PUBLIC_SUPABASE_URL");
        std::env::remove_var("SUPABASE_SECRET_KEY");
        assert!(
            req.starts_with("POST /rest/v1/nopecha_usage HTTP/1.1"),
            "{req}"
        );
        let lower = req.to_lowercase();
        assert!(lower.contains("apikey: secret-key"), "{req}");
        assert!(lower.contains("authorization: bearer secret-key"), "{req}");
        let body = req.split("\r\n\r\n").nth(1).unwrap_or("");
        let value: Value = serde_json::from_str(body).expect("usage json");
        assert_eq!(value["user_id"], "user-42");
        assert_eq!(value["user_email"], "u@example.com");
        assert_eq!(value["type"], "textcaptcha");
        assert_eq!(value["cost"], 1);
    }

    #[tokio::test]
    async fn solves_text_captcha_via_nopecha() {
        let base = spawn_mock_server(2, |method, path| match (method, path) {
            ("POST", "/") => (200, r#"{"data":"job-1"}"#.to_string()),
            ("GET", p) if p.starts_with("/?key=k1&id=job-1") => {
                (200, r#"{"data":["WXYZ"]}"#.to_string())
            }
            other => (404, format!("unexpected {other:?}")),
        })
        .await;
        let client = Client::new();
        let config = CaptchaConfig {
            nopecha_keys: vec!["k1".to_string()],
            nopecha_base_url: base,
            ..CaptchaConfig::default()
        };
        let solved = solve_text(&client, &config, b"fake-image-bytes")
            .await
            .expect("solve text");
        assert_eq!(solved, "WXYZ");
    }

    #[tokio::test]
    async fn solves_recaptcha_v3_via_capsolver() {
        let base = spawn_mock_server(2, |method, path| match (method, path) {
            ("POST", "/createTask") => (200, r#"{"errorId":0,"taskId":"task-1"}"#.to_string()),
            ("POST", "/getTaskResult") => (
                200,
                r#"{"errorId":0,"status":"ready","solution":{"gRecaptchaResponse":"TOKEN123"}}"#
                    .to_string(),
            ),
            other => (404, format!("unexpected {other:?}")),
        })
        .await;
        let client = Client::new();
        let config = CaptchaConfig {
            capsolver_key: Some("cap-key".to_string()),
            capsolver_base_url: base,
            ..CaptchaConfig::default()
        };
        let token = solve_recaptcha_v3(
            &client,
            &config,
            "https://example.com",
            "site-key",
            "search_invoice",
            0.3,
            None,
        )
        .await
        .expect("solve v3");
        assert_eq!(token, "TOKEN123");
    }
    #[test]
    fn turnstile_proxy_is_sent_as_a_structured_object() {
        let payload = super::nopecha_proxy_payload("socks5://user:pass@118.70.128.60:41954")
            .expect("proxy object");
        assert_eq!(payload["scheme"], "http");
        assert_eq!(payload["host"], "118.70.128.60");
        assert_eq!(payload["port"], 41954);
        assert_eq!(payload["username"], "user");
        assert_eq!(payload["password"], "pass");

        let payload = super::nopecha_proxy_payload("socks5://118.70.128.60:1080").expect("object");
        assert_eq!(payload["scheme"], "socks5");
        assert_eq!(payload["port"], 1080);
        assert!(payload.get("username").is_none());

        assert!(super::nopecha_proxy_payload(" ").is_none());
    }

}
