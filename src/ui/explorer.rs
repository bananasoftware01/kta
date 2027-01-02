use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::base::{TreeItem, TreeState, h_flex, v_flex};
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent, TitleStyle};
use gpui_kit::component::list::ListItem;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::tree::Tree;
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::application::WorkspaceTab;
use crate::domain::{Company, CompanyItem, CompanyItemKind, InvoiceSide};

pub struct OpenTabRequested(pub WorkspaceTab);

/// The "new company" button was clicked.
pub struct NewCompanyRequested;

/// A company row asked for its settings dialog.
pub struct EditCompanyRequested(pub Company);

/// The tree row id for a tab. Built here only, so the explorer and its
/// programmatic selection can never disagree about the format.
fn node_id(target: &WorkspaceTab) -> SharedString {
    let suffix = match target.item_kind {
        CompanyItemKind::Invoices(InvoiceSide::Sold) => "sold",
        CompanyItemKind::Invoices(InvoiceSide::Purchase) => "purchase",
        CompanyItemKind::Documents => "documents",
        CompanyItemKind::Reports => "reports",
    };
    format!("{}:{suffix}", target.company_id).into()
}

/// The hover hint for a tree row: what the row gets and from where.
fn row_tooltip(id: &str, label: &str) -> String {
    if id.starts_with("company:") {
        return label.to_string();
    }
    if id.ends_with(":invoices") {
        return "Hóa đơn điện tử tải từ hoadondientu.gdt.gov.vn".into();
    }
    if id.ends_with(":sold") {
        return "Hóa đơn bán ra tải từ hoadondientu.gdt.gov.vn".into();
    }
    if id.ends_with(":purchase") {
        return "Hóa đơn mua vào tải từ hoadondientu.gdt.gov.vn".into();
    }
    if id.ends_with(":documents") {
        return "Tờ khai đã nộp tải từ Cổng Dịch vụ công (dichvucong.gdt.gov.vn) và Thuế điện tử".into();
    }
    if id.ends_with(":reports") {
        return "Tạo và xuất báo cáo thuế (01/GTGT, 01/CNKD, PL142…)".into();
    }
    label.to_string()
}

/// The row that holds both invoice books; it opens no tab itself.
fn invoices_node_id(company_id: &str) -> SharedString {
    format!("{company_id}:invoices").into()
}

pub struct ExplorerPanel {
    focus_handle: FocusHandle,
    tree_state: Entity<TreeState>,
    current_selection: Rc<RefCell<Option<SharedString>>>,
    /// Row id -> tab, shared with the tree observer so a rebuild can swap it.
    targets: Rc<RefCell<HashMap<SharedString, WorkspaceTab>>>,
    /// Company per id, for the row's settings button.
    companies: HashMap<String, Company>,
    _selection_subscription: Subscription,
}

/// Builds one root row per company: invoices split into the two books, then
/// documents. `expand` names the company to open; otherwise the first is.
fn tree_items(
    companies: &[CompanyItem],
    targets: &mut HashMap<SharedString, WorkspaceTab>,
    expand: Option<&str>,
) -> Vec<TreeItem> {
    companies
        .iter()
        .enumerate()
        .map(|(ix, company)| {
            let mut invoices = TreeItem::new(
                invoices_node_id(&company.company.id),
                format!("Hóa đơn ({})", company.invoice_count()),
            )
            // Open by default: the two books are the point of this level.
            .expanded(true);

            for kind in CompanyItemKind::INVOICES {
                let target = WorkspaceTab::new(
                    company.company.id.clone(),
                    company.company.name.clone(),
                    kind,
                );
                let id = node_id(&target);
                targets.insert(id.clone(), target);
                invoices = invoices.child(TreeItem::new(
                    id,
                    format!("{} ({})", kind, company.count(kind)),
                ));
            }

            let documents = WorkspaceTab::new(
                company.company.id.clone(),
                company.company.name.clone(),
                CompanyItemKind::Documents,
            );
            let documents_id = node_id(&documents);
            targets.insert(documents_id.clone(), documents);

            let reports = WorkspaceTab::new(
                company.company.id.clone(),
                company.company.name.clone(),
                CompanyItemKind::Reports,
            );
            let reports_id = node_id(&reports);
            targets.insert(reports_id.clone(), reports);

            let expanded = match expand {
                Some(id) => id == company.company.id,
                None => ix == 0,
            };

            TreeItem::new(
                format!("company:{}", company.company.id),
                company.company.name.clone(),
            )
            .expanded(expanded)
            .child(invoices)
            .child(TreeItem::new(
                documents_id,
                format!("Tờ khai ({})", company.document_count),
            ))
            .child(TreeItem::new(reports_id, "Báo cáo".to_string()))
        })
        .collect()
}

