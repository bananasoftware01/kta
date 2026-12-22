//! Rust port of the hddt "tải PDF gốc" feature.
//!
//! - `model` / `xml`: parse Vietnamese GDT e-invoice XML (raw or GDT `export-xml` ZIP).
//! - `catalog`: static metadata directory of e-invoice providers.
//! - `providers`: one module per provider download implementation.
//! - `lookup`: generic lookup code/candidates extraction and lookup-info resolution.
//! - `download`: `Downloader` + provider registry.
//! - `captcha`: captcha solver backends used by providers that need them.

pub mod captcha;
pub mod catalog;
pub mod context;
pub mod download;
pub mod error;
pub mod lookup;
pub mod model;
mod pdf;
pub mod providers;
mod util;
mod vnpt_data;
pub mod xml;

pub use captcha::{CaptchaConfig, CaptchaUsageUser};
pub use catalog::{get_provider_detail, ProviderInfo, PROVIDER_LIST};
pub use context::{DownloadContext, ProxyConfig, RuntimeConfig};
pub use download::{download_original_pdf, extract_pdf_from_zip, DownloadedPdf, Downloader};
pub use error::{Error, Result};
pub use lookup::{
    direct_download_url, lookup_candidates, lookup_code, lookup_info, lookup_info_from_xml,
    lookup_info_from_xml_bytes, LookupCandidate, LookupInfo,
};
pub use model::{detect_query_type, ExtraField, Invoice, InvoiceItem};
pub use providers::{
    provider_status, BoxFuture, InvoiceProvider, ProviderLookupInfo, ProviderRegistry,
    ProviderStatus,
};
pub use xml::{extract_xml_from_bytes, parse_invoice_xml, parse_invoice_xml_bytes};
