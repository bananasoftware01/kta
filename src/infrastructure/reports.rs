//! Tax report generation ported from the old hddt project: 01/GTGT Excel/XML,
//! 01/CNKD Excel/XML, PL142 and the 01-2/BK-HĐKD goods appendix.

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read, Write};

use chrono::Datelike as _;
use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Workbook, XlsxError};
use zip::write::SimpleFileOptions;

use crate::application::{
    GeneratedReportFile, ReportExport, ReportField, ReportPreview, RepositoryError,
    RepositoryResult,
};
use crate::domain::{
    Company, CnkdData, DateRange, GtgtData, Invoice, InvoiceDetail, ReportTemplate, cnkd_data,
    gtgt_data,
};

const GTGT_TEMPLATE: &[u8] = include_bytes!("../../assets/01_GTGT_TT89_2026.xlsx");

pub struct TaxReportExporter;

impl ReportExport for TaxReportExporter {
    fn preview(
        &self,
        company: &Company,
        range: DateRange,
        template: ReportTemplate,
        purchase: &[(Invoice, Option<InvoiceDetail>)],
        sold: &[(Invoice, Option<InvoiceDetail>)],
        edits: &HashMap<String, String>,
    ) -> RepositoryResult<ReportPreview> {
        preview(company, range, template, purchase, sold, edits)
            .map_err(|error| RepositoryError(format!("Không tạo được báo cáo: {error}")))
    }

    fn generate(
        &self,
        company: &Company,
        range: DateRange,
        template: ReportTemplate,
        purchase: &[(Invoice, Option<InvoiceDetail>)],
        sold: &[(Invoice, Option<InvoiceDetail>)],
        edits: &HashMap<String, String>,
    ) -> RepositoryResult<Vec<GeneratedReportFile>> {
        generate(company, range, template, purchase, sold, edits)
            .map_err(|error| RepositoryError(format!("Không tạo được báo cáo: {error}")))
    }
}

