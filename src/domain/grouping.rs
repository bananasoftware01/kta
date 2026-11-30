use crate::domain::Company;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompanyItemKind {
    Invoices,
    Documents,
}

impl std::fmt::Display for CompanyItemKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invoices => write!(f, "Hóa đơn"),
            Self::Documents => write!(f, "Documents"),
        }
    }
}

/// Aggregated counts and metadata for a company in the explorer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompanyItem {
    pub company: Company,
    pub invoice_count: usize,
    pub document_count: usize,
}

impl CompanyItem {
    /// Builds one group per company. Counts come from the caller so the
    /// explorer can show badges without loading the item lists.
    pub fn build_groups(
        companies: &[Company],
        invoice_count: impl Fn(&str) -> usize,
        document_count: impl Fn(&str) -> usize,
    ) -> Vec<Self> {
        companies
            .iter()
            .map(|company| Self {
                company: company.clone(),
                invoice_count: invoice_count(&company.id),
                document_count: document_count(&company.id),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Document, DocumentStatus, DocumentType, Invoice, InvoiceStatus};
    use chrono::NaiveDate;

    #[test]
    fn groups_companies_with_correct_counts() {
        let companies = vec![
            Company::new("c1", "Company 1"),
            Company::new("c2", "Company 2"),
        ];

        let date = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        let invoices = [
            Invoice {
                id: "1".into(),
                company_id: "c1".into(),
                number: "INV-001".into(),
                issued_on: date,
                symbol: "K25THA".into(),
                partner_name: "CÔNG TY MOCK A".into(),
                partner_tax_code: "0109744141".into(),
                status: InvoiceStatus::New,
                total_vnd: 1_100_000,
            },
            Invoice {
                id: "2".into(),
                company_id: "c1".into(),
                number: "INV-002".into(),
                issued_on: date,
                symbol: "K25THA".into(),
                partner_name: "CÔNG TY MOCK B".into(),
                partner_tax_code: "0304043037".into(),
                status: InvoiceStatus::Adjustment,
                total_vnd: 2_200_000,
            },
        ];

        let documents = [Document {
            id: "d1".into(),
            company_id: "c2".into(),
            title: "Doc 1".into(),
            doc_type: DocumentType::Contract,
            created_at: date,
            file_size_kb: 100,
            status: DocumentStatus::Active,
        }];

        let groups = CompanyItem::build_groups(
            &companies,
            |id| invoices.iter().filter(|inv| inv.company_id == id).count(),
            |id| documents.iter().filter(|doc| doc.company_id == id).count(),
        );
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].company.name, "Company 1");
        assert_eq!(groups[0].invoice_count, 2);
        assert_eq!(groups[0].document_count, 0);

        assert_eq!(groups[1].company.name, "Company 2");
        assert_eq!(groups[1].invoice_count, 0);
        assert_eq!(groups[1].document_count, 1);
    }
}
