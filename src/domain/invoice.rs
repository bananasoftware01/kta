use chrono::NaiveDate;

/// An invoice amount is stored in integer cents, never floating point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invoice {
    pub id: String,
    pub company_id: String,
    pub number: String,
    pub issued_on: NaiveDate,
    pub status: InvoiceStatus,
    pub payment_method: PaymentMethod,
    pub amount_cents: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvoiceStatus {
    Paid,
    Pending,
    Unpaid,
}

impl std::fmt::Display for InvoiceStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Paid => write!(f, "Paid"),
            Self::Pending => write!(f, "Pending"),
            Self::Unpaid => write!(f, "Unpaid"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaymentMethod {
    CreditCard,
    PayPal,
    BankTransfer,
}

impl std::fmt::Display for PaymentMethod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CreditCard => write!(f, "Credit Card"),
            Self::PayPal => write!(f, "PayPal"),
            Self::BankTransfer => write!(f, "Bank Transfer"),
        }
    }
}