impl ExplorerPanel {
    pub fn new(companies: &[CompanyItem], cx: &mut Context<Self>) -> Self {
        let mut target_by_id = HashMap::new();
        let items = tree_items(companies, &mut target_by_id, None);

        let current_selection = Rc::new(RefCell::new(None));
        let targets = Rc::new(RefCell::new(target_by_id));
        let tree_state = cx.new(|cx| TreeState::new(cx).items(items));

        let current_sel = current_selection.clone();
        let observed_targets = targets.clone();
        let subscription = cx.observe(&tree_state, move |_, state, cx| {
            let selected_id = state.read(cx).selected_item().map(|item| item.id.clone());
            if selected_id != *current_sel.borrow() {
                *current_sel.borrow_mut() = selected_id.clone();
                let target = selected_id
                    .as_ref()
                    .and_then(|id| observed_targets.borrow().get(id).cloned());
                if let Some(target) = target {
                    cx.emit(OpenTabRequested(target));
                }
            }
        });

        Self {
            focus_handle: cx.focus_handle(),
            tree_state,
            current_selection,
            targets,
            companies: companies
                .iter()
                .map(|item| (item.company.id.clone(), item.company.clone()))
                .collect(),
            _selection_subscription: subscription,
        }
    }

    /// Rebuilds the tree after the company list changed. The active row is
    /// kept when it still exists, and `expand` opens a company (a new one, or
    /// the one that was just edited).
    pub fn set_companies(
        &mut self,
        companies: &[CompanyItem],
        expand: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let mut targets = HashMap::new();
        let items = tree_items(companies, &mut targets, expand);
        *self.targets.borrow_mut() = targets;
        self.companies = companies
            .iter()
            .map(|item| (item.company.id.clone(), item.company.clone()))
            .collect();

        let selected = self.current_selection.borrow().clone();
        self.tree_state.update(cx, |state, cx| {
            state.set_items(items, cx);
            let index = selected.and_then(|id| state.index_of(&id));
            state.set_selected_index(index, cx);
        });
    }

    /// The row the explorer currently shows as selected, if any.
    #[cfg(test)]
    pub(crate) fn selected_row(&self) -> Option<SharedString> {
        self.current_selection.borrow().clone()
    }

    /// Whether the tree currently shows a row with this id.
    #[cfg(test)]
    pub(crate) fn has_row(&self, id: &str, cx: &App) -> bool {
        self.tree_state.read(cx).index_of(&id.into()).is_some()
    }

    pub fn set_active_target(&mut self, target: Option<&WorkspaceTab>, cx: &mut Context<Self>) {
        let id: Option<SharedString> = target.map(node_id);
        *self.current_selection.borrow_mut() = id.clone();
        self.tree_state.update(cx, |state, cx| {
            if let Some(ref shared_id) = id {
                let ix = state.index_of(shared_id);
                state.set_selected_index(ix, cx);
            } else {
                state.set_selected_index(None, cx);
            }
        });
    }
}

impl Render for ExplorerPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = cx.entity();
        let companies = self.companies.clone();
        let targets = self.targets.clone();
        let theme = cx.theme();
        v_flex()
            .size_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(div().flex_1().min_h_0().pt_1().child(Tree::new(
                &self.tree_state,
                move |ix, entry, selected, _window, cx| {
                    let theme = cx.theme();
                    let is_folder = entry.is_folder();
                    let depth = entry.depth();
                    let company = (depth == 0)
                        .then(|| entry.item().id.strip_prefix("company:"))
                        .flatten()
                        .and_then(|id| companies.get(id).cloned());

                    let chevron = if is_folder {
                        Icon::new(if entry.is_expanded() {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .xsmall()
                        .text_color(theme.muted_foreground)
                        .into_any_element()
                    } else {
                        div().w(px(14.)).flex_shrink_0().into_any_element()
                    };

                    let icon = if depth == 0 {
                        Icon::new(IconName::Building2)
                            .small()
                            .text_color(theme.primary)
                            .into_any_element()
                    } else if entry.item().id.ends_with(":invoices") {
                        Icon::new(IconName::FileText)
                            .small()
                            .text_color(if selected {
                                theme.primary
                            } else {
                                theme.muted_foreground
                            })
                            .into_any_element()
                    } else {
                        Icon::new(IconName::File)
                            .small()
                            .text_color(if selected {
                                theme.primary
                            } else {
                                theme.muted_foreground
                            })
                            .into_any_element()
                    };

                    // The tree opens a row only when its selection *changes*,
                    // so a row already showing as selected needs a click of its
                    // own: this is how "back to the list" works while a detail
                    // has the keyboard.
                    let target = targets.borrow().get(&entry.item().id).cloned();
                    let list_clicked = panel.clone();

                    ListItem::new(ix)
                        .selected(selected)
                        .w_full()
                        .py_0p5()
                        .px_1()
                        .when_some(target, |row, target| {
                            row.on_click(move |_, _, cx| {
                                list_clicked
                                    .update(cx, |_, cx| cx.emit(OpenTabRequested(target.clone())))
                            })
                        })
                        .child(
                            h_flex()
                                .w_full()
                                .gap_1p5()
                                .items_center()
                                .pl(px(6. + 16. * depth as f32))
                                .child(chevron)
                                .child(icon)
                                .child({
                                    let hint =
                                        row_tooltip(&entry.item().id, &entry.item().label);
                                    div()
                                        .id(SharedString::from(format!(
                                            "tree-label-{}",
                                            entry.item().id
                                        )))
                                        .flex_1()
                                        .min_w_0()
                                        .text_sm()
                                        .text_color(if selected || depth == 0 {
                                            theme.foreground
                                        } else {
                                            theme.muted_foreground
                                        })
                                        .font_weight(if depth == 0 {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .truncate()
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(hint.clone()).build(window, cx)
                                        })
                                        .child(entry.item().label.clone())
                                })
                                .when_some(company, |row, company| {
                                    let panel = panel.clone();
                                    let label = format!("Sửa thông tin {}", company.name);
                                    let company_clicked = company.clone();
                                    row.child(
                                    Button::new(format!("edit-company-{}", company.id))
                                        .xsmall()
                                        .with_variant(ButtonVariant::Ghost)
                                        .icon(IconName::Settings)
                                        .tooltip(
                                            "Tên, tài khoản, tệp và lịch tải dữ liệu của công ty",
                                        )
                                        .accessibility_label(label)
                                        .on_click(move |_, _, cx| {
                                            panel.update(cx, |_, cx| {
                                                cx.emit(EditCompanyRequested(
                                                    company_clicked.clone(),
                                                ))
                                            })
                                        }),
                                )
                                }),
                        )
                },
            )))
    }
}

