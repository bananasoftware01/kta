use super::haravan::is_haravan_invoice;
use super::portal_flow::portal_search_keys;
use super::prelude::*;

pub struct HiloProvider;
impl InvoiceProvider for HiloProvider {
    fn name(&self) -> &'static str {
        "Hilo (eInvoice)"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        is_hilo_invoice(invoice)
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        !portal_search_keys(invoice).is_empty() && !invoice.nbmst.trim().is_empty()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some("https://tracuuhddt78.hilo.com.vn/Invoice/search".to_string()),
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
        Box::pin(super::portal_flow::download_portal_pdf(ctx, invoice, false))
    }
}

fn is_hilo_invoice(invoice: &Invoice) -> bool {
    let mst = invoice.provider_mst();
    let msttcgp = invoice.msttcgp.trim();
    if msttcgp == "0106858609"
        || msttcgp == "0107500414"
        || msttcgp == "0312662961"
        || is_haravan_invoice(invoice)
    {
        return false;
    }
    mst == "0106713804"
        || invoice.tvandnkntt.trim() == "0106713804"
        || invoice
            .tentvandnkntt
            .trim()
            .eq_ignore_ascii_case("tvan_hilo")
        || invoice.nbmst.trim().starts_with("0314790969")
}
