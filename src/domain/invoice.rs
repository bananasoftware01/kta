use chrono::NaiveDate;

/// A Vietnamese electronic invoice as displayed in the result preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invoice {
    pub id: String,
    pub company_id: String,
    pub number: String,
    pub symbol: String,
    pub issued_on: NaiveDate,
    pub partner_name: String,
    pub partner_tax_code: String,
    pub status: InvoiceStatus,
    /// Total payable in whole Vietnamese đồng, never floating point.
    pub total_vnd: u64,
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
