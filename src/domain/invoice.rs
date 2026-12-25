use chrono::{NaiveDate, TimeDelta};
use serde_json::{Map, Value};

/// Which side of the tax account an invoice sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum InvoiceSide {
    /// The company issued it.
    Sold,
    /// The company received it.
    Purchase,
}

impl InvoiceSide {
    pub const ALL: [Self; 2] = [Self::Sold, Self::Purchase];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sold => "Sold",
            Self::Purchase => "Purchase",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|side| side.as_str() == value)
    }
}

impl std::fmt::Display for InvoiceSide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Sold => "Bán ra",
            Self::Purchase => "Mua vào",
        })
    }
}

/// The invoice a replacement or adjustment refers to (`khmshdgoc`, `khhdgoc`,
/// `shdgoc`, `tdlhdgoc`, `gchdgoc`). Kept with the row so the list and the
/// export can show it without opening the detail.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelatedInvoice {
    pub template: String,
    pub symbol: String,
    pub number: String,
    pub issued_on: Option<NaiveDate>,
    pub reason: String,
}

impl RelatedInvoice {
    pub fn is_empty(&self) -> bool {
        self.template.is_empty()
            && self.symbol.is_empty()
            && self.number.is_empty()
            && self.issued_on.is_none()
            && self.reason.is_empty()
    }

    /// Reads the related fields from a portal list row or detail JSON.
    pub fn from_object(object: &Map<String, Value>) -> Self {
        let field = |key: &str| match object.get(key) {
            Some(Value::String(value)) => value.trim().to_string(),
            Some(Value::Number(value)) => value.to_string(),
            _ => String::new(),
        };
        let raw_date = field("tdlhdgoc");
        Self {
            template: field("khmshdgoc"),
            symbol: field("khhdgoc"),
            number: field("shdgoc"),
            issued_on: portal_date(&raw_date),
            reason: field("gchdgoc"),
        }
    }

    /// The old app's `Hóa đơn liên quan` cell text, in the same order.
    pub fn display(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.template.is_empty() {
            parts.push(format!("Mẫu số: {}", self.template));
        }
        if !self.symbol.is_empty() {
            parts.push(format!("Ký hiệu: {}", self.symbol));
        }
        if !self.number.is_empty() {
            parts.push(format!("Số: {}", self.number));
        }
        if let Some(day) = self.issued_on {
            parts.push(format!("Ngày: {}", day.format("%d/%m/%Y")));
        }
        if !self.reason.is_empty() {
            parts.push(format!("Lý do: {}", self.reason));
        }
        parts.join(", ")
    }

    /// Whether this row names an invoice the app can look up (number or
    /// symbol present), rather than only a reason.
    pub fn has_invoice(&self) -> bool {
        !self.number.is_empty() || !self.symbol.is_empty()
    }

    /// The short form for a table cell.
    pub fn short(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.number.is_empty() {
            parts.push(format!("Số {}", self.number));
        }
        if !self.symbol.is_empty() {
            parts.push(self.symbol.clone());
        }
        if let Some(day) = self.issued_on {
            parts.push(day.format("%d/%m/%Y").to_string());
        }
        if parts.is_empty() {
            self.display()
        } else {
            parts.join(" · ")
        }
    }

    /// JSON for the invoices table's `related` column.
    pub fn to_storage(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        let mut map = Map::new();
        if !self.template.is_empty() {
            map.insert("khmshdgoc".into(), Value::String(self.template.clone()));
        }
        if !self.symbol.is_empty() {
            map.insert("khhdgoc".into(), Value::String(self.symbol.clone()));
        }
        if !self.number.is_empty() {
            map.insert("shdgoc".into(), Value::String(self.number.clone()));
        }
        if let Some(day) = self.issued_on {
            map.insert(
                "tdlhdgoc".into(),
                Value::String(day.format("%Y-%m-%d").to_string()),
            );
        }
        if !self.reason.is_empty() {
            map.insert("gchdgoc".into(), Value::String(self.reason.clone()));
        }
        Value::Object(map).to_string()
    }

    pub fn from_storage(value: &str) -> Self {
        if value.trim().is_empty() {
            return Self::default();
        }
        serde_json::from_str::<Value>(value)
            .ok()
            .and_then(|value| value.as_object().cloned())
            .map(|object| Self::from_object(&object))
            .unwrap_or_default()
    }
}

