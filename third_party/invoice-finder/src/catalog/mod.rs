//! Static directory of Vietnamese e-invoice providers (metadata only).

pub mod data;

pub use data::{provider_by_mst, ProviderInfo, PROVIDER_LIST};

use crate::model::Invoice;

const HARAVAN: ProviderInfo = ProviderInfo {
    stt: "",
    name: "CÔNG TY CỔ PHẦN CÔNG NGHỆ HARAVAN",
    mst: "0312662961",
    home_page: "https://www.haravan.com",
    lookup: "https://e-invoices.haravan.app/Invoice/search",
};

const SUNTORY_PEPSICO: ProviderInfo = ProviderInfo {
    stt: "",
    name: "CÔNG TY TNHH NƯỚC GIẢI KHÁT SUNTORY PEPSICO VIỆT NAM",
    mst: "0300816663",
    home_page: "https://www.suntorypepsico.vn",
    lookup: "https://einvoice78.suntorypepsico.vn/Invoice/Search",
};

/// Port of hddt `getProviderDetail`.
pub fn get_provider_detail(invoice: &Invoice) -> Option<&'static ProviderInfo> {
    let provider = invoice.provider.trim().to_lowercase();
    if provider == "petrolimex" || provider.contains("petrolimex") {
        return provider_by_mst("0100107370");
    }
    if provider == "haravan"
        || provider.contains("haravan")
        || invoice.nbmst.trim() == "0312662961"
        || invoice.nbmst.trim() == "0311428380"
    {
        return Some(&HARAVAN);
    }
    if provider == "suntory pepsico"
        || provider.contains("suntory")
        || provider.contains("pepsico")
        || invoice.nbmst.trim().starts_with("0300816663")
    {
        return Some(&SUNTORY_PEPSICO);
    }

    let nbten = invoice.nbten.to_uppercase();
    let nbcks = invoice.nbcks.to_uppercase();
    let nbmst = invoice.nbmst.trim();
    let exclusive_msts = ["2900428497", "3300338405", "0400332955", "0400332955-003"];
    let is_exclusive = exclusive_msts
        .iter()
        .any(|m| nbmst == *m || nbmst.starts_with(m));
    if !is_exclusive {
        let is_petrolimex = [
            "0300555450",
            "0100107370",
            "4200240380",
            "0700883181",
            "5700101690",
        ]
        .iter()
        .any(|m| nbmst.starts_with(m))
            || nbcks.contains("TẬP ĐOÀN XĂNG DẦU VIỆT NAM")
            || nbcks.contains("PETROLIMEX")
            || nbcks.contains("XĂNG DẦU KHU VỰC")
            || nbten.contains("TẬP ĐOÀN XĂNG DẦU VIỆT NAM")
            || nbten.contains("PETROLIMEX")
            || nbten.contains("XĂNG DẦU KHU VỰC");
        if is_petrolimex {
            return provider_by_mst("0100107370");
        }
    }

    let mut mst = invoice.msttcgp.trim();
    if mst.is_empty() {
        mst = invoice.tvandnkntt.trim();
    }
    if mst.is_empty() {
        return None;
    }
    provider_by_mst(mst).or_else(|| {
        let platform = invoice.tvandnkntt.trim();
        if !platform.is_empty() {
            provider_by_mst(platform)
        } else {
            None
        }
    })
}

pub(crate) fn common_public_portal_url(invoice: &Invoice, provider_name: &str) -> Option<String> {
    let provider = provider_name.to_lowercase();
    let mst = invoice.provider_mst();
    if provider.contains("vingroup") {
        return Some("https://e-invoice-tt78.vingroup.net/HomVinNoLogin/SearchBySalt".to_string());
    }
    if provider.contains("petrolimex") {
        return Some("https://hoadon.petrolimex.com.vn/".to_string());
    }
    if provider.contains("dalathasfarm") || invoice.nbmst.starts_with("5800000167") {
        return Some("https://invoice.dalathasfarm.com".to_string());
    }
    if provider.contains("ministop") || invoice.nbmst.starts_with("0313096162") {
        if mst.starts_with("0100684378") {
            return Some("https://ministop-tt78.vnpt-invoice.com.vn/Portal/Index/".to_string());
        }
        return Some("https://msv-ei.fast.com.vn/?m=000001".to_string());
    }
    if mst.starts_with("0100684378") || provider.contains("vnpt") {
        return Some("https://portal-hst.vnpt-invoice.com.vn".to_string());
    }
    if mst.starts_with("0100109106") || provider.contains("viettel") {
        return Some("https://sinvoice.viettel.vn/tracuuhoadon".to_string());
    }
    if mst.starts_with("0101243150") || provider.contains("meinvoice") || provider.contains("misa")
    {
        return Some("https://www.meinvoice.vn/tra-cuu/".to_string());
    }
    if mst.starts_with("0105987432")
        || provider.contains("easyinvoice")
        || provider.contains("softdreams")
    {
        return Some("https://tracuu.easyinvoice.vn/".to_string());
    }
    if mst.starts_with("0101360697") || provider.contains("bkav") || provider.contains("ehoadon") {
        return Some("https://van.ehoadon.vn/TraCuu".to_string());
    }
    if mst.starts_with("0104128565") || provider.contains("fpt") {
        return Some("https://einvoice.fpt.com.vn/tra-cuu".to_string());
    }
    if mst.starts_with("0102519041") || provider.contains("ihoadon") || provider.contains("efy") {
        return Some("https://ihoadon.vn/kiem-tra/?lang=vn".to_string());
    }
    if mst.starts_with("0101300842")
        || provider.contains("thái sơn")
        || provider.contains("thaison")
    {
        return Some("https://einvoice.vn/tra-cuu".to_string());
    }
    if mst.starts_with("0312662961")
        || provider.contains("haravan")
        || invoice.nbmst.starts_with("0312662961")
        || invoice.nbmst.starts_with("0311428380")
    {
        return Some("https://e-invoices.haravan.app/Invoice/search".to_string());
    }
    if provider.contains("suntory") || invoice.nbmst.starts_with("0300816663") {
        return Some("https://einvoice78.suntorypepsico.vn/Invoice/Search".to_string());
    }
    if mst.starts_with("0106713804") || provider.contains("hilo") {
        return Some("https://evat.hilo.com.vn/Invoice/search".to_string());
    }
    if mst.starts_with("0106026495")
        || provider.contains("m-invoice")
        || provider.contains("minvoice")
    {
        return Some("https://tracuuhoadon.minvoice.com.vn/tra-cuu-hoa-don".to_string());
    }
    if mst.starts_with("0302712571") || provider.contains("matbao") || provider.contains("mắt bão")
    {
        return Some("https://matbao.in/tra-cuu-hoa-don".to_string());
    }
    if mst.starts_with("0302431595")
        || provider.contains("p.a việt nam")
        || provider.contains("hoadon30s")
    {
        return Some("https://tracuu.hoadon30s.vn/".to_string());
    }
    if mst.starts_with("0104614692")
        || provider.contains("qinvoice")
        || provider.contains("idocnet")
    {
        return Some("https://hoadontvan.com/TraCuu".to_string());
    }
    if mst.starts_with("0314743623")
        || mst.starts_with("0400462489")
        || provider.contains("tuần châu")
        || provider.contains("tuanchau")
        || provider.contains("vĩnh hy")
    {
        return Some("https://e-invoicetuanchau.com/Tracuu.aspx".to_string());
    }
    if provider.contains("winmart") || invoice.nbmst.starts_with("0104918404") {
        return Some("https://hoadon.winmart.vn/".to_string());
    }
    None
}
