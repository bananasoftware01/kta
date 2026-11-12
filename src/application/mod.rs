use crate::domain::{Company, CompanyItem, CompanyItemKind, Document, Invoice};

/// Port for retrieving workspace data. Implemented by the infrastructure layer.
pub trait WorkspaceRepository {
    fn list_companies(&self) -> Vec<Company>;
    fn list_invoices(&self) -> Vec<Invoice>;
    fn list_documents(&self) -> Vec<Document>;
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

/// Application state for the workspace. Coordinates domain entities and tracks user view tabs.
#[derive(Debug, PartialEq, Eq)]
pub struct Workspace {
    companies: Vec<Company>,
    invoices: Vec<Invoice>,
    documents: Vec<Document>,
    groups: Vec<CompanyItem>,
    tabs: Vec<WorkspaceTab>,
    active_tab_index: Option<usize>,
}

impl Workspace {
    pub fn new(companies: Vec<Company>, invoices: Vec<Invoice>, documents: Vec<Document>) -> Self {
        let groups = CompanyItem::build_groups(&companies, &invoices, &documents);
        let mut ws = Self {
            companies,
            invoices,
            documents,
            groups,
            tabs: Vec::new(),
            active_tab_index: None,
        };

        // Open first company's invoices tab initially if available
        if let Some(first) = ws.companies.first() {
            ws.open_tab(WorkspaceTab::new(
                first.id.clone(),
                first.name.clone(),
                CompanyItemKind::Invoices,
            ));
        }

        ws
    }

    pub fn groups(&self) -> &[CompanyItem] {
        &self.groups
    }

    pub fn companies(&self) -> &[Company] {
        &self.companies
    }

    pub fn tabs(&self) -> &[WorkspaceTab] {
        &self.tabs
    }

    pub fn active_tab_index(&self) -> Option<usize> {
        self.active_tab_index
    }

    pub fn active_tab(&self) -> Option<&WorkspaceTab> {
        self.active_tab_index.and_then(|ix| self.tabs.get(ix))
    }

    /// Open an item. If a tab for this item is already open, activate it;
    /// otherwise add a new tab and make it active.
    pub fn open_tab(&mut self, tab: WorkspaceTab) {
        if let Some(pos) = self.tabs.iter().position(|t| *t == tab) {
            self.active_tab_index = Some(pos);
        } else {
            self.tabs.push(tab);
            self.active_tab_index = Some(self.tabs.len() - 1);
        }
    }

    /// Select an open tab by index.
    pub fn select_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active_tab_index = Some(index);
        }
    }

    /// Close an open tab by index. Adjusts the active tab index if needed.
    pub fn close_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.tabs.remove(index);
            if self.tabs.is_empty() {
                self.active_tab_index = None;
            } else if let Some(active) = self.active_tab_index {
                if active >= self.tabs.len() {
                    self.active_tab_index = Some(self.tabs.len() - 1);
                } else if active > index {
                    self.active_tab_index = Some(active - 1);
                }
            }
        }
    }

    pub fn invoices_for_company(&self, company_id: &str) -> Vec<Invoice> {
        self.invoices
            .iter()
            .filter(|inv| inv.company_id == company_id)
            .cloned()
            .collect()
    }

    pub fn documents_for_company(&self, company_id: &str) -> Vec<Document> {
        self.documents
            .iter()
            .filter(|doc| doc.company_id == company_id)
            .cloned()
            .collect()
    }
}

/// Use case: loads repository data and initializes the workspace state.
pub struct LoadWorkspace<'a> {
    repository: &'a dyn WorkspaceRepository,
}

impl<'a> LoadWorkspace<'a> {
    pub fn new(repository: &'a dyn WorkspaceRepository) -> Self {
        Self { repository }
    }

    pub fn execute(&self) -> Workspace {
        let companies = self.repository.list_companies();
        let invoices = self.repository.list_invoices();
        let documents = self.repository.list_documents();
        Workspace::new(companies, invoices, documents)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockRepo;

    impl WorkspaceRepository for MockRepo {
        fn list_companies(&self) -> Vec<Company> {
            vec![Company::new("c1", "Acme"), Company::new("c2", "Beta")]
        }
        fn list_invoices(&self) -> Vec<Invoice> {
            vec![]
        }
        fn list_documents(&self) -> Vec<Document> {
            vec![]
        }
    }

    #[test]
    fn loads_workspace_and_initializes_first_tab() {
        let workspace = LoadWorkspace::new(&MockRepo).execute();
        assert_eq!(workspace.tabs().len(), 1);
        assert_eq!(workspace.active_tab_index(), Some(0));
        assert_eq!(
            workspace.active_tab(),
            Some(&WorkspaceTab::new("c1", "Acme", CompanyItemKind::Invoices))
        );
    }

    #[test]
    fn opening_new_tab_appends_and_activates() {
        let mut workspace = LoadWorkspace::new(&MockRepo).execute();
        let new_tab = WorkspaceTab::new("c2", "Beta", CompanyItemKind::Invoices);
        workspace.open_tab(new_tab.clone());

        assert_eq!(workspace.tabs().len(), 2);
        assert_eq!(workspace.active_tab_index(), Some(1));
        assert_eq!(workspace.active_tab(), Some(&new_tab));
    }

    #[test]
    fn opening_existing_tab_reuses_and_activates_without_duplicate() {
        let mut workspace = LoadWorkspace::new(&MockRepo).execute();
        let tab2 = WorkspaceTab::new("c2", "Beta", CompanyItemKind::Invoices);
        workspace.open_tab(tab2);
        assert_eq!(workspace.active_tab_index(), Some(1));

        // Re-open tab 1
        let tab1 = WorkspaceTab::new("c1", "Acme", CompanyItemKind::Invoices);
        workspace.open_tab(tab1);

        assert_eq!(workspace.tabs().len(), 2);
        assert_eq!(workspace.active_tab_index(), Some(0));
    }

    #[test]
    fn closing_tabs_adjusts_active_index_properly() {
        let mut workspace = LoadWorkspace::new(&MockRepo).execute();
        let tab2 = WorkspaceTab::new("c2", "Beta", CompanyItemKind::Invoices);
        let tab3 = WorkspaceTab::new("c2", "Beta", CompanyItemKind::Documents);
        workspace.open_tab(tab2);
        workspace.open_tab(tab3);
        assert_eq!(workspace.tabs().len(), 3);
        assert_eq!(workspace.active_tab_index(), Some(2));

        // Close the active last tab
        workspace.close_tab(2);
        assert_eq!(workspace.tabs().len(), 2);
        assert_eq!(workspace.active_tab_index(), Some(1));

        // Close remaining tabs
        workspace.close_tab(0);
        assert_eq!(workspace.tabs().len(), 1);
        assert_eq!(workspace.active_tab_index(), Some(0));

        workspace.close_tab(0);
        assert_eq!(workspace.tabs().len(), 0);
        assert_eq!(workspace.active_tab_index(), None);
    }
}