fn portal_date(value: &str) -> Option<NaiveDate> {
    if value.trim().is_empty() {
        return None;
    }
    if let Ok(stamp) = chrono::DateTime::parse_from_rfc3339(value) {
        return Some((stamp.naive_utc() + TimeDelta::hours(7)).date());
    }
    let head: String = value.trim().chars().take(10).collect();
    NaiveDate::parse_from_str(&head, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(&head, "%d/%m/%Y"))
        .ok()
}

/// A Vietnamese electronic invoice as displayed in the result preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invoice {
    pub id: String,
    pub company_id: String,
    pub side: InvoiceSide,
    pub number: String,
    /// Ký hiệu (khhdon), e.g. `1C25TAA`.
    pub symbol: String,
    /// Mẫu số (khmshdon), needed to ask the portal for this invoice again.
    pub symbol_template: String,
    /// MST người bán (nbmst): the detail and PDF endpoints identify an invoice
    /// by it, and for a sold invoice it is not the partner.
    pub seller_tax_code: String,
    pub issued_on: NaiveDate,
    pub partner_name: String,
    pub partner_tax_code: String,
    /// The original invoice this replacement/adjustment refers to, when any.
    pub related: RelatedInvoice,
    pub status: InvoiceStatus,
    /// Total payable in whole Vietnamese đồng, never floating point.
    pub total_vnd: u64,
    /// The invoice's detail (line items) is on disk. A read-side projection of
    /// the detail store, never written together with the row.
    pub detail_loaded: bool,
    /// Where the original file sits, relative to the file store root. Also a
    /// read-side projection: the file is the record, this is how the table
    /// reaches it.
    pub file_path: Option<String>,
}

impl Invoice {
    /// The other party as the table names it. A sold invoice the portal left
    /// with no buyer is a retail sale — no name, no tax code — and the old app
    /// printed "Bán cho người tiêu dùng" for it instead of an empty cell.
    pub fn partner_label(&self) -> &str {
        if !self.partner_name.is_empty() {
            &self.partner_name
        } else if self.side == InvoiceSide::Sold {
            "Bán cho người tiêu dùng"
        } else {
            ""
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvoiceStatus {
    New,
    Replacement,
    Adjustment,
    Replaced,
    Adjusted,
    Cancelled,
}

impl InvoiceStatus {
    /// Stored name, so the local database stays readable.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Replacement => "Replacement",
            Self::Adjustment => "Adjustment",
            Self::Replaced => "Replaced",
            Self::Adjusted => "Adjusted",
            Self::Cancelled => "Cancelled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::New,
            Self::Replacement,
            Self::Adjustment,
            Self::Replaced,
            Self::Adjusted,
            Self::Cancelled,
        ]
        .into_iter()
        .find(|status| status.as_str() == value)
    }

    /// The table's own label. `Display` keeps the portal's full phrase, which
    /// an Excel export writes cell for cell; a grid column needs a chip, not a
    /// sentence, so this is the short form of the same fact.
    pub fn short(self) -> &'static str {
        match self {
            Self::New => "HĐ mới",
            Self::Replacement => "HĐ thay thế",
            Self::Adjustment => "HĐ điều chỉnh",
            Self::Replaced => "Bị thay thế",
            Self::Adjusted => "Bị điều chỉnh",
            Self::Cancelled => "Đã hủy",
        }
    }
}

impl std::fmt::Display for InvoiceStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::New => "Hóa đơn mới",
            Self::Replacement => "Hóa đơn thay thế",
            Self::Adjustment => "Hóa đơn điều chỉnh",
            Self::Replaced => "Hóa đơn đã bị thay thế",
            Self::Adjusted => "Hóa đơn đã bị điều chỉnh",
            Self::Cancelled => "Hóa đơn đã bị hủy",
        })
    }
}

