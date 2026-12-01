use super::DocumentType;

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Company {
    pub id: String,
    pub name: String,
    pub settings: CompanySettings,
}

impl Company {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            settings: CompanySettings::default(),
        }
    }
}

/// Per-company configuration the workspace needs. The hoadondientu values drive
/// the invoice import; the dichvucong ones are stored until that import exists.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct CompanySettings {
    /// Mã số thuế the remote tax services are queried with.
    pub tax_code: String,
    /// hoadondientu: which invoices to import.
    pub invoices: InvoiceSync,
    /// dichvucong: which documents to import.
    pub documents: DocumentSync,
}

/// Login for a remote service. An empty username means no account is set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Account {
    pub username: String,
    pub password: String,
}

/// Which invoices to pull from hoadondientu, and how often.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct InvoiceSync {
    pub account: Account,
    /// Invoices the company issued.
    pub sale: bool,
    /// Invoices the company received.
    pub buy: bool,
    /// Invoices issued through the tax authority's e-invoice system.
    pub e_invoice: bool,
    /// Invoices issued through a cash-register (POS) system.
    pub pos_invoice: bool,
    /// Minutes between runs. 0 = auto-sync off.
    pub auto_sync_minutes: u32,
}

impl Default for InvoiceSync {
    fn default() -> Self {
        // A new company pulls everything until the user narrows it down.
        Self {
            account: Account::default(),
            sale: true,
            buy: true,
            e_invoice: true,
            pos_invoice: true,
            auto_sync_minutes: 0,
        }
    }
}

/// Which documents to pull from dichvucong, and how often.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct DocumentSync {
    pub account: Account,
    /// Document types to pull. Empty = none.
    pub types: Vec<DocumentType>,
    /// Minutes between runs. 0 = auto-sync off.
    pub auto_sync_minutes: u32,
}

impl Default for DocumentSync {
    fn default() -> Self {
        Self {
            account: Account::default(),
            types: DocumentType::ALL.to_vec(),
            auto_sync_minutes: 0,
        }
    }
}

/// Toggle `doc_type` in a sync selection, keeping the list unique.
pub fn toggle_type(types: &mut Vec<DocumentType>, doc_type: DocumentType, on: bool) {
    types.retain(|selected| *selected != doc_type);
    if on {
        types.push(doc_type);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_company_starts_with_everything_selected() {
        let settings = CompanySettings::default();
        assert!(settings.invoices.sale && settings.invoices.buy);
        assert!(settings.invoices.e_invoice && settings.invoices.pos_invoice);
        assert_eq!(settings.documents.types, DocumentType::ALL);
        assert_eq!(settings.invoices.auto_sync_minutes, 0);
        assert_eq!(settings.documents.auto_sync_minutes, 0);
    }

    #[test]
    fn toggling_a_document_type_keeps_the_list_unique() {
        let mut types = vec![DocumentType::Contract];
        toggle_type(&mut types, DocumentType::Contract, true);
        assert_eq!(types, vec![DocumentType::Contract]);
        toggle_type(&mut types, DocumentType::Legal, true);
        assert_eq!(types, vec![DocumentType::Contract, DocumentType::Legal]);
        toggle_type(&mut types, DocumentType::Contract, false);
        assert_eq!(types, vec![DocumentType::Legal]);
    }
}
