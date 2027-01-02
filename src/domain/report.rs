//! Tax reports generated from the company's stored invoices: the 01/GTGT and
//! 01/CNKD declarations, the 8% reduction appendix (PL142) and the goods and
//! services appendix (01-2/BK-HĐKD). Ported from the old hddt project.

use super::{Invoice, InvoiceDetail, InvoiceStatus};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReportTemplate {
    ToKhai01Gtgt,
    PhuLuc142,
    BangKeHdkd,
    ToKhai01Cnkd,
}

impl ReportTemplate {
    pub const ALL: [Self; 4] = [
        Self::ToKhai01Gtgt,
        Self::PhuLuc142,
        Self::BangKeHdkd,
        Self::ToKhai01Cnkd,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ToKhai01Gtgt => "Tờ khai thuế GTGT 01/GTGT",
            Self::PhuLuc142 => "Phụ lục giảm thuế PL142",
            Self::BangKeHdkd => "Bảng kê hàng hóa 01-2/BK-HĐKD",
            Self::ToKhai01Cnkd => "Tờ khai hộ kinh doanh 01/CNKD",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::ToKhai01Gtgt => "Excel theo mẫu HTKK TT89/2026 và XML tờ khai",
            Self::PhuLuc142 => "Hàng hóa, dịch vụ mua vào và bán ra áp dụng thuế suất 8%",
            Self::BangKeHdkd => "Bảng kê hàng hóa, dịch vụ mua vào và bán ra",
            Self::ToKhai01Cnkd => "Excel và XML tờ khai cho hộ kinh doanh, cá nhân kinh doanh",
        }
    }

    /// Whether this template produces an XML declaration that cannot be edited
    /// safely outside the app, so it needs the form page.
    pub fn has_xml(self) -> bool {
        matches!(self, Self::ToKhai01Gtgt | Self::ToKhai01Cnkd)
    }

    /// Which invoice books feed this report.
    pub fn sides(self) -> Vec<super::InvoiceSide> {
        match self {
            Self::ToKhai01Cnkd => vec![super::InvoiceSide::Sold],
            _ => vec![super::InvoiceSide::Sold, super::InvoiceSide::Purchase],
        }
    }
}

fn active(invoice: &Invoice) -> bool {
    !matches!(
        invoice.status,
        InvoiceStatus::Replaced | InvoiceStatus::Cancelled
    )
}

fn signed_value(kind: u32, value: f64) -> f64 {
    if kind == 3 || value < 0.0 {
        -value.abs()
    } else {
        value
    }
}

fn signed_tax(kind: u32, amount: f64, tax: f64) -> f64 {
    if kind == 3 || amount < 0.0 || tax < 0.0 {
        -tax.abs()
    } else {
        tax
    }
}

fn is_untaxed(label: &str) -> bool {
    let label = label.trim().to_uppercase();
    ["KCT", "KKNT", "KTT", "KHONG"].iter().any(|part| label.contains(part))
}

/// Chỉ tiêu của Tờ khai thuế GTGT Mẫu số 01/GTGT (Thông tư 89/2026/TT-BTC).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GtgtData {
    pub ct21: i64,
    pub ct22: i64,
    pub ct23: i64,
    pub ct24: i64,
    pub ct25: i64,
    pub ct26: i64,
    pub ct27: i64,
    pub ct28: i64,
    pub ct29: i64,
    pub ct30: i64,
    pub ct31: i64,
    pub ct32: i64,
    pub ct33: i64,
    pub ct32a: i64,
    pub ct32b: i64,
    pub ct34a: i64,
    pub ct34: i64,
    pub ct35: i64,
    pub ct36: i64,
    pub ct37: i64,
    pub ct38: i64,
    pub ct39a: i64,
    pub ct40a: i64,
    pub ct40b: i64,
    pub ct40: i64,
    pub ct41: i64,
    pub ct42: i64,
    pub ct43: i64,
}