fn edit_text(edits: &HashMap<String, String>, key: &str, fallback: &str) -> String {
    edits
        .get(key)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

fn edit_i64_opt(edits: &HashMap<String, String>, key: &str) -> Option<i64> {
    let raw = edits.get(key)?.trim().replace(['.', ',', ' '], "");
    if raw.is_empty() {
        return None;
    }
    raw.parse().ok()
}

fn edit_i64(edits: &HashMap<String, String>, key: &str, fallback: i64) -> i64 {
    edit_i64_opt(edits, key).unwrap_or(fallback)
}

fn gtgt_with_edits(base: &GtgtData, edits: &HashMap<String, String>) -> GtgtData {
    let mut data = base.clone();
    data.ct22 = edit_i64(edits, "ct22", data.ct22);
    data.ct37 = edit_i64(edits, "ct37", data.ct37);
    data.ct38 = edit_i64(edits, "ct38", data.ct38);
    data.ct39a = edit_i64(edits, "ct39a", data.ct39a);
    data.ct40b = edit_i64(edits, "ct40b", data.ct40b);
    data.ct42 = edit_i64(edits, "ct42", data.ct42);
    data.ct36 = data.ct35 - data.ct25;
    let before = data.ct36 - data.ct22 + data.ct37 - data.ct38 - data.ct39a;
    data.ct40a = before.max(0);
    data.ct40 = (data.ct40a - data.ct40b).max(0);
    data.ct41 = (-before).max(0);
    data.ct43 = (data.ct41 - data.ct42).max(0);
    data
}

fn cnkd_with_edits(base: &CnkdData, edits: &HashMap<String, String>) -> CnkdData {
    let mut data = base.clone();
    for (index, group) in data.groups.iter_mut().enumerate() {
        let key = format!("group{}_revenue", index + 1);
        if let Some(revenue) = edit_i64_opt(edits, &key) {
            group.revenue_vat = revenue;
            group.revenue_pit = revenue;
            group.vat = (revenue as f64 * group.vat_rate).round() as i64;
            group.pit = (revenue as f64 * group.pit_rate).round() as i64;
        }
    }
    data.total_revenue = data.groups.iter().map(|group| group.revenue_vat).sum();
    data.total_vat = data.groups.iter().map(|group| group.vat).sum();
    data.total_pit = data.groups.iter().map(|group| group.pit).sum();
    data
}

fn preview(
    company: &Company,
    range: DateRange,
    template: ReportTemplate,
    purchase: &[(Invoice, Option<InvoiceDetail>)],
    sold: &[(Invoice, Option<InvoiceDetail>)],
    edits: &HashMap<String, String>,
) -> RepositoryResult<ReportPreview> {
    let (default_name, default_address) = company_identity(company, purchase, sold);
    let default_mst = company_tax_code(company);
    let name = edit_text(edits, "company_name", &default_name);
    let address = edit_text(edits, "address", &default_address);
    let mst = edit_text(edits, "tax_code", &default_mst);
    let field = |key: &str, label: &str, hint: &str, value: String| ReportField {
        key: key.to_string(),
        label: label.to_string(),
        value,
        hint: hint.to_string(),
    };
    let money = |value: i64| {
        let negative = value < 0;
        let digits = value.unsigned_abs().to_string();
        let mut out = String::new();
        for (index, ch) in digits.chars().rev().enumerate() {
            if index > 0 && index % 3 == 0 {
                out.push('.');
            }
            out.push(ch);
        }
        let mut out: String = out.chars().rev().collect();
        if negative {
            out.insert(0, '-');
        }
        out
    };
    Ok(match template {
        ReportTemplate::ToKhai01Gtgt => {
            let data = gtgt_with_edits(&gtgt_data(purchase, sold), edits);
            let summary = vec![
                ("Kỳ tính thuế".into(), ky_label(range)),
                ("Mã số thuế".into(), mst.clone()),
                ("Tên người nộp thuế".into(), name.clone()),
                ("Địa chỉ".into(), address.clone()),
                (
                    "[21] Không phát sinh mua, bán".into(),
                    if data.ct21 == 1 { "X" } else { "" }.into(),
                ),
                (
                    "[22] Thuế GTGT còn được khấu trừ kỳ trước".into(),
                    money(data.ct22),
                ),
                ("[23] Giá trị HHDV mua vào".into(), money(data.ct23)),
                ("[24] Thuế GTGT mua vào".into(), money(data.ct24)),
                (
                    "[25] Thuế GTGT mua vào được khấu trừ".into(),
                    money(data.ct25),
                ),
                ("[26] HHDV bán ra không chịu thuế".into(), money(data.ct26)),
                ("[27] HHDV bán ra chịu thuế".into(), money(data.ct27)),
                ("[28] Thuế GTGT bán ra".into(), money(data.ct28)),
                ("[29] HHDV bán ra 0%".into(), money(data.ct29)),
                ("[30] HHDV bán ra 5%".into(), money(data.ct30)),
                ("[31] Thuế GTGT bán ra 5%".into(), money(data.ct31)),
                ("[32] HHDV bán ra 10% / 8%".into(), money(data.ct32)),
                ("[33] Thuế GTGT bán ra 10% / 8%".into(), money(data.ct33)),
                ("[34] Tổng doanh thu HHDV bán ra".into(), money(data.ct34)),
                ("[35] Tổng thuế GTGT bán ra".into(), money(data.ct35)),
                ("[36] Thuế GTGT phát sinh trong kỳ".into(), money(data.ct36)),
                ("[37] Điều chỉnh giảm".into(), money(data.ct37)),
                ("[38] Điều chỉnh tăng".into(), money(data.ct38)),
                (
                    "[39a] Thuế GTGT nhận bàn giao được khấu trừ".into(),
                    money(data.ct39a),
                ),
                (
                    "[40a] Thuế GTGT phải nộp SXKD trong kỳ".into(),
                    money(data.ct40a),
                ),
                ("[40b] Thuế GTGT mua vào dự án được bù trừ".into(), money(data.ct40b)),
                ("[40] Thuế GTGT phải nộp trong kỳ".into(), money(data.ct40)),
                ("[41] Thuế GTGT chưa khấu trừ hết kỳ này".into(), money(data.ct41)),
                ("[42] Thuế GTGT đề nghị hoàn".into(), money(data.ct42)),
                ("[43] Thuế GTGT còn được khấu trừ chuyển kỳ sau".into(), money(data.ct43)),
            ];
            let fields = vec![
                field("tax_code", "Mã số thuế", "In trên tờ khai", mst.clone()),
                field("company_name", "Tên người nộp thuế", "In trên tờ khai", name.clone()),
                field("address", "Địa chỉ", "In trên tờ khai", address.clone()),
                field(
                    "ct22",
                    "[22] Thuế GTGT còn được khấu trừ kỳ trước",
                    "Lấy từ chỉ tiêu [43] của tờ khai kỳ trước chuyển sang",
                    data.ct22.to_string(),
                ),
                field(
                    "ct37",
                    "[37] Điều chỉnh giảm thuế GTGT kỳ trước",
                    "Chỉ điền khi có điều chỉnh giảm",
                    data.ct37.to_string(),
                ),
                field(
                    "ct38",
                    "[38] Điều chỉnh tăng thuế GTGT kỳ trước",
                    "Chỉ điền khi có điều chỉnh tăng",
                    data.ct38.to_string(),
                ),
                field(
                    "ct39a",
                    "[39a] Thuế GTGT nhận bàn giao được khấu trừ",
                    "Chỉ điền khi có bàn giao dự án đầu tư",
                    data.ct39a.to_string(),
                ),
                field(
                    "ct40b",
                    "[40b] Thuế GTGT của dự án đầu tư được bù trừ",
                    "Chỉ điền khi có dự án đầu tư đang triển khai",
                    data.ct40b.to_string(),
                ),
                field(
                    "ct42",
                    "[42] Thuế GTGT đề nghị hoàn",
                    "Chỉ điền khi đề nghị hoàn thuế",
                    data.ct42.to_string(),
                ),
            ];
            let mut warnings = Vec::new();
            if purchase.is_empty() && sold.is_empty() {
                warnings.push(
                    "Chưa có hóa đơn mua vào hoặc bán ra trong kỳ này. Tờ khai sẽ ghi không phát sinh [21]."
                        .into(),
                );
            } else {
                if purchase.is_empty() {
                    warnings.push("Chưa có hóa đơn mua vào trong kỳ này.".into());
                }
                if sold.is_empty() {
                    warnings.push("Chưa có hóa đơn bán ra trong kỳ này.".into());
                }
            }
            if name.trim().is_empty() {
                warnings.push("Chưa có tên người nộp thuế — hãy nhập trong phần chỉnh sửa.".into());
            }
            if mst.trim().is_empty() {
                warnings.push("Chưa có mã số thuế — hãy nhập trong phần chỉnh sửa.".into());
            }
            ReportPreview {
                summary,
                fields,
                warnings,
                xml: Some(gtgt_xml(&data, range, &mst, &name, &address)),
            }
        }
        ReportTemplate::ToKhai01Cnkd => {
            let data = cnkd_with_edits(&cnkd_data(sold), edits);
            let mut summary = Vec::new();
            for (index, group) in data.groups.iter().enumerate() {
                summary.push((
                    format!("{}. {}", index + 1, group.name),
                    format!(
                        "Doanh thu {} · GTGT {} ({:.0}%) · TNCN {} ({:.0}%)",
                        money(group.revenue_vat),
                        money(group.vat),
                        group.vat_rate * 100.0,
                        money(group.pit),
                        group.pit_rate * 100.0
                    ),
                ));
            }
            summary.push(("Tổng doanh thu".into(), money(data.total_revenue)));
            summary.push(("Tổng thuế GTGT".into(), money(data.total_vat)));
            summary.push(("Tổng thuế TNCN".into(), money(data.total_pit)));
            let fields = vec![
                field("tax_code", "Mã số thuế", "In trên tờ khai", mst.clone()),
                field("company_name", "Tên người nộp thuế", "In trên tờ khai", name.clone()),
                field(
                    "group1_revenue",
                    "Doanh thu nhóm 1: Phân phối, cung cấp hàng hóa",
                    "Doanh thu tính thuế GTGT và TNCN của nhóm 1",
                    data.groups[0].revenue_vat.to_string(),
                ),
                field(
                    "group2_revenue",
                    "Doanh thu nhóm 2: Dịch vụ, xây dựng không bao thầu NVL",
                    "Doanh thu tính thuế GTGT và TNCN của nhóm 2",
                    data.groups[1].revenue_vat.to_string(),
                ),
                field(
                    "group3_revenue",
                    "Doanh thu nhóm 3: Sản xuất, vận tải, xây dựng có bao thầu NVL",
                    "Doanh thu tính thuế GTGT và TNCN của nhóm 3",
                    data.groups[2].revenue_vat.to_string(),
                ),
                field(
                    "group4_revenue",
                    "Doanh thu nhóm 4: Hoạt động kinh doanh khác",
                    "Doanh thu tính thuế GTGT và TNCN của nhóm 4",
                    data.groups[3].revenue_vat.to_string(),
                ),
            ];
            let mut warnings = Vec::new();
            if sold.is_empty() {
                warnings.push("Chưa có hóa đơn bán ra trong kỳ này.".into());
            }
            if name.trim().is_empty() {
                warnings.push("Chưa có tên người nộp thuế — hãy nhập trong phần chỉnh sửa.".into());
            }
            if mst.trim().is_empty() {
                warnings.push("Chưa có mã số thuế — hãy nhập trong phần chỉnh sửa.".into());
            }
            ReportPreview {
                summary,
                fields,
                warnings,
                xml: Some(cnkd_xml(&data, range, &mst, &name)),
            }
        }
        ReportTemplate::PhuLuc142 => {
            let (buy, sell) = pl142_items(purchase, sold);
            let buy_amount: f64 = buy.iter().map(|item| item.amount).sum();
            let buy_tax: f64 = buy.iter().map(|item| item.tax).sum();
            let sell_amount: f64 = sell.iter().map(|item| item.amount).sum();
            let warnings = if buy.is_empty() && sell.is_empty() {
                vec!["Không có hàng hóa, dịch vụ thuế suất dưới 10% trong kỳ này.".into()]
            } else {
                Vec::new()
            };
            ReportPreview {
                summary: vec![
                    ("Hàng hóa mua vào thuế suất dưới 10%".into(), format!("{} dòng", buy.len())),
                    ("Giá trị mua vào chưa thuế".into(), money(buy_amount.round() as i64)),
                    ("Thuế GTGT mua vào được khấu trừ".into(), money(buy_tax.round() as i64)),
                    ("Hàng hóa bán ra thuế suất dưới 10%".into(), format!("{} dòng", sell.len())),
                    ("Giá trị bán ra chưa thuế".into(), money(sell_amount.round() as i64)),
                ],
                fields: Vec::new(),
                warnings,
                xml: None,
            }
        }
        ReportTemplate::BangKeHdkd => {
            let products = bang_ke_products(purchase, sold);
            let purchase_amount: f64 = products.iter().map(|p| p.3).sum();
            let sold_amount: f64 = products.iter().map(|p| p.5).sum();
            let warnings = if products.is_empty() {
                vec!["Không có hàng hóa, dịch vụ nào trong kỳ này.".into()]
            } else {
                Vec::new()
            };
            ReportPreview {
                summary: vec![
                    ("Số nhóm hàng hóa, dịch vụ".into(), products.len().to_string()),
                    ("Tổng giá trị nhập trong kỳ".into(), money(purchase_amount.round() as i64)),
                    ("Tổng giá trị xuất trong kỳ".into(), money(sold_amount.round() as i64)),
                ],
                fields: Vec::new(),
                warnings,
                xml: None,
            }
        }
    })
}

pub fn generate(
    company: &Company,
    range: DateRange,
    template: ReportTemplate,
    purchase: &[(Invoice, Option<InvoiceDetail>)],
    sold: &[(Invoice, Option<InvoiceDetail>)],
    edits: &HashMap<String, String>,
) -> RepositoryResult<Vec<GeneratedReportFile>> {
    let from = range.from.format("%d-%m-%Y");
    let to = range.to.format("%d-%m-%Y");
    let (default_name, default_address) = company_identity(company, purchase, sold);
    let default_mst = company_tax_code(company);
    let name = edit_text(edits, "company_name", &default_name);
    let address = edit_text(edits, "address", &default_address);
    let mst = edit_text(edits, "tax_code", &default_mst);
    let files = match template {
        ReportTemplate::ToKhai01Gtgt => {
            let data = gtgt_with_edits(&gtgt_data(purchase, sold), edits);
            vec![
                GeneratedReportFile {
                    name: format!("ToKhai_01-GTGT_CongTy_{from}_{to}.xlsx"),
                    bytes: gtgt_workbook(range, &data, &name, &mst)?,
                },
                GeneratedReportFile {
                    name: format!("ToKhai_01-GTGT_CongTy_{from}_{to}.xml"),
                    bytes: gtgt_xml(&data, range, &mst, &name, &address).into_bytes(),
                },
            ]
        }
        ReportTemplate::PhuLuc142 => vec![GeneratedReportFile {
            name: format!("PL142_GiamThue_{from}_{to}.xlsx"),
            bytes: pl142_workbook(purchase, sold)?,
        }],
        ReportTemplate::BangKeHdkd => vec![GeneratedReportFile {
            name: format!("BangKeHDKD_{from}_{to}.xlsx"),
            bytes: bang_ke_workbook(purchase, sold, range)?,
        }],
        ReportTemplate::ToKhai01Cnkd => {
            let data = cnkd_with_edits(&cnkd_data(sold), edits);
            vec![
                GeneratedReportFile {
                    name: format!("ToKhai_01-CNKD_HKD_{from}_{to}.xlsx"),
                    bytes: cnkd_workbook(range, &data, &name, &mst)?,
                },
                GeneratedReportFile {
                    name: format!("ToKhai_01-CNKD_HKD_{from}_{to}.xml"),
                    bytes: cnkd_xml(&data, range, &mst, &name).into_bytes(),
                },
            ]
        }
    };
    Ok(files)
}

fn excel<E: std::fmt::Display>(result: Result<Vec<u8>, E>) -> RepositoryResult<Vec<u8>> {
    result.map_err(|error| RepositoryError(format!("Không tạo được tệp Excel: {error}")))
}

fn company_tax_code(company: &Company) -> String {
    let raw = if !company.settings.tax_code.trim().is_empty() {
        company.settings.tax_code.trim()
    } else {
        company.settings.invoices.account.username.trim()
    };
    let raw = raw.trim_end_matches("-ql").trim_end_matches("-QL");
    if let Some((head, rest)) = raw.split_once('-')
        && head.len() == 10
        && head.chars().all(|c| c.is_ascii_digit())
    {
        if rest.len() == 3 && rest.chars().all(|c| c.is_ascii_digit()) {
            return raw.to_string();
        }
        if rest.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
            return head.to_string();
        }
    }
    raw.to_string()
}

