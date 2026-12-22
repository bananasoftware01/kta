pub(crate) use super::{BoxFuture, InvoiceProvider, ProviderLookupInfo};
pub(crate) use crate::captcha::{solve_recaptcha_v3, solve_slider, solve_text, solve_turnstile};
pub(crate) use crate::context::DownloadContext;
pub(crate) use crate::error::{Error, Result};
pub(crate) use crate::lookup::{direct_download_url, find_extra, lookup_code, normalize_key};
pub(crate) use crate::model::Invoice;
pub(crate) use crate::pdf::{ensure_pdf, preview_text};
pub(crate) use crate::util::*;
pub(crate) use base64::Engine;
pub(crate) use reqwest::header::{ACCEPT, CONTENT_TYPE, ORIGIN, REFERER, USER_AGENT};
pub(crate) use reqwest::StatusCode;
pub(crate) use serde_json::{json, Value};
pub(crate) use std::time::Duration;

pub(crate) const UA_CHROME: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/149.0.0.0 Safari/537.36";
pub(crate) const UA_FIREFOX: &str =
    "Mozilla/5.0 (X11; Linux x86_64; rv:145.0) Gecko/20100101 Firefox/145.0";