pub fn gtgt_data(
    purchase: &[(Invoice, Option<InvoiceDetail>)],
    sold: &[(Invoice, Option<InvoiceDetail>)],
) -> GtgtData {
    let valid_purchase: Vec<_> = purchase.iter().filter(|(inv, _)| active(inv)).collect();
    let valid_sold: Vec<_> = sold.iter().filter(|(inv, _)| active(inv)).collect();

    let mut ct23 = 0.0;
    let mut ct24 = 0.0;
    for (invoice, detail) in &valid_purchase {
        let Some(detail) = detail else {
            ct23 += invoice.total_vnd as f64;
            continue;
        };
        if let Some(value) = detail.export.before_tax {
            ct23 += signed_value(0, value);
        } else if !detail.items.is_empty() {
            for item in &detail.items {
                ct23 += signed_value(item.kind, item.amount);
            }
        } else if !detail.tax_groups.is_empty() {
            for group in &detail.tax_groups {
                ct23 += signed_value(0, group.amount);
            }
        } else {
            ct23 += signed_value(0, detail.before_tax);
        }

        if let Some(value) = detail.export.tax {
            ct24 += signed_value(0, value);
        } else if !detail.items.is_empty() {
            for item in &detail.items {
                ct24 += signed_tax(item.kind, item.amount, item.tax);
            }
        } else if !detail.tax_groups.is_empty() {
            for group in &detail.tax_groups {
                ct24 += signed_tax(0, group.amount, group.tax);
            }
        } else {
            ct24 += signed_value(0, detail.tax);
        }
    }
    ct23 = ct23.round();
    ct24 = ct24.round();
    let ct25 = ct24;

    let mut ct26 = 0.0;
    let mut ct29 = 0.0;
    let mut ct30 = 0.0;
    let mut ct31 = 0.0;
    let mut ct32 = 0.0;
    let mut ct33 = 0.0;

    for (invoice, detail) in &valid_sold {
        let Some(detail) = detail else {
            ct32 += invoice.total_vnd as f64;
            continue;
        };
        if !detail.items.is_empty() {
            for item in &detail.items {
                let val = signed_value(item.kind, item.amount);
                let tax = signed_tax(item.kind, item.amount, item.tax);
                let label = item.tax_label();
                let rate = item.rate();
                if is_untaxed(&label) {
                    ct26 += val;
                } else if label.contains('%') && rate == 0.0 {
                    ct29 += val;
                } else if rate == 0.05 {
                    ct30 += val;
                    ct31 += tax;
                } else {
                    ct32 += val;
                    ct33 += tax;
                }
            }
        } else if !detail.tax_groups.is_empty() {
            for group in &detail.tax_groups {
                let val = signed_value(0, group.amount);
                let tax = signed_tax(0, group.amount, group.tax);
                let label = group.rate.trim().to_uppercase();
                let rate = super::parse_tax_rate(&group.rate);
                if is_untaxed(&label) {
                    ct26 += val;
                } else if label.starts_with('0') || rate == 0.0 {
                    ct29 += val;
                } else if rate == 0.05 {
                    ct30 += val;
                    ct31 += tax;
                } else {
                    ct32 += val;
                    ct33 += tax;
                }
            }
        } else {
            ct32 += signed_value(0, detail.before_tax);
            ct33 += signed_tax(0, detail.before_tax, detail.tax);
        }
    }

    let ct26 = ct26.round();
    let ct29 = ct29.round();
    let ct30 = ct30.round();
    let ct31 = ct31.round();
    let ct32 = ct32.round();
    let ct33 = ct33.round();
    let ct32a = 0.0;
    let ct32b = 0.0;
    let ct34a = 0.0;

    let ct27 = ct29 + ct30 + ct32 + ct32a - ct32b;
    let ct28 = ct31 + ct33;
    let ct34 = ct26 + ct27 + ct34a;
    let ct35 = ct28;
    let ct22 = 0.0;
    let ct36 = ct35 - ct25;
    let ct37 = 0.0;
    let ct38 = 0.0;
    let ct39a = 0.0;
    let ct40b = 0.0;
    let ct42 = 0.0;
    let ct40a = (ct36 - ct22 + ct37 - ct38 - ct39a).max(0.0);
    let ct40 = (ct40a - ct40b).max(0.0);
    let ct41 = (-(ct36 - ct22 + ct37 - ct38 - ct39a)).max(0.0);
    let ct43 = (ct41 - ct42).max(0.0);
    let ct21 = if ct23 == 0.0 && ct24 == 0.0 && ct34 == 0.0 && ct35 == 0.0 {
        1
    } else {
        0
    };

    GtgtData {
        ct21,
        ct22: ct22 as i64,
        ct23: ct23 as i64,
        ct24: ct24 as i64,
        ct25: ct25 as i64,
        ct26: ct26 as i64,
        ct27: ct27 as i64,
        ct28: ct28 as i64,
        ct29: ct29 as i64,
        ct30: ct30 as i64,
        ct31: ct31 as i64,
        ct32: ct32 as i64,
        ct33: ct33 as i64,
        ct32a: ct32a as i64,
        ct32b: ct32b as i64,
        ct34a: ct34a as i64,
        ct34: ct34 as i64,
        ct35: ct35 as i64,
        ct36: ct36 as i64,
        ct37: ct37 as i64,
        ct38: ct38 as i64,
        ct39a: ct39a as i64,
        ct40a: ct40a as i64,
        ct40b: ct40b as i64,
        ct40: ct40 as i64,
        ct41: ct41 as i64,
        ct42: ct42 as i64,
        ct43: ct43 as i64,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CnkdGroup {
    pub name: &'static str,
    pub revenue_vat: i64,
    pub vat: i64,
    pub revenue_pit: i64,
    pub pit: i64,
    pub vat_rate: f64,
    pub pit_rate: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CnkdData {
    pub groups: [CnkdGroup; 4],
    pub total_revenue: i64,
    pub total_vat: i64,
    pub total_pit: i64,
}

pub fn cnkd_data(sold: &[(Invoice, Option<InvoiceDetail>)]) -> CnkdData {
    let mut total_sales = 0.0;
    for (invoice, detail) in sold.iter().filter(|(inv, _)| active(inv)) {
        let Some(detail) = detail else {
            total_sales += invoice.total_vnd as f64;
            continue;
        };
        if let Some(value) = detail.export.before_tax {
            total_sales += signed_value(0, value);
        } else if !detail.items.is_empty() {
            for item in &detail.items {
                total_sales += signed_value(item.kind, item.amount);
            }
        } else {
            total_sales += signed_value(0, detail.before_tax);
        }
    }
    let revenue = total_sales.round() as i64;
    let group = |name: &'static str, revenue: i64, vat_rate: f64, pit_rate: f64| CnkdGroup {
        name,
        revenue_vat: revenue,
        vat: (revenue as f64 * vat_rate).round() as i64,
        revenue_pit: revenue,
        pit: (revenue as f64 * pit_rate).round() as i64,
        vat_rate,
        pit_rate,
    };
    let groups = [
        group("Phân phối, cung cấp hàng hóa", revenue, 0.01, 0.005),
        group("Dịch vụ, xây dựng không bao thầu nguyên vật liệu", 0, 0.05, 0.02),
        group(
            "Sản xuất, vận tải, dịch vụ có gắn với hàng hóa, xây dựng có bao thầu nguyên vật liệu",
            0,
            0.03,
            0.015,
        ),
        group("Hoạt động kinh doanh khác", 0, 0.02, 0.01),
    ];
    CnkdData {
        total_revenue: groups[0].revenue_vat,
        total_vat: groups[0].vat,
        total_pit: groups[0].pit,
        groups,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Invoice, InvoiceDetail, InvoiceSide};
    use chrono::NaiveDate;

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
    fn gtgt_calculation_matches_the_old_project() {
        let purchase = vec![(
            invoice(InvoiceSide::Purchase, "p1"),
            Some(detail(
                r#"{"shdon":"1","tgtcthue":10000000,"tgtthue":1000000,"hdhhdvu":[{"thtien":10000000,"tsuat":0.1,"tthue":1000000}]}"#,
            )),
        )];
        let sold = vec![(
            invoice(InvoiceSide::Sold, "s1"),
            Some(detail(
                r#"{"shdon":"2","tgtcthue":20000000,"tgtthue":2000000,"hdhhdvu":[{"thtien":20000000,"tsuat":0.1,"tthue":2000000}]}"#,
            )),
        )];
        let data = gtgt_data(&purchase, &sold);
        assert_eq!(data.ct23, 10_000_000);
        assert_eq!(data.ct24, 1_000_000);
        assert_eq!(data.ct25, 1_000_000);
        assert_eq!(data.ct32, 20_000_000);
        assert_eq!(data.ct33, 2_000_000);
        assert_eq!(data.ct36, 1_000_000);
        assert_eq!(data.ct40, 1_000_000);
    }

    #[test]
    fn gtgt_splits_sales_by_tax_rate_and_skips_cancelled() {
        let sold = vec![(
            invoice(InvoiceSide::Sold, "s1"),
            Some(detail(
                r#"{"shdon":"2","hdhhdvu":[
                    {"thtien":1000000,"ltsuat":"0%","tsuat":0,"tthue":0},
                    {"thtien":2000000,"ltsuat":"5%","tsuat":0.05,"tthue":100000},
                    {"thtien":3000000,"ltsuat":"10%","tsuat":0.1,"tthue":300000},
                    {"thtien":500000,"ltsuat":"KCT","tsuat":"KCT","tthue":0}
                ]}"#,
            )),
        ), (
            invoice(InvoiceSide::Sold, "s2"),
            Some(detail(
                r#"{"shdon":"3","tgtcthue":999,"tgtthue":99,"hdhhdvu":[{"thtien":999,"tsuat":0.1}]}"#,
            )),
        )];
        let mut sold = sold;
        sold[1].0.status = InvoiceStatus::Cancelled;
        let data = gtgt_data(&[], &sold);
        assert_eq!(data.ct26, 500_000);
        assert_eq!(data.ct29, 1_000_000);
        assert_eq!(data.ct30, 2_000_000);
        assert_eq!(data.ct31, 100_000);
        assert_eq!(data.ct32, 3_000_000);
        assert_eq!(data.ct33, 300_000);
        assert_eq!(data.ct27, 6_000_000);
        assert_eq!(data.ct34, 6_500_000);
    }

    #[test]
    fn cnkd_calculation_matches_the_old_project() {
        let sold = vec![(
            invoice(InvoiceSide::Sold, "s1"),
            Some(detail(r#"{"shdon":"2","tgtcthue":20000000,"tgtthue":2000000}"#)),
        )];
        let data = cnkd_data(&sold);
        assert_eq!(data.total_revenue, 20_000_000);
        assert_eq!(data.total_vat, 200_000);
        assert_eq!(data.total_pit, 100_000);
    }
}
