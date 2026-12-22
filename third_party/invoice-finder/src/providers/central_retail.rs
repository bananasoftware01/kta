use super::prelude::*;

async fn download_central_retail(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let download_url = if let Some(ma_tc) =
        find_extra(invoice, "extnmua").and_then(|value| extract_tag_content(&value, "MaTC"))
    {
        Some(format!(
            "https://hddt.centralretail.com.vn/vi-vn/tai-hoa-don-dien-tu/{ma_tc}"
        ))
    } else if let Some(qr) = find_extra(invoice, "qrcode") {
        let value = extract_qr_code(&qr).unwrap_or(qr);
        if value.to_lowercase().contains("centralretail.com.vn") {
            Some(value.replace(
                "/tra-cuu-hoa-don-dien-tu-qr/",
                "/vi-vn/tai-hoa-don-dien-tu/",
            ))
        } else {
            None
        }
    } else {
        None
    }
    .ok_or_else(|| Error::Provider("CentralRetail: download URL not found".into()))?;
    let bytes = ctx
        .get_bytes(&download_url, None, Some("application/zip, */*"))
        .await?;
    ensure_pdf(bytes, "CentralRetail")
}

pub struct CentralRetailProvider;
impl InvoiceProvider for CentralRetailProvider {
    fn name(&self) -> &'static str {
        "Central Retail"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        is_central_retail(invoice)
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        let url = find_extra(invoice, "extnmua")
            .and_then(|v| extract_tag_content(&v, "MaTC"))
            .map(|ma_tc| {
                format!("https://hddt.centralretail.com.vn/vi-vn/tai-hoa-don-dien-tu/{ma_tc}")
            })
            .or_else(|| {
                find_extra(invoice, "qrcode").and_then(|qr| {
                    let value = extract_qr_code(&qr).unwrap_or(qr);
                    value
                        .to_lowercase()
                        .contains("centralretail.com.vn")
                        .then(|| {
                            value.replace(
                                "/tra-cuu-hoa-don-dien-tu-qr/",
                                "/vi-vn/tai-hoa-don-dien-tu/",
                            )
                        })
                })
            })
            .unwrap_or_else(|| "https://hddt.centralretail.com.vn".to_string());
        let browser_download_url = if url == "https://hddt.centralretail.com.vn" {
            None
        } else {
            Some(url.clone())
        };
        ProviderLookupInfo {
            url: Some(url),
            code: None,
            info: None,
            browser_download_url,
        }
    }
    fn download<'a>(
        &'a self,
        ctx: &'a DownloadContext,
        invoice: &'a Invoice,
        _jwt: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<u8>>> {
        Box::pin(download_central_retail(ctx, invoice))
    }
}

fn is_central_retail(invoice: &Invoice) -> bool {
    let has_domain = invoice
        .ttkhac
        .iter()
        .chain(invoice.cttkhac.iter())
        .chain(invoice.nbttkhac.iter())
        .chain(invoice.nmttkhac.iter())
        .any(|f| f.dlieu.to_lowercase().contains("centralretail.com.vn"));
    if has_domain {
        return true;
    }
    ["0302286281", "0102313379", "0301472278", "3300854978"]
        .iter()
        .any(|mst| invoice.nbmst.trim().starts_with(mst))
}

fn extract_tag_content(value: &str, tag: &str) -> Option<String> {
    let re = regex::Regex::new(&format!(
        r"(?i)\[{}\]\s*(.*?)\s*\[/{}\]",
        regex::escape(tag),
        regex::escape(tag)
    ))
    .ok()?;
    re.captures(value)
        .map(|c| c[1].trim().to_string())
        .filter(|s| !s.is_empty())
}

fn extract_qr_code(value: &str) -> Option<String> {
    let re = regex::Regex::new(r"(?is)\[QRCODE\d*\](.*?)\[/QRCODE\d*\]").ok()?;
    re.captures(value)
        .map(|c| c[1].trim().to_string())
        .filter(|s| !s.is_empty())
}
