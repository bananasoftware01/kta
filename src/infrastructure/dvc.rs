//! Cổng DVC / Thuế điện tử client for submitted declarations ("Chứng từ").
//!
//! This is the browser extension's `tab-dvc.js` + `tab-thue.js` interaction,
//! moved into the app so it runs in-process against the tax portals:
//!
//! * log in to dichvucong.gdt.gov.vn with the company's account and a captcha
//!   the user reads (`/tthc/login` → `/tthc/login/getCaptcha` →
//!   `/tthc/loginLDAP`);
//! * search the newer half of a range on Cổng DVC (`/tthc/ho-so/search`) and
//!   the half before 01/07/2025 through its Thuế điện tử bridge
//!   (`/tthc/tchs/thuedientu`, one captcha per search);
//! * download each declaration's files from `/tthc/tchs/files/detail/{id}`:
//!   the original XML (`downloadhoso` / `downloadhoso-tdt`), every notification
//!   (`downloadthongbao` / `downloadthongbao-tdt`) and the attachments
//!   (`data-tai-lieu-dkem` → `download-tai-lieu-dkem`).
//!
//! shortcut: the extension's direct thuedientu.gdt.gov.vn Struts fallback
//! (after asking the user to log in to that site) is not ported. The Cổng DVC
//! bridge serves the same old (eTax) declarations and files with the one
//! account the company settings hold; add that fallback only if the bridge
//! turns out not to cover a filing users need.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use chrono::{Local, NaiveDate, NaiveDateTime};
use serde_json::{Value, json};
use ureq::Agent;

use crate::application::{
    CaptchaChallenge, DocumentSync as DocumentSyncPort, FetchProgress, RangeFetch, RepositoryError,
    RepositoryResult,
};
use crate::domain::{Company, DateRange, Document, DocumentSource, month_end, month_start};

use super::dvc_html::{
    DeclarationRow, DetailPage, Payload, decode_payload, file_slug, find_elements, parse_detail,
    parse_search,
};
use super::files::FileStore;
use super::gdt::log_call;
use super::mock;
use super::sqlite::{DocumentFile, SqliteRepository};

const BASE: &str = "https://dichvucong.gdt.gov.vn";
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) \
     AppleWebKit/537.36 (KHTML, like Gecko) Chrome/146.0.0.0 Safari/537.36";
/// The date both portals split on: newer filings moved to Cổng DVC, older ones
/// stay on Thuế điện tử (reached through the Cổng DVC bridge).
const SPLIT_YEAR: i32 = 2025;
const SPLIT_MONTH: u32 = 7;
const SPLIT_DAY: u32 = 1;
/// Pause between requests when a search takes several pages.
const REQUEST_PAUSE: Duration = Duration::from_millis(250);
/// Pause between declarations in the file pass.
const FILE_PAUSE: Duration = Duration::from_millis(350);
const MAX_PAGES: usize = 200;
const BODY_LIMIT: u64 = 128 * 1024 * 1024;

fn split_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(SPLIT_YEAR, SPLIT_MONTH, SPLIT_DAY).expect("the split date is valid")
}

fn auth_expired() -> RepositoryError {
    RepositoryError(
        "Phiên đăng nhập Cổng DVC đã hết hạn. Vui lòng tải lại để đăng nhập lại.".into(),
    )
}

fn is_auth_error(message: &str) -> bool {
    let lower = message.to_lowercase();
    lower.contains("phiên đăng nhập")
        || lower.contains("hết hạn")
        || lower.contains("401")
        || lower.contains("403")
}

struct PendingLogin {
    agent: Agent,
    csrf: String,
}

/// The DVC/Thuế điện tử client plus the local store its reads write into.
pub struct DvcDocumentSync {
    repository: SqliteRepository,
    files: FileStore,
    /// One cookie-holding agent per company account; the portal's login session
    /// lives in its cookie jar.
    sessions: Mutex<HashMap<String, Agent>>,
    /// A login captcha is one round trip with the page's CSRF token and cookie;
    /// the agent is kept between `login_challenge` and `login`.
    pending_logins: Mutex<HashMap<String, PendingLogin>>,
    /// CSRF tokens for the Cổng DVC → Thuế điện tử search bridge, refreshed by
    /// `search_challenge`.
    search_csrf: Mutex<HashMap<String, String>>,
}

impl DvcDocumentSync {
    pub fn new(repository: SqliteRepository, files: FileStore) -> Self {
        Self {
            repository,
            files,
            sessions: Mutex::new(HashMap::new()),
            pending_logins: Mutex::new(HashMap::new()),
            search_csrf: Mutex::new(HashMap::new()),
        }
    }

    fn key(company: &Company) -> String {
        format!(
            "{}|{}",
            company.id,
            company.settings.documents.account.username.trim()
        )
    }

    fn is_demo(company: &Company) -> bool {
        mock::is_demo_account(&company.settings.documents.account.username)
    }

    fn require_account(company: &Company) -> RepositoryResult<()> {
        let account = &company.settings.documents.account;
        let username = account.username.trim();
        if username.is_empty() {
            return Err(RepositoryError(
                "Chưa đặt tài khoản dichvucong cho công ty này".into(),
            ));
        }
        if !mock::is_demo_account(username) && account.password.is_empty() {
            return Err(RepositoryError(
                "Chưa đặt mật khẩu dichvucong cho công ty này".into(),
            ));
        }
        Ok(())
    }

    fn session_agent(&self, company: &Company) -> RepositoryResult<Agent> {
        let key = Self::key(company);
        self.sessions
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(&key)
            .cloned()
            .ok_or_else(|| {
                RepositoryError("Chưa đăng nhập Cổng DVC. Vui lòng tải lại để đăng nhập.".into())
            })
    }

    fn store_file(
        &self,
        company_id: &str,
        document: &Document,
        name: &str,
        bytes: &[u8],
        at: NaiveDateTime,
    ) -> RepositoryResult<()> {
        let stored = self.files.put_document_file(
            company_id,
            document.submitted_on,
            &document.id,
            name,
            bytes,
        )?;
        self.repository.save_document_file(&DocumentFile {
            document_id: document.id.clone(),
            company_id: company_id.to_string(),
            name: name.to_string(),
            path: stored.path,
            sha256: stored.sha256,
            bytes: stored.bytes as i64,
            at,
        })
    }

    /// The CSRF token the JSON download endpoints expect after a detail page's
    /// own token was missing (an old eTax declaration whose detail page failed).
    fn csrf_from_search_page(&self, agent: &Agent) -> RepositoryResult<String> {
        let url = format!("{BASE}/tthc/tchs");
        let response = get(agent, &url, HTML_ACCEPT, &[])?;
        if matches!(response.status, 401 | 403) {
            return Err(auth_expired());
        }
        let text = response.text();
        if looks_like_login_page(&text) {
            return Err(auth_expired());
        }
        let csrf = page_csrf(&text);
        if csrf.is_empty() {
            return Err(RepositoryError(
                "Không lấy được mã CSRF từ Cổng DVC. Vui lòng tải lại.".into(),
            ));
        }
        Ok(csrf)
    }

