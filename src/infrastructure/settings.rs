//! App-wide preferences, stored as one small JSON file beside the database
//! (`<user data dir>/kta/settings.json`). The file is a plain struct with
//! defaulted fields, so adding a new settings section later does not break an
//! older file.

use std::path::{Path, PathBuf};
use std::time::Duration;

use invoice_finder::CaptchaConfig;
use serde_json::Value;

use crate::application::{AppSettings, CaptchaSettings};

/// Reads the saved preferences, or the defaults when there is no file yet (or
/// it cannot be parsed). A broken file must never stop the app from opening.
pub fn load_settings() -> AppSettings {
    path()
        .and_then(|path| load_from(&path).ok())
        .unwrap_or_default()
}

/// Writes the preferences to the app's data directory.
pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    let path = path().ok_or_else(|| "Không tìm thấy thư mục dữ liệu".to_string())?;
    save_to(&path, settings)
}

/// The effective invoice-finder captcha config: environment variables first,
/// then any non-empty value the user saved in the settings window.
pub fn captcha_config(settings: &CaptchaSettings) -> CaptchaConfig {
    let mut config = CaptchaConfig::from_env();
    let field = |value: &str| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    };
    if let Some(value) = field(&settings.ocr_endpoint) {
        config.ocr_endpoint = Some(value);
    }
    if let Some(value) = field(&settings.ocr_api_key) {
        config.ocr_api_key = Some(value);
    }
    if let Some(value) = field(&settings.capsolver_key) {
        config.capsolver_key = Some(value);
    }
    let keys = split_nopecha_keys(&settings.nopecha_keys);
    if !keys.is_empty() {
        config.nopecha_keys = keys;
    }
    if let Some(value) = field(&settings.proxy_url) {
        config.nopecha_proxy = Some(value);
    }
    config
}

fn split_nopecha_keys(raw: &str) -> Vec<String> {
    raw.split(['\n', ',', ';'])
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_string)
        .collect()
}

fn http_agent(proxy: Option<ureq::Proxy>) -> ureq::Agent {
    let mut builder = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .timeout_connect(Some(Duration::from_secs(10)))
        .http_status_as_error(false);
    if let Some(proxy) = proxy {
        builder = builder.proxy(Some(proxy));
    }
    builder.build().into()
}

/// Checks the entered NopeCHA keys against NopeCHA's status endpoint. One
/// failing key does not hide the rest; the message says how many work.
pub fn check_nopecha_keys(raw: &str) -> Result<String, String> {
    check_nopecha_keys_at("https://api.nopecha.com", raw)
}

fn check_nopecha_keys_at(base: &str, raw: &str) -> Result<String, String> {
    let keys = split_nopecha_keys(raw);
    if keys.is_empty() {
        return Err("Chưa nhập khóa NopeCHA".to_string());
    }
    let agent = http_agent(None);
    let mut ok = 0;
    let mut total_credit: f64 = 0.0;
    let mut has_credit = false;
    let mut errors = Vec::new();
    for (index, key) in keys.iter().enumerate() {
        let mut url = url::Url::parse(&format!("{}/status/", base.trim_end_matches('/')))
            .map_err(|error| format!("Địa chỉ kiểm tra không hợp lệ: {error}"))?;
        url.query_pairs_mut().append_pair("key", key);
        match agent.get(url.as_str()).call() {
            Ok(mut response) => {
                let status = response.status().as_u16();
                let text = response.body_mut().read_to_string().unwrap_or_default();
                let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                let error = value.get("error").or_else(|| value.get("message"));
                let credit = value.get("credit").and_then(Value::as_f64);
                if (200..300).contains(&status)
                    && error.is_none()
                    && credit.is_none_or(|credit| credit > 0.0)
                {
                    ok += 1;
                    if let Some(credit) = credit {
                        total_credit += credit;
                        has_credit = true;
                    }
                } else if credit == Some(0.0) && error.is_none() {
                    errors.push(format!("khóa {}: hết credit", index + 1));
                } else {
                    let detail = error
                        .map(Value::to_string)
                        .unwrap_or_else(|| {
                            let sample: String = text.chars().take(120).collect();
                            if sample.trim().is_empty() {
                                format!("HTTP {status}")
                            } else {
                                format!("HTTP {status}: {sample}")
                            }
                        });
                    errors.push(format!("khóa {}: {detail}", index + 1));
                }
            }
            Err(error) => errors.push(format!("khóa {}: {error}", index + 1)),
        }
    }
    if ok == 0 {
        return Err(format!(
            "Không khóa NopeCHA nào dùng được ({})",
            errors.join("; ")
        ));
    }
    let summary = if has_credit {
        format!("{ok}/{} khóa OK · credit {}", keys.len(), total_credit)
    } else {
        format!("{ok}/{} khóa OK", keys.len())
    };
    if errors.is_empty() {
        Ok(summary)
    } else {
        Ok(format!("{summary} · {}", errors.join("; ")))
    }
}