impl BasePanel for ExplorerPanel {
    fn panel_name(&self) -> &'static str {
        "Companies"
    }

    fn closable(&self, _: &App) -> bool {
        false
    }

    fn zoomable(&self, _: &App) -> bool {
        false
    }
}

impl Panel for ExplorerPanel {
    fn title_style(&self, cx: &App) -> Option<TitleStyle> {
        let theme = cx.theme();
        Some(TitleStyle {
            background: theme.sidebar,
            foreground: theme.sidebar_foreground,
        })
    }

    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        h_flex().gap_1p5().items_center().child("Công ty")
    }

    /// The one action this panel has: adding a company. It sits in the title
    /// bar, so the list starts at the tree's first row.
    fn toolbar_buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<Vec<Button>> {
        Some(vec![
            Button::new("new-company")
                .icon(IconName::Plus)
                .accessibility_label("Thêm công ty và đặt mật khẩu máy chủ")
                .tooltip("Thêm công ty và đặt mật khẩu máy chủ")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(NewCompanyRequested))),
        ])
    }

    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        None
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }
}

impl EventEmitter<PanelEvent> for ExplorerPanel {}
impl EventEmitter<OpenTabRequested> for ExplorerPanel {}
impl EventEmitter<NewCompanyRequested> for ExplorerPanel {}
impl EventEmitter<EditCompanyRequested> for ExplorerPanel {}

impl Focusable for ExplorerPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{invoices_node_id, node_id, row_tooltip, tree_items};
    use crate::application::WorkspaceTab;
    use crate::domain::{Company, CompanyItem, CompanyItemKind, InvoiceSide};
    use std::collections::HashMap;

    fn group(sold: usize, purchase: usize, documents: usize) -> CompanyItem {
        CompanyItem {
            company: Company::new("c1", "Acme"),
            sold_count: sold,
            purchase_count: purchase,
            document_count: documents,
        }
    }

    #[test]
    fn a_company_lists_the_two_books_under_invoices() {
        let mut targets = HashMap::new();
        let items = tree_items(&[group(12, 34, 5)], &mut targets, None);

        assert_eq!(items.len(), 1, "one company");
        let company = &items[0];
        assert_eq!(company.label, "Acme");
        let invoices = &company.children[0];
        assert_eq!(invoices.id, invoices_node_id("c1"));
        assert_eq!(invoices.label, "Hóa đơn (46)");
        assert_eq!(invoices.children.len(), 2, "the two books, not one table");
        assert_eq!(invoices.children[0].label, "Hóa đơn Bán ra (12)");
        assert_eq!(invoices.children[1].label, "Hóa đơn Mua vào (34)");
        assert_eq!(company.children[1].label, "Tờ khai (5)");

        // Each book opens its own tab; the folders above them open none.
        let sold = WorkspaceTab::new("c1", "Acme", CompanyItemKind::Invoices(InvoiceSide::Sold));
        let purchase = WorkspaceTab::new(
            "c1",
            "Acme",
            CompanyItemKind::Invoices(InvoiceSide::Purchase),
        );
        assert_eq!(targets[&node_id(&sold)], sold);
        assert_eq!(targets[&node_id(&purchase)], purchase);
        assert_eq!(
            targets.len(),
            4,
            "two books, documents and reports, nothing for the folders"
        );
        assert_eq!(company.children[2].label, "Báo cáo");
        assert_eq!(
            row_tooltip(&invoices.id, &invoices.label),
            "Hóa đơn điện tử tải từ hoadondientu.gdt.gov.vn"
        );
        assert!(row_tooltip(&company.children[1].id, "Tờ khai (5)").contains("dichvucong"));
        assert!(row_tooltip(&invoices.children[0].id, "Hóa đơn Bán ra (12)")
            .contains("hoadondientu.gdt.gov.vn"));
        assert!(row_tooltip(&company.children[2].id, "Báo cáo").contains("báo cáo thuế"));
    }
}