    fn post_download(
        &self,
        agent: &Agent,
        path: &str,
        body_json: &str,
        csrf: &str,
        referer: &str,
        stop: &AtomicBool,
    ) -> RepositoryResult<Option<Downloaded>> {
        if stop.load(Ordering::Relaxed) {
            return Err(RepositoryError("Đã hủy".into()));
        }
        let url = format!("{BASE}{path}");
        let headers = vec![
            ("origin", BASE.to_string()),
            ("referer", referer.to_string()),
            ("x-requested-with", "XMLHttpRequest".to_string()),
            ("x-xsrf-token", csrf.to_string()),
        ];
        let response = post(
            agent,
            &url,
            "application/json",
            body_json.as_bytes(),
            "*/*",
            &headers,
        )?;
        if matches!(response.status, 401 | 403) {
            return Err(auth_expired());
        }
        match decode_payload(
            response.status,
            &response.content_type,
            &response.content_disposition,
            &response.body,
        )? {
            Payload::Bytes {
                data,
                server_name,
                content_type,
            } => Ok(Some(Downloaded {
                data,
                server_name,
                content_type,
            })),
            Payload::Missing(_) => Ok(None),
        }
    }

    /// Fetches and stores every file of one declaration and returns whether its
    /// original XML was among them.
    fn download_document(
        &self,
        agent: &Agent,
        company: &Company,
        document: &Document,
        stop: &AtomicBool,
    ) -> RepositoryResult<bool> {
        if stop.load(Ordering::Relaxed) {
            return Err(RepositoryError("Đã hủy".into()));
        }
        let now = Local::now().naive_local();
        let mut document = document.clone();
        let loai = match document.source {
            DocumentSource::ThueDienTu => "ETAX",
            DocumentSource::DichVuCong => "",
        };
        let detail_url = format!(
            "{BASE}/tthc/tchs/files/detail/{}?loai={loai}",
            percent_encode(&document.id)
        );
        let detail_headers = vec![
            ("origin", BASE.to_string()),
            ("referer", format!("{BASE}/tthc/tchs")),
        ];
        let detail_response = get(agent, &detail_url, HTML_ACCEPT, &detail_headers)?;
        if matches!(detail_response.status, 401 | 403) {
            return Err(auth_expired());
        }
        let detail_text = detail_response.text();
        if looks_like_login_page(&detail_text) {
            return Err(auth_expired());
        }
        let mut detail = DetailPage {
            target_id: document.id.clone(),
            is_etax: matches!(document.source, DocumentSource::ThueDienTu),
            ..DetailPage::default()
        };
        let detail_loaded = if (200..300).contains(&detail_response.status) {
            detail = parse_detail(&detail_text, &document.id);
            apply_summary(&mut document, &detail);
            true
        } else if document.source == DocumentSource::ThueDienTu && detail_response.status >= 500 {
            // The extension treats a 500 detail for an old eTax filing as "the
            // bridge has no detail page" and still tries the file endpoints.
            false
        } else {
            return Err(RepositoryError(format!(
                "Không mở được chi tiết hồ sơ {} (HTTP {}).",
                document.id, detail_response.status
            )));
        };
        let is_etax = matches!(document.source, DocumentSource::ThueDienTu) || detail.is_etax;
        let target_id = if detail.target_id.trim().is_empty() {
            document.id.clone()
        } else {
            detail.target_id.clone()
        };
        let mut csrf = detail.csrf.clone();
        if csrf.is_empty() {
            csrf = self.csrf_from_search_page(agent)?;
        }

        // Validate the declaration id before downloading; the portal uses this
        // to bind the session to the record. Failures are not fatal.
        if stop.load(Ordering::Relaxed) {
            return Err(RepositoryError("Đã hủy".into()));
        }
        let validate_url = format!(
            "{BASE}/tthc/tchs/validateIdTkhai?idTKhai={}",
            percent_encode(&target_id)
        );
        let validate_headers = vec![
            ("origin", BASE.to_string()),
            ("referer", detail_url.clone()),
            ("x-requested-with", "XMLHttpRequest".to_string()),
        ];
        let _ = get(agent, &validate_url, "*/*", &validate_headers);
        if target_id != document.id {
            let other = format!(
                "{BASE}/tthc/tchs/validateIdTkhai?idTKhai={}",
                percent_encode(&document.id)
            );
            let _ = get(agent, &other, "*/*", &validate_headers);
        }
        std::thread::sleep(Duration::from_millis(300));

        let mut has_xml = false;

        // 1. Original declaration XML (often a ZIP with the XML inside).
        let hoso_path = if is_etax {
            "/tthc/tchs/downloadhoso-tdt?loaiTraCuu=ETAX"
        } else {
            "/tthc/tchs/downloadhoso"
        };
        let hoso_body = json!({ "maHoSo": target_id }).to_string();
        let mut hoso_payload =
            self.post_download(agent, hoso_path, &hoso_body, &csrf, &detail_url, stop)?;
        if hoso_payload.is_none() && target_id != document.id {
            let body = json!({ "maHoSo": document.id }).to_string();
            hoso_payload = self.post_download(agent, hoso_path, &body, &csrf, &detail_url, stop)?;
        }
        match hoso_payload {
            Some(downloaded) => {
                let (files, xml) = unpack_primary(&downloaded);
                has_xml = xml;
                for (name, bytes) in files {
                    self.store_file(&company.id, &document, &name, &bytes, now)?;
                }
            }
            None => {}
        }
        if stop.load(Ordering::Relaxed) {
            return Err(RepositoryError("Đã hủy".into()));
        }

        // 2. Notifications attached to the filing.
        for (index, notification) in detail.notifications.iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                return Err(RepositoryError("Đã hủy".into()));
            }
            let body = json!({ "idTbao": notification.id, "loaiTBao": "" }).to_string();
            let path = if is_etax {
                "/tthc/tchs/downloadthongbao-tdt?loaiTraCuu=ETAX"
            } else {
                "/tthc/tchs/downloadthongbao"
            };
            let payload = self.post_download(agent, path, &body, &csrf, &detail_url, stop);
            let Ok(Some(downloaded)) = payload else {
                continue;
            };
            let title = if notification.title.trim().is_empty() {
                notification.id.as_str()
            } else {
                notification.title.as_str()
            };
            let base = format!("TB{}_{}", index + 1, file_slug(title, 40));
            for (name, bytes) in unpack_notification(&downloaded, &base) {
                let relative = format!("thong_bao/{name}");
                self.store_file(&company.id, &document, &relative, &bytes, now)?;
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        // 3. Attached documents (Cổng DVC only; the eTax bridge has none).
        if !is_etax && detail_loaded {
            if stop.load(Ordering::Relaxed) {
                return Err(RepositoryError("Đã hủy".into()));
            }
            let list_body = json!({ "maHso": document.id }).to_string();
            let list_url = format!("{BASE}/tthc/tchs/data-tai-lieu-dkem");
            let list_headers = vec![
                ("origin", BASE.to_string()),
                ("referer", detail_url.clone()),
                ("x-requested-with", "XMLHttpRequest".to_string()),
                ("x-xsrf-token", csrf.clone()),
            ];
            if let Ok(response) = post(
                agent,
                &list_url,
                "application/json",
                list_body.as_bytes(),
                "*/*",
                &list_headers,
            ) && (200..300).contains(&response.status)
                && let Ok(json) = serde_json::from_str::<Value>(&response.text())
                && let Some(items) = json.get("data").and_then(Value::as_array)
            {
                for (index, item) in items.iter().enumerate() {
                    if stop.load(Ordering::Relaxed) {
                        return Err(RepositoryError("Đã hủy".into()));
                    }
                    let Some(ma_tep) = item.get("maTep").and_then(Value::as_str) else {
                        continue;
                    };
                    let ten_tep = item
                        .get("tenTep")
                        .and_then(Value::as_str)
                        .unwrap_or("tai_lieu");
                    let dinh_dang = item
                        .get("dinhDangTep")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let body = json!({
                        "maHso": document.id,
                        "idGiaoDichTthcFile": ma_tep,
                    })
                    .to_string();
                    let path = "/tthc/tchs/download-tai-lieu-dkem";
                    let Ok(Some(downloaded)) =
                        self.post_download(agent, path, &body, &csrf, &detail_url, stop)
                    else {
                        continue;
                    };
                    let ext = clean_ext(dinh_dang).unwrap_or_else(|| {
                        detect_ext(
                            &downloaded.data,
                            downloaded.server_name.as_deref(),
                            &downloaded.content_type,
                            "bin",
                        )
                    });
                    let name = format!("TL{}_{}.{}", index + 1, file_slug(ten_tep, 40), ext);
                    let relative = format!("tai_lieu/{name}");
                    self.store_file(&company.id, &document, &relative, &downloaded.data, now)?;
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }

        self.repository
            .upsert_documents(&company.id, std::slice::from_ref(&document))?;
        Ok(has_xml)
    }
}

/// A file payload that came back from a download endpoint.
struct Downloaded {
    data: Vec<u8>,
    server_name: Option<String>,
    content_type: String,
}

impl DocumentSyncPort for DvcDocumentSync {
    fn has_session(&self, company: &Company) -> bool {
        if company
            .settings
            .documents
            .account
            .username
            .trim()
            .is_empty()
        {
            return false;
        }
        if Self::is_demo(company) {
            return true;
        }
        self.sessions
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .contains_key(&Self::key(company))
    }

    fn login_challenge(&self, company: &Company) -> RepositoryResult<CaptchaChallenge> {
        Self::require_account(company)?;
        if Self::is_demo(company) {
            return Err(RepositoryError(
                "Tài khoản demo không cần đăng nhập Cổng DVC".into(),
            ));
        }
        let agent = new_agent();
        let login_url = format!("{BASE}/tthc/login");
        let page = get(&agent, &login_url, HTML_ACCEPT, &[])?;
        if !(200..300).contains(&page.status) {
            return Err(RepositoryError(format!(
                "Không mở được trang đăng nhập Cổng DVC (HTTP {}).",
                page.status
            )));
        }
        let csrf = page_csrf(&page.text());
        if csrf.is_empty() {
            return Err(RepositoryError(
                "Không đọc được mã CSRF của trang đăng nhập Cổng DVC.".into(),
            ));
        }
        let captcha_url = format!("{BASE}/tthc/login/getCaptcha?{}", now_millis());
        let captcha_headers = vec![("referer", login_url.clone()), ("origin", BASE.to_string())];
        let captcha = get(
            &agent,
            &captcha_url,
            "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
            &captcha_headers,
        )?;
        let is_image = captcha.content_type.to_lowercase().starts_with("image/")
            || captcha.body.starts_with(b"\x89PNG");
        if !(200..300).contains(&captcha.status) || !is_image {
            return Err(RepositoryError(
                "Không tải được ảnh mã xác nhận của Cổng DVC.".into(),
            ));
        }
        self.pending_logins
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(Self::key(company), PendingLogin { agent, csrf });
        Ok(CaptchaChallenge {
            image_png: captcha.body,
            title: "Đăng nhập dichvucong".into(),
            description: format!(
                "Nhập mã xác nhận trong ảnh để đăng nhập tài khoản {} trên dichvucong.gdt.gov.vn.",
                company.settings.documents.account.username.trim()
            ),
        })
    }

    fn login(&self, company: &Company, answer: &str) -> RepositoryResult<()> {
        Self::require_account(company)?;
        let answer = answer.trim();
        if answer.is_empty() {
            return Err(RepositoryError("Chưa nhập mã xác nhận".into()));
        }
        let key = Self::key(company);
        let pending = self
            .pending_logins
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&key)
            .ok_or_else(|| {
                RepositoryError("Mã xác nhận đã hết hiệu lực. Vui lòng thử lại.".into())
            })?;
        let password = &company.settings.documents.account.password;
        let encoded_password =
            base64::engine::general_purpose::STANDARD.encode(password.as_bytes());
        let form = form_encode(&[
            ("tenDN", company.settings.documents.account.username.trim()),
            ("matKhau", encoded_password.as_str()),
            ("doiTuong", "DN"),
            ("captcha", answer),
        ]);
        let url = format!("{BASE}/tthc/loginLDAP");
        let headers = vec![
            ("origin", BASE.to_string()),
            ("referer", format!("{BASE}/tthc/login")),
            ("x-requested-with", "XMLHttpRequest".to_string()),
            ("x-xsrf-token", pending.csrf.clone()),
            ("x-csrf-token", pending.csrf.clone()),
        ];
        let response = post(
            &pending.agent,
            &url,
            "application/x-www-form-urlencoded; charset=UTF-8",
            form.as_bytes(),
            "*/*",
            &headers,
        )?;
        let text = response.text();
        let json: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let status = match json.get("status") {
            Some(Value::String(value)) => value.clone(),
            Some(Value::Number(value)) => value.to_string(),
            _ => String::new(),
        };
        if status == "200" || status == "201" {
            self.sessions
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(key, pending.agent);
            return Ok(());
        }
        let message = json
            .get("desc")
            .and_then(Value::as_str)
            .or_else(|| json.get("message").and_then(Value::as_str))
            .map(str::trim)
            .filter(|message| !message.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    format!(
                        "Đăng nhập dichvucong không thành công (HTTP {}).",
                        response.status
                    )
                } else {
                    trimmed.chars().take(200).collect()
                }
            });
        Err(RepositoryError(message))
    }

    fn logout(&self, company: &Company) {
        let key = Self::key(company);
        self.sessions
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&key);
        self.pending_logins
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&key);
        self.search_csrf
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&key);
    }

    fn search_challenge(&self, company: &Company) -> RepositoryResult<CaptchaChallenge> {
        Self::require_account(company)?;
        if Self::is_demo(company) {
            return Err(RepositoryError(
                "Tài khoản demo không cần mã xác nhận".into(),
            ));
        }
        let agent = self.session_agent(company)?;
        let search_url = format!("{BASE}/tthc/tchs");
        let page = get(&agent, &search_url, HTML_ACCEPT, &[])?;
        if matches!(page.status, 401 | 403) {
            self.logout(company);
            return Err(auth_expired());
        }
        let page_text = page.text();
        if looks_like_login_page(&page_text) {
            self.logout(company);
            return Err(auth_expired());
        }
        let csrf = page_csrf(&page_text);
        if csrf.is_empty() {
            return Err(RepositoryError(
                "Không đọc được mã CSRF của trang tra cứu Cổng DVC.".into(),
            ));
        }
        let captcha_url = format!("{BASE}/tthc/getCaptcha?{}", now_millis());
        let captcha_headers = vec![
            ("referer", search_url.clone()),
            ("origin", BASE.to_string()),
        ];
        let captcha = get(
            &agent,
            &captcha_url,
            "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
            &captcha_headers,
        )?;
        let is_image = captcha.content_type.to_lowercase().starts_with("image/")
            || captcha.body.starts_with(b"\x89PNG");
        if !(200..300).contains(&captcha.status) || !is_image {
            if captcha.text().to_lowercase().contains("đăng nhập") {
                self.logout(company);
                return Err(auth_expired());
            }
            return Err(RepositoryError(
                "Không tải được ảnh mã xác nhận tra cứu của Cổng DVC.".into(),
            ));
        }
        self.search_csrf
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(Self::key(company), csrf);
        Ok(CaptchaChallenge {
            image_png: captcha.body,
            title: "Tra cứu Thuế điện tử".into(),
            description:
                "Nhập mã xác nhận để tra cứu hồ sơ nộp trước 01/07/2025 trên Thuế điện tử.".into(),
        })
    }

    fn fetch(
        &self,
        company: &Company,
        range: DateRange,
        search_captcha: Option<&str>,
        progress: &FetchProgress,
        stop: &AtomicBool,
    ) -> RepositoryResult<RangeFetch> {
        Self::require_account(company)?;
        let now = Local::now().naive_local();
        if range.from > now.date() {
            return Err(RepositoryError(format!(
                "Khoảng {} chưa tới",
                range.from.format("%d/%m/%Y")
            )));
        }
        let range = range
            .clip_to(now.date())
            .expect("the range starts no later than today");

        if Self::is_demo(company) {
            let rows = mock::documents(&company.id, range, progress, stop);
            if stop.load(Ordering::Relaxed) {
                return Err(RepositoryError("Đã hủy".into()));
            }
            let written = self.repository.upsert_documents(&company.id, &rows)?;
            self.repository
                .record_document_coverage(&company.id, range, now)?;
            return Ok(RangeFetch {
                rows: written,
                at: now,
            });
        }

        let agent = self.session_agent(company)?;
        let key = Self::key(company);
        let split = split_date();
        let mut rows: Vec<DeclarationRow> = Vec::new();

        // 1. Submissions before 01/07/2025 live on Thuế điện tử, reached through
        // Cổng DVC's bridge with one captcha the user reads.
        if range.from < split {
            let old_from = range.from;
            let old_to = range
                .to
                .min(split.pred_opt().expect("the day before the split exists"));
            let captcha = search_captcha
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    RepositoryError(
                        "Cần mã xác nhận để tra cứu hồ sơ trước 01/07/2025 trên Thuế điện tử."
                            .into(),
                    )
                })?;
            let csrf = self
                .search_csrf
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .get(&key)
                .cloned()
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    RepositoryError("Chưa có phiên tra cứu Thuế điện tử. Vui lòng thử lại.".into())
                })?;
            let tu = old_from.format("%d/%m/%Y").to_string();
            let den = old_to.format("%d/%m/%Y").to_string();
            let url = format!("{BASE}/tthc/tchs/thuedientu");
            let mut page = 1usize;
            let mut total_pages = 1usize;
            loop {
                if stop.load(Ordering::Relaxed) {
                    return Err(RepositoryError("Đã hủy".into()));
                }
                let page_text = page.to_string();
                let form = form_encode(&[
                    ("_csrf", csrf.as_str()),
                    ("page", page_text.as_str()),
                    ("size", "10"),
                    ("maToKhai_tdt", ""),
                    ("maGiaoDichTthc_tdt", ""),
                    ("tuNgay_tdt", tu.as_str()),
                    ("denNgay_tdt", den.as_str()),
                    ("scope_tdt2", "SELF"),
                    ("mstUyQuyen_tdt2", ""),
                    ("captcha", if page == 1 { captcha } else { "" }),
                    ("btnSearch_tdt", ""),
                ]);
                let headers = vec![
                    ("origin", BASE.to_string()),
                    ("referer", format!("{BASE}/tthc/tchs")),
                    ("hx-current-url", format!("{BASE}/tthc/tchs")),
                    ("hx-request", "true".to_string()),
                    ("hx-target", "bangKetQuaTraCuu_tdt".to_string()),
                    ("hx-trigger", "form_search_tdt".to_string()),
                    ("x-csrf-token", csrf.clone()),
                    ("x-xsrf-token", csrf.clone()),
                    ("x-requested-with", "XMLHttpRequest".to_string()),
                ];
                let response = post(
                    &agent,
                    &url,
                    "application/x-www-form-urlencoded; charset=UTF-8",
                    form.as_bytes(),
                    "text/html-partial",
                    &headers,
                )?;
                if matches!(response.status, 401 | 403) {
                    self.logout(company);
                    return Err(auth_expired());
                }
                let html = response.text();
                if looks_like_login_page(&html) {
                    self.logout(company);
                    return Err(auth_expired());
                }
                let parsed =
                    parse_search(&html, DocumentSource::ThueDienTu).map_err(RepositoryError)?;
                if page == 1 {
                    if let Some(total) = parsed.total_records {
                        progress.add_expected(total);
                    }
                    total_pages = parsed.total_pages.max(1);
                }
                let count = parsed.rows.len();
                if count == 0 && page > 1 {
                    break;
                }
                rows.extend(parsed.rows.into_iter().map(|mut row| {
                    row.source = DocumentSource::ThueDienTu;
                    row
                }));
                progress.add_page(count);
                if page >= total_pages || page >= MAX_PAGES {
                    break;
                }
                page += 1;
                std::thread::sleep(REQUEST_PAUSE);
            }
        }

        // 2. Submissions from 01/07/2025 onward are on Cổng DVC itself. One
        // wide request (`size=10000`) returns the whole range.
        if range.to >= split {
            let new_from = range.from.max(split);
            let new_to = range.to;
            let tu = new_from.format("%d/%m/%Y").to_string();
            let den = new_to.format("%d/%m/%Y").to_string();
            let mut page = 1usize;
            let mut total_pages = 1usize;
            loop {
                if stop.load(Ordering::Relaxed) {
                    return Err(RepositoryError("Đã hủy".into()));
                }
                let page_text = page.to_string();
                let query = form_encode(&[
                    ("maNghiepVu", ""),
                    ("maTTHC", ""),
                    ("maToKhai", ""),
                    ("maHoSo", ""),
                    ("tuNgay", tu.as_str()),
                    ("denNgay", den.as_str()),
                    ("scope_tdt1", "SELF"),
                    ("mstUyQuyen_tdt1", ""),
                    ("captcha", "a"),
                    ("page", page_text.as_str()),
                    ("size", "10000"),
                ]);
                let url = format!("{BASE}/tthc/ho-so/search?{query}");
                let headers = vec![
                    ("origin", BASE.to_string()),
                    ("referer", format!("{BASE}/tthc/tchs")),
                    ("hx-current-url", format!("{BASE}/tthc/tchs")),
                    ("hx-request", "true".to_string()),
                    ("hx-target", "table-container".to_string()),
                    ("hx-trigger", "form-search-advanced".to_string()),
                    ("x-requested-with", "XMLHttpRequest".to_string()),
                ];
                let response = get(&agent, &url, "text/html-partial", &headers)?;
                if matches!(response.status, 401 | 403) {
                    self.logout(company);
                    return Err(auth_expired());
                }
                let html = response.text();
                if looks_like_login_page(&html) {
                    self.logout(company);
                    return Err(auth_expired());
                }
                if !(200..300).contains(&response.status) {
                    return Err(RepositoryError(format!(
                        "Cổng DVC trả về HTTP {} khi tra cứu hồ sơ.",
                        response.status
                    )));
                }
                let parsed =
                    parse_search(&html, DocumentSource::DichVuCong).map_err(RepositoryError)?;
                if page == 1 {
                    if let Some(total) = parsed.total_records {
                        progress.add_expected(total);
                    }
                    total_pages = parsed.total_pages.max(1);
                }
                let count = parsed.rows.len();
                rows.extend(parsed.rows.into_iter().map(|mut row| {
                    row.source = DocumentSource::DichVuCong;
                    row
                }));
                progress.add_page(count);
                if page >= total_pages || count == 0 || page >= MAX_PAGES {
                    break;
                }
                page += 1;
                std::thread::sleep(REQUEST_PAUSE);
            }
        }

        let documents: Vec<Document> = rows
            .into_iter()
            .map(|row| document_from_row(&company.id, row))
            .collect();
        let count = documents.len();
        self.repository.upsert_documents(&company.id, &documents)?;
        self.repository
            .record_document_coverage(&company.id, range, now)?;
        Ok(RangeFetch {
            rows: count,
            at: now,
        })
    }

    fn fetch_files(
        &self,
        company: &Company,
        range: DateRange,
        only: Option<&str>,
        progress: &FetchProgress,
        stop: &AtomicBool,
    ) -> RepositoryResult<usize> {
        Self::require_account(company)?;
        let mut pending = self.repository.pending_document_files(&company.id, range)?;
        if let Some(only) = only {
            pending.retain(|document| document.id == only);
        }
        progress.set_details_total(pending.len());
        if pending.is_empty() {
            return Ok(0);
        }

        if Self::is_demo(company) {
            let now = Local::now().naive_local();
            let mut stored = 0;
            for document in pending {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let files = mock::document_files(&document);
                for (name, bytes) in files {
                    self.store_file(&company.id, &document, name, &bytes, now)?;
                }
                self.repository
                    .mark_document_downloaded(&document.id, true)?;
                stored += 1;
                progress.add_detail();
                std::thread::sleep(mock::DEMO_DETAIL_PAUSE);
            }
            return Ok(stored);
        }

        let agent = self.session_agent(company)?;
        let mut stored = 0usize;
        let mut last_error: Option<String> = None;
        let mut last_search: Option<(DocumentSource, NaiveDate)> = None;
        for document in pending {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let search_key = (document.source, document.submitted_on);
            if last_search != Some(search_key) {
                let _ = ensure_search_state(&agent, &document);
                last_search = Some(search_key);
            }
            match self.download_document(&agent, company, &document, stop) {
                Ok(has_xml) => {
                    self.repository
                        .mark_document_downloaded(&document.id, has_xml)?;
                    stored += 1;
                    progress.add_detail();
                }
                Err(error) => {
                    if is_auth_error(&error.0) {
                        self.logout(company);
                        last_error = Some(error.0);
                        break;
                    }
                    last_error = Some(error.0);
                }
            }
            std::thread::sleep(FILE_PAUSE);
        }
        match last_error {
            Some(error) if stored == 0 => Err(RepositoryError(error)),
            _ => Ok(stored),
        }
    }

    fn due(&self, company: &Company, now: NaiveDateTime) -> RepositoryResult<bool> {
        let settings = &company.settings.documents;
        if settings.auto_sync_minutes == 0 || settings.account.username.trim().is_empty() {
            return Ok(false);
        }
        let first = month_start(now.date());
        let month = DateRange::new(first, month_end(first));
        let coverage = self.repository.document_coverage_of(&company.id, month)?;
        Ok(match coverage.last_at {
            None => true,
            Some(at) => {
                now.signed_duration_since(at)
                    >= chrono::Duration::minutes(settings.auto_sync_minutes as i64)
            }
        })
    }
}

