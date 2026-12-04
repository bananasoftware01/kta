use chrono::NaiveDate;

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
}
