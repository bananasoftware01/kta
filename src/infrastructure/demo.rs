use crate::application::WorkspaceRepository;
use crate::domain::{Company, Document, DocumentStatus, DocumentType, Invoice, InvoiceStatus};

/// In-memory workspace adapter providing demo companies with invoices and documents.
pub struct DemoRepository;

impl WorkspaceRepository for DemoRepository {
    fn list_companies(&self) -> Vec<Company> {
        vec![
            Company::new("acme", "Acme Corporation"),
            Company::new("stark", "Stark Industries"),
            Company::new("wayne", "Wayne Enterprises"),
            Company::new("cyberdyne", "Cyberdyne Systems"),
        ]
    }

    fn list_invoices(&self) -> Vec<Invoice> {
        // Match hddt's preview mock shape, with deterministic dates and a few
        // additional statuses to exercise the preview badges.
        self.list_companies()
            .into_iter()
            .flat_map(|company| {
                (0..10).map(move |index| Invoice {
                    id: format!("{}-mock-{index}", company.id),
                    company_id: company.id.clone(),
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
            })
            .collect()
    }

    fn list_documents(&self) -> Vec<Document> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::LoadWorkspace;

    #[test]
    fn demo_repository_loads_companies_with_data() {
        let workspace = LoadWorkspace::new(&DemoRepository).execute();
        assert_eq!(workspace.groups().len(), 4);
        assert_eq!(workspace.groups()[0].company.name, "Acme Corporation");
        assert_eq!(workspace.groups()[0].invoice_count, 10);
        assert_eq!(workspace.groups()[0].document_count, 2);

        let acme_invoices = workspace.invoices_for_company("acme");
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
            let invoices = workspace.invoices_for_company(&company.company.id);
            assert_eq!(invoices.len(), 10);
            assert_eq!(
                invoices
                    .iter()
                    .map(|invoice| invoice.total_vnd)
                    .sum::<u64>(),
                11_000_000
            );
        }

        let acme_docs = workspace.documents_for_company("acme");
        assert_eq!(acme_docs.len(), 2);
    }
}