const HTML_ACCEPT: &str =
    "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8";

struct Response {
    status: u16,
    content_type: String,
    content_disposition: String,
    body: Vec<u8>,
}

impl Response {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn new_agent() -> Agent {
    let config = Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .build();
    config.into()
}

fn get(
    agent: &Agent,
    url: &str,
    accept: &str,
    extra: &[(&str, String)],
) -> RepositoryResult<Response> {
    let mut attempts = 0u32;
    loop {
        let started = Instant::now();
        let mut request = agent
            .get(url)
            .header("user-agent", USER_AGENT)
            .header("accept", accept)
            .header("accept-language", "vi-VN,vi;q=0.9,en-US;q=0.8,en;q=0.7")
            .header(
                "sec-ch-ua",
                "\"Chromium\";v=\"146\", \"Not-A.Brand\";v=\"24\", \"Google Chrome\";v=\"146\"",
            )
            .header("sec-ch-ua-mobile", "?0")
            .header("sec-ch-ua-platform", "\"macOS\"");
        for (name, value) in extra {
            request = request.header(*name, value.as_str());
        }
        let mut response = match request.call() {
            Ok(response) => response,
            Err(error) => {
                return Err(RepositoryError(format!(
                    "Không kết nối được Cổng DVC: {error}"
                )));
            }
        };
        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        let content_disposition = response
            .headers()
            .get("content-disposition")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        let body = response
            .body_mut()
            .with_config()
            .limit(BODY_LIMIT)
            .read_to_vec()
            .map_err(|error| {
                RepositoryError(format!("Không đọc được phản hồi Cổng DVC: {error}"))
            })?;
        log_call("GET", url, status, body.len(), started, &body);
        if status == 429 && attempts < 3 {
            attempts += 1;
            std::thread::sleep(Duration::from_millis(1500 * attempts as u64));
            continue;
        }
        return Ok(Response {
            status,
            content_type,
            content_disposition,
            body,
        });
    }
}

fn post(
    agent: &Agent,
    url: &str,
    content_type: &str,
    body: &[u8],
    accept: &str,
    extra: &[(&str, String)],
) -> RepositoryResult<Response> {
    let mut attempts = 0u32;
    loop {
        let started = Instant::now();
        let mut request = agent
            .post(url)
            .header("user-agent", USER_AGENT)
            .header("accept", accept)
            .header("accept-language", "vi-VN,vi;q=0.9,en-US;q=0.8,en;q=0.7")
            .header(
                "sec-ch-ua",
                "\"Chromium\";v=\"146\", \"Not-A.Brand\";v=\"24\", \"Google Chrome\";v=\"146\"",
            )
            .header("sec-ch-ua-mobile", "?0")
            .header("sec-ch-ua-platform", "\"macOS\"")
            .header("content-type", content_type);
        for (name, value) in extra {
            request = request.header(*name, value.as_str());
        }
        let mut response = match request.send(body) {
            Ok(response) => response,
            Err(error) => {
                return Err(RepositoryError(format!(
                    "Không kết nối được Cổng DVC: {error}"
                )));
            }
        };
        let status = response.status().as_u16();
        let response_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        let content_disposition = response
            .headers()
            .get("content-disposition")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        let bytes = response
            .body_mut()
            .with_config()
            .limit(BODY_LIMIT)
            .read_to_vec()
            .map_err(|error| {
                RepositoryError(format!("Không đọc được phản hồi Cổng DVC: {error}"))
            })?;
        log_call("POST", url, status, bytes.len(), started, &bytes);
        if status == 429 && attempts < 3 {
            attempts += 1;
            std::thread::sleep(Duration::from_millis(1500 * attempts as u64));
            continue;
        }
        return Ok(Response {
            status,
            content_type: response_type,
            content_disposition,
            body: bytes,
        });
    }
}

fn page_csrf(html: &str) -> String {
    for meta in find_elements(html, "meta") {
        if meta
            .attr("name")
            .is_some_and(|name| name.eq_ignore_ascii_case("csrf-token"))
            && let Some(content) = meta.attr("content")
            && !content.trim().is_empty()
        {
            return content.trim().to_string();
        }
    }
    for input in find_elements(html, "input") {
        let id = input.attr("id").unwrap_or("");
        let name = input.attr("name").unwrap_or("");
        if (id.eq_ignore_ascii_case("csrfToken") || name.eq_ignore_ascii_case("_csrf"))
            && let Some(value) = input.attr("value")
            && !value.trim().is_empty()
        {
            return value.trim().to_string();
        }
    }
    String::new()
}

fn looks_like_login_page(html: &str) -> bool {
    let lower = html.to_lowercase();
    let has_search_page = lower.contains("form-search-advanced")
        || lower.contains("bangketquatracuu_tdt")
        || lower.contains("việc làm hồ sơ")
        || lower.contains("table-container");
    // A declaration's full detail page carries the layout's login-modal script
    // (and its `#modalLdap` handler) even when the session is fine. Those
    // markers are not a login page; the actual login form inputs are.
    let has_detail_page = lower.contains("downloadhoso")
        || lower.contains("downloadthongbao")
        || lower.contains("id=\"downloadform\"");
    if has_search_page || has_detail_page {
        return false;
    }
    lower.contains("id=\"modalldap\"")
        || lower.contains("id='modalldap'")
        || lower.contains("name=\"tendn\"")
        || lower.contains("name='tendn'")
        || lower.contains("vui lòng đăng nhập")
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0)
}