fn company_identity(
    company: &Company,
    purchase: &[(Invoice, Option<InvoiceDetail>)],
    sold: &[(Invoice, Option<InvoiceDetail>)],
) -> (String, String) {
    for (_, detail) in sold {
        if let Some(detail) = detail {
            if !detail.seller.name.trim().is_empty() {
                return (
                    detail.seller.name.trim().to_string(),
                    detail.seller.address.trim().to_string(),
                );
            }
        }
    }
    for (_, detail) in purchase {
        if let Some(detail) = detail {
            if !detail.buyer.name.trim().is_empty() {
                return (
                    detail.buyer.name.trim().to_string(),
                    detail.buyer.address.trim().to_string(),
                );
            }
        }
    }
    (company.name.clone(), String::new())
}

fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn is_year(range: DateRange) -> bool {
    range.from.month() == 1
        && range.from.day() == 1
        && range.to.month() == 12
        && range.to.day() >= 28
        && range.from.year() == range.to.year()
}

fn quarter(range: DateRange) -> Option<(u32, i32)> {
    if is_year(range) || range.from.year() != range.to.year() {
        return None;
    }
    if range.from.month() % 3 == 1
        && range.to.month() == range.from.month() + 2
        && range.to.day() >= 28
    {
        Some(((range.from.month() - 1) / 3 + 1, range.from.year()))
    } else {
        None
    }
}

fn ky_label(range: DateRange) -> String {
    if is_year(range) {
        format!("Năm {}", range.from.year())
    } else if let Some((quarter, year)) = quarter(range) {
        format!("Quý {quarter} năm {year}")
    } else {
        format!("Tháng {} năm {}", range.from.month(), range.from.year())
    }
}

