use gpui_kit::base::dock::PanelId;
use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::dock::{
    BasePanel, DockPlacement, Panel, PanelControl, PanelEvent, panel_handle,
};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use kta::application::WorkspaceTab;
use kta::domain::{
    CompanyItemKind, Document, DocumentStatus, Invoice, InvoiceStatus, PaymentMethod,
};

pub struct PanelClosed(pub WorkspaceTab);
pub struct PanelActivated(pub WorkspaceTab);

pub struct InvoiceTableDelegate {
    pub data: Vec<Invoice>,
    pub columns: Vec<Column>,
}

impl InvoiceTableDelegate {
    pub fn new(data: Vec<Invoice>) -> Self {
        Self {
            data,
            columns: vec![
                Column::new("number", "Invoice #").width(140.),
                Column::new("issued_on", "Issue Date").width(120.),
                Column::new("status", "Status").width(120.),
                Column::new("payment_method", "Payment Method").width(160.),
                Column::new("amount", "Amount").width(140.).text_right(),
            ],
        }
    }
}

impl TableDelegate for InvoiceTableDelegate {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.data.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let row = &self.data[row_ix];

        match self.columns[col_ix].key.as_ref() {
            "number" => div()
                .font_weight(FontWeight::MEDIUM)
                .child(row.number.clone())
                .into_any_element(),
            "issued_on" => div().child(row.issued_on.to_string()).into_any_element(),
            "status" => {
                let (badge_bg, badge_fg) = match row.status {
                    InvoiceStatus::Paid => (
                        hsla(142.0 / 360.0, 0.7, 0.45, 0.15),
                        hsla(142.0 / 360.0, 0.7, 0.35, 1.0),
                    ),
                    InvoiceStatus::Pending => (
                        hsla(45.0 / 360.0, 0.9, 0.5, 0.15),
                        hsla(45.0 / 360.0, 0.9, 0.35, 1.0),
                    ),
                    InvoiceStatus::Unpaid => (hsla(0.0, 0.7, 0.5, 0.15), hsla(0.0, 0.7, 0.45, 1.0)),
                };
                div()
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .bg(badge_bg)
                    .text_color(badge_fg)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .child(row.status.to_string())
                    .into_any_element()
            }
            "payment_method" => match row.payment_method {
                PaymentMethod::CreditCard => "Credit Card",
                PaymentMethod::PayPal => "PayPal",
                PaymentMethod::BankTransfer => "Bank Transfer",
            }
            .to_string()
            .into_any_element(),
            "amount" => div()
                .w_full()
                .text_right()
                .font_weight(FontWeight::MEDIUM)
                .child(format!(
                    "${}.{:02}",
                    row.amount_cents / 100,
                    row.amount_cents % 100
                ))
                .into_any_element(),
            _ => div().into_any_element(),
        }
    }
}

pub struct DocumentTableDelegate {
    pub data: Vec<Document>,
    pub columns: Vec<Column>,
}

impl DocumentTableDelegate {
    pub fn new(data: Vec<Document>) -> Self {
        Self {
            data,
            columns: vec![
                Column::new("title", "Document Name").width(280.),
                Column::new("doc_type", "Type").width(150.),
                Column::new("created_at", "Date").width(120.),
                Column::new("file_size", "Size").width(100.),
                Column::new("status", "Status").width(130.),
            ],
        }
    }
}

impl TableDelegate for DocumentTableDelegate {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.data.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let row = &self.data[row_ix];

        match self.columns[col_ix].key.as_ref() {
            "title" => div()
                .font_weight(FontWeight::MEDIUM)
                .child(row.title.clone())
                .into_any_element(),
            "doc_type" => div().child(row.doc_type.to_string()).into_any_element(),
            "created_at" => div().child(row.created_at.to_string()).into_any_element(),
            "file_size" => div()
                .child(format!("{} KB", row.file_size_kb))
                .into_any_element(),
            "status" => {
                let (badge_bg, badge_fg) = match row.status {
                    DocumentStatus::Active | DocumentStatus::Verified => (
                        hsla(142.0 / 360.0, 0.7, 0.45, 0.15),
                        hsla(142.0 / 360.0, 0.7, 0.35, 1.0),
                    ),
                    DocumentStatus::PendingReview => (
                        hsla(45.0 / 360.0, 0.9, 0.5, 0.15),
                        hsla(45.0 / 360.0, 0.9, 0.35, 1.0),
                    ),
                    DocumentStatus::Archived => (
                        hsla(215.0 / 360.0, 0.2, 0.5, 0.15),
                        hsla(215.0 / 360.0, 0.2, 0.45, 1.0),
                    ),
                };
                div()
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .bg(badge_bg)
                    .text_color(badge_fg)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .child(row.status.to_string())
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }
}

/// An individual data view panel that integrates natively into the GPUI Kit Dock system.
///
/// Because this is a genuine dock panel, it participates in dock tab dragging, reordering,
/// splitting, zooming, and closing.
pub struct DataViewPanel {
    pub target: WorkspaceTab,
    focus_handle: FocusHandle,
    invoice_table_state: Option<Entity<TableState<InvoiceTableDelegate>>>,
    document_table_state: Option<Entity<TableState<DocumentTableDelegate>>>,
    invoices: Vec<Invoice>,
    documents: Vec<Document>,
}

impl DataViewPanel {
    pub fn new_invoices(
        target: WorkspaceTab,
        invoices: Vec<Invoice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let invoice_table_state =
            cx.new(|cx| TableState::new(InvoiceTableDelegate::new(invoices.clone()), window, cx));
        Self {
            target,
            focus_handle: cx.focus_handle(),
            invoice_table_state: Some(invoice_table_state),
            document_table_state: None,
            invoices,
            documents: Vec::new(),
        }
    }