/// `encodeURIComponent` for query and path values.
fn percent_encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => encoded.push(byte as char),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

fn form_encode(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn document_from_row(company_id: &str, row: DeclarationRow) -> Document {
    Document {
        id: row.id,
        company_id: company_id.to_string(),
        source: row.source,
        title: row.title,
        ten_tthc: row.ten_tthc,
        ky_tinh_thue: row.ky_tinh_thue,
        loai_to_khai: row.loai_to_khai,
        lan_nop: row.lan_nop,
        lan_bo_sung: row.lan_bo_sung,
        submitted_on: row.submitted_on,
        submitted_at: row.submitted_at,
        status: row.status,
        has_xml: false,
        file_count: 0,
        file_bytes: 0,
        downloaded: false,
    }
}

/// Re-runs the portal search for this declaration's own day so the server-side
/// session state holds the row before `validateIdTkhai` / `downloadhoso`.
/// Both portals bind downloads to the result page currently in the session;
/// without this every download comes back "Hồ sơ truyền lên không hợp lệ".
fn ensure_search_state(agent: &Agent, document: &Document) -> RepositoryResult<()> {
    let day = document.submitted_on.format("%d/%m/%Y").to_string();
    match document.source {
        DocumentSource::DichVuCong => {
            let query = form_encode(&[
                ("maNghiepVu", ""),
                ("maTTHC", ""),
                ("maToKhai", ""),
                ("maHoSo", ""),
                ("tuNgay", day.as_str()),
                ("denNgay", day.as_str()),
                ("scope_tdt1", "SELF"),
                ("mstUyQuyen_tdt1", ""),
                ("captcha", "a"),
                ("page", "1"),
                ("size", "10000"),
            ]);
            let url = format!("{BASE}/tthc/ho-so/search?{query}");
            let headers = vec![
                ("origin", BASE.to_string()),
                ("referer", format!("{BASE}/tthc/tchs")),
                ("hx-current-url", format!("{BASE}/tthc/tchs")),
                ("hx-request", "true".to_string()),
                ("hx-target", "table-container".to_string()),
                ("hx-trigger", "form-search-advanced".to_string()),
                ("x-requested-with", "XMLHttpRequest".to_string()),
            ];
            let response = get(agent, &url, "text/html-partial", &headers)?;
            if matches!(response.status, 401 | 403) {
                return Err(auth_expired());
            }
        }
        DocumentSource::ThueDienTu => {
            let search_url = format!("{BASE}/tthc/tchs");
            let page = get(agent, &search_url, HTML_ACCEPT, &[])?;
            if matches!(page.status, 401 | 403) {
                return Err(auth_expired());
            }
            let page_text = page.text();
            if looks_like_login_page(&page_text) {
                return Err(auth_expired());
            }
            let csrf = page_csrf(&page_text);
            let form = form_encode(&[
                ("_csrf", csrf.as_str()),
                ("page", "1"),
                ("size", "10"),
                ("maToKhai_tdt", ""),
                ("maGiaoDichTthc_tdt", ""),
                ("tuNgay_tdt", day.as_str()),
                ("denNgay_tdt", day.as_str()),
                ("scope_tdt2", "SELF"),
                ("mstUyQuyen_tdt2", ""),
                ("captcha", ""),
                ("btnSearch_tdt", ""),
            ]);
            let headers = vec![
                ("origin", BASE.to_string()),
                ("referer", format!("{BASE}/tthc/tchs")),
                ("hx-current-url", format!("{BASE}/tthc/tchs")),
                ("hx-request", "true".to_string()),
                ("hx-target", "bangKetQuaTraCuu_tdt".to_string()),
                ("hx-trigger", "form_search_tdt".to_string()),
                ("x-csrf-token", csrf.clone()),
                ("x-xsrf-token", csrf.clone()),
                ("x-requested-with", "XMLHttpRequest".to_string()),
            ];
            let response = post(
                agent,
                &format!("{BASE}/tthc/tchs/thuedientu"),
                "application/x-www-form-urlencoded; charset=UTF-8",
                form.as_bytes(),
                "text/html-partial",
                &headers,
            )?;
            if matches!(response.status, 401 | 403) {
                return Err(auth_expired());
            }
        }
    }
    Ok(())
}

fn apply_summary(document: &mut Document, detail: &DetailPage) {
    if let Some(value) = detail.summary_value("tờ khai") {
        document.title = value.to_string();
    }
    if let Some(value) = detail.summary_value("thủ tục hành chính") {
        document.ten_tthc = value.to_string();
    }
    if let Some(value) = detail.summary_value("kỳ tính thuế") {
        document.ky_tinh_thue = value.to_string();
    }
    if let Some(value) = detail.summary_value("loại tờ khai") {
        document.loai_to_khai = value.to_string();
    }
    if let Some(value) = detail.summary_value("lần nộp") {
        document.lan_nop = value.to_string();
    }
    if let Some(value) = detail.summary_value("lần bổ sung") {
        document.lan_bo_sung = value.to_string();
    }
    if let Some(value) = detail.summary_value("trạng thái hiện tại") {
        document.status = value.to_string();
    }
    if let Some(value) = detail.summary_value("ngày nộp") {
        document.submitted_at = value.to_string();
    }
}

/// The files inside an archive: name -> bytes.
type ZipEntries = Vec<(String, Vec<u8>)>;

/// Extracts a ZIP's files, or `None` when the bytes are not a ZIP archive.
fn extract_zip(bytes: &[u8]) -> Option<Result<ZipEntries, String>> {
    if !bytes.starts_with(b"PK") {
        return None;
    }
    let mut archive = match zip::ZipArchive::new(std::io::Cursor::new(bytes)) {
        Ok(archive) => archive,
        Err(error) => return Some(Err(error.to_string())),
    };
    let mut files = Vec::new();
    for index in 0..archive.len() {
        let mut file = match archive.by_index(index) {
            Ok(file) => file,
            Err(error) => return Some(Err(error.to_string())),
        };
        if file.is_dir() {
            continue;
        }
        let name = file.name().to_string();
        if name.starts_with("__MACOSX/") || name.ends_with(".DS_Store") {
            continue;
        }
        let mut data = Vec::new();
        if let Err(error) = std::io::Read::read_to_end(&mut file, &mut data) {
            return Some(Err(error.to_string()));
        }
        files.push((name, data));
        if files.len() >= 200 {
            break;
        }
    }
    if files.is_empty() {
        Some(Err("tệp nén rỗng".into()))
    } else {
        Some(Ok(files))
    }
}

fn looks_xml(bytes: &[u8]) -> bool {
    let trimmed = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .map(|start| &bytes[start..])
        .unwrap_or(bytes);
    trimmed.starts_with(b"<")
}

fn clean_ext(value: &str) -> Option<String> {
    let cleaned: String = value
        .trim()
        .trim_start_matches('.')
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .take(8)
        .collect::<String>()
        .to_lowercase();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn extension_of(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let (_, ext) = base.rsplit_once('.')?;
    clean_ext(ext)
}

fn detect_ext(
    bytes: &[u8],
    server_name: Option<&str>,
    content_type: &str,
    default: &str,
) -> String {
    if looks_xml(bytes) {
        return "xml".into();
    }
    if bytes.starts_with(b"%PDF") {
        return "pdf".into();
    }
    if bytes.starts_with(b"PK") {
        return "zip".into();
    }
    if let Some(ext) = server_name.and_then(extension_of) {
        return ext;
    }
    let ct = content_type.to_lowercase();
    for (needle, ext) in [
        ("pdf", "pdf"),
        ("xml", "xml"),
        ("json", "json"),
        ("zip", "zip"),
        ("png", "png"),
        ("jpeg", "jpg"),
    ] {
        if ct.contains(needle) {
            return ext.into();
        }
    }
    default.into()
}

/// The original declaration payload: a ZIP holding the XML (and anything else
/// the portal bundled) or the raw file itself. The main XML is always named
/// `ToKhai.xml`, so a user can find it without guessing the portal's name.
fn unpack_primary(downloaded: &Downloaded) -> (Vec<(String, Vec<u8>)>, bool) {
    if let Some(Ok(entries)) = extract_zip(&downloaded.data) {
        let xml_total = entries
            .iter()
            .filter(|(name, bytes)| name.to_lowercase().ends_with(".xml") || looks_xml(bytes))
            .count();
        let mut xml_index = 0;
        let mut out = Vec::new();
        for (name, bytes) in entries {
            let is_xml = name.to_lowercase().ends_with(".xml") || looks_xml(&bytes);
            let target = if is_xml {
                xml_index += 1;
                if xml_total == 1 || xml_index == 1 {
                    "ToKhai.xml".to_string()
                } else {
                    format!("ToKhai_{xml_index}.xml")
                }
            } else {
                let base = name.rsplit('/').next().unwrap_or("Tep");
                let ext = detect_ext(&bytes, Some(base), &downloaded.content_type, "bin");
                let stem = base.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(base);
                format!("{}.{}", file_slug(stem, 50), ext)
            };
            out.push((target, bytes));
        }
        let has_xml = xml_index > 0;
        if !out.is_empty() {
            return (out, has_xml);
        }
    }
    let ext = detect_ext(
        &downloaded.data,
        downloaded.server_name.as_deref(),
        &downloaded.content_type,
        "xml",
    );
    let has_xml = ext == "xml";
    (
        vec![(format!("ToKhai.{ext}"), downloaded.data.clone())],
        has_xml,
    )
}

fn unpack_notification(downloaded: &Downloaded, base: &str) -> Vec<(String, Vec<u8>)> {
    if let Some(Ok(entries)) = extract_zip(&downloaded.data) {
        let count = entries.len();
        let mut out = Vec::new();
        for (index, (name, bytes)) in entries.into_iter().enumerate() {
            let ext = extension_of(&name)
                .unwrap_or_else(|| detect_ext(&bytes, None, &downloaded.content_type, "xml"));
            let file_name = if count == 1 {
                format!("{base}.{ext}")
            } else {
                format!("{base}_{}.{ext}", index + 1)
            };
            out.push((file_name, bytes));
        }
        if !out.is_empty() {
            return out;
        }
    }
    let ext = detect_ext(
        &downloaded.data,
        downloaded.server_name.as_deref(),
        &downloaded.content_type,
        "xml",
    );
    vec![(format!("{base}.{ext}"), downloaded.data.clone())]
}

#[cfg(test)]
mod tests {
    use super::{
        DvcDocumentSync, apply_summary, detect_ext, extract_zip, file_slug, looks_like_login_page,
        unpack_primary,
    };
    use crate::application::{DocumentQuery, DocumentRepository, DocumentSync as _, FetchProgress};
    use crate::domain::{Account, Company, DateRange, Document, DocumentSource};
    use crate::infrastructure::{FileStore, SqliteRepository};
    use chrono::NaiveDate;

    struct TempDb {
        repository: SqliteRepository,
        files: FileStore,
        path: std::path::PathBuf,
        files_root: std::path::PathBuf,
    }

    impl TempDb {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("kta-dvc-{name}-{}.db", std::process::id()));
            let _ = std::fs::remove_file(&path);
            let files_root = path.with_extension("files");
            let _ = std::fs::remove_dir_all(&files_root);
            Self {
                repository: SqliteRepository::open(&path).expect("open database"),
                files: FileStore::new(&files_root),
                path,
                files_root,
            }
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
            let _ = std::fs::remove_dir_all(&self.files_root);
            for suffix in ["-wal", "-shm"] {
                let _ = std::fs::remove_file(self.path.with_extension(format!("db{suffix}")));
            }
        }
    }

    fn demo_company() -> Company {
        let mut company = Company::new("c1", "Công ty thử nghiệm");
        company.settings.documents.account = Account {
            username: "demo".into(),
            password: String::new(),
        };
        company
    }

    fn range(from: (i32, u32, u32), to: (i32, u32, u32)) -> DateRange {
        DateRange::new(
            NaiveDate::from_ymd_opt(from.0, from.1, from.2).unwrap(),
            NaiveDate::from_ymd_opt(to.0, to.1, to.2).unwrap(),
        )
    }

    #[test]
    fn a_demo_read_lists_declarations_and_their_files_land_on_disk() {
        let db = TempDb::new("demo");
        let sync = DvcDocumentSync::new(db.repository.clone(), db.files.clone());
        let company = demo_company();
        let week = range((2025, 6, 29), (2025, 7, 2));
        let stop = std::sync::atomic::AtomicBool::new(false);
        let progress = FetchProgress::default();

        let fetched = sync
            .fetch(&company, week, None, &progress, &stop)
            .expect("demo list");
        assert_eq!(fetched.rows, 5);
        assert_eq!(progress.invoices(), 5);
        let coverage = db
            .repository
            .document_coverage_of("c1", week)
            .expect("coverage");
        assert!(coverage.is_complete());

        let page = db
            .repository
            .query_documents(&DocumentQuery::range("c1", week))
            .expect("query");
        assert_eq!(page.total, 5);
        assert!(
            page.rows
                .iter()
                .any(|d| d.source == DocumentSource::ThueDienTu)
        );
        assert!(
            page.rows
                .iter()
                .any(|d| d.source == DocumentSource::DichVuCong)
        );
        assert!(page.rows.iter().all(|d| !d.downloaded));
        assert_eq!(page.files.loaded, 0);

        let file_progress = FetchProgress::default();
        let stored = sync
            .fetch_files(&company, week, None, &file_progress, &stop)
            .expect("demo files");
        assert_eq!(stored, 5);
        assert_eq!(file_progress.details(), (5, 5));

        let page = db
            .repository
            .query_documents(&DocumentQuery::range("c1", week))
            .expect("query after files");
        assert!(page.rows.iter().all(|d| d.downloaded && d.has_xml));
        assert!(page.rows.iter().all(|d| d.file_count == 2));
        assert_eq!(page.files.loaded, 5);
        let files = db.repository.document_files_of("c1").expect("files");
        assert_eq!(files.len(), 10);
        for file in &files {
            assert!(file.path.starts_with("c1/chungtu/"), "{}", file.path);
            assert!(
                db.files.path_of("c1", &file.path).is_file(),
                "{}",
                file.path
            );
        }
        assert!(
            db.repository
                .pending_document_files("c1", week)
                .expect("pending")
                .is_empty()
        );
    }

    #[test]
    fn a_demo_read_upserts_metadata_without_clearing_downloaded_files() {
        let db = TempDb::new("upsert");
        let sync = DvcDocumentSync::new(db.repository.clone(), db.files.clone());
        let company = demo_company();
        let week = range((2025, 7, 1), (2025, 7, 2));
        let stop = std::sync::atomic::AtomicBool::new(false);
        sync.fetch(&company, week, None, &FetchProgress::default(), &stop)
            .expect("list");
        sync.fetch_files(&company, week, None, &FetchProgress::default(), &stop)
            .expect("files");

        let mut again = demo_company();
        again.settings.documents.account.username = "demo".into();
        sync.fetch(&company, week, None, &FetchProgress::default(), &stop)
            .expect("re-read");
        let page = db
            .repository
            .query_documents(&DocumentQuery::range("c1", week))
            .expect("query");
        assert!(page.rows.iter().all(|d| d.downloaded && d.file_count == 2));
    }

    #[test]
    fn a_company_without_an_account_is_refused() {
        let db = TempDb::new("no-account");
        let sync = DvcDocumentSync::new(db.repository.clone(), db.files.clone());
        let company = Company::new("c1", "Chưa có tài khoản");
        let error = sync
            .fetch(
                &company,
                range((2025, 7, 1), (2025, 7, 5)),
                None,
                &FetchProgress::default(),
                &std::sync::atomic::AtomicBool::new(false),
            )
            .expect_err("no account");
        assert!(error.0.starts_with("Chưa đặt tài khoản"), "{error}");
    }

    #[test]
    fn a_detail_page_with_the_layout_login_script_is_not_a_login_page() {
        assert!(!looks_like_login_page(
            r##"<script>$("#modalLdap").modal('show');</script>
               <a onclick="downloadHoSo(this); return false;">Tải xuống</a>"##
        ));
        assert!(looks_like_login_page(
            r#"<div id="modalLdap"><input name="tenDN"/></div>"#
        ));
    }

    #[test]
    fn a_future_range_is_refused_and_no_days_are_recorded() {
        let db = TempDb::new("future");
        let sync = DvcDocumentSync::new(db.repository.clone(), db.files.clone());
        let company = demo_company();
        let today = chrono::Local::now().date_naive();
        let future = DateRange::new(today.succ_opt().unwrap(), today.succ_opt().unwrap());
        let error = sync
            .fetch(
                &company,
                future,
                None,
                &FetchProgress::default(),
                &std::sync::atomic::AtomicBool::new(false),
            )
            .expect_err("future");
        assert!(error.0.starts_with("Khoảng"), "{error}");
        assert!(
            db.repository
                .document_coverage_of("c1", future)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn the_pre_july_half_requires_a_search_captcha() {
        let db = TempDb::new("captcha");
        let sync = DvcDocumentSync::new(db.repository.clone(), db.files.clone());
        let mut company = demo_company();
        company.settings.documents.account.username = "real-user".into();
        company.settings.documents.account.password = "secret".into();
        let error = sync
            .fetch(
                &company,
                range((2025, 6, 1), (2025, 6, 30)),
                None,
                &FetchProgress::default(),
                &std::sync::atomic::AtomicBool::new(false),
            )
            .expect_err("needs login first");
        assert!(
            error.0.contains("đăng nhập") || error.0.contains("xác nhận"),
            "{error}"
        );
    }

    #[test]
    fn a_downloaded_zip_is_unpacked_and_its_xml_is_named() {
        let cursor = std::io::Cursor::new(Vec::new());
        let mut writer = zip::ZipWriter::new(cursor);
        let options = zip::write::SimpleFileOptions::default();
        writer.start_file("files_1.xml", options).unwrap();
        std::io::Write::write_all(&mut writer, b"<hoso/>").unwrap();
        let cursor = writer.finish().unwrap();
        let bytes = cursor.into_inner();
        let entries = extract_zip(&bytes).expect("zip").expect("valid");
        assert_eq!(entries.len(), 1);
        let downloaded = super::Downloaded {
            data: bytes,
            server_name: None,
            content_type: String::new(),
        };
        let (files, has_xml) = unpack_primary(&downloaded);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].0, "ToKhai.xml");
        assert_eq!(files[0].1, b"<hoso/>");
        assert!(has_xml);
    }

    #[test]
    fn a_raw_xml_payload_is_named_tokhai_and_detection_covers_magic_bytes() {
        let downloaded = super::Downloaded {
            data: b"<?xml version=\"1.0\"?><a/>".to_vec(),
            server_name: Some("files_1.xml".into()),
            content_type: "application/octet-stream".into(),
        };
        let (files, has_xml) = unpack_primary(&downloaded);
        assert_eq!(files[0].0, "ToKhai.xml");
        assert!(has_xml);
        assert_eq!(detect_ext(b"%PDF-1.4", None, "", "bin"), "pdf");
        assert_eq!(detect_ext(b"PK\x03\x04", None, "", "bin"), "zip");
        assert_eq!(detect_ext(b"abc", Some("a.PDF"), "", "bin"), "pdf");
        assert_eq!(file_slug("Đường dẫn", 20), "duong_dan");
    }

    #[test]
    fn detail_summary_updates_the_metadata_but_keeps_the_identity() {
        let mut document = Document {
            id: "d1".into(),
            company_id: "c1".into(),
            source: DocumentSource::DichVuCong,
            title: "old".into(),
            ten_tthc: String::new(),
            ky_tinh_thue: String::new(),
            loai_to_khai: String::new(),
            lan_nop: String::new(),
            lan_bo_sung: String::new(),
            submitted_on: NaiveDate::from_ymd_opt(2025, 7, 1).unwrap(),
            submitted_at: String::new(),
            status: String::new(),
            has_xml: false,
            file_count: 0,
            file_bytes: 0,
            downloaded: false,
        };
        let detail = super::DetailPage {
            summary: vec![
                ("Tờ khai".into(), "01/GTGT".into()),
                ("Kỳ tính thuế".into(), "Q1/2026".into()),
                ("Trạng thái hiện tại".into(), "Đã chấp nhận".into()),
            ],
            ..super::DetailPage::default()
        };
        apply_summary(&mut document, &detail);
        assert_eq!(document.title, "01/GTGT");
        assert_eq!(document.ky_tinh_thue, "Q1/2026");
        assert_eq!(document.status, "Đã chấp nhận");
        assert_eq!(document.id, "d1");
    }
}