fn gtgt_xml(
    data: &GtgtData,
    range: DateRange,
    mst: &str,
    company_name: &str,
    address: &str,
) -> String {
    let (kieu, ky, tu_thang, den_thang) = if is_year(range) {
        (
            "Y",
            range.from.year().to_string(),
            range.from.format("%m/%Y").to_string(),
            range.to.format("%m/%Y").to_string(),
        )
    } else if let Some((quarter, year)) = quarter(range) {
        ("Q", format!("{quarter}/{year}"), String::new(), String::new())
    } else {
        (
            "M",
            range.from.format("%m/%Y").to_string(),
            range.from.format("%m/%Y").to_string(),
            range.to.format("%m/%Y").to_string(),
        )
    };
    let today = chrono::Local::now().date_naive().format("%Y-%m-%d");
    let from = range.from.format("%d/%m/%Y");
    let to = range.to.format("%d/%m/%Y");
    let mst = escape_xml(mst);
    let company_name = escape_xml(company_name);
    let address = escape_xml(address);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<HSoThueDTu xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns="http://kekhaithue.gdt.gov.vn/TKhaiThue">
  <HSoKhaiThue Id="ID-NODETOSIGN">
    <TTinChung>
      <TTinDVu>
        <maDVu>TTGQ TTHC</maDVu>
        <tenDVu>TTGQ TTHC</tenDVu>
        <pbanDVu>1.0.0</pbanDVu>
        <ttinNhaCCapDVu>TTGQ TTHC</ttinNhaCCapDVu>
      </TTinDVu>
      <TTinTKhaiThue>
        <TKhaiThue>
          <maTKhai>2032</maTKhai>
          <tenTKhai>TỜ KHAI THUẾ GIÁ TRỊ GIA TĂNG (Mẫu số 01/GTGT)</tenTKhai>
          <moTaBMau>(Kèm theo Thông tư số 89/2026/TT-BTC ngày 30 tháng 6 năm 2026 của Bộ trưởng Bộ Tài chính)</moTaBMau>
          <pbanTKhaiXML>3.0.9</pbanTKhaiXML>
          <loaiTKhai>C</loaiTKhai>
          <soLan>0</soLan>
          <KyKKhaiThue>
            <kieuKy>{kieu}</kieuKy>
            <kyKKhai>{ky}</kyKKhai>
            <kyKKhaiTuNgay>{from}</kyKKhaiTuNgay>
            <kyKKhaiDenNgay>{to}</kyKKhaiDenNgay>
            <kyKKhaiTuThang>{tu_thang}</kyKKhaiTuThang>
            <kyKKhaiDenThang>{den_thang}</kyKKhaiDenThang>
          </KyKKhaiThue>
          <maCQTNoiNop />
          <tenCQTNoiNop />
          <ngayLapTKhai>{today}</ngayLapTKhai>
          <GiaHan>
            <maLyDoGiaHan />
            <lyDoGiaHan />
          </GiaHan>
          <nguoiKy />
          <ngayKy>{today}</ngayKy>
          <nganhNgheKD />
        </TKhaiThue>
        <NNT>
          <mst>{mst}</mst>
          <tenNNT>{company_name}</tenNNT>
          <dchiNNT>{address}</dchiNNT>
          <tenXaNNT />
          <maXaNNT />
          <maHuyenNNT />
          <tenHuyenNNT />
          <maTinhNNT />
          <tenTinhNNT />
          <dthoaiNNT />
          <faxNNT />
          <emailNNT />
        </NNT>
      </TTinTKhaiThue>
    </TTinChung>
    <CTieuTKhaiChinh>
      <ma_NganhNghe>00</ma_NganhNghe>
      <ten_NganhNghe>Hoạt động sản xuất kinh doanh thông thường</ten_NganhNghe>
      <tieuMucHachToan>1701</tieuMucHachToan>
      <Header>
        <ct09 />
        <ct10 />
        <DiaChiHDSXKDKhacTinhNDTSC>
          <ct11a_phuongXa_ma />
          <ct11a_phuongXa_ten />
          <ct11c_tinhTP_ma />
          <ct11c_tinhTP_ten />
        </DiaChiHDSXKDKhacTinhNDTSC>
      </Header>
      <ct21>{}</ct21>
      <ct21_Cqt>0</ct21_Cqt>
      <ct21_Ghichu />
      <ct22>{}</ct22>
      <ct22_Cqt>0</ct22_Cqt>
      <ct22_Ghichu />
      <GiaTriVaThueGTGTHHDVMuaVao>
        <ct23>{}</ct23>
        <ct23_Cqt>0</ct23_Cqt>
        <ct24>{}</ct24>
        <ct24_Cqt>0</ct24_Cqt>
        <ct23_24_Ghichu />
      </GiaTriVaThueGTGTHHDVMuaVao>
      <HangHoaDichVuNhapKhau>
        <ct23a>0</ct23a>
        <ct24a>0</ct24a>
      </HangHoaDichVuNhapKhau>
      <ct25>{}</ct25>
      <ct25_Cqt>0</ct25_Cqt>
      <ct25_Ghichu />
      <ct26>{}</ct26>
      <ct26_Cqt>0</ct26_Cqt>
      <ct26_Ghichu />
      <HHDVBRaChiuThueGTGT>
        <ct27>{}</ct27>
        <ct28>{}</ct28>
      </HHDVBRaChiuThueGTGT>
      <ct29>{}</ct29>
      <ct29_Cqt>0</ct29_Cqt>
      <ct29_Ghichu />
      <HHDVBRaChiuTSuat5>
        <ct30>{}</ct30>
        <ct30_Cqt>0</ct30_Cqt>
        <ct31>{}</ct31>
        <ct31_Cqt>0</ct31_Cqt>
        <ct30_31_Ghichu />
      </HHDVBRaChiuTSuat5>
      <HHDVBRaChiuTSuat10>
        <ct32>{}</ct32>
        <ct32_Cqt>0</ct32_Cqt>
        <ct33>{}</ct33>
        <ct33_Cqt>0</ct33_Cqt>
        <ct32_33_Ghichu />
      </HHDVBRaChiuTSuat10>
      <ct32a>{}</ct32a>
      <ct32a_Cqt>0</ct32a_Cqt>
      <ct32a_Ghichu />
      <ct32b>{}</ct32b>
      <ct34a>{}</ct34a>
      <ct34a_Cqt>0</ct34a_Cqt>
      <ct34a_Ghichu />
      <TongDThuVaThueGTGTHHDVBRa>
        <ct34>{}</ct34>
        <ct35>{}</ct35>
      </TongDThuVaThueGTGTHHDVBRa>
      <ct36>{}</ct36>
      <ct37>{}</ct37>
      <ct38>{}</ct38>
      <ct39a>{}</ct39a>
      <ct39a_Cqt>0</ct39a_Cqt>
      <ct39a_Ghichu />
      <ct40a>{}</ct40a>
      <ct40b>{}</ct40b>
      <ct40b_Cqt>0</ct40b_Cqt>
      <ct40b_Ghichu />
      <ct40>{}</ct40>
      <ct41>{}</ct41>
      <ct42>{}</ct42>
      <ct42_Cqt>0</ct42_Cqt>
      <ct42_Ghichu />
      <ct43>{}</ct43>
    </CTieuTKhaiChinh>
  </HSoKhaiThue>
</HSoThueDTu>"#,
        data.ct21,
        data.ct22,
        data.ct23,
        data.ct24,
        data.ct25,
        data.ct26,
        data.ct27,
        data.ct28,
        data.ct29,
        data.ct30,
        data.ct31,
        data.ct32,
        data.ct33,
        data.ct32a,
        data.ct32b,
        data.ct34a,
        data.ct34,
        data.ct35,
        data.ct36,
        data.ct37,
        data.ct38,
        data.ct39a,
        data.ct40a,
        data.ct40b,
        data.ct40,
        data.ct41,
        data.ct42,
        data.ct43,
    )
}

fn cnkd_xml(data: &CnkdData, range: DateRange, mst: &str, company_name: &str) -> String {
    let from = range.from.format("%d/%m/%Y");
    let to = range.to.format("%d/%m/%Y");
    let today = chrono::Local::now().date_naive().format("%d/%m/%Y");
    let mst = escape_xml(mst);
    let company_name = escape_xml(company_name);
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<HSoThueDTu xmlns="http://nhantokhai.gdt.gov.vn/TKhaiThue">
  <HSoKhaiThue>
    <TTinChung>
      <maTKhai>01/CNKD</maTKhai>
      <tenTKhai>Tờ khai thuế đối với hộ kinh doanh, cá nhân kinh doanh</tenTKhai>
      <moTaBMau>(Ban hành kèm theo Thông tư số 40/2021/TT-BTC ngày 01/06/2021 của Bộ Tài chính)</moTaBMau>
      <pBMTKhaiXML>2.6.0</pBMTKhaiXML>
      <mst>{mst}</mst>
      <tenNNT>{company_name}</tenNNT>
      <kyKKhaiTuNgay>{from}</kyKKhaiTuNgay>
      <kyKKhaiDenNgay>{to}</kyKKhaiDenNgay>
      <ngayLapTKhai>{today}</ngayLapTKhai>
    </TTinChung>
    <CTietTKhaiChinh>"#
    );
    for (index, group) in data.groups.iter().enumerate() {
        out.push_str(&format!(
            r#"
      <NhomNganh{n}>
        <tenNganh>{}</tenNganh>
        <doanhThuGTGT>{}</doanhThuGTGT>
        <thueGTGT>{}</thueGTGT>
        <doanhThuTNCN>{}</doanhThuTNCN>
        <thueTNCN>{}</thueTNCN>
      </NhomNganh{n}>"#,
            escape_xml(group.name),
            group.revenue_vat,
            group.vat,
            group.revenue_pit,
            group.pit,
            n = index + 1
        ));
    }
    out.push_str(&format!(
        r#"
      <TongDoanhThu>{}</TongDoanhThu>
      <TongThueGTGT>{}</TongThueGTGT>
      <TongThueTNCN>{}</TongThueTNCN>
    </CTietTKhaiChinh>
  </HSoKhaiThue>
</HSoThueDTu>"#,
        data.total_revenue, data.total_vat, data.total_pit
    ));
    out
}

