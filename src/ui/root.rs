use std::collections::HashMap;

use crate::application::{Workspace, WorkspaceTab};
use crate::domain::CompanyItemKind;
use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::dock::{
    DockArea, DockLayout, DockPlacement, DockSkin, PanelId, PanelStyle, panel_handle,
};
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable};
use gpui_kit::*;

use crate::ui::data_view::{DataViewPanel, PanelActivated, PanelClosed, ViewData};
use crate::ui::explorer::{ExplorerPanel, OpenTabRequested};

pub struct Root {
    dock_area: Entity<DockArea>,
    workspace: Workspace,
    open_panels: HashMap<WorkspaceTab, Entity<DataViewPanel>>,
    explorer: Entity<ExplorerPanel>,
    _subscriptions: Vec<Subscription>,
}

impl Root {
    pub fn new(workspace: Workspace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (dock_area, skin) = DockSkin::dock_area("workspace", Some(1), window, cx);
        skin.set_panel_style(PanelStyle::Auto, cx);
        skin.set_close_button_visible(true, cx);

        // Nothing is open until the user picks a company item in the explorer;
        // item data is loaded at that moment, so the center starts blank.
        let explorer = cx.new(|ecx| ExplorerPanel::new(workspace.groups(), ecx));
        let open_panels = HashMap::new();
        let center_tabs = DockLayout::tabs();

        dock_area.update(cx, |area, cx| {
            area.set_dock(
                DockPlacement::Left,
                DockLayout::tabs().panel_view(panel_handle(explorer.clone()), cx),
                window,
                cx,
            );
            area.set_dock_size(DockPlacement::Left, px(260.), window, cx);
            area.set_dock_collapsible(DockPlacement::Left, false, window, cx);

            area.set_center(center_tabs, window, cx);
        });

        let mut root = Root {
            dock_area,
            workspace,
            open_panels,
            explorer: explorer.clone(),
            _subscriptions: Vec::new(),
        };

        let sub_open = cx.subscribe_in(
            &explorer,
            window,
            |root, _, event: &OpenTabRequested, window, cx| {
                root.open_or_select_tab(event.0.clone(), window, cx);
            },
        );
        root._subscriptions.push(sub_open);

        root
    }

    /// Only called for a panel this root just created, so a panel never carries
    /// more than one set of subscriptions however often its tab is clicked.
    fn subscribe_panel(&mut self, panel: &Entity<DataViewPanel>, cx: &mut Context<Self>) {
        let sub_activated = cx.subscribe(panel, |root, _, event: &PanelActivated, cx| {
            root.explorer.update(cx, |exp, cx| {
                exp.set_active_target(Some(&event.0), cx);
            });
        });
        let sub_closed = cx.subscribe(panel, |root, _, event: &PanelClosed, cx| {
            root.open_panels.remove(&event.0);
            // The sidebar still has the closed tab selected, and its guard
            // ignores a repeat click on the same row. Clearing lets the row
            // open the tab again; a neighbouring panel re-selects itself a
            // frame later.
            root.explorer
                .update(cx, |exp, cx| exp.set_active_target(None, cx));
        });
        self._subscriptions.push(sub_activated);
        self._subscriptions.push(sub_closed);
    }

    pub fn open_or_select_tab(
        &mut self,
        tab: WorkspaceTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self.open_panels.get(&tab).cloned();
        let is_in_dock = existing.as_ref().is_some_and(|panel| {
            let id = PanelId::from(panel.entity_id());
            self.dock_area.read(cx).panel(id).is_some()
        });

        if let (Some(panel), true) = (existing, is_in_dock) {
            let id = PanelId::from(panel.entity_id());
            self.dock_area.update(cx, |area, cx| {
                area.select_panel(id, window, cx);
            });
            return;
        }

        let data = match tab.item_kind {
            CompanyItemKind::Invoices => {
                let rows = self.workspace.invoices_for_company(&tab.company_id);
                ViewData::invoices(rows, window, cx)
            }
            CompanyItemKind::Documents => {
                let rows = self.workspace.documents_for_company(&tab.company_id);
                ViewData::documents(rows, window, cx)
            }
        };

        let panel = cx.new(|cx| DataViewPanel::new(tab.clone(), data, cx));
        self.open_panels.insert(tab, panel.clone());
        self.dock_area.update(cx, |area, cx| {
            area.add_panel_view(
                panel_handle(panel.clone()),
                DockPlacement::Center,
                None,
                window,
                cx,
            );
        });
        self.subscribe_panel(&panel, cx);
    }
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();

        v_flex()
            .size_full()
            .children(self.workspace.error().map(|error| {
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .px_4()
                    .py_2()
                    .bg(theme.danger.opacity(0.12))
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .small()
                            .text_color(theme.danger),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(format!("Không tải được danh sách công ty: {error}")),
                    )
                    .into_any_element()
            }))
            .child(self.dock_area.clone())
    }
}

