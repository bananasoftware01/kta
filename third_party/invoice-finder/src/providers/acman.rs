use super::prelude::*;

async fn download_acman(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let code = find_extra(invoice, "matracuu")
        .or_else(|| lookup_code(invoice))
        .ok_or_else(|| Error::MissingLookupCode("ACMAN".into()))?;
    let url = "https://hoadondientu.acman.vn/tra-cuu/hoa-don.html";
    let page = ctx
        .get_bytes(
            url,
            None,
            Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        )
        .await?;
    let page_html = String::from_utf8_lossy(&page);
    let view_state = hidden_input(&page_html, "__VIEWSTATE")
        .ok_or_else(|| Error::Provider("ACMAN: __VIEWSTATE not found".into()))?;
    let view_state_gen = hidden_input(&page_html, "__VIEWSTATEGENERATOR").unwrap_or_default();
    let event_validation = hidden_input(&page_html, "__EVENTVALIDATION").unwrap_or_default();
    let resp = ctx
        .client
        .post(url)
        .header(USER_AGENT, UA_CHROME)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(ORIGIN, "https://hoadondientu.acman.vn")
        .header(REFERER, url)
        .form(&[
            ("__EVENTTARGET", "ctl00$PageContent$btnTraCuu"),
            ("__EVENTARGUMENT", ""),
            ("__VIEWSTATE", view_state.as_str()),
            ("__VIEWSTATEGENERATOR", view_state_gen.as_str()),
            ("__EVENTVALIDATION", event_validation.as_str()),
            ("ctl00$PageContent$txtMaDonViPhatHanh", invoice.nbmst.trim()),
            ("ctl00$PageContent$txtMaTraCuuHoaDon", code.as_str()),
        ])
        .send()
        .await?;
    let search_bytes = ctx.response_bytes(resp, "ACMAN search").await?;
    let search_html = String::from_utf8_lossy(&search_bytes);
    if search_html.contains("Không tìm thấy")
        || search_html.to_lowercase().contains("không có kết quả")
    {
        return Err(Error::Provider("ACMAN: invoice not found".into()));
    }
    let new_view_state = hidden_input(&search_html, "__VIEWSTATE")
        .ok_or_else(|| Error::Provider("ACMAN: __VIEWSTATE not found after search".into()))?;
    let new_view_state_gen = hidden_input(&search_html, "__VIEWSTATEGENERATOR").unwrap_or_default();
    let new_event_validation = hidden_input(&search_html, "__EVENTVALIDATION").unwrap_or_default();
    let resp = ctx
        .client
        .post(url)
        .header(USER_AGENT, UA_CHROME)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(ORIGIN, "https://hoadondientu.acman.vn")
        .header(REFERER, url)
        .form(&[
            (
                "__EVENTTARGET",
                "ctl00$PageContent$rptDanhSachHoaDon$ctl00$btnDownloadPDF",
            ),
            ("__EVENTARGUMENT", ""),
            ("__VIEWSTATE", new_view_state.as_str()),
            ("__VIEWSTATEGENERATOR", new_view_state_gen.as_str()),
            ("__EVENTVALIDATION", new_event_validation.as_str()),
            ("ctl00$PageContent$txtMaDonViPhatHanh", invoice.nbmst.trim()),
            ("ctl00$PageContent$txtMaTraCuuHoaDon", code.as_str()),
        ])
        .send()
        .await?;
    let bytes = ctx.response_bytes(resp, "ACMAN download").await?;
    ensure_pdf(bytes, "ACMAN")
}

pub struct AcmanProvider;
impl InvoiceProvider for AcmanProvider {
    fn name(&self) -> &'static str {
        "ACMAN"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0104908371" || invoice.tvandnkntt.trim() == "0104908371"
    }
    fn can_download(&self, invoice: &Invoice) -> bool {
        find_extra(invoice, "matracuu").is_some() || lookup_code(invoice).is_some()
    }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo {
            url: Some("https://hoadondientu.acman.vn/tra-cuu/hoa-don.html".to_string()),
            code: find_extra(invoice, "matracuu"),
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
        Box::pin(download_acman(ctx, invoice))
    }
}
