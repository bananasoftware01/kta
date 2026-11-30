use crate::domain::{Company, CompanyItem, CompanyItemKind, Document, Invoice};

/// Why a port call failed. Adapters map their own errors into this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepositoryError(pub String);

impl std::fmt::Display for RepositoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub type RepositoryResult<T> = Result<T, RepositoryError>;

/// Port for listing companies. Implemented by the infrastructure layer.
pub trait CompanyRepository {
    fn list(&self) -> RepositoryResult<Vec<Company>>;
}

/// Port for a company's invoices. `list` is only called when a tab opens.
pub trait InvoiceRepository {
    fn count(&self, company_id: &str) -> RepositoryResult<usize>;
    fn list(&self, company_id: &str) -> RepositoryResult<Vec<Invoice>>;
}

/// Port for a company's documents. `list` is only called when a tab opens.
pub trait DocumentRepository {
    fn count(&self, company_id: &str) -> RepositoryResult<usize>;
    fn list(&self, company_id: &str) -> RepositoryResult<Vec<Document>>;
}

/// An open tab in the database workspace representing an item (invoices or documents) of a company.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WorkspaceTab {
    pub company_id: String,
    pub company_name: String,
    pub item_kind: CompanyItemKind,
}

impl WorkspaceTab {
    pub fn new(
        company_id: impl Into<String>,
        company_name: impl Into<String>,
        item_kind: CompanyItemKind,
    ) -> Self {
        Self {
            company_id: company_id.into(),
            company_name: company_name.into(),
            item_kind,
        }
    }

    pub fn title(&self) -> String {
        format!("{} · {}", self.company_name, self.item_kind)
    }
}

/// Application state for the workspace: the company groups shown in the explorer
/// plus the ports used to load one company's items on demand.
///
/// Open tabs and their panels are the view's state; this type only knows what
/// the data source can answer.
pub struct Workspace {
    invoice_repo: Box<dyn InvoiceRepository>,
    document_repo: Box<dyn DocumentRepository>,
    groups: Vec<CompanyItem>,
    error: Option<RepositoryError>,
}

impl Workspace {
    pub fn new(
        company_repo: Box<dyn CompanyRepository>,
        invoice_repo: Box<dyn InvoiceRepository>,
        document_repo: Box<dyn DocumentRepository>,
    ) -> Self {
        // The company list is a snapshot, so the port is used here and dropped.
        match company_repo.list() {
            Ok(companies) => Self {
                groups: CompanyItem::build_groups(
                    &companies,
                    // Badges are cosmetic: a failed count shows 0. The table
                    // reports the real error when the tab is opened.
                    |company_id| invoice_repo.count(company_id).unwrap_or(0),
                    |company_id| document_repo.count(company_id).unwrap_or(0),
                ),
                invoice_repo,
                document_repo,
                error: None,
            },
            Err(error) => Self {
                groups: Vec::new(),
                invoice_repo,
                document_repo,
                error: Some(error),
            },
        }
    }

    pub fn groups(&self) -> &[CompanyItem] {
        &self.groups
    }

    /// Set when the company list could not be read at startup.
    pub fn error(&self) -> Option<&RepositoryError> {
        self.error.as_ref()
    }

    /// Fetch a company's invoices. Called only when a tab is opened.
    pub fn invoices_for_company(&self, company_id: &str) -> RepositoryResult<Vec<Invoice>> {
        self.invoice_repo.list(company_id)
    }

    /// Fetch a company's documents. Called only when a tab is opened.
    pub fn documents_for_company(&self, company_id: &str) -> RepositoryResult<Vec<Document>> {
        self.document_repo.list(company_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    #[derive(Default, Clone)]
    struct MockRepo {
        invoice_loads: Rc<Cell<usize>>,
        document_loads: Rc<Cell<usize>>,
        fail: bool,
    }

    impl CompanyRepository for MockRepo {
        fn list(&self) -> RepositoryResult<Vec<Company>> {
            if self.fail {
                return Err(RepositoryError("db down".into()));
            }
            Ok(vec![Company::new("c1", "Acme"), Company::new("c2", "Beta")])
        }
    }

    impl InvoiceRepository for MockRepo {
        fn count(&self, _: &str) -> RepositoryResult<usize> {
            Ok(0)
        }
        fn list(&self, _: &str) -> RepositoryResult<Vec<Invoice>> {
            if self.fail {
                return Err(RepositoryError("db down".into()));
            }
            self.invoice_loads.set(self.invoice_loads.get() + 1);
            Ok(vec![])
        }
    }

    impl DocumentRepository for MockRepo {
        fn count(&self, _: &str) -> RepositoryResult<usize> {
            Ok(0)
        }
        fn list(&self, _: &str) -> RepositoryResult<Vec<Document>> {
            if self.fail {
                return Err(RepositoryError("db down".into()));
            }
            self.document_loads.set(self.document_loads.get() + 1);
            Ok(vec![])
        }
    }

    /// A workspace over a mock repo, plus the counters that prove what got loaded.
    fn workspace() -> (Workspace, Rc<Cell<usize>>, Rc<Cell<usize>>) {
        let repo = MockRepo::default();
        let invoice_loads = repo.invoice_loads.clone();
        let document_loads = repo.document_loads.clone();
        let workspace = Workspace::new(
            Box::new(repo.clone()),
            Box::new(repo.clone()),
            Box::new(repo),
        );
        (workspace, invoice_loads, document_loads)
    }

    fn failing_workspace() -> Workspace {
        let repo = MockRepo {
            fail: true,
            ..MockRepo::default()
        };
        Workspace::new(
            Box::new(repo.clone()),
            Box::new(repo.clone()),
            Box::new(repo),
        )
    }

    #[test]
    fn startup_loads_companies_only() {
        let (workspace, invoice_loads, document_loads) = workspace();
        assert_eq!(workspace.groups().len(), 2);
        assert_eq!(workspace.error(), None);
        assert_eq!(invoice_loads.get(), 0);
        assert_eq!(document_loads.get(), 0);
    }

    #[test]
    fn item_lists_load_only_when_requested() {
        let (workspace, invoice_loads, document_loads) = workspace();
        workspace.invoices_for_company("c1").unwrap();
        assert_eq!(invoice_loads.get(), 1);
        assert_eq!(document_loads.get(), 0);
        workspace.documents_for_company("c1").unwrap();
        assert_eq!(document_loads.get(), 1);
    }

    #[test]
    fn company_failure_is_reported_instead_of_showing_an_empty_workspace() {
        let workspace = failing_workspace();
        assert_eq!(workspace.error(), Some(&RepositoryError("db down".into())));
        assert!(workspace.groups().is_empty());
    }

    #[test]
    fn item_failure_is_returned_to_the_caller() {
        let workspace = failing_workspace();
        assert_eq!(
            workspace.invoices_for_company("c1"),
            Err(RepositoryError("db down".into()))
        );
        assert_eq!(
            workspace.documents_for_company("c1"),
            Err(RepositoryError("db down".into()))
        );
    }
}