#[cfg(test)]
mod tests {
    // No `use super::*`: that glob pulls GPUI's `test` attribute in, which the
    // `#[gpui_kit::test]` expansion would then resolve back to.
    use super::{Root, ViewData};
    use crate::application::{
        CompanyRepository, DocumentRepository, InvoiceRepository, RepositoryResult, Workspace,
        WorkspaceTab,
    };
    use crate::domain::{
        Company, CompanyItemKind, Document, DocumentStatus, DocumentType, Invoice, InvoiceStatus,
    };
    use gpui_kit::TestAppContext;

    struct TestRepo;

    impl CompanyRepository for TestRepo {
        fn list(&self) -> RepositoryResult<Vec<Company>> {
            Ok(vec![Company::new("c1", "Acme")])
        }
    }

    impl InvoiceRepository for TestRepo {
        fn count(&self, _: &str) -> RepositoryResult<usize> {
            Ok(1)
        }
        fn list(&self, _: &str) -> RepositoryResult<Vec<Invoice>> {
            Ok(vec![Invoice {
                id: "i1".into(),
                company_id: "c1".into(),
                number: "1000".into(),
                symbol: "K25THA".into(),
                issued_on: chrono::NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
                partner_name: "CÔNG TY MOCK A".into(),
                partner_tax_code: "0109744141".into(),
                status: InvoiceStatus::New,
                total_vnd: 1_100_000,
            }])
        }
    }

    impl DocumentRepository for TestRepo {
        fn count(&self, _: &str) -> RepositoryResult<usize> {
            Ok(0)
        }
        fn list(&self, _: &str) -> RepositoryResult<Vec<Document>> {
            Ok(vec![Document {
                id: "d1".into(),
                company_id: "c1".into(),
                title: "Doc".into(),
                doc_type: DocumentType::Contract,
                created_at: chrono::NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
                file_size_kb: 245,
                status: DocumentStatus::Active,
            }])
        }
    }

    fn workspace() -> Workspace {
        Workspace::new(Box::new(TestRepo), Box::new(TestRepo), Box::new(TestRepo))
    }

    fn invoices_tab() -> WorkspaceTab {
        WorkspaceTab::new("c1", "Acme", CompanyItemKind::Invoices)
    }

    #[gpui_kit::test]
    fn reopening_a_closed_tab_builds_a_new_panel(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| Root::new(workspace(), window, cx));
        let tab = invoices_tab();

        let first = window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                // The sidebar shows the row it just opened.
                root.explorer.update(cx, |explorer, cx| {
                    explorer.set_active_target(Some(&tab), cx)
                });
                root.open_panels[&tab].entity_id()
            })
            .unwrap();

        // Close it the way the dock's close button does.
        window
            .update(cx, |root, window, cx| {
                let panel = root.open_panels[&tab].clone();
                root.dock_area
                    .update(cx, |area, cx| area.remove_panel(panel, window, cx));
            })
            .unwrap();
        assert!(
            window
                .update(cx, |root, _, _| root.open_panels.is_empty())
                .unwrap()
        );
        // The explorer must let go of the closed row, otherwise its guard
        // swallows the next click on it and the tab can never reopen.
        assert!(
            window
                .update(cx, |root, _, cx| root
                    .explorer
                    .update(cx, |explorer, _| explorer.selected_row()))
                .unwrap()
                .is_none()
        );

        let second = window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                root.open_panels[&tab].entity_id()
            })
            .unwrap();

        assert_ne!(first, second, "the reopened tab must be a fresh panel");
    }

    #[gpui_kit::test]
    fn clicking_an_open_tab_does_not_add_subscriptions(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| Root::new(workspace(), window, cx));
        let tab = invoices_tab();

        let after_first = window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                root._subscriptions.len()
            })
            .unwrap();

        for _ in 0..3 {
            window
                .update(cx, |root, window, cx| {
                    root.open_or_select_tab(tab.clone(), window, cx)
                })
                .unwrap();
        }

        assert_eq!(
            window
                .update(cx, |root, _, _| root._subscriptions.len())
                .unwrap(),
            after_first
        );
    }

    #[gpui_kit::test]
    fn a_failed_load_shows_an_error_panel_instead_of_an_empty_table(cx: &mut TestAppContext) {
        struct Failing;
        impl CompanyRepository for Failing {
            fn list(&self) -> RepositoryResult<Vec<Company>> {
                Ok(vec![Company::new("c1", "Acme")])
            }
        }
        impl InvoiceRepository for Failing {
            fn count(&self, _: &str) -> RepositoryResult<usize> {
                Ok(0)
            }
            fn list(&self, _: &str) -> RepositoryResult<Vec<Invoice>> {
                Err(crate::application::RepositoryError("db down".into()))
            }
        }
        impl DocumentRepository for Failing {
            fn count(&self, _: &str) -> RepositoryResult<usize> {
                Ok(0)
            }
            fn list(&self, _: &str) -> RepositoryResult<Vec<Document>> {
                Ok(vec![])
            }
        }

        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                Workspace::new(Box::new(Failing), Box::new(Failing), Box::new(Failing)),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |panel, cx| {
                    assert!(matches!(panel.data, ViewData::Failed(_)));
                    assert_eq!(panel.summary(cx).2, "Không tải được dữ liệu");
                });
            })
            .unwrap();
    }
}
