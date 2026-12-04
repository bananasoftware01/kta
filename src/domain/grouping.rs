use crate::domain::{Company, InvoiceSide};

/// One list a company can open. Invoices are split by side, because a tax
/// account keeps two separate books and mixing them in one table makes both
/// harder to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompanyItemKind {
    Invoices(InvoiceSide),
    Documents,
}

impl CompanyItemKind {
    /// Both invoice books, in the order the explorer lists them.
    pub const INVOICES: [Self; 2] = [
        Self::Invoices(InvoiceSide::Sold),
        Self::Invoices(InvoiceSide::Purchase),
    ];

    pub fn side(self) -> Option<InvoiceSide> {
        match self {
            Self::Invoices(side) => Some(side),
            Self::Documents => None,
        }
    }
}

impl std::fmt::Display for CompanyItemKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invoices(side) => write!(f, "Hóa đơn {side}"),
            Self::Documents => write!(f, "Documents"),
        }
    }
}

/// Aggregated counts and metadata for a company in the explorer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompanyItem {
    pub company: Company,
    pub sold_count: usize,
    pub purchase_count: usize,
    pub document_count: usize,
}

impl CompanyItem {
    /// Both invoice books together, for the "Hóa đơn" row.
    pub fn invoice_count(&self) -> usize {
        self.sold_count + self.purchase_count
    }

    pub fn count(&self, kind: CompanyItemKind) -> usize {
        match kind {
            CompanyItemKind::Invoices(InvoiceSide::Sold) => self.sold_count,
            CompanyItemKind::Invoices(InvoiceSide::Purchase) => self.purchase_count,
            CompanyItemKind::Documents => self.document_count,
        }
    }

    /// Builds one group per company. Counts come from the caller so the
    /// explorer can show badges without loading the item lists.
    pub fn build_groups(
        companies: &[Company],
        sold_count: impl Fn(&str) -> usize,
        purchase_count: impl Fn(&str) -> usize,
        document_count: impl Fn(&str) -> usize,
    ) -> Vec<Self> {
        companies
            .iter()
            .map(|company| Self {
                company: company.clone(),
                sold_count: sold_count(&company.id),
                purchase_count: purchase_count(&company.id),
                document_count: document_count(&company.id),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        Document, DocumentStatus, DocumentType, Invoice, InvoiceSide, InvoiceStatus,
    };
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
                side: InvoiceSide::Sold,
                symbol_template: "1".into(),
                seller_tax_code: "0101248141".into(),
                detail_loaded: false,
                file_path: None,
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
                side: InvoiceSide::Purchase,
                symbol_template: "1".into(),
                seller_tax_code: "0101248141".into(),
                detail_loaded: false,
                file_path: None,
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
            |id| {
                invoices
                    .iter()
                    .filter(|inv| inv.company_id == id && inv.side == InvoiceSide::Sold)
                    .count()
            },
            |id| {
                invoices
                    .iter()
                    .filter(|inv| inv.company_id == id && inv.side == InvoiceSide::Purchase)
                    .count()
            },
            |id| documents.iter().filter(|doc| doc.company_id == id).count(),
        );
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].company.name, "Company 1");
        assert_eq!(groups[0].sold_count, 1);
        assert_eq!(groups[0].purchase_count, 1);
        assert_eq!(groups[0].invoice_count(), 2);
        assert_eq!(groups[0].document_count, 0);
        assert_eq!(
            groups[0].count(CompanyItemKind::Invoices(InvoiceSide::Sold)),
            1
        );

        assert_eq!(groups[1].company.name, "Company 2");
        assert_eq!(groups[1].invoice_count(), 0);
        assert_eq!(groups[1].document_count, 1);
    }
}
