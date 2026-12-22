//! Per-provider invoice download implementations.
//!
//! Each e-invoice provider lives in its own file and implements [`InvoiceProvider`].
//! Static metadata for the 108 provider platforms lives in [`crate::catalog`].

mod acman;
mod bachkhoa;
mod bidv;
mod bkav;
mod casta;
mod central_retail;
mod direct_link;
mod e_invoice;
mod easy_invoice;
mod fast;
mod giaothongso;
mod gsm;
mod haravan;
mod hilo;
mod m_invoice;
mod megabiz;
mod meinvoice;
mod my_invoice;
mod nacencomm;
mod panasonic;
mod petrolimex;
mod portal_flow;
mod prelude;
mod pvoil;
mod sapo;
mod smartsign;
mod tax24;
mod ts24;
mod tuanchau;
mod vietinvoice;
mod vinhoadon;
mod vininvoice;
mod vinvoice;
mod vn_invoice;
mod vnpt;
mod xinvoice;

use crate::context::DownloadContext;
use crate::error::Result;
use crate::model::Invoice;
use std::future::Future;
use std::pin::Pin;
use std::sync::OnceLock;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Lookup details resolved by a provider implementation.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct ProviderLookupInfo {
    /// Public lookup page for the provider/seller.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Lookup code / secret / key extracted for this provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Optional provider-specific display hint (e.g. "Mã: ...").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info: Option<String>,
    /// Optional direct URL the browser / extension can use to fetch the original PDF.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub browser_download_url: Option<String>,
}

impl ProviderLookupInfo {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into());
        self
    }

    pub fn with_info(mut self, info: impl Into<String>) -> Self {
        self.info = Some(info.into());
        self
    }

    pub fn with_browser_download_url(mut self, url: impl Into<String>) -> Self {
        self.browser_download_url = Some(url.into());
        self
    }
}

/// One e-invoice provider's download implementation.
///
/// Implement this trait and register the value with [`ProviderRegistry::register`]
/// to add a new provider.
pub trait InvoiceProvider: Send + Sync {
    /// Short provider name, also stored on [`crate::DownloadedPdf::provider`].
    fn name(&self) -> &'static str;

    /// Whether this provider handles the invoice.
    fn detect(&self, invoice: &Invoice) -> bool;

    /// Whether the invoice has enough data to attempt the download.
    fn can_download(&self, invoice: &Invoice) -> bool {
        self.detect(invoice)
    }

    /// Resolve provider-specific lookup information (link, code, hint, ...).
    fn lookup_info(&self, _invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo::default()
    }

    /// Download the original invoice PDF bytes.
    fn download<'a>(
        &'a self,
        ctx: &'a DownloadContext,
        invoice: &'a Invoice,
        jwt: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<u8>>>;
}

const BLOCKED_MSTS: &[&str] = &[
    "0100107518",
    "0100283873",
    "2700113651",
    "0301103908",
    "0100111948",
    "0301452948",
    "0301442379",
    "0301412222",
    "0100233488",
    "0309103635-001",
    "0102100878-002",
    "0100112437",
];

