use crate::application::{
    CompanyRepository, DocumentRepository, InvoiceRepository, RepositoryResult,
};
use crate::domain::{Company, Document, DocumentStatus, DocumentType, Invoice, InvoiceStatus};

/// In-memory workspace adapter providing demo companies with invoices and documents.
#[derive(Clone, Copy, Default)]
pub struct DemoRepository;

impl DemoRepository {
    fn companies(&self) -> Vec<Company> {
        vec![
            Company::new("acme", "Acme Corporation"),
            Company::new("stark", "Stark Industries"),
            Company::new("wayne", "Wayne Enterprises"),
            Company::new("cyberdyne", "Cyberdyne Systems"),
        ]
    }

    fn invoices(&self, company_id: &str) -> Vec<Invoice> {
        // Match hddt's preview mock shape, with deterministic dates and a few
        // additional statuses to exercise the preview badges.
        (0..10)
            .map(|index| Invoice {
                id: format!("{company_id}-mock-{index}"),
                company_id: company_id.into(),
                number: (1000 + index).to_string(),
                symbol: "K25THA".into(),
                issued_on: chrono::NaiveDate::from_ymd_opt(2025, 1, index + 1)
                    .expect("valid demo invoice date"),
                partner_name: if index % 2 == 0 {
                    "CÔNG TY MOCK A"
                } else {
                    "CÔNG TY MOCK B"
                }
                .into(),
                partner_tax_code: if index % 2 == 0 {
                    "0109744141"
                } else {
                    "0304043037"
                }
                .into(),
                status: match index {
                    5 => InvoiceStatus::Replacement,
                    6 => InvoiceStatus::Adjustment,
                    7 => InvoiceStatus::Replaced,
                    8 => InvoiceStatus::Adjusted,
                    9 => InvoiceStatus::Cancelled,
                    _ => InvoiceStatus::New,
                },
                total_vnd: 1_100_000,
            })
            .collect()
    }

    fn documents(&self, company_id: &str) -> Vec<Document> {
        use DocumentStatus::{Active, Archived, PendingReview, Verified};
        use DocumentType::{Compliance, Contract, Financial, Legal, TaxDocument};

        [
            (
                "d1",
                "acme",
                "Master Services Agreement",
                Contract,
                "2024-12-15",
                245,
                Active,
            ),
            (
                "d2",
                "acme",
                "W-9 Tax Form",
                TaxDocument,
                "2025-01-05",
                120,
                Verified,
            ),
            (
                "d3",
                "stark",
                "Defense NDA & Rights Agreement",
                Legal,
                "2025-01-02",
                512,
                Active,
            ),
            (
                "d4",
                "stark",
                "Certificate of Insurance",
                Compliance,
                "2025-01-18",
                340,
                Verified,
            ),
            (
                "d5",
                "wayne",
                "Facility Lease Agreement",
                Contract,
                "2024-11-01",
                1024,
                Active,
            ),
            (
                "d6",
                "wayne",
                "Vendor Security Audit",
                Compliance,
                "2025-02-10",
                410,
                Verified,
            ),
            (
                "d7",
                "wayne",
                "Annual Financial Report 2024",
                Financial,
                "2025-01-20",
                2048,
                Archived,
            ),
            (
                "d8",
                "cyberdyne",
                "Software License Agreement",
                Contract,
                "2025-02-01",
                180,
                PendingReview,
            ),
        ]
        .into_iter()
        .filter(|(_, doc_company_id, ..)| *doc_company_id == company_id)
        .map(
            |(id, company_id, title, doc_type, date, file_size_kb, status)| Document {
                id: id.into(),
                company_id: company_id.into(),
                title: title.into(),
                doc_type,
                created_at: date.parse().expect("valid demo document date"),
                file_size_kb,
                status,
            },
        )
        .collect()
    }
}

impl CompanyRepository for DemoRepository {
    fn list(&self) -> RepositoryResult<Vec<Company>> {
        Ok(self.companies())
    }
}

impl InvoiceRepository for DemoRepository {
    fn count(&self, company_id: &str) -> RepositoryResult<usize> {
        // shortcut: the demo counts by building the rows; a real adapter uses COUNT(*)
        Ok(self.invoices(company_id).len())
    }

    fn list(&self, company_id: &str) -> RepositoryResult<Vec<Invoice>> {
        Ok(self.invoices(company_id))
    }
}

impl DocumentRepository for DemoRepository {
    fn count(&self, company_id: &str) -> RepositoryResult<usize> {
        // shortcut: the demo counts by building the rows; a real adapter uses COUNT(*)
        Ok(self.documents(company_id).len())
    }

    fn list(&self, company_id: &str) -> RepositoryResult<Vec<Document>> {
        Ok(self.documents(company_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::Workspace;

    fn demo_workspace() -> Workspace {
        Workspace::new(
            Box::new(DemoRepository),
            Box::new(DemoRepository),
            Box::new(DemoRepository),
        )
    }

    #[test]
    fn demo_repository_loads_companies_with_data() {
        let workspace = demo_workspace();
        assert_eq!(workspace.groups().len(), 4);
        assert_eq!(workspace.groups()[0].company.name, "Acme Corporation");
        assert_eq!(workspace.groups()[0].invoice_count, 10);
        assert_eq!(workspace.groups()[0].document_count, 2);

        let acme_invoices = workspace.invoices_for_company("acme").unwrap();
        assert_eq!(acme_invoices.len(), 10);
        assert_eq!(acme_invoices[0].number, "1000");
        assert_eq!(acme_invoices[0].symbol, "K25THA");
        assert_eq!(acme_invoices[0].partner_name, "CÔNG TY MOCK A");
        assert_eq!(acme_invoices[0].partner_tax_code, "0109744141");
        assert_eq!(acme_invoices[0].total_vnd, 1_100_000);
        assert_eq!(acme_invoices[0].status, InvoiceStatus::New);
        assert_eq!(acme_invoices[1].partner_tax_code, "0304043037");
        assert_eq!(acme_invoices[9].status, InvoiceStatus::Cancelled);
        for company in workspace.groups() {
            let invoices = workspace.invoices_for_company(&company.company.id).unwrap();
            assert_eq!(invoices.len(), 10);
            assert_eq!(
                invoices
                    .iter()
                    .map(|invoice| invoice.total_vnd)
                    .sum::<u64>(),
                11_000_000
            );
        }

        let acme_docs = workspace.documents_for_company("acme").unwrap();
        assert_eq!(acme_docs.len(), 2);
    }
}