    pub fn new_documents(
        target: WorkspaceTab,
        documents: Vec<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let document_table_state =
            cx.new(|cx| TableState::new(DocumentTableDelegate::new(documents.clone()), window, cx));
        Self {
            target,
            focus_handle: cx.focus_handle(),
            invoice_table_state: None,
            document_table_state: Some(document_table_state),
            invoices: Vec::new(),
            documents,
        }
    }
}

impl BasePanel for DataViewPanel {
    fn panel_name(&self) -> &'static str {
        "DataViewPanel"
    }

    fn closable(&self, _: &App) -> bool {
        true
    }

    fn zoomable(&self, _: &App) -> bool {
        true
    }

    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        if active {
            cx.emit(PanelActivated(self.target.clone()));
        }
    }

    fn on_removed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(PanelClosed(self.target.clone()));
    }
}

impl Panel for DataViewPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let icon = match self.target.item_kind {
            CompanyItemKind::Invoices => IconName::FileText,
            CompanyItemKind::Documents => IconName::File,
        };

        h_flex()
            .gap_1p5()
            .items_center()
            .child(Icon::new(icon).small().text_color(theme.primary))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.target.title()),
            )
    }

    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some(self.target.title().into())
    }

    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        Some(PanelControl::Toolbar)
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }
}

impl Render for DataViewPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let company_name = &self.target.company_name;

        let header = match self.target.item_kind {
            CompanyItemKind::Invoices => {
                let total_cents: u64 = self.invoices.iter().map(|i| i.amount_cents as u64).sum();
                let paid_count = self
                    .invoices
                    .iter()
                    .filter(|i| i.status == InvoiceStatus::Paid)
                    .count();
                let pending_count = self
                    .invoices
                    .iter()
                    .filter(|i| i.status == InvoiceStatus::Pending)
                    .count();
                let unpaid_count = self
                    .invoices
                    .iter()
                    .filter(|i| i.status == InvoiceStatus::Unpaid)
                    .count();

                h_flex()
                    .w_full()
                    .py_2()
                    .px_4()
                    .justify_between()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(format!("{company_name} · Invoices")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .bg(theme.muted)
                                    .text_color(theme.muted_foreground)
                                    .child(format!("{} records", self.invoices.len())),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .text_xs()
                            .child(
                                div()
                                    .text_color(theme.muted_foreground)
                                    .child(format!(
                                        "Paid: {paid_count}  |  Pending: {pending_count}  |  Unpaid: {unpaid_count}"
                                    )),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(format!(
                                        "Total: ${}.{:02}",
                                        total_cents / 100,
                                        total_cents % 100
                                    )),
                            ),
                    )
            }
            CompanyItemKind::Documents => {
                let total_size_kb: u32 = self.documents.iter().map(|d| d.file_size_kb).sum();

                h_flex()
                    .w_full()
                    .py_2()
                    .px_4()
                    .justify_between()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(format!("{company_name} · Documents")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .bg(theme.muted)
                                    .text_color(theme.muted_foreground)
                                    .child(format!("{} files", self.documents.len())),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("Total Size: {total_size_kb} KB")),
                    )
            }
        };

        let table_view = match (&self.invoice_table_state, &self.document_table_state) {
            (Some(state), _) => div()
                .flex_1()
                .size_full()
                .child(DataTable::new(state).stripe(true).bordered(false)),
            (_, Some(state)) => div()
                .flex_1()
                .size_full()
                .child(DataTable::new(state).stripe(true).bordered(false)),
            _ => div().flex_1().size_full(),
        };

        v_flex()
            .size_full()
            .bg(theme.background)
            .child(header)
            .child(table_view)
    }
}

impl Focusable for DataViewPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if let Some(state) = &self.invoice_table_state {
            state.focus_handle(cx)
        } else if let Some(state) = &self.document_table_state {
            state.focus_handle(cx)
        } else {
            self.focus_handle.clone()
        }
    }
}

impl EventEmitter<PanelEvent> for DataViewPanel {}
impl EventEmitter<PanelClosed> for DataViewPanel {}
impl EventEmitter<PanelActivated> for DataViewPanel {}

pub fn select_or_add_tab(
    dock_area: &Entity<gpui_kit::component::dock::DockArea>,
    open_panels: &mut std::collections::HashMap<WorkspaceTab, Entity<DataViewPanel>>,
    tab: WorkspaceTab,
    workspace: &kta::application::Workspace,
    window: &mut Window,
    cx: &mut App,
) -> Entity<DataViewPanel> {
    let existing = open_panels.get(&tab).cloned();
    let is_in_dock = existing.as_ref().is_some_and(|p| {
        let id = PanelId::from(p.entity_id());
        dock_area.read(cx).panel(id).is_some()
    });

    if let (Some(panel), true) = (existing, is_in_dock) {
        let id = PanelId::from(panel.entity_id());
        dock_area.update(cx, |area, cx| {
            area.select_panel(id, window, cx);
        });
        panel
    } else {
        let panel = match tab.item_kind {
            CompanyItemKind::Invoices => {
                let data = workspace.invoices_for_company(&tab.company_id);
                cx.new(|cx| DataViewPanel::new_invoices(tab.clone(), data, window, cx))
            }
            CompanyItemKind::Documents => {
                let data = workspace.documents_for_company(&tab.company_id);
                cx.new(|cx| DataViewPanel::new_documents(tab.clone(), data, window, cx))
            }
        };
        open_panels.insert(tab, panel.clone());

        dock_area.update(cx, |area, cx| {
            area.add_panel_view(
                panel_handle(panel.clone()),
                DockPlacement::Center,
                None,
                window,
                cx,
            );
        });
        panel
    }
}
