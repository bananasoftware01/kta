use super::prelude::*;

const HOSTS: [(&str, &str); 2] = [
    ("https://ehoadondientu.com", "https://ehoadondientu.com/Tracuu.aspx"),
    (
        "https://e-invoicetuanchau.com",
        "https://e-invoicetuanchau.com/Tracuu.aspx",
    ),
];

fn looks_like_tuanchau_id(id: &str, nbmst: &str) -> bool {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with("ct_") || trimmed.contains('_') {
        return true;
    }
    let clean_nbmst: String = nbmst.chars().filter(|c| c.is_ascii_digit()).collect();
    if !clean_nbmst.is_empty()
        && trimmed.starts_with(&clean_nbmst)
        && trimmed.len() >= clean_nbmst.len() + 10
    {
        return true;
    }
    trimmed.len() >= 20 && trimmed.chars().all(|c| c.is_ascii_digit())
}

fn resolve_dlhdon_id(invoice: &Invoice) -> Option<String> {
    let nbmst = invoice.nbmst.trim();
    let mut candidates: Vec<String> = Vec::new();
    if let Some(id) = invoice.dlhdon_id.as_deref() {
        candidates.push(id.trim().to_string());
    }
    if let Some(xml) = invoice.xml.as_deref() {
        if let Some(id) = regex_first(r#"(?is)<DLHDon[^>]+\bId=["']([^"']+)["']"#, xml) {
            candidates.push(id);
        }
    }
    for value in [invoice.mhdon.trim(), invoice.id.trim()] {
        if !value.is_empty() {
            candidates.push(value.to_string());
        }
    }
    for field in invoice
        .cttkhac
        .iter()
        .chain(invoice.ttkhac.iter())
        .chain(invoice.ttttkhac.iter())
        .chain(invoice.nmttkhac.iter())
    {
        let key = normalize_key(&field.ttruong);
        if matches!(key.as_str(), "dlhdon" | "dlhdonid" | "id" | "matracuu" | "mtcuu")
            && looks_like_tuanchau_id(&field.dlieu, nbmst)
        {
            candidates.push(field.dlieu.trim().to_string());
        }
    }
    candidates
        .into_iter()
        .find(|id| looks_like_tuanchau_id(id, nbmst))
}

fn format_r_param(raw_id: &str, nbmst: &str) -> String {
    let id = raw_id.trim();
    if id.starts_with("ct_") {
        if id[3..].contains('_') {
            return id.to_string();
        }
        let rest = &id[3..];
        if rest.len() > 10 {
            return format!("ct_{}_{}", &rest[..rest.len() - 10], &rest[rest.len() - 10..]);
        }
        return id.to_string();
    }
    if id.contains('_') {
        return format!("ct_{id}");
    }
    let clean_nbmst: String = nbmst.chars().filter(|c| c.is_ascii_digit()).collect();
    if !clean_nbmst.is_empty()
        && id.starts_with(&clean_nbmst)
        && id.len() > clean_nbmst.len() + 10
    {
        return format!(
            "ct_{}_{}",
            &id[..id.len() - 10],
            &id[id.len() - 10..]
        );
    }
    if id.len() > 10 {
        return format!("ct_{}_{}", &id[..id.len() - 10], &id[id.len() - 10..]);
    }
    format!("ct_{id}")
}

async fn download_tuanchau(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let id = resolve_dlhdon_id(invoice)
        .ok_or_else(|| Error::Provider("Tuần Châu: DLHDon Id not found in invoice".into()))?;
    let r = format_r_param(&id, invoice.nbmst.trim());
    let mut contexts: Vec<DownloadContext> = Vec::new();
    if let Some(proxy) = ctx.proxies.vnpt_url() {
        if let Ok(proxied) = ctx.with_proxied_client(Some(proxy)) {
            contexts.push(proxied);
        }
    }
    contexts.push(ctx.clone());
    let mut last_error: Option<Error> = None;
    for client_ctx in &contexts {
        for (base, lookup) in HOSTS {
            let url = format!(
                "{base}/Account/GenerateFile.aspx?r={}&type=pdf",
                percent_encode(&r)
            );
            match client_ctx
                .get_bytes(&url, Some(lookup), Some("application/pdf,*/*"))
                .await
            {
                Ok(bytes) => match ensure_pdf(bytes, "Tuần Châu") {
                    Ok(pdf) => return Ok(pdf),
                    Err(err) => last_error = Some(err),
                },
                Err(err) => last_error = Some(err),
            }
        }
    }
    Err(last_error
        .unwrap_or_else(|| Error::Provider("Tuần Châu: download failed".into())))
}

pub struct TuanchauProvider;
impl InvoiceProvider for TuanchauProvider {
    fn name(&self) -> &'static str {
        "Tuần Châu"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        let mst = invoice.provider_mst();
        mst == "0314743623"
            || mst.starts_with("0314743623-")
            || mst == "0400462489"
            || mst.starts_with("0400462489-")
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        resolve_dlhdon_id(invoice).is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some("https://ehoadondientu.com/Tracuu.aspx".to_string()),
            code: resolve_dlhdon_id(invoice),
            info: None,
            browser_download_url: None,
        }
    }
    fn download<'a>(
        &'a self,
        ctx: &'a DownloadContext,
        invoice: &'a Invoice,
        _jwt: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<u8>>> {
        Box::pin(download_tuanchau(ctx, invoice))
    }
}
