use super::prelude::*;

async fn download_vn_invoice(
    ctx: &DownloadContext,
    invoice: &Invoice,
    jwt: Option<&str>,
) -> Result<Vec<u8>> {
    let xml = ctx.xml_text(invoice, jwt).await?;
    let transaction_id = extract_ma_bao_mat(&xml)
        .ok_or_else(|| Error::Provider("vn-invoice: 'Mã bảo mật' not found in XML".into()))?;
    let id_raw = regex_first(r#"(?is)<DLHDon[^>]+\bId=["']([^"']+)["']"#, &xml)
        .ok_or_else(|| Error::Provider("vn-invoice: DLHDon Id not found in XML".into()))?;
    let id_clean = if id_raw.to_lowercase().starts_with("id-") {
        &id_raw[3..]
    } else {
        id_raw.as_str()
    };
    let id: i64 = id_clean
        .parse()
        .map_err(|_| Error::Provider(format!("vn-invoice: invalid DLHDon Id {id_raw}")))?;
    let shdon = regex_first(r#"(?is)<SHDon>([^<]+)</SHDon>"#, &xml)
        .ok_or_else(|| Error::Provider("vn-invoice: SHDon not found in XML".into()))?;
    let invoice_no = format!("{:0>8}", shdon.trim());
    let serial_no = regex_first(r#"(?is)<KHHDon>([^<]+)</KHHDon>"#, &xml)
        .ok_or_else(|| Error::Provider("vn-invoice: KHHDon not found in XML".into()))?;
    let payload = json!({
        "templateNo": 1,
        "serialNo": serial_no.trim(),
        "invoiceNo": invoice_no,
        "id": id,
        "vnisType": 1,
        "sellerTaxCode": invoice.nbmst.trim(),
        "transactionId": transaction_id,
    });
    let resp = ctx.client
        .post("https://gateway.v50.vninvoice.vn/api/portal/PortalApiService/download/public/unofficial")
        .header(USER_AGENT, UA_CHROME)
        .header(ACCEPT, "application/json, text/plain, */*")
        .header(CONTENT_TYPE, "application/json")
        .header(ORIGIN, "https://tracuu.v50.vninvoice.vn")
        .header(REFERER, "https://tracuu.v50.vninvoice.vn/")
        .json(&payload)
        .send()
        .await?;
    let bytes = ctx.response_bytes(resp, "vn-invoice download").await?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|e| Error::UnexpectedResponse(format!("vn-invoice invalid JSON: {e}")))?;
    let file_b64 = value
        .get("fileBytes")
        .and_then(|v| v.as_str())
        .ok_or_else(|| Error::Provider("vn-invoice: fileBytes not found in response".into()))?;
    let pdf = base64::engine::general_purpose::STANDARD
        .decode(file_b64)
        .map_err(|e| Error::Provider(format!("vn-invoice: invalid base64 fileBytes: {e}")))?;
    ensure_pdf(pdf, "vn-invoice")
}

pub struct VinInvoiceProvider;
impl InvoiceProvider for VinInvoiceProvider {
    fn name(&self) -> &'static str {
        "vn-invoice"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        invoice.msttcgp.trim() == "0101352495" || invoice.tvandnkntt.trim() == "0101352495"
    }
    fn lookup_info(&self, _invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo::new().with_url("https://tracuu.v50.vninvoice.vn/")
    }
    fn download<'a>(
        &'a self,
        ctx: &'a DownloadContext,
        invoice: &'a Invoice,
        jwt: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<u8>>> {
        Box::pin(download_vn_invoice(ctx, invoice, jwt))
    }
}

fn extract_ma_bao_mat(xml: &str) -> Option<String> {
    let re = regex::Regex::new(r"(?is)<TTin>(.*?)</TTin>").ok()?;
    let dl_re = regex::Regex::new(r"(?is)<DLieu>(.*?)</DLieu>").ok()?;
    for cap in re.captures_iter(xml) {
        let block = &cap[1];
        if block.to_lowercase().contains("mã bảo mật") {
            if let Some(dl) = dl_re.captures(block) {
                let value = dl[1].trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    regex_first(
        r"(?is)<TTruong>\s*Mã bảo mật\s*</TTruong>[\s\S]*?<DLieu>([^<]+)</DLieu>",
        xml,
    )
}