// ------------------------------------------------------- 01/GTGT Excel template

enum CellPatch<'a> {
    Number(i64),
    Text(&'a str),
    Formula(&'a str, i64),
}

fn patch_cell(xml: &mut String, reference: &str, patch: CellPatch<'_>) -> bool {
    let needle = format!("<c r=\"{reference}\"");
    let Some(start) = xml.find(&needle) else {
        return false;
    };
    let rest = &xml[start..];
    let Some(gt) = rest.find('>') else {
        return false;
    };
    let tag_end = start + gt + 1;
    let end = if rest.as_bytes().get(gt - 1) == Some(&b'/') {
        tag_end
    } else {
        match xml[tag_end..].find("</c>") {
            Some(offset) => tag_end + offset + 4,
            None => return false,
        }
    };
    let old_tag = &xml[start..tag_end];
    let style = old_tag
        .find(" s=\"")
        .and_then(|s| {
            let after = &old_tag[s + 4..];
            after.find('"').map(|end| &after[..end])
        })
        .map(|value| format!(" s=\"{value}\""))
        .unwrap_or_default();
    let replacement = match patch {
        CellPatch::Number(value) => format!("<c r=\"{reference}\"{style}><v>{value}</v></c>"),
        CellPatch::Text(value) => {
            if value.is_empty() {
                format!("<c r=\"{reference}\"{style}/>")
            } else {
                format!(
                    "<c r=\"{reference}\"{style} t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                    escape_xml(value)
                )
            }
        }
        CellPatch::Formula(formula, value) => format!(
            "<c r=\"{reference}\"{style}><f>{}</f><v>{value}</v></c>",
            escape_xml(formula)
        ),
    };
    xml.replace_range(start..end, &replacement);
    true
}

fn gtgt_workbook(
    range: DateRange,
    data: &GtgtData,
    company_name: &str,
    mst: &str,
) -> RepositoryResult<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(GTGT_TEMPLATE))
        .map_err(|error| RepositoryError(format!("Không mở được mẫu tờ khai: {error}")))?;
    let mut entries = Vec::new();
    let mut sheet = String::new();
    let mut workbook_xml = String::new();
    for index in 0..archive.len() {
        let mut file = archive
            .by_index(index)
            .map_err(|error| RepositoryError(format!("Không đọc được mẫu tờ khai: {error}")))?;
        let name = file.name().to_string();
        let method = file.compression();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|error| RepositoryError(format!("Không đọc được mẫu tờ khai: {error}")))?;
        if name == "xl/worksheets/sheet1.xml" {
            sheet = String::from_utf8_lossy(&bytes).to_string();
        } else if name == "xl/workbook.xml" {
            workbook_xml = String::from_utf8_lossy(&bytes).to_string();
        }
        entries.push((name, method, bytes));
    }
    let name = company_name;
    let label = ky_label(range);
    let patches = [
        ("G18", CellPatch::Text(&label)),
        ("F19", CellPatch::Text("X")),
        ("D20", CellPatch::Text(name)),
        ("D21", CellPatch::Text(mst)),
        (
            "B22",
            CellPatch::Text(
                "[06] Tên tổ chức, cá nhân cung cấp dịch vụ làm thủ tục về thuế (nếu có):    ",
            ),
        ),
        ("D23", CellPatch::Text("")),
        (
            "B24",
            CellPatch::Text(
                "[08] Hợp đồng dịch vụ làm thủ tục về thuế: Số                                  ngày   ",
            ),
        ),
        ("D95", CellPatch::Text("")),
        ("K95", CellPatch::Text("")),
        ("D97", CellPatch::Text("")),
        ("K97", CellPatch::Text("")),
        ("J46", CellPatch::Text(if data.ct21 == 1 { "X" } else { "" })),
        ("P47", CellPatch::Number(data.ct22)),
        ("L47", CellPatch::Formula("P47", data.ct22)),
        ("J50", CellPatch::Number(data.ct23)),
        ("L50", CellPatch::Number(data.ct24)),
        ("L52", CellPatch::Number(data.ct25)),
        ("J57", CellPatch::Number(data.ct26)),
        ("J59", CellPatch::Number(data.ct29)),
        ("J60", CellPatch::Number(data.ct30)),
        ("L60", CellPatch::Number(data.ct31)),
        ("J61", CellPatch::Number(data.ct32)),
        ("L61", CellPatch::Number(data.ct33)),
        ("J62", CellPatch::Number(data.ct32a)),
        ("J63", CellPatch::Number(data.ct32b)),
        ("J64", CellPatch::Number(data.ct34a)),
        ("J58", CellPatch::Formula("J59+J60+J61+J62-J63", data.ct27)),
        ("L58", CellPatch::Formula("L60+L61", data.ct28)),
        ("J65", CellPatch::Formula("J57+J58+J64", data.ct34)),
        ("L65", CellPatch::Formula("L58", data.ct35)),
        ("L69", CellPatch::Formula("L65-L52", data.ct36)),
        ("L71", CellPatch::Number(data.ct37)),
        ("L72", CellPatch::Number(data.ct38)),
        ("L76", CellPatch::Number(data.ct39a)),
        (
            "L78",
            CellPatch::Formula(
                "IF(L69-L47+L71-L72-L76>0,L69-L47+L71-L72-L76,0)",
                data.ct40a,
            ),
        ),
        ("L79", CellPatch::Number(data.ct40b)),
        ("L80", CellPatch::Formula("IF(L78-L79>0,L78-L79,0)", data.ct40)),
        (
            "L81",
            CellPatch::Formula(
                "IF(L69-L47+L71-L72-L76>0,0,ABS(L69-L47+L71-L72-L76))",
                data.ct41,
            ),
        ),
        ("L82", CellPatch::Number(data.ct42)),
        ("L83", CellPatch::Formula("IF(L81-L82>0,L81-L82,0)", data.ct43)),
        ("K99", CellPatch::Number(1)),
        ("L99", CellPatch::Text("")),
        ("N99", CellPatch::Number(if quarter(range).is_some() { 1 } else { 0 })),
        ("O99", CellPatch::Text("")),
    ];
    for (cell, patch) in patches {
        patch_cell(&mut sheet, cell, patch);
    }
    workbook_xml = workbook_xml.replace("<calcPr />", "<calcPr fullCalcOnLoad=\"1\" />");
    for (name, _, bytes) in &mut entries {
        if name == "xl/worksheets/sheet1.xml" {
            *bytes = sheet.as_bytes().to_vec();
        } else if name == "xl/workbook.xml" {
            *bytes = workbook_xml.as_bytes().to_vec();
        }
    }
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, method, bytes) in entries {
        let options = SimpleFileOptions::default().compression_method(method);
        writer
            .start_file(name, options)
            .map_err(|error| RepositoryError(format!("Không ghi được mẫu tờ khai: {error}")))?;
        writer
            .write_all(&bytes)
            .map_err(|error| RepositoryError(format!("Không ghi được mẫu tờ khai: {error}")))?;
    }
    writer
        .finish()
        .map(|cursor| cursor.into_inner())
        .map_err(|error| RepositoryError(format!("Không đóng được mẫu tờ khai: {error}")))
}

