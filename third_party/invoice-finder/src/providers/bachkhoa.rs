use super::prelude::*;

async fn download_bachkhoa(ctx: &DownloadContext, invoice: &Invoice) -> Result<Vec<u8>> {
    let base = "https://hdbk.pmbk.vn";
    let nbmst = invoice.nbmst.trim();
    let khhdon = invoice.khhdon.trim();
    let shdon = invoice.shdon.trim();
    if nbmst.is_empty() || khhdon.is_empty() || shdon.is_empty() {
        return Err(Error::MissingField("nbmst/khhdon/shdon for BachKhoa"));
    }
    let mut ky_hieu_hoa_don = khhdon.to_string();
    let mut ky_hieu_mau = 1i32;
    let khmshdon = invoice.khmshdon.trim();
    let first_is_form = khhdon
        .chars()
        .next()
        .is_some_and(|c| ('1'..='6').contains(&c));
    if !khmshdon.is_empty() {
        ky_hieu_mau = khmshdon.parse::<i32>().unwrap_or(1);
        if first_is_form {
            ky_hieu_hoa_don = khhdon.chars().skip(1).collect();
        }
    } else if first_is_form {
        ky_hieu_mau = khhdon
            .chars()
            .next()
            .and_then(|c| c.to_digit(10))
            .unwrap_or(1) as i32;
        ky_hieu_hoa_don = khhdon.chars().skip(1).collect();
    }
    let so_hoa_don: i64 = shdon.parse().unwrap_or(0);
    let payload = json!({
        "kyHieuMauSoHoaDon": ky_hieu_mau,
        "kyHieuHoaDon": ky_hieu_hoa_don,
        "soHoaDon": so_hoa_don,
        "maSoThue": nbmst,
    });
    let resp = ctx
        .client
        .post(format!("{base}/api/HoaDonDienTu/TraCuuBySoHoaDon"))
        .header(USER_AGENT, UA_CHROME)
        .header(ACCEPT, "application/json, text/plain, */*")
        .header(CONTENT_TYPE, "application/json")
        .header(ORIGIN, base)
        .header(REFERER, format!("{base}/tra-cuu-hoa-don"))
        .json(&payload)
        .send()
        .await?;
    let bytes = ctx.response_bytes(resp, "BachKhoa lookup").await?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|e| Error::UnexpectedResponse(format!("BachKhoa invalid JSON: {e}")))?;
    let invoice_id = value
        .get("data")
        .and_then(|d| d.get("hoaDonDienTuId"))
        .and_then(json_id_string);
    let mut raw_path = value
        .get("path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if invoice_id.is_none() && raw_path.is_empty() {
        return Err(Error::Provider("BachKhoa: invoice not found".into()));
    }
    if let Some(id) = invoice_id {
        let detail = ctx
            .get_bytes(
                &format!("{base}/api/HoaDonDienTu/GetById_TraCuu/{id}"),
                Some(&format!("{base}/tra-cuu-hoa-don")),
                Some("application/json, text/plain, */*"),
            )
            .await?;
        let detail_value: Value = serde_json::from_slice(&detail)
            .map_err(|e| Error::UnexpectedResponse(format!("BachKhoa detail invalid JSON: {e}")))?;
        let resp = ctx
            .client
            .post(format!("{base}/api/HoaDonDienTu/TaiHoaDon_TraCuu"))
            .header(USER_AGENT, UA_CHROME)
            .header(ACCEPT, "application/json, text/plain, */*")
            .header(CONTENT_TYPE, "application/json")
            .header(ORIGIN, base)
            .header(REFERER, format!("{base}/tra-cuu-hoa-don"))
            .json(&detail_value)
            .send()
            .await?;
        if resp.status().is_success() {
            let body = resp.bytes().await?.to_vec();
            if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                if let Some(path) = v.get("filePDF").and_then(|v| v.as_str()) {
                    raw_path = path.to_string();
                }
            }
        }
    }
    if raw_path.is_empty() {
        return Err(Error::Provider(
            "BachKhoa: invoice PDF path not found".into(),
        ));
    }
    let pdf_path = raw_path
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_string();
    let pdf_url = format!("{base}/{pdf_path}");
    let bytes = ctx
        .get_bytes(
            &pdf_url,
            Some(&format!("{base}/tra-cuu-hoa-don")),
            Some("application/pdf, */*"),
        )
        .await?;
    ensure_pdf(bytes, "BachKhoa")
}

pub struct BachKhoaProvider;
impl InvoiceProvider for BachKhoaProvider {
    fn name(&self) -> &'static str {
        "Bach Khoa"
    }
    fn detect(&self, invoice: &Invoice) -> bool {
        let mst = if invoice.msttcgp.trim().is_empty() {
            invoice.tvandnkntt.trim()
        } else {
            invoice.msttcgp.trim()
        };
        ["0200784873", "0202029650"]
            .iter()
            .any(|m| mst.starts_with(m) || invoice.tvandnkntt.trim().starts_with(m))
    }
    fn lookup_info(&self, _invoice: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo::new().with_url("https://hdbk.pmbk.vn/tra-cuu-hoa-don")
    }
    fn download<'a>(
        &'a self,
        ctx: &'a DownloadContext,
        invoice: &'a Invoice,
        _jwt: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<u8>>> {
        Box::pin(download_bachkhoa(ctx, invoice))
    }
}