/// Opens a request to NopeCHA through the entered proxy; any HTTP answer means
/// the tunnel works, a connection/TLS error means it does not.
pub fn check_proxy(proxy_url: &str) -> Result<String, String> {
    let raw = proxy_url.trim();
    if raw.is_empty() {
        return Err("Chưa nhập proxy".to_string());
    }
    let proxy = ureq::Proxy::new(raw).map_err(|error| format!("Proxy không hợp lệ: {error}"))?;
    let agent = http_agent(Some(proxy));
    let mut response = agent
        .get("https://api.nopecha.com/status/")
        .call()
        .map_err(|error| format!("Không kết nối được qua proxy: {error}"))?;
    let status = response.status().as_u16();
    let _ = response.body_mut().read_to_string();
    Ok(format!("Proxy OK · NopeCHA trả lời HTTP {status}"))
}

fn path() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("kta").join("settings.json"))
}

fn load_from(path: &Path) -> Result<AppSettings, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AppSettings::default());
        }
        Err(error) => return Err(format!("Không đọc được cài đặt: {error}")),
    };
    serde_json::from_str(&text).map_err(|error| format!("Tệp cài đặt không hợp lệ: {error}"))
}

fn save_to(path: &Path, settings: &AppSettings) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|error| format!("Không tạo được thư mục cài đặt: {error}"))?;
    }
    let text = serde_json::to_string_pretty(settings)
        .map_err(|error| format!("Không ghi được cài đặt: {error}"))?;
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, text)
        .map_err(|error| format!("Không ghi được tệp cài đặt: {error}"))?;
    if std::fs::rename(&temp, path).is_err() {
        let copied = std::fs::copy(&temp, path).map(|_| ());
        let _ = std::fs::remove_file(&temp);
        copied.map_err(|error| format!("Không lưu được tệp cài đặt: {error}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{captcha_config, load_from, save_to};
    use crate::application::{AppSettings, CaptchaSettings};

    fn temp_file(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("kta-settings-{name}-{}.json", std::process::id()))
    }

    #[test]
    fn settings_round_trip_and_a_missing_file_is_the_default() {
        let path = temp_file("round-trip");
        let _ = std::fs::remove_file(&path);
        assert_eq!(load_from(&path).unwrap(), AppSettings::default());

        let settings = AppSettings {
            captcha: CaptchaSettings {
                ocr_endpoint: "https://ocr.example/solve".into(),
                ocr_api_key: "ocr-key".into(),
                capsolver_key: "cap-key".into(),
                nopecha_keys: "one, two".into(),
                proxy_url: "socks5://127.0.0.1:1080".into(),
            },
        };
        save_to(&path, &settings).expect("saved");
        assert_eq!(load_from(&path).unwrap(), settings);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn saved_captcha_values_override_the_environment_fields() {
        let settings = CaptchaSettings {
            ocr_endpoint: " https://ocr.example/solve ".into(),
            ocr_api_key: "ocr-key".into(),
            capsolver_key: "cap-key".into(),
            nopecha_keys: "one, two;three".into(),
            proxy_url: "http://proxy.example:8080".into(),
        };
        let config = captcha_config(&settings);
        assert_eq!(config.ocr_endpoint.as_deref(), Some("https://ocr.example/solve"));
        assert_eq!(config.ocr_api_key.as_deref(), Some("ocr-key"));
        assert_eq!(config.capsolver_key.as_deref(), Some("cap-key"));
        assert_eq!(config.nopecha_keys, vec!["one", "two", "three"]);
        assert_eq!(config.nopecha_proxy.as_deref(), Some("http://proxy.example:8080"));
    }

    #[test]
    fn an_older_settings_file_without_new_fields_still_loads() {
        let path = temp_file("old");
        std::fs::write(&path, r#"{"captcha":{"capsolver_key":"old-key"}}"#).unwrap();
        let settings = load_from(&path).unwrap();
        assert_eq!(settings.captcha.capsolver_key, "old-key");
        assert!(settings.captcha.ocr_endpoint.is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn checking_nopecha_reports_each_key_and_credit() {
        use super::check_nopecha_keys_at;
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let request = String::from_utf8_lossy(&buf);
                let ok = request.contains("key=good");
                let body = if ok {
                    r#"{"credit":120,"quota":40000}"#
                } else {
                    r#"{"error":16,"message":"Out of credit"}"#
                };
                let status = if ok { "200 OK" } else { "403 Forbidden" };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(body.as_bytes()).unwrap();
            }
        });
        let result = check_nopecha_keys_at(&format!("http://{addr}"), "good, bad").unwrap();
        assert!(result.contains("1/2 khóa OK"), "{result}");
        assert!(result.contains("credit 120"), "{result}");
        assert!(result.contains("khóa 2"), "{result}");
        server.join().ok();
    }

    #[test]
    fn checking_empty_nopecha_or_proxy_says_what_is_missing() {
        assert!(super::check_nopecha_keys("   ").is_err());
        assert!(super::check_proxy("   ").is_err());
    }
}