// ------------------------------------------------------------- other Excel files

struct Formats {
    scope: Format,
    header: Format,
    wrap: Format,
    center: Format,
    money: Format,
    number: Format,
    percent: Format,
    total_text: Format,
    total_money: Format,
}

impl Formats {
    fn new() -> Self {
        Self {
            scope: Format::new().set_align(FormatAlign::Center),
            header: Format::new()
                .set_bold()
                .set_text_wrap()
                .set_align(FormatAlign::Center)
                .set_align(FormatAlign::VerticalCenter)
                .set_border(FormatBorder::Thin)
                .set_background_color("#F8CBAC"),
            wrap: Format::new().set_text_wrap().set_border(FormatBorder::Thin),
            center: Format::new()
                .set_border(FormatBorder::Thin)
                .set_align(FormatAlign::Center),
            money: Format::new()
                .set_border(FormatBorder::Thin)
                .set_num_format("#,##0"),
            number: Format::new()
                .set_border(FormatBorder::Thin)
                .set_num_format("#,##0.##"),
            percent: Format::new()
                .set_border(FormatBorder::Thin)
                .set_num_format("0%"),
            total_text: Format::new()
                .set_bold()
                .set_border(FormatBorder::Thin)
                .set_text_wrap(),
            total_money: Format::new()
                .set_bold()
                .set_border(FormatBorder::Thin)
                .set_num_format("#,##0"),
        }
    }
}

fn active(invoice: &Invoice) -> bool {
    !matches!(
        invoice.status,
        crate::domain::InvoiceStatus::Replaced | crate::domain::InvoiceStatus::Cancelled
    )
}

fn product_name(item: &crate::domain::DetailItem) -> String {
    if item.note.is_empty() {
        item.name.clone()
    } else {
        format!("{} {}", item.name, item.note)
    }
}

fn pl142_items(
    purchase: &[(Invoice, Option<InvoiceDetail>)],
    sold: &[(Invoice, Option<InvoiceDetail>)],
) -> (Vec<crate::domain::DetailItem>, Vec<crate::domain::DetailItem>) {
    let filters = |pairs: &[(Invoice, Option<InvoiceDetail>)]| {
        let mut rows = Vec::new();
        for (invoice, detail) in pairs {
            if !active(invoice) {
                continue;
            }
            let Some(detail) = detail else { continue };
            for item in &detail.items {
                let label = item.tax_label();
                let rate = item.rate();
                if label.to_uppercase().contains("KCT") {
                    continue;
                }
                if item.rate > 0.0 || label.contains('%') {
                    if rate < 0.1 {
                        rows.push(item.clone());
                    }
                }
            }
        }
        rows
    };
    (filters(purchase), filters(sold))
}

fn pl142_workbook(
    purchase: &[(Invoice, Option<InvoiceDetail>)],
    sold: &[(Invoice, Option<InvoiceDetail>)],
) -> RepositoryResult<Vec<u8>> {
    excel(|| -> Result<Vec<u8>, XlsxError> {
        let f = Formats::new();
        let mut workbook = Workbook::new();
        let sheet = workbook.add_worksheet();
        sheet.set_name("PL142")?;
        let (buy, sell) = pl142_items(purchase, sold);
        sheet.write_string_with_format(0, 1, "I. Hàng hóa, dịch vụ mua vào trong kỳ được áp dụng mức thuế suất thuế giá trị gia tăng 8% (áp dụng cho người nộp thuế kê khai theo phương pháp khấu trừ thuế)", &Format::new().set_bold())?;
        for (col, title, width) in [
            (1, "STT", 6.),
            (2, "Tên hàng hóa, dịch vụ", 32.),
            (3, "Giá trị hàng hóa, dịch vụ mua vào chưa có thuế GTGT được khấu trừ trong kỳ", 24.),
            (4, "Thuế GTGT của hàng hóa, dịch vụ mua vào được khấu trừ trong kỳ", 24.),
        ] {
            sheet.write_string_with_format(1, col, title, &f.header)?;
            sheet.set_column_width(col, width)?;
        }
        sheet.write_string_with_format(2, 1, "(1)", &f.center)?;
        sheet.write_string_with_format(2, 2, "(2)", &f.center)?;
        sheet.write_string_with_format(2, 3, "(3)", &f.center)?;
        sheet.write_string_with_format(2, 4, "(4)", &f.center)?;
        let mut row = 3u32;
        for (index, item) in buy.iter().enumerate() {
            sheet.write_number_with_format(row, 1, (index + 1) as f64, &f.center)?;
            sheet.write_string_with_format(row, 2, product_name(item), &f.wrap)?;
            sheet.write_number_with_format(row, 3, item.amount.round(), &f.money)?;
            sheet.write_number_with_format(row, 4, item.tax.round(), &f.money)?;
            row += 1;
        }
        row += 2;
        sheet.write_string_with_format(row, 1, "II. Hàng hóa, dịch vụ bán ra trong kỳ", &Format::new().set_bold())?;
        row += 1;
        let header_row = row;
        for (col, title, width) in [
            (1, "STT", 6.),
            (2, "Tên hàng hóa, dịch vụ", 32.),
            (3, "Giá trị hàng hóa, dịch vụ chưa có thuế GTGT", 24.),
            (4, "Thuế suất thuế GTGT theo quy định", 14.),
            (5, "Thuế suất thuế GTGT sau giảm", 14.),
            (6, "Thuế GTGT của hàng hóa, dịch vụ bán ra được giảm", 22.),
        ] {
            sheet.write_string_with_format(header_row, col, title, &f.header)?;
            sheet.set_column_width(col, width)?;
        }
        row += 1;
        let ids = ["(1)", "(2)", "(3)", "(4)", "(5)=(4)x80%", "(6)=(3)x[(4)-(5)]"];
        for (index, id) in ids.iter().enumerate() {
            sheet.write_string_with_format(row, 1 + index as u16, *id, &f.center)?;
        }
        row += 1;
        for (index, item) in sell.iter().enumerate() {
            sheet.write_number_with_format(row, 1, (index + 1) as f64, &f.center)?;
            sheet.write_string_with_format(row, 2, product_name(item), &f.wrap)?;
            sheet.write_number_with_format(row, 3, item.amount.round(), &f.money)?;
            sheet.write_number_with_format(row, 4, 0.1, &f.percent)?;
            sheet.write_number_with_format(row, 5, item.rate(), &f.percent)?;
            let reduced = item.amount.round() * (0.1 - item.rate());
            sheet.write_number_with_format(row, 6, reduced.round(), &f.money)?;
            row += 1;
        }
        workbook.save_to_buffer()
    }())
}

fn bang_ke_products(
    purchase: &[(Invoice, Option<InvoiceDetail>)],
    sold: &[(Invoice, Option<InvoiceDetail>)],
) -> Vec<(String, String, f64, f64, f64, f64)> {
    let mut products: BTreeMap<String, (String, String, f64, f64, f64, f64)> = BTreeMap::new();
    let mut add = |pairs: &[(Invoice, Option<InvoiceDetail>)], buy: bool| {
        for (invoice, detail) in pairs {
            if !active(invoice) {
                continue;
            }
            let Some(detail) = detail else { continue };
            for item in &detail.items {
                if item.kind == 4 {
                    continue;
                }
                let name = product_name(item).trim().to_string();
                let unit = item.unit.trim().to_string();
                let key = format!("{}|{}", name.to_lowercase(), unit.to_lowercase());
                let entry = products
                    .entry(key)
                    .or_insert_with(|| (name.clone(), unit.clone(), 0., 0., 0., 0.));
                if buy {
                    entry.2 += item.quantity;
                    entry.3 += item.amount;
                } else {
                    entry.4 += item.quantity;
                    entry.5 += item.amount;
                }
            }
        }
    };
    add(purchase, true);
    add(sold, false);
    products.into_values().collect()
}

