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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum DocumentType {
    Contract,
    TaxDocument,
    Financial,
    Compliance,
    Legal,
}

impl DocumentType {
    /// Every type, in the order the settings dialog lists them.
    pub const ALL: [Self; 5] = [
        Self::Contract,
        Self::TaxDocument,
        Self::Financial,
        Self::Compliance,
        Self::Legal,
    ];

    /// Stored name, so the local database stays readable.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Contract => "Contract",
            Self::TaxDocument => "TaxDocument",
            Self::Financial => "Financial",
            Self::Compliance => "Compliance",
            Self::Legal => "Legal",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }
}

impl std::fmt::Display for DocumentType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Contract => "Hợp đồng",
            Self::TaxDocument => "Chứng từ thuế",
            Self::Financial => "Tài chính",
            Self::Compliance => "Tuân thủ",
            Self::Legal => "Pháp lý",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentStatus {
    Active,
    Verified,
    PendingReview,
    Archived,
}

impl DocumentStatus {
    /// Stored name, so the local database stays readable.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Verified => "Verified",
            Self::PendingReview => "PendingReview",
            Self::Archived => "Archived",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::Active,
            Self::Verified,
            Self::PendingReview,
            Self::Archived,
        ]
        .into_iter()
        .find(|status| status.as_str() == value)
    }
}

impl std::fmt::Display for DocumentStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Active => write!(f, "Đang dùng"),
            Self::Verified => write!(f, "Đã xác minh"),
            Self::PendingReview => write!(f, "Chờ duyệt"),
            Self::Archived => write!(f, "Lưu trữ"),
        }
    }
}