const UNSUPPORTED_BY_DESIGN: &[&str] = &["0104128565", "0100112437"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderStatus {
    Supported { name: &'static str },
    Blocked,
    Unsupported(String),
}

/// Ordered provider registry.
#[derive(Default)]
pub struct ProviderRegistry {
    providers: Vec<Box<dyn InvoiceProvider>>,
}

impl ProviderRegistry {
    pub fn empty() -> Self {
        Self {
            providers: Vec::new(),
        }
    }

    /// Registry containing all built-in providers.
    pub fn builtin() -> Self {
        Self {
            providers: builtin_providers(),
        }
    }

    pub fn register(&mut self, provider: impl InvoiceProvider + 'static) -> &mut Self {
        self.providers.push(Box::new(provider));
        self
    }

    pub fn with(mut self, provider: impl InvoiceProvider + 'static) -> Self {
        self.register(provider);
        self
    }

    pub fn providers(&self) -> &[Box<dyn InvoiceProvider>] {
        &self.providers
    }

    pub fn is_blocked(&self, invoice: &Invoice) -> bool {
        let nbmst = invoice.nbmst.trim();
        BLOCKED_MSTS.iter().any(|mst| nbmst.starts_with(mst))
    }

    pub fn find(&self, invoice: &Invoice) -> Option<&dyn InvoiceProvider> {
        self.providers
            .iter()
            .find(|provider| provider.detect(invoice))
            .map(|provider| provider.as_ref())
    }

    pub fn find_by_name(&self, name: &str) -> Option<&dyn InvoiceProvider> {
        self.providers
            .iter()
            .find(|provider| provider.name() == name)
            .map(|provider| provider.as_ref())
    }
}

/// Shared built-in registry (created once).
pub fn builtin_registry() -> &'static ProviderRegistry {
    static REGISTRY: OnceLock<ProviderRegistry> = OnceLock::new();
    REGISTRY.get_or_init(ProviderRegistry::builtin)
}

/// Determine whether the built-in registry can download an invoice.
pub fn provider_status(invoice: &Invoice) -> ProviderStatus {
    let registry = builtin_registry();
    if registry.is_blocked(invoice) {
        return ProviderStatus::Blocked;
    }
    if let Some(provider) = registry.find(invoice) {
        if provider.can_download(invoice) {
            return ProviderStatus::Supported {
                name: provider.name(),
            };
        }
        return ProviderStatus::Unsupported(format!(
            "provider {} requires additional lookup data for this invoice",
            provider.name()
        ));
    }
    if let Some(detail) = crate::catalog::get_provider_detail(invoice) {
        if UNSUPPORTED_BY_DESIGN.contains(&detail.mst) {
            return ProviderStatus::Unsupported(format!(
                "{} ({}) does not currently support automatic original-PDF download",
                detail.name, detail.mst
            ));
        }
        return ProviderStatus::Unsupported(format!(
            "download flow for provider {} ({}) is not implemented in this crate (often requires captcha/browser)",
            detail.name, detail.mst
        ));
    }
    ProviderStatus::Unsupported("no downloader found for this invoice".to_string())
}

pub(crate) fn builtin_providers() -> Vec<Box<dyn InvoiceProvider>> {
    vec![
        // Standard portal flows
        Box::new(direct_link::DirectLinkProvider),
        Box::new(giaothongso::GiaothongsoProvider),
        Box::new(central_retail::CentralRetailProvider),
        Box::new(panasonic::PanasonicProvider),
        Box::new(gsm::GsmProvider),
        Box::new(bidv::BidvProvider),
        Box::new(sapo::SapoProvider),
        Box::new(meinvoice::MeinvoiceProvider),
        Box::new(fast::FastProvider),
        Box::new(vietinvoice::VietInvoiceProvider),
        Box::new(my_invoice::MyInvoiceProvider),
        Box::new(casta::CastaProvider),
        Box::new(ts24::Ts24Provider),
        Box::new(tuanchau::TuanchauProvider),
        // Captcha-requiring flows
        Box::new(easy_invoice::EasyInvoiceProvider),
        Box::new(e_invoice::EInvoiceProvider),
        Box::new(petrolimex::PetrolimexProvider),
        Box::new(vnpt::VnptProvider),
        Box::new(m_invoice::MInvoiceProvider),
        Box::new(pvoil::PvoilProvider),
        Box::new(xinvoice::XInvoiceProvider),
        Box::new(vinvoice::VinvoiceProvider),
        Box::new(vinhoadon::VinhoadonProvider),
        Box::new(megabiz::MegabizProvider),
        Box::new(vininvoice::VininvoiceProvider),
        Box::new(smartsign::SmartsignProvider),
        Box::new(haravan::HaravanProvider),
        Box::new(hilo::HiloProvider),
        // GDT XML / portal flows
        Box::new(vn_invoice::VinInvoiceProvider),
        Box::new(bachkhoa::BachKhoaProvider),
        Box::new(nacencomm::NacencommProvider),
        Box::new(bkav::BkavProvider),
        Box::new(acman::AcmanProvider),
        Box::new(tax24::Tax24Provider),
    ]
}