fn bang_ke_workbook(
    purchase: &[(Invoice, Option<InvoiceDetail>)],
    sold: &[(Invoice, Option<InvoiceDetail>)],
    range: DateRange,
) -> RepositoryResult<Vec<u8>> {
    excel(|| -> Result<Vec<u8>, XlsxError> {
        let f = Formats::new();
        let mut workbook = Workbook::new();
        let sheet = workbook.add_worksheet();
        sheet.set_name("BangKeHDKD")?;
        let title = Format::new()
            .set_bold()
            .set_font_size(14)
            .set_align(FormatAlign::Center);
        sheet.merge_range(0, 1, 0, 10, "BẢNG KÊ HÀNG HÓA DỊCH VỤ (01-2/BK-HĐKD)", &title)?;
        sheet.merge_range(
            1,
            1,
            1,
            10,
            &format!(
                "Từ ngày {} đến ngày {}",
                range.from.format("%d/%m/%Y"),
                range.to.format("%d/%m/%Y")
            ),
            &f.scope,
        )?;
        sheet.write_string_with_format(3, 1, "I. Vật liệu, dụng cụ, sản phẩm, hàng hoá", &Format::new().set_bold())?;
        let header_row = 5u32;
        for (col, text, width) in [
            (1, "Vật liệu, dụng cụ, sản phẩm, hàng hóa/ Nhóm hàng hóa", 32.),
            (2, "Đơn vị tính", 12.),
            (3, "Tồn đầu kỳ - Số lượng", 14.),
            (4, "Tồn đầu kỳ - Thành tiền", 16.),
            (5, "Nhập trong kỳ - Số lượng", 14.),
            (6, "Nhập trong kỳ - Thành tiền", 16.),
            (7, "Xuất trong kỳ - Số lượng", 14.),
            (8, "Xuất trong kỳ - Thành tiền", 16.),
            (9, "Tồn cuối kỳ - Số lượng", 14.),
            (10, "Tồn cuối kỳ - Thành tiền", 16.),
        ] {
            sheet.write_string_with_format(header_row, col, text, &f.header)?;
            sheet.set_column_width(col, width)?;
        }
        let products = bang_ke_products(purchase, sold);
        let mut row = header_row + 1;
        for (name, unit, buy_qty, buy_amount, sold_qty, sold_amount) in &products {
            let end_qty = buy_qty - sold_qty;
            let end_amount = buy_amount - sold_amount;
            sheet.write_string_with_format(row, 1, name, &f.wrap)?;
            sheet.write_string_with_format(row, 2, unit, &f.center)?;
            sheet.write_number_with_format(row, 3, 0., &f.number)?;
            sheet.write_number_with_format(row, 4, 0., &f.money)?;
            sheet.write_number_with_format(row, 5, *buy_qty, &f.number)?;
            sheet.write_number_with_format(row, 6, buy_amount.round(), &f.money)?;
            sheet.write_number_with_format(row, 7, *sold_qty, &f.number)?;
            sheet.write_number_with_format(row, 8, sold_amount.round(), &f.money)?;
            sheet.write_number_with_format(row, 9, end_qty, &f.number)?;
            sheet.write_number_with_format(row, 10, end_amount.round(), &f.money)?;
            row += 1;
        }
        row += 2;
        sheet.write_string_with_format(row, 1, "II. Chi phí quản lý", &Format::new().set_bold())?;
        row += 2;
        sheet.write_string_with_format(row, 1, "Chỉ tiêu", &f.header)?;
        sheet.write_string_with_format(row, 2, "Mã chỉ tiêu", &f.header)?;
        sheet.write_string_with_format(row, 3, "Số tiền", &f.header)?;
        row += 1;
        for (name, code) in [
            ("Chi phí nhân công", "24"),
            ("Chi phí điện", "25"),
            ("Chi phí nước", "26"),
            ("Chi phí viễn thông", "27"),
            ("Chi phí thuê kho bãi, mặt bằng kinh doanh", "28"),
            ("Chi phí quản lý (chi phí văn phòng phẩm, công cụ, dụng cụ,…)", "29"),
            ("Chi phí khác (hội nghị, công tác phí, thanh lý, nhượng bán tài sản cố định, thuê ngoài khác,…)", "30"),
        ] {
            sheet.write_string_with_format(row, 1, name, &f.wrap)?;
            sheet.write_string_with_format(row, 2, code, &f.center)?;
            sheet.write_number_with_format(row, 3, 0., &f.money)?;
            row += 1;
        }
        sheet.write_string_with_format(row, 1, "Tổng cộng", &f.total_text)?;
        sheet.write_string_with_format(row, 2, "31", &f.center)?;
        sheet.write_number_with_format(row, 3, 0., &f.total_money)?;
        workbook.save_to_buffer()
    }())
}

