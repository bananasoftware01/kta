use super::prelude::*;

async fn download_panasonic(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let (template, serial, shdon_padded) = panasonic_params(invoice);
    let pattern = format!("{template}|{serial}|{shdon_padded}");
    let url = format!(
        "https://invoice.vn.panasonic.com/Inv/downloadZip?pattern={}",
        percent_encode(&pattern)
    );
    let referer = panasonic_lookup_url(invoice);
    let bytes = ctx
        .get_bytes(
            &url,
            Some(&referer),
            Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        )
        .await?;
    ensure_pdf(bytes, "Panasonic")
}

pub struct PanasonicProvider;
impl InvoiceProvider for PanasonicProvider {
    fn name(&self) -> &'static str {
        "Panasonic"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.nbmst.trim().starts_with("0101824243")
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo::new().with_url(panasonic_lookup_url(invoice))
    }
    fn download<'a>(
        &'a self,
        ctx: &'a DownloadContext,
        invoice: &'a Invoice,
        _jwt: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<u8>>> {
        Box::pin(download_panasonic(ctx, invoice))
    }
}

fn panasonic_params(invoice: &Invoice) -> (String, String, String) {
    let shdon_raw = invoice.shdon.trim();
    let stripped = shdon_raw.trim_start_matches('0');
    let shdon_padded = format!("{:0>8}", if stripped.is_empty() { "0" } else { stripped });
    let mut serial = invoice.khhdon.trim().to_string();
    if serial.chars().count() == 7
        && serial
            .chars()
            .next()
            .is_some_and(|c| ('1'..='6').contains(&c))
    {
        serial = serial.chars().skip(1).collect();
    }
    let template = if invoice.khmshdon.trim().is_empty() {
        "1/001".to_string()
    } else if invoice.khmshdon.contains('/') {
        invoice.khmshdon.trim().to_string()
    } else {
        format!("{}/001", invoice.khmshdon.trim())
    };
    (template, serial, shdon_padded)
}

fn panasonic_lookup_url(invoice: &Invoice) -> String {
    let (template, serial, shdon_padded) = panasonic_params(invoice);
    let raw = format!("{template};{serial};{shdon_padded}");
    use base64::Engine;
    let rec = format!(
        "%20{}",
        base64::engine::general_purpose::STANDARD.encode(raw)
    );
    format!("https://invoice.vn.panasonic.com/inv/ginv?rec={rec}")
}
