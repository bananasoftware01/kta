use chrono::NaiveDate;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub id: String,
    pub company_id: String,
    pub title: String,
    pub doc_type: DocumentType,
    pub created_at: NaiveDate,
    pub file_size_kb: u32,
    pub status: DocumentStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentType {
    Contract,
    TaxDocument,
    Financial,
    Compliance,
    Legal,
}

impl std::fmt::Display for DocumentType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Contract => write!(f, "Contract"),
            Self::TaxDocument => write!(f, "Tax Document"),
            Self::Financial => write!(f, "Financial"),
            Self::Compliance => write!(f, "Compliance"),
            Self::Legal => write!(f, "Legal"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentStatus {
    Active,
    Verified,
    PendingReview,
    Archived,
}

impl std::fmt::Display for DocumentStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Active => write!(f, "Active"),
            Self::Verified => write!(f, "Verified"),
            Self::PendingReview => write!(f, "Pending Review"),
            Self::Archived => write!(f, "Archived"),
        }
    }
}
