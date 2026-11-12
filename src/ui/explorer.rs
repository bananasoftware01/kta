use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::base::{TreeItem, TreeState, h_flex};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::list::ListItem;
use gpui_kit::component::tree::Tree;
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable};
use gpui_kit::*;

use kta::application::WorkspaceTab;
use kta::domain::{CompanyItem, CompanyItemKind};

pub struct OpenTabRequested(pub WorkspaceTab);

pub struct ExplorerPanel {
    focus_handle: FocusHandle,
    tree_state: Entity<TreeState>,
    current_selection: Rc<RefCell<Option<SharedString>>>,
    _selection_subscription: Subscription,
}

impl ExplorerPanel {
    pub fn new(
        companies: &[CompanyItem],
        active_tab: Option<&WorkspaceTab>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut target_by_id = HashMap::new();
        let mut items = Vec::new();

        let mut is_first_company = true;

        for company in companies {
            let inv_id: SharedString = format!("{}:invoices", company.company.id).into();
            let doc_id: SharedString = format!("{}:documents", company.company.id).into();

            let inv_target = WorkspaceTab::new(
                company.company.id.clone(),
                company.company.name.clone(),
                CompanyItemKind::Invoices,
            );
            let doc_target = WorkspaceTab::new(
                company.company.id.clone(),
                company.company.name.clone(),
                CompanyItemKind::Documents,
            );

            target_by_id.insert(inv_id.clone(), inv_target);
            target_by_id.insert(doc_id.clone(), doc_target);

            let company_item = TreeItem::new(
                format!("company:{}", company.company.id),
                company.company.name.clone(),
            )
            .expanded(is_first_company)
            .child(TreeItem::new(
                inv_id,
                format!("Invoices ({})", company.invoice_count),
            ))
            .child(TreeItem::new(
                doc_id,
                format!("Documents ({})", company.document_count),
            ));

            items.push(company_item);

            is_first_company = false;
        }

        let initial_id: Option<SharedString> = active_tab.map(|t| match t.item_kind {
            CompanyItemKind::Invoices => format!("{}:invoices", t.company_id).into(),
            CompanyItemKind::Documents => format!("{}:documents", t.company_id).into(),
        });

        let current_selection = Rc::new(RefCell::new(initial_id.clone()));
        let tree_state = cx.new(|cx| {
            let mut state = TreeState::new(cx).items(items);
            if let Some(ref id) = initial_id {
                let ix = state.index_of(id);
                state.set_selected_index(ix, cx);
            }
            state
        });

        let current_sel = current_selection.clone();
        let targets = target_by_id.clone();
        let subscription = cx.observe(&tree_state, move |_, state, cx| {
            let selected_id = state.read(cx).selected_item().map(|item| item.id.clone());
            if selected_id != *current_sel.borrow() {
                *current_sel.borrow_mut() = selected_id.clone();
                if let Some(target) = selected_id.as_ref().and_then(|id| targets.get(id)) {
                    cx.emit(OpenTabRequested(target.clone()));
                }
            }
        });

        Self {
            focus_handle: cx.focus_handle(),
            tree_state,
            current_selection,
            _selection_subscription: subscription,
        }
    }

    pub fn set_active_target(&mut self, target: Option<&WorkspaceTab>, cx: &mut Context<Self>) {
        let id: Option<SharedString> = target.map(|t| match t.item_kind {
            CompanyItemKind::Invoices => format!("{}:invoices", t.company_id).into(),
            CompanyItemKind::Documents => format!("{}:documents", t.company_id).into(),
        });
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
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Tree::new(&self.tree_state, move |ix, entry, selected, _window, cx| {
            let theme = cx.theme();
            let is_folder = entry.is_folder();
            let depth = entry.depth();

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

            ListItem::new(ix)
                .selected(selected)
                .w_full()
                .py_0p5()
                .px_1()
                .child(
                    h_flex()
                        .w_full()
                        .gap_1p5()
                        .items_center()
                        .pl(px(6. + 16. * depth as f32))
                        .child(chevron)
                        .child(icon)
                        .child(
                            div()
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
                                .child(entry.item().label.clone()),
                        ),
                )
        })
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
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .gap_1p5()
            .items_center()
            .child(
                Icon::new(IconName::Building2)
                    .small()
                    .text_color(theme.primary),
            )
            .child("Companies")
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

impl Focusable for ExplorerPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
