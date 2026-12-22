use crate::error::{Error, Result};
use serde_json::Value;
use std::io::{Cursor, Read};

/// Extract the first PDF from a ZIP archive (recursing into one nested ZIP level).
pub fn extract_pdf_from_zip(bytes: &[u8]) -> Result<Vec<u8>> {
    extract_pdf_from_archive(bytes, 0)
}

fn extract_pdf_from_archive(bytes: &[u8], depth: usize) -> Result<Vec<u8>> {
    let cursor = Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor)
        .map_err(|e| Error::Zip(format!("cannot open ZIP archive: {e}")))?;
    let mut fallback_hdcd: Option<Vec<u8>> = None;
    let mut nested: Option<Vec<u8>> = None;
    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .map_err(|e| Error::Zip(format!("cannot read ZIP entry: {e}")))?;
        if file.is_dir() {
            continue;
        }
        let name = file.name().to_lowercase();
        let mut data = Vec::new();
        file.read_to_end(&mut data)?;
        if name.ends_with(".pdf") {
            if name.contains("_hdcd") {
                if fallback_hdcd.is_none() {
                    fallback_hdcd = Some(data);
                }
            } else {
                return Ok(data);
            }
        } else if data.starts_with(b"%PDF") {
            return Ok(data);
        } else if depth == 0 && data.starts_with(b"PK") && nested.is_none() {
            nested = Some(data);
        }
    }
    if let Some(nested) = nested {
        if let Ok(pdf) = extract_pdf_from_archive(&nested, depth + 1) {
            return Ok(pdf);
        }
    }
    if let Some(pdf) = fallback_hdcd {
        return Ok(pdf);
    }
    Err(Error::InvalidPdf(
        "no PDF file found inside ZIP archive".to_string(),
    ))
}

pub(crate) fn ensure_pdf(bytes: Vec<u8>, context: &str) -> Result<Vec<u8>> {
    if bytes.starts_with(b"%PDF") {
        return Ok(bytes);
    }
    if bytes.starts_with(b"PK") {
        if let Ok(pdf) = extract_pdf_from_zip(&bytes) {
            if pdf.starts_with(b"%PDF") {
                return Ok(pdf);
            }
        }
        return Err(Error::InvalidPdf(format!(
            "{context}: ZIP response did not contain a PDF"
        )));
    }
    if bytes.starts_with(b"{") {
        if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
            if let Some(msg) = value
                .get("message")
                .or_else(|| value.get("error"))
                .and_then(|v| v.as_str())
            {
                return Err(Error::Provider(format!("{context}: {msg}")));
            }
        }
    }
    Err(Error::InvalidPdf(format!(
        "{context}: expected PDF, got {} bytes ({})",
        bytes.len(),
        preview_text(&bytes)
    )))
}

pub(crate) fn preview_text(bytes: &[u8]) -> String {
    let take = bytes.len().min(240);
    String::from_utf8_lossy(&bytes[..take])
        .replace(['\n', '\r'], " ")
        .trim()
        .to_string()
}
