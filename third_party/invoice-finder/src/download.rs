use crate::captcha::{CaptchaConfig, CaptchaUsageUser};
use crate::context::DownloadContext;
use crate::error::{Error, Result};
use crate::model::Invoice;
use crate::pdf::ensure_pdf;
use crate::providers::{provider_status, ProviderRegistry, ProviderStatus};
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(90);

pub use crate::pdf::extract_pdf_from_zip;

#[derive(Debug, Clone)]
pub struct DownloadedPdf {
    pub bytes: Vec<u8>,
    pub provider: String,
}

impl DownloadedPdf {
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Invoice PDF downloader composed of a shared runtime context and a provider registry.
#[derive(Clone)]
pub struct Downloader {
    ctx: DownloadContext,
    registry: Arc<ProviderRegistry>,
}

impl Downloader {
    pub fn new() -> Result<Self> {
        Self::with_timeout_and_captcha(DEFAULT_TIMEOUT, CaptchaConfig::default())
    }

    /// Create a downloader configured from environment variables:
    /// `CAPTCHA_OCR_ENDPOINT`, `CAPTCHA_OCR_API_KEY`, `CAP_SOLVER_KEY`, `NOPECHA_KEY(S)`,
    /// `CAPTCHA_PROXY_URL`.
    pub fn from_env() -> Result<Self> {
        Self::with_captcha(CaptchaConfig::from_env())
    }

    pub fn with_timeout(timeout: Duration) -> Result<Self> {
        Self::with_timeout_and_captcha(timeout, CaptchaConfig::default())
    }

    pub fn with_captcha(captcha: CaptchaConfig) -> Result<Self> {
        Self::with_timeout_and_captcha(DEFAULT_TIMEOUT, captcha)
    }

    pub fn with_timeout_and_captcha(timeout: Duration, captcha: CaptchaConfig) -> Result<Self> {
        Ok(Self {
            ctx: DownloadContext::new(captcha, timeout)?,
            registry: Arc::new(ProviderRegistry::builtin()),
        })
    }

    /// Attach NopeCHA usage accounting identity to this downloader clone.
    pub fn with_captcha_usage(
        mut self,
        user_id: impl Into<String>,
        user_email: Option<&str>,
    ) -> Self {
        let user_id = user_id.into();
        if !user_id.trim().is_empty() {
            self.ctx.captcha.usage_user = Some(CaptchaUsageUser {
                user_id: user_id.trim().to_string(),
                user_email: user_email
                    .map(str::trim)
                    .filter(|email| !email.is_empty())
                    .map(str::to_string),
            });
        }
        self
    }

    /// Replace the provider registry (e.g. to add a custom provider).
    pub fn with_registry(mut self, registry: ProviderRegistry) -> Self {
        self.registry = Arc::new(registry);
        self
    }

    pub fn captcha_config(&self) -> &CaptchaConfig {
        &self.ctx.captcha
    }

    pub fn registry(&self) -> &ProviderRegistry {
        &self.registry
    }

    /// Optional browser/extension download URL for the invoice provider, if supported.
    pub fn browser_download_url(&self, invoice: &Invoice) -> Option<String> {
        if self.registry.is_blocked(invoice) {
            return None;
        }
        let provider = self.registry.find(invoice)?;
        provider.lookup_info(invoice).browser_download_url
    }

    /// Download the original invoice PDF using the first matching provider.
    pub async fn download(&self, invoice: &Invoice, jwt: Option<&str>) -> Result<DownloadedPdf> {
        let jwt = jwt.or(invoice.jwt.as_deref());
        if self.registry.is_blocked(invoice) {
            return Err(Error::UnsupportedProvider(
                "this seller is blocked from direct original-PDF download".to_string(),
            ));
        }
        let provider = match self.registry.find(invoice) {
            Some(provider) => provider,
            None => {
                let reason = match provider_status(invoice) {
                    ProviderStatus::Unsupported(reason) => reason,
                    ProviderStatus::Blocked => {
                        "this seller is blocked from direct original-PDF download".to_string()
                    }
                    ProviderStatus::Supported { name } => {
                        format!("provider {name} is not registered in this downloader")
                    }
                };
                return Err(Error::UnsupportedProvider(reason));
            }
        };
        if !provider.can_download(invoice) {
            return Err(Error::MissingLookupCode(provider.name().to_string()));
        }
        let bytes = provider.download(&self.ctx, invoice, jwt).await?;
        Ok(DownloadedPdf {
            bytes: ensure_pdf(bytes, provider.name())?,
            provider: provider.name().to_string(),
        })
    }
}

/// Convenience helper: create a downloader from environment captcha config and download the original PDF.
pub async fn download_original_pdf(invoice: &Invoice, jwt: Option<&str>) -> Result<DownloadedPdf> {
    Downloader::from_env()?.download(invoice, jwt).await
}
