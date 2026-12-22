use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("invalid XML: {0}")]
    Xml(String),
    #[error("missing required field: {0}")]
    MissingField(&'static str),
    #[error("unsupported provider: {0}")]
    UnsupportedProvider(String),
    #[error("missing lookup code for provider {0}")]
    MissingLookupCode(String),
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("unexpected response: {0}")]
    UnexpectedResponse(String),
    #[error("invalid PDF: {0}")]
    InvalidPdf(String),
    #[error("ZIP error: {0}")]
    Zip(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("URL parse error: {0}")]
    Url(#[from] url::ParseError),
    #[error("provider error: {0}")]
    Provider(String),
    #[error("captcha error: {0}")]
    Captcha(String),
}

pub type Result<T> = std::result::Result<T, Error>;
