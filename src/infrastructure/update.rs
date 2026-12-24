//! Update check against the project's GitHub releases: compare the latest
//! release tag with this build's version, pick the installer for this OS, and
//! download + launch it when the user clicks the update button.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

const REPO: &str = "bananasoftware01/kta";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: String,
    pub name: String,
    pub url: String,
}

/// Checks GitHub's latest release. Network/API failures are returned so a
/// manual check can say why, while the startup check simply ignores them.
pub fn check_for_update() -> Result<Option<AvailableUpdate>, String> {
    if std::env::var("KTA_CHECK_UPDATE").ok().as_deref() == Some("0") {
        return Ok(None);
    }
    let agent = agent(Duration::from_secs(15));
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let mut response = agent
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", format!("kta/{CURRENT_VERSION}"))
        .call()
        .map_err(|error| format!("Không kiểm tra được bản cập nhật: {error}"))?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|error| format!("Không đọc được phản hồi cập nhật: {error}"))?;
    if !(200..300).contains(&status) {
        return Err(format!("GitHub trả về HTTP {status}"));
    }
    parse_release_for(&body, CURRENT_VERSION, std::env::consts::OS)
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .into()
}

/// Parses one GitHub release payload and returns an update only when its tag
/// is newer than `current` and carries an installer for `os`.
pub fn parse_release_for(
    body: &str,
    current: &str,
    os: &str,
) -> Result<Option<AvailableUpdate>, String> {
    let json: Value = serde_json::from_str(body)
        .map_err(|error| format!("Phản hồi bản cập nhật không hợp lệ: {error}"))?;
    let tag = json["tag_name"]
        .as_str()
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .ok_or_else(|| "Bản phát hành mới nhất không có tên phiên bản".to_string())?;
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if !is_newer(&version, current) {
        return Ok(None);
    }
    let assets: Vec<(String, String)> = json["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|asset| {
            let name = asset["name"].as_str()?.to_string();
            let url = asset["browser_download_url"].as_str()?.to_string();
            Some((name, url))
        })
        .collect();
    let (name, url) = pick_asset(&assets, os)
        .ok_or_else(|| format!("Bản {version} chưa có tệp cài đặt cho hệ điều hành này"))?;
    if !url.starts_with("https://") {
        return Err("Đường dẫn tải bản cập nhật không hợp lệ".into());
    }
    Ok(Some(AvailableUpdate { version, name, url }))
}

fn pick_asset(assets: &[(String, String)], os: &str) -> Option<(String, String)> {
    let ends = |name: &str, suffix: &str| name.to_ascii_lowercase().ends_with(suffix);
    let pick = |suffix: &str, prefer_setup: bool| {
        assets
            .iter()
            .find(|(name, _)| {
                ends(name, suffix) && (!prefer_setup || name.to_ascii_lowercase().contains("setup"))
            })
            .cloned()
    };
    match os {
        "windows" => pick(".exe", true).or_else(|| pick(".exe", false)),
        "macos" => pick(".dmg", false),
        _ => None,
    }
}

/// Numeric semver comparison, ignoring a leading `v` and any `-prerelease`
/// suffix. Missing components count as zero (`0.2` == `0.2.0`).
pub fn is_newer(latest: &str, current: &str) -> bool {
    fn parts(version: &str) -> Vec<u64> {
        version
            .trim()
            .trim_start_matches(['v', 'V'])
            .split('-')
            .next()
            .unwrap_or_default()
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect()
    }
    let latest = parts(latest);
    let current = parts(current);
    let len = latest.len().max(current.len());
    for index in 0..len {
        let left = latest.get(index).copied().unwrap_or(0);
        let right = current.get(index).copied().unwrap_or(0);
        if left != right {
            return left > right;
        }
    }
    false
}

/// Downloads the selected installer under `<temp>/kta-update/<version>/`.
pub fn download_update(update: &AvailableUpdate) -> Result<PathBuf, String> {
    const MAX_UPDATE_BYTES: u64 = 1024 * 1024 * 1024;
    let name = Path::new(&update.name)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "Tên tệp cập nhật không hợp lệ".to_string())?;
    if !update.url.starts_with("https://") {
        return Err("Đường dẫn tải bản cập nhật không hợp lệ".into());
    }
    let agent = agent(Duration::from_secs(300));
    let mut response = agent
        .get(&update.url)
        .header("Accept", "application/octet-stream")
        .header("User-Agent", format!("kta/{CURRENT_VERSION}"))
        .call()
        .map_err(|error| format!("Không tải được bản cập nhật: {error}"))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("Tải bản cập nhật thất bại (HTTP {status})"));
    }
    let dir = std::env::temp_dir()
        .join("kta-update")
        .join(&update.version);
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("Không tạo được thư mục cập nhật: {error}"))?;
    let path = dir.join(name);
    let mut file = std::fs::File::create(&path)
        .map_err(|error| format!("Không tạo được tệp cập nhật: {error}"))?;
    // Default read_to_vec() caps at 10MB; the installer is ~45MB. Stream with
    // an explicit generous limit instead of buffering under that default cap.
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(MAX_UPDATE_BYTES)
        .reader();
    std::io::copy(&mut reader, &mut file)
        .map_err(|error| format!("Không tải được tệp cập nhật: {error}"))?;
    Ok(path)
}

/// Opens/starts the downloaded installer. The caller quits the running app
/// afterwards so the installer can replace it.
pub fn run_installer(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new(path);
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg(path);
        command
    };
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(path);
        command
    };
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Không mở được bộ cài đặt: {error}"))
}

#[cfg(test)]
mod tests {
    use super::{is_newer, parse_release_for};

    fn release(tag: &str, assets: &[(&str, &str)]) -> String {
        let assets: Vec<serde_json::Value> = assets
            .iter()
            .map(|(name, url)| serde_json::json!({"name": name, "browser_download_url": url}))
            .collect();
        serde_json::json!({"tag_name": tag, "assets": assets}).to_string()
    }

    #[test]
    fn newer_versions_compare_numerically() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("0.2.0-beta", "0.2.0"));
    }

    #[test]
    fn a_newer_release_picks_the_platform_installer() {
        let body = release(
            "v0.2.0",
            &[
                ("kta.exe", "https://example.test/kta.exe"),
                ("kta-setup.exe", "https://example.test/kta-setup.exe"),
                ("kta-0.2.0-macos-arm64.dmg", "https://example.test/kta.dmg"),
            ],
        );
        let windows = parse_release_for(&body, "0.1.0", "windows")
            .unwrap()
            .expect("an update");
        assert_eq!(windows.version, "0.2.0");
        assert_eq!(windows.name, "kta-setup.exe");
        assert_eq!(windows.url, "https://example.test/kta-setup.exe");

        let mac = parse_release_for(&body, "0.1.0", "macos")
            .unwrap()
            .expect("an update");
        assert_eq!(mac.name, "kta-0.2.0-macos-arm64.dmg");

        let same = parse_release_for(&body, "0.2.0", "windows").unwrap();
        assert!(same.is_none(), "the running version is not newer");
    }

    #[test]
    fn a_release_without_an_installer_for_this_os_is_not_offered() {
        let body = release(
            "v0.2.0",
            &[("kta-0.2.0-macos-arm64.dmg", "https://example.test/kta.dmg")],
        );
        assert!(parse_release_for(&body, "0.1.0", "windows").is_err());
        assert!(parse_release_for(&body, "0.1.0", "linux").is_err());
    }
}
