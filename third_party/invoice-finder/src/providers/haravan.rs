use super::portal_flow::portal_search_keys;
use super::prelude::*;

pub struct HaravanProvider;
impl InvoiceProvider for HaravanProvider {
    fn name(&self) -> &'static str {
        "Haravan"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        is_haravan_invoice(invoice)
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        !portal_search_keys(invoice).is_empty() && !invoice.nbmst.trim().is_empty()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some("https://e-invoices.haravan.app/Invoice/search".to_string()),
            code: portal_search_keys(invoice).into_iter().next(),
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
        Box::pin(super::portal_flow::download_portal_pdf(ctx, invoice, true))
    }
}

pub(super) fn is_haravan_invoice(invoice: &Invoice) -> bool {
    let mst = invoice.provider_mst();
    if mst == "0312662961"
        || invoice.msttcgp.trim() == "0312662961"
        || invoice.tvandnkntt.trim() == "0312662961"
    {
        return true;
    }
    let nbmst = invoice.nbmst.trim();
    if nbmst.starts_with("0312662961") || nbmst.starts_with("0311428380") {
        return true;
    }
    if invoice.provider.to_lowercase().contains("haravan") {
        return true;
    }
    let list = invoice
        .cttkhac
        .iter()
        .chain(invoice.ttkhac.iter())
        .chain(invoice.nbttkhac.iter());
    let mut has_extra01 = false;
    let mut has_extra02 = false;
    for field in list {
        let key = field.ttruong.trim().to_lowercase();
        if key == "extra01" && !field.dlieu.trim().is_empty() {
            has_extra01 = true;
        }
        if key == "extra02" && field.dlieu.trim().starts_with('#') {
            has_extra02 = true;
        }
    }
    if has_extra01 && has_extra02 {
        return true;
    }
    if let Some(xml) = &invoice.xml {
        let lower = xml.to_lowercase();
        if lower.contains("<ttruong>extra01</ttruong>")
            && lower.contains("extra02")
            && lower.contains(">#")
        {
            return true;
        }
    }
    false
}