/// Match vi-VN number grouping for whole-đồng invoice totals.
pub fn format_vnd(amount: u64) -> String {
    let digits = amount.to_string();
    let mut formatted = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            formatted.push('.');
        }
        formatted.push(digit);
    }
    formatted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_whole_dong_without_rounding() {
        for (amount, expected) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1.000"),
            (1_100_000, "1.100.000"),
            (5_000_000_000, "5.000.000.000"),
        ] {
            assert_eq!(format_vnd(amount), expected);
        }
    }

    #[test]
    fn a_side_round_trips_through_its_stored_name() {
        for side in InvoiceSide::ALL {
            assert_eq!(InvoiceSide::parse(side.as_str()), Some(side));
        }
        assert_eq!(InvoiceSide::parse("both"), None);
        assert_eq!(InvoiceSide::Sold.to_string(), "Bán ra");
        assert_eq!(InvoiceSide::Purchase.to_string(), "Mua vào");
    }

    #[test]
    fn a_status_round_trips_through_its_stored_name() {
        for status in [
            InvoiceStatus::New,
            InvoiceStatus::Replacement,
            InvoiceStatus::Adjustment,
            InvoiceStatus::Replaced,
            InvoiceStatus::Adjusted,
            InvoiceStatus::Cancelled,
        ] {
            assert_eq!(InvoiceStatus::parse(status.as_str()), Some(status));
        }
        assert_eq!(InvoiceStatus::parse("Gone"), None);
    }

    #[test]
    fn status_labels_match_the_invoice_preview() {
        assert_eq!(InvoiceStatus::New.to_string(), "Hóa đơn mới");
        assert_eq!(InvoiceStatus::Replacement.to_string(), "Hóa đơn thay thế");
        assert_eq!(InvoiceStatus::Adjustment.to_string(), "Hóa đơn điều chỉnh");
        assert_eq!(
            InvoiceStatus::Replaced.to_string(),
            "Hóa đơn đã bị thay thế"
        );
        assert_eq!(
            InvoiceStatus::Adjusted.to_string(),
            "Hóa đơn đã bị điều chỉnh"
        );
        assert_eq!(InvoiceStatus::Cancelled.to_string(), "Hóa đơn đã bị hủy");
    }

    #[test]
    fn the_table_label_says_the_same_thing_short() {
        for status in [
            InvoiceStatus::New,
            InvoiceStatus::Replacement,
            InvoiceStatus::Adjustment,
            InvoiceStatus::Replaced,
            InvoiceStatus::Adjusted,
            InvoiceStatus::Cancelled,
        ] {
            assert!(
                status.short().chars().count() < status.to_string().chars().count(),
                "{} is not shorter than {}",
                status.short(),
                status
            );
        }
        assert_eq!(InvoiceStatus::New.short(), "HĐ mới");
        assert_eq!(InvoiceStatus::Cancelled.short(), "Đã hủy");
    }

    #[test]
    fn a_sold_invoice_without_a_buyer_is_a_retail_sale() {
        let mut invoice = Invoice {
            id: "i1".into(),
            company_id: "c1".into(),
            side: InvoiceSide::Sold,
            number: "783".into(),
            symbol: "C25TAA/001".into(),
            symbol_template: "1".into(),
            seller_tax_code: "0106180909".into(),
            issued_on: NaiveDate::from_ymd_opt(2026, 8, 14).unwrap(),
            partner_name: String::new(),
            partner_tax_code: String::new(),
            related: Default::default(),
            status: InvoiceStatus::New,
            total_vnd: 1_100_000,
            detail_loaded: false,
            file_path: None,
        };
        assert_eq!(invoice.partner_label(), "Bán cho người tiêu dùng");

        // A named buyer wins, and a purchase book has no retail case.
        invoice.partner_name = "CÔNG TY MUA".into();
        assert_eq!(invoice.partner_label(), "CÔNG TY MUA");
        invoice.partner_name.clear();
        invoice.side = InvoiceSide::Purchase;
        assert_eq!(invoice.partner_label(), "");
    }

    #[test]
    fn related_invoice_reads_displays_and_round_trips_through_storage() {
        let object: Map<String, Value> = serde_json::from_value(serde_json::json!({
            "khmshdgoc": "1",
            "khhdgoc": "1C24TAA",
            "shdgoc": 100,
            "tdlhdgoc": "2025-06-30T17:00:00Z",
            "gchdgoc": "Sai thông tin"
        }))
        .unwrap();
        let related = RelatedInvoice::from_object(&object);
        assert_eq!(related.template, "1");
        assert_eq!(related.symbol, "1C24TAA");
        assert_eq!(related.number, "100");
        assert_eq!(
            related.issued_on,
            NaiveDate::from_ymd_opt(2025, 7, 1)
        );
        assert_eq!(
            related.display(),
            "Mẫu số: 1, Ký hiệu: 1C24TAA, Số: 100, Ngày: 01/07/2025, Lý do: Sai thông tin"
        );
        assert_eq!(RelatedInvoice::from_storage(&related.to_storage()), related);
        assert!(RelatedInvoice::default().is_empty());
    }
}
