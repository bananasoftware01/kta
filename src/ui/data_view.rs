use crate::application::{RepositoryError, RepositoryResult, WorkspaceTab};
use crate::domain::{CompanyItemKind, Document, Invoice, format_vnd};
use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::ui::document_table::DocumentTableDelegate;
use crate::ui::invoice_table::InvoiceTableDelegate;

pub struct PanelClosed(pub WorkspaceTab);
pub struct PanelActivated(pub WorkspaceTab);

/// What a panel shows: one loaded table, or why loading failed.
pub enum ViewData {
    Invoices(Entity<TableState<InvoiceTableDelegate>>),
    Documents(Entity<TableState<DocumentTableDelegate>>),
    Failed(RepositoryError),
}

impl ViewData {
    pub fn invoices(
        rows: RepositoryResult<Vec<Invoice>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        match rows {
            Ok(rows) => Self::Invoices(
                cx.new(|cx| TableState::new(InvoiceTableDelegate::new(rows), window, cx)),
            ),
            Err(error) => Self::Failed(error),
        }
    }

    pub fn documents(
        rows: RepositoryResult<Vec<Document>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        match rows {
            Ok(rows) => Self::Documents(
                cx.new(|cx| TableState::new(DocumentTableDelegate::new(rows), window, cx)),
            ),
            Err(error) => Self::Failed(error),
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
    pub(crate) data: ViewData,
}

impl DataViewPanel {
    pub fn new(target: WorkspaceTab, data: ViewData, cx: &mut Context<Self>) -> Self {
        Self {
            target,
            focus_handle: cx.focus_handle(),
            data,
        }
    }

    /// Count badge, optional note, and the right-hand summary, read from the
    /// one copy of the rows the table delegate owns.
    pub(crate) fn summary(&self, cx: &App) -> (String, Option<&'static str>, String) {
        match &self.data {
            ViewData::Invoices(state) => {
                let delegate = state.read(cx).delegate();
                (
                    format!("{} hóa đơn", delegate.count()),
                    Some("Dữ liệu mẫu · Chưa hỗ trợ tải tệp"),
                    format!("Tổng tiền: {} ₫", format_vnd(delegate.total_vnd())),
                )
            }
            ViewData::Documents(state) => {
                let delegate = state.read(cx).delegate();
                (
                    format!("{} files", delegate.count()),
                    None,
                    format!("Total Size: {} KB", delegate.total_size_kb()),
                )
            }
            ViewData::Failed(_) => ("—".into(), None, "Không tải được dữ liệu".into()),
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
        let (count_label, note, summary) = self.summary(cx);

        let header = h_flex()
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
                            .child(format!(
                                "{} · {}",
                                self.target.company_name, self.target.item_kind
                            )),
                    )
                    .child(
                        div()
                            .text_xs()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .bg(theme.muted)
                            .text_color(theme.muted_foreground)
                            .child(count_label),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .text_xs()
                    .children(note.map(|note| {
                        div()
                            .text_color(theme.muted_foreground)
                            .child(note)
                            .into_any_element()
                    }))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(summary),
                    ),
            );

        let body: AnyElement = match &self.data {
            ViewData::Invoices(state) => DataTable::new(state)
                .stripe(true)
                .bordered(false)
                .into_any_element(),
            ViewData::Documents(state) => DataTable::new(state)
                .stripe(true)
                .bordered(false)
                .into_any_element(),
            ViewData::Failed(error) => v_flex()
                .size_full()
                .p_6()
                .gap_2()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(Icon::new(IconName::TriangleAlert).text_color(theme.danger))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child("Không tải được dữ liệu"),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(error.to_string()),
                )
                .into_any_element(),
        };

        v_flex()
            .size_full()
            .bg(theme.background)
            .child(header)
            .child(div().flex_1().size_full().child(body))
    }
}

impl Focusable for DataViewPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.data {
            ViewData::Invoices(state) => state.focus_handle(cx),
            ViewData::Documents(state) => state.focus_handle(cx),
            ViewData::Failed(_) => self.focus_handle.clone(),
        }
    }
}

impl EventEmitter<PanelEvent> for DataViewPanel {}
impl EventEmitter<PanelClosed> for DataViewPanel {}
impl EventEmitter<PanelActivated> for DataViewPanel {}