fn cnkd_workbook(
    range: DateRange,
    data: &CnkdData,
    _company_name: &str,
    mst: &str,
) -> RepositoryResult<Vec<u8>> {
    excel(|| -> Result<Vec<u8>, XlsxError> {
        let f = Formats::new();
        let mut workbook = Workbook::new();
        let sheet = workbook.add_worksheet();
        sheet.set_name("Tờ khai 01-CNKD")?;
        let title = Format::new()
            .set_bold()
            .set_font_size(14)
            .set_align(FormatAlign::Center);
        sheet.merge_range(0, 0, 0, 7, "TỜ KHAI THUẾ ĐỐI VỚI HỘ KINH DOANH, CÁ NHÂN KINH DOANH", &title)?;
        let italic = Format::new().set_italic().set_font_size(10);
        sheet.merge_range(
            1,
            0,
            1,
            7,
            "[Mẫu 01/CNKD - Ban hành kèm theo Thông tư số 40/2021/TT-BTC]",
            &Format::new().set_italic().set_font_size(10),
        )?;
        sheet.merge_range(
            3,
            0,
            3,
            7,
            &format!("Mã số thuế: {mst}"),
            &Format::new().set_bold(),
        )?;
        sheet.merge_range(
            4,
            0,
            4,
            7,
            &format!(
                "Kỳ tính thuế: Từ ngày {} đến ngày {}",
                range.from.format("%d/%m/%Y"),
                range.to.format("%d/%m/%Y")
            ),
            &italic,
        )?;
        let header = 6u32;
        for (col, text, width) in [
            (0, "STT", 6.),
            (1, "Danh mục ngành nghề kinh doanh", 42.),
            (2, "Doanh thu tính thuế GTGT", 20.),
            (3, "Tỷ lệ GTGT", 12.),
            (4, "Thuế GTGT phải nộp", 18.),
            (5, "Doanh thu tính thuế TNCN", 20.),
            (6, "Tỷ lệ TNCN", 12.),
            (7, "Thuế TNCN phải nộp", 18.),
        ] {
            sheet.write_string_with_format(header, col, text, &f.header)?;
            sheet.set_column_width(col, width)?;
        }
        let mut row = header + 1;
        for (index, group) in data.groups.iter().enumerate() {
            sheet.write_number_with_format(row, 0, (index + 1) as f64, &f.center)?;
            sheet.write_string_with_format(row, 1, group.name, &f.wrap)?;
            sheet.write_number_with_format(row, 2, group.revenue_vat as f64, &f.money)?;
            sheet.write_number_with_format(row, 3, group.vat_rate, &f.percent)?;
            sheet.write_number_with_format(row, 4, group.vat as f64, &f.money)?;
            sheet.write_number_with_format(row, 5, group.revenue_pit as f64, &f.money)?;
            sheet.write_number_with_format(row, 6, group.pit_rate, &f.percent)?;
            sheet.write_number_with_format(row, 7, group.pit as f64, &f.money)?;
            row += 1;
        }
        sheet.write_string_with_format(row, 0, "", &f.total_text)?;
        sheet.write_string_with_format(row, 1, "TỔNG CỘNG", &f.total_text)?;
        sheet.write_number_with_format(row, 2, data.total_revenue as f64, &f.total_money)?;
        sheet.write_string_with_format(row, 3, "", &f.total_text)?;
        sheet.write_number_with_format(row, 4, data.total_vat as f64, &f.total_money)?;
        sheet.write_number_with_format(row, 5, data.total_revenue as f64, &f.total_money)?;
        sheet.write_string_with_format(row, 6, "", &f.total_text)?;
        sheet.write_number_with_format(row, 7, data.total_pit as f64, &f.total_money)?;
        workbook.save_to_buffer()
    }())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Invoice, InvoiceDetail, InvoiceSide, InvoiceStatus};
    use chrono::NaiveDate;
    use std::io::Read as _;

    fn company() -> Company {
        let mut company = Company::new("c1", "CÔNG TY TNHH ABC");
        company.settings.tax_code = "0101234567".into();
        company
    }

    fn invoice(side: InvoiceSide, id: &str) -> Invoice {
        Invoice {
            id: id.into(),
            company_id: "c1".into(),
            side,
            number: "1".into(),
            symbol: "K25THA".into(),
            symbol_template: "1".into(),
            seller_tax_code: "0101234567".into(),
            issued_on: NaiveDate::from_ymd_opt(2025, 1, 15).unwrap(),
            partner_name: "Bên kia".into(),
            partner_tax_code: String::new(),
            related: Default::default(),
            status: InvoiceStatus::New,
            total_vnd: 1_100_000,
            detail_loaded: true,
            file_path: None,
        }
    }

    fn detail(json: &str) -> InvoiceDetail {
        InvoiceDetail::from_json(json).expect("detail")
    }

    #[test]
    fn gtgt_generates_official_excel_and_xml() {
        let purchase = vec![(
            invoice(InvoiceSide::Purchase, "p1"),
            Some(detail(r#"{"shdon":"1","tgtcthue":10000000,"tgtthue":1000000,"nbten":"CÔNG TY BÁN","nbdchi":"Hà Nội","hdhhdvu":[{"thtien":10000000,"tsuat":0.1}]}"#)),
        )];
        let sold = vec![(
            invoice(InvoiceSide::Sold, "s1"),
            Some(detail(r#"{"shdon":"2","tgtcthue":20000000,"tgtthue":2000000,"nbten":"CÔNG TY TNHH ABC","nbdchi":"TP HCM","hdhhdvu":[{"thtien":20000000,"tsuat":0.1}]}"#)),
        )];
        let files = generate(
            &company(),
            DateRange::new(
                NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
                NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
            ),
            ReportTemplate::ToKhai01Gtgt,
            &purchase,
            &sold,
            &HashMap::new(),
        )
        .expect("files");
        assert_eq!(files.len(), 2);
        assert!(files[0].name.ends_with(".xlsx"));
        assert!(files[1].name.ends_with(".xml"));
        let xml = String::from_utf8(files[1].bytes.clone()).unwrap();
        assert!(xml.contains("<maTKhai>2032</maTKhai>"));
        assert!(xml.contains("<ct23>10000000</ct23>"));
        assert!(xml.contains("<ct40>1000000</ct40>"));
        let mut archive = zip::ZipArchive::new(Cursor::new(files[0].bytes.clone())).expect("xlsx");
        let mut sheet = String::new();
        archive
            .by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut sheet)
            .unwrap();
        assert!(sheet.contains("<c r=\"J50\" s=\"92\"><v>10000000</v></c>"), "{sheet:.0}");
        assert!(sheet.contains("CÔNG TY TNHH ABC"));
        assert!(sheet.contains("<c r=\"L80\" s=\"145\"><f>IF(L78-L79&gt;0,L78-L79,0)</f><v>1000000</v></c>"));
    }

    #[test]
    fn cnkd_and_appendices_generate_files() {
        let sold = vec![(
            invoice(InvoiceSide::Sold, "s1"),
            Some(detail(r#"{"shdon":"2","tgtcthue":20000000,"tgtthue":2000000,"hdhhdvu":[{"ten":"Hàng 8%","dvtinh":"Cái","sluong":2,"thtien":20000000,"ltsuat":"8%","tsuat":0.08,"tthue":1600000}]}"#)),
        )];
        let cnkd = generate(
            &company(),
            DateRange::new(
                NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
                NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
            ),
            ReportTemplate::ToKhai01Cnkd,
            &[],
            &sold,
            &HashMap::new(),
        )
        .expect("cnkd");
        assert_eq!(cnkd.len(), 2);
        assert!(String::from_utf8(cnkd[1].bytes.clone()).unwrap().contains("<TongDoanhThu>20000000</TongDoanhThu>"));
        let pl142 = generate(
            &company(),
            DateRange::new(
                NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
                NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
            ),
            ReportTemplate::PhuLuc142,
            &[],
            &sold,
            &HashMap::new(),
        )
        .expect("pl142");
        assert!(pl142[0].bytes.starts_with(b"PK"));
        let bang_ke = generate(
            &company(),
            DateRange::new(
                NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
                NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
            ),
            ReportTemplate::BangKeHdkd,
            &[],
            &sold,
            &HashMap::new(),
        )
        .expect("bang ke");
        assert!(bang_ke[0].bytes.starts_with(b"PK"));
    }

    #[test]
    fn preview_shows_xml_and_applies_edited_fields() {
        let purchase = vec![(
            invoice(InvoiceSide::Purchase, "p1"),
            Some(detail(r#"{"shdon":"1","tgtcthue":10000000,"tgtthue":1000000,"nbten":"CÔNG TY BÁN","nbdchi":"Hà Nội","hdhhdvu":[{"thtien":10000000,"tsuat":0.1}]}"#)),
        )];
        let sold = vec![(
            invoice(InvoiceSide::Sold, "s1"),
            Some(detail(r#"{"shdon":"2","tgtcthue":20000000,"tgtthue":2000000,"nbten":"CÔNG TY TNHH ABC","nbdchi":"TP HCM","hdhhdvu":[{"thtien":20000000,"tsuat":0.1}]}"#)),
        )];
        let range = DateRange::new(
            NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2025, 1, 31).unwrap(),
        );
        let mut edits = HashMap::new();
        edits.insert("tax_code".into(), "0109999999".into());
        edits.insert("company_name".into(), "CÔNG TY SỬA".into());
        edits.insert("ct22".into(), "500000".into());
        edits.insert("ct42".into(), "100000".into());
        let preview = preview(
            &company(),
            range,
            ReportTemplate::ToKhai01Gtgt,
            &purchase,
            &sold,
            &edits,
        )
        .expect("preview");
        assert!(preview.fields.iter().any(|field| field.key == "ct22" && field.value == "500000"));
        let xml = preview.xml.expect("xml preview");
        assert!(xml.contains("<mst>0109999999</mst>"));
        assert!(xml.contains("<tenNNT>CÔNG TY SỬA</tenNNT>"));
        assert!(xml.contains("<ct22>500000</ct22>"));
        assert!(xml.contains("<ct40a>500000</ct40a>"));
        assert!(xml.contains("<ct41>0</ct41>"));
        assert!(xml.contains("<ct43>0</ct43>"));
    }
}
