use chrono::NaiveDate;

/// A declaration the company submitted to the tax authority. In this app the
/// feature is called "Chứng từ": the list a company browses and downloads
/// files into, one folder per declaration under its file store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    /// Mã hồ sơ (or Mã giao dịch for old eTax records): the portal's own id,
    /// unique across both sources, so a re-read updates the same row.
    pub id: String,
    pub company_id: String,
    pub source: DocumentSource,
    /// Tờ khai / tên thủ tục as the list shows it.
    pub title: String,
    /// Tên thủ tục hành chính, kept separately for the table's tooltip.
    pub ten_tthc: String,
    pub ky_tinh_thue: String,
    pub loai_to_khai: String,
    pub lan_nop: String,
    pub lan_bo_sung: String,
    /// Ngày nộp, the day the portal's range search filters on.
    pub submitted_on: NaiveDate,
    /// The raw date/time the portal printed ("28/03/2025 14:19:23").
    pub submitted_at: String,
    /// Trạng thái hiện tại, the portal's own sentence.
    pub status: String,
    /// The original declaration XML is among the downloaded files.
    pub has_xml: bool,
    /// Files downloaded to disk (declaration, notifications, attachments).
    pub file_count: u32,
    pub file_bytes: u64,
    /// At least one file has been downloaded for this declaration.
    pub downloaded: bool,
}

/// Which portal served a declaration. The extension splits at 01/07/2025:
/// newer submissions live on Cổng DVC, older ones on Thuế điện tử (eTax).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum DocumentSource {
    DichVuCong,
    ThueDienTu,
}

impl DocumentSource {
    pub const ALL: [Self; 2] = [Self::DichVuCong, Self::ThueDienTu];

    /// Stored name, so the local database stays readable.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DichVuCong => "DVC",
            Self::ThueDienTu => "ETAX",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "DVC" | "DICHVUCONG" | "DỊCH VỤ CÔNG" => Some(Self::DichVuCong),
            "ETAX" | "TDT" | "THUEDIENTU" | "THUẾ ĐIỆN TỬ" => Some(Self::ThueDienTu),
            _ => None,
        }
    }

    /// The short badge the table draws.
    pub fn badge(self) -> &'static str {
        match self {
            Self::DichVuCong => "DVC",
            Self::ThueDienTu => "TDT",
        }
    }
}

impl std::fmt::Display for DocumentSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::DichVuCong => "Dịch vụ công",
            Self::ThueDienTu => "Thuế điện tử",
        })
    }
}

impl Document {
    /// What the table and window titles call this declaration.
    pub fn title(&self) -> &str {
        if !self.title.is_empty() {
            &self.title
        } else if !self.ten_tthc.is_empty() {
            &self.ten_tthc
        } else {
            &self.id
        }
    }

    /// One declaration as plain text, for the clipboard.
    pub fn copy_text(&self) -> String {
        format!(
            "{} · {} · {} · {} · {}",
            self.id,
            self.title(),
            self.ky_tinh_thue,
            self.submitted_on.format("%d/%m/%Y"),
            self.status
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Document, DocumentSource};
    use chrono::NaiveDate;

    fn document() -> Document {
        Document {
            id: "11320250308400389".into(),
            company_id: "c1".into(),
            source: DocumentSource::ThueDienTu,
            title: "03/TNDN - Tờ khai quyết toán thuế TNDN".into(),
            ten_tthc: String::new(),
            ky_tinh_thue: "2024".into(),
            loai_to_khai: "Chính thức".into(),
            lan_nop: "1".into(),
            lan_bo_sung: "0".into(),
            submitted_on: NaiveDate::from_ymd_opt(2025, 3, 28).unwrap(),
            submitted_at: "28/03/2025 14:19:23".into(),
            status: "Cơ quan thuế chấp nhận hồ sơ khai thuế điện tử của NNT".into(),
            has_xml: true,
            file_count: 3,
            file_bytes: 2048,
            downloaded: true,
        }
    }

    #[test]
    fn source_names_round_trip_both_ways() {
        for source in DocumentSource::ALL {
            assert_eq!(DocumentSource::parse(source.as_str()), Some(source));
        }
        assert_eq!(
            DocumentSource::parse("ETAX"),
            Some(DocumentSource::ThueDienTu)
        );
        assert_eq!(DocumentSource::parse("khác"), None);
        assert_eq!(DocumentSource::DichVuCong.to_string(), "Dịch vụ công");
        assert_eq!(DocumentSource::ThueDienTu.badge(), "TDT");
    }

    #[test]
    fn a_title_falls_back_to_the_procedure_then_to_the_id() {
        let mut doc = document();
        assert_eq!(doc.title(), "03/TNDN - Tờ khai quyết toán thuế TNDN");
        doc.title.clear();
        doc.ten_tthc = "Khai quyết toán thuế".into();
        assert_eq!(doc.title(), "Khai quyết toán thuế");
        doc.ten_tthc.clear();
        assert_eq!(doc.title(), "11320250308400389");
    }

    #[test]
    fn copy_text_carries_the_facts_a_user_would_quote() {
        let text = document().copy_text();
        assert!(text.contains("11320250308400389"));
        assert!(text.contains("28/03/2025"));
        assert!(text.contains("2024"));
    }
}
