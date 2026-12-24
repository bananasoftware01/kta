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
/// the invoice import; the dichvucong ones drive the submitted-declaration
/// ("Chứng từ") import, which reads Cổng DVC and Thuế điện tử.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct CompanySettings {
    /// Mã số thuế the remote tax services are queried with.
    pub tax_code: String,
    /// hoadondientu: which invoices to import.
    pub invoices: InvoiceSync,
    /// dichvucong: the submitted declarations ("Chứng từ") to import.
    pub documents: DocumentSync,
    /// Gmail mailbox scanned when the user asks for PDFs from email.
    #[serde(default)]
    pub gmail: GmailSettings,
}

/// Gmail login for the mailbox that receives invoice emails. Gmail requires an
/// app password (not the normal account password) when 2-step verification is on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct GmailSettings {
    pub account: Account,
}

/// Login for a remote service. An empty username means no account is set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Account {
    pub username: String,
    pub password: String,
}

/// Which invoices to pull from hoadondientu, and how often.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(default)]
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

/// Which submitted declarations to pull from dichvucong/thuedientu, and how
/// often. The declaration types are filtered on the tab itself, not here: every
/// declaration of the current month is small enough to read in one search.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct DocumentSync {
    pub account: Account,
    /// Minutes between runs. 0 = auto-sync off.
    pub auto_sync_minutes: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_company_starts_with_everything_selected() {
        let settings = CompanySettings::default();
        assert!(settings.invoices.sale && settings.invoices.buy);
        assert!(settings.invoices.e_invoice && settings.invoices.pos_invoice);
        assert_eq!(settings.invoices.auto_sync_minutes, 0);
        assert_eq!(settings.documents.auto_sync_minutes, 0);
        assert!(settings.documents.account.username.is_empty());
    }

    #[test]
    fn old_stored_settings_without_a_document_cadence_still_load() {
        let stored = r#"{"id":"c1","name":"Acme","settings":{"tax_code":"0101248141","invoices":{"account":{"username":"u","password":"p"},"sale":true,"buy":true,"e_invoice":true,"pos_invoice":false,"auto_sync_minutes":0},"documents":{"account":{"username":"d","password":"p"},"types":["TaxDocument"],"auto_sync_minutes":60}}}"#;
        let company: Company = serde_json::from_str(stored).expect("old settings load");
        assert_eq!(company.settings.documents.auto_sync_minutes, 60);
        assert_eq!(company.settings.documents.account.username, "d");
    }
}
