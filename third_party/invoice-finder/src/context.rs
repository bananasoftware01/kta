use crate::captcha::CaptchaConfig;
use crate::error::{Error, Result};
use crate::model::Invoice;
use crate::pdf::preview_text;
use crate::util::{percent_encode, pseudo_uuid, resolve_khmshdon};
use crate::xml::extract_xml_from_bytes;
use reqwest::header::{ACCEPT, ORIGIN, REFERER, USER_AGENT};
use reqwest::{Client, Proxy};
use serde_json::Value;
use std::time::Duration;

const GDT_API: &str = "https://hoadondientu.gdt.gov.vn/api";
const UA_CHROME: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/149.0.0.0 Safari/537.36";

/// Runtime dependencies shared by all provider implementations.
#[derive(Debug, Clone)]
pub struct DownloadContext {
    pub client: Client,
    pub captcha: CaptchaConfig,
    pub(crate) timeout: Duration,
}

impl DownloadContext {
    pub fn new(captcha: CaptchaConfig, timeout: Duration) -> Result<Self> {
        let client = Client::builder()
            .timeout(timeout)
            .cookie_store(true)
            .user_agent(UA_CHROME)
            .build()?;
        Ok(Self {
            client,
            captcha,
            timeout,
        })
    }

    /// Build a client using the first configured proxy env var (SOCKS proxies are
    /// resolved remotely via socks5h, matching hddt's socks-proxy-agent behavior).
    pub(crate) fn client_with_proxy(&self, env_names: &[&str]) -> Result<Client> {
        let mut builder = Client::builder()
            .timeout(self.timeout)
            .cookie_store(true)
            .user_agent(UA_CHROME);
        if let Some(raw) = env_names
            .iter()
            .find_map(|name| std::env::var(name).ok())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
        {
            let proxy = if raw.starts_with("socks5://") {
                raw.replacen("socks5://", "socks5h://", 1)
            } else if raw.starts_with("socks://") {
                raw.replacen("socks://", "socks5h://", 1)
            } else {
                raw
            };
            builder = builder.proxy(Proxy::all(&proxy).map_err(|e| {
                Error::Provider(format!("invalid proxy configuration: {e}"))
            })?);
        }
        Ok(builder.build()?)
    }

    pub(crate) async fn response_bytes(
        &self,
        resp: reqwest::Response,
        context: &str,
    ) -> Result<Vec<u8>> {
        let status = resp.status();
        let bytes = resp.bytes().await?.to_vec();
        if !status.is_success() {
            let preview = preview_text(&bytes);
            return Err(Error::Provider(format!(
                "{context}: HTTP {status}{}",
                if preview.is_empty() {
                    String::new()
                } else {
                    format!(": {preview}")
                }
            )));
        }
        Ok(bytes)
    }

    pub(crate) async fn get_bytes(
        &self,
        url: &str,
        referer: Option<&str>,
        accept: Option<&str>,
    ) -> Result<Vec<u8>> {
        let mut req = self.client.get(url).header(USER_AGENT, UA_CHROME);
        if let Some(referer) = referer {
            req = req.header(REFERER, referer);
        }
        if let Some(accept) = accept {
            req = req.header(ACCEPT, accept);
        }
        let resp = req.send().await?;
        let status = resp.status();
        let bytes = resp.bytes().await?.to_vec();
        if !status.is_success() {
            return Err(Error::Provider(format!(
                "GET {url}: HTTP {status}: {}",
                preview_text(&bytes)
            )));
        }
        Ok(bytes)
    }

    pub(crate) async fn render_html_to_pdf(&self, html: &str) -> Result<Vec<u8>> {
        let url = std::env::var("PDF_WORKER_URL")
            .or_else(|_| std::env::var("GOTENBERG_URL"))
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                Error::Provider(
                    "HTML-to-PDF renderer is not configured (set PDF_WORKER_URL)".into(),
                )
            })?;
        let part = reqwest::multipart::Part::bytes(html.as_bytes().to_vec())
            .file_name("index.html")
            .mime_str("text/html; charset=utf-8")?;
        let form = reqwest::multipart::Form::new().part("files", part);
        let mut req = self.client.post(&url).multipart(form);
        if url.contains("/api/pdf") {
            req = req.header(ORIGIN, "https://taihoadon.online");
        }
        let resp = req.send().await?;
        let status = resp.status();
        let bytes = resp.bytes().await?.to_vec();
        if !status.is_success() {
            return Err(Error::Provider(format!(
                "PDF renderer failed (HTTP {status}): {}",
                preview_text(&bytes)
            )));
        }
        Ok(bytes)
    }

    pub(crate) async fn xml_text(&self, invoice: &Invoice, jwt: Option<&str>) -> Result<String> {
        if let Some(xml) = invoice.xml.as_deref() {
            if xml.contains("<HDon") || xml.contains("<DLHDon") {
                return Ok(xml.to_string());
            }
        }
        let jwt = jwt.ok_or(Error::MissingField(
            "JWT is required to download XML from GDT",
        ))?;
        let zip = self.download_gdt_xml_zip(invoice, jwt).await?;
        extract_xml_from_bytes(&zip)
    }

    pub(crate) async fn download_gdt_xml_zip(
        &self,
        invoice: &Invoice,
        jwt: &str,
    ) -> Result<Vec<u8>> {
        let nbmst = invoice.nbmst.trim();
        let khhdon = invoice.khhdon.trim();
        let shdon = invoice.shdon.trim();
        if nbmst.is_empty() || khhdon.is_empty() || shdon.is_empty() {
            return Err(Error::MissingField("nbmst/khhdon/shdon for GDT XML export"));
        }
        let khmshdon = resolve_khmshdon(invoice);
        let query_type = invoice.query_type();
        let url = format!("{GDT_API}/{query_type}/invoices/export-xml");
        let action = percent_encode("Tải hóa đơn");
        let request_id = pseudo_uuid();
        let resp = self
            .client
            .get(&url)
            .header(USER_AGENT, UA_CHROME)
            .header(ACCEPT, "application/json, text/plain, */*")
            .header("request-id", request_id)
            .header("end-point", "/tra-cuu/tra-cuu-hoa-don")
            .header("action", action)
            .header("authorization", format!("Bearer {jwt}"))
            .query(&[
                ("nbmst", nbmst),
                ("khhdon", khhdon),
                ("shdon", shdon),
                ("khmshdon", khmshdon.as_str()),
            ])
            .send()
            .await?;
        let status = resp.status();
        let bytes = resp.bytes().await?.to_vec();
        if !status.is_success() {
            let preview = preview_text(&bytes);
            if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                if let Some(msg) = v
                    .get("message")
                    .or_else(|| v.get("error"))
                    .and_then(|v| v.as_str())
                {
                    return Err(Error::Provider(format!("GDT XML export: {msg}")));
                }
            }
            return Err(Error::Provider(format!(
                "GDT XML export failed (HTTP {status}): {preview}"
            )));
        }
        if bytes.starts_with(b"PK") || bytes.starts_with(b"<") {
            return Ok(bytes);
        }
        Err(Error::UnexpectedResponse(format!(
            "GDT XML export returned unexpected content: {}",
            preview_text(&bytes)
        )))
    }
}
