use crate::application::WorkspaceRepository;
use crate::domain::{
    Company, Document, DocumentStatus, DocumentType, Invoice, InvoiceStatus, PaymentMethod,
};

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
        use InvoiceStatus::{Paid, Pending, Unpaid};
        use PaymentMethod::{BankTransfer, CreditCard, PayPal};

        [
            (
                "1",
                "acme",
                "INV-2025-001",
                "2025-01-10",
                Paid,
                CreditCard,
                245_000,
            ),
            (
                "2",
                "acme",
                "INV-2025-002",
                "2025-01-28",
                Paid,
                BankTransfer,
                890_000,
            ),
            (
                "3",
                "acme",
                "INV-2025-003",
                "2025-02-14",
                Pending,
                BankTransfer,
                320_000,
            ),
            (
                "4",
                "acme",
                "INV-2025-004",
                "2025-03-01",
                Unpaid,
                PayPal,
                75_000,
            ),
            (
                "5",
                "stark",
                "INV-2025-101",
                "2025-01-15",
                Paid,
                BankTransfer,
                4_500_000,
            ),
            (
                "6",
                "stark",
                "INV-2025-102",
                "2025-02-03",
                Pending,
                CreditCard,
                1_250_000,
            ),
            (
                "7",
                "stark",
                "INV-2025-103",
                "2025-03-11",
                Unpaid,
                BankTransfer,
                9_800_000,
            ),
            (
                "8",
                "wayne",
                "INV-2025-201",
                "2025-01-08",
                Paid,
                BankTransfer,
                1_840_000,
            ),
            (
                "9",
                "wayne",
                "INV-2025-202",
                "2025-02-19",
                Paid,
                CreditCard,
                625_000,
            ),
            (
                "10",
                "wayne",
                "INV-2025-203",
                "2025-03-22",
                Pending,
                BankTransfer,
                3_100_000,
            ),
            (
                "11",
                "cyberdyne",
                "INV-2025-301",
                "2025-02-05",
                Paid,
                PayPal,
                410_000,
            ),
            (
                "12",
                "cyberdyne",
                "INV-2025-302",
                "2025-03-15",
                Unpaid,
                CreditCard,
                1_580_000,
            ),
        ]
        .into_iter()
        .map(
            |(id, company_id, number, date, status, payment_method, amount_cents)| Invoice {
                id: id.into(),
                company_id: company_id.into(),
                number: number.into(),
                issued_on: date.parse().expect("valid demo invoice date"),
                status,
                payment_method,
                amount_cents,
            },
        )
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
        assert_eq!(workspace.groups()[0].invoice_count, 4);
        assert_eq!(workspace.groups()[0].document_count, 2);

        let acme_invoices = workspace.invoices_for_company("acme");
        assert_eq!(acme_invoices.len(), 4);
        assert_eq!(acme_invoices[0].number, "INV-2025-001");
        assert_eq!(acme_invoices[0].amount_cents, 245_000);

        let acme_docs = workspace.documents_for_company("acme");
        assert_eq!(acme_docs.len(), 2);
    }
}
