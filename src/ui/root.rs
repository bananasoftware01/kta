use std::collections::HashMap;

use gpui_kit::component::dock::{
    DockArea, DockLayout, DockPlacement, DockSkin, PanelStyle, panel_handle,
};
use gpui_kit::*;
use kta::application::{Workspace, WorkspaceTab};
use kta::domain::CompanyItemKind;

use crate::ui::explorer::{ExplorerPanel, OpenTabRequested};
use crate::ui::table::{DataViewPanel, PanelActivated, PanelClosed, select_or_add_tab};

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
        skin.set_panel_style(PanelStyle::TabBar, cx);
        skin.set_close_button_visible(true, cx);

        let initial_tab = workspace.active_tab().cloned();
        let explorer =
            cx.new(|ecx| ExplorerPanel::new(workspace.groups(), initial_tab.as_ref(), ecx));

        let mut open_panels = HashMap::new();
        let mut center_tabs = DockLayout::tabs();
        let mut initial_panel_entities = Vec::new();

        // Seed initial tabs into the dock system (e.g. Invoices and Documents for first company)
        // so that multiple tabs are immediately visible, draggable, and reorderable.
        if let Some(first_comp) = workspace.companies().first() {
            let inv_tab = WorkspaceTab::new(
                first_comp.id.clone(),
                first_comp.name.clone(),
                CompanyItemKind::Invoices,
            );
            let inv_data = workspace.invoices_for_company(&first_comp.id);
            let inv_panel =
                cx.new(|cx| DataViewPanel::new_invoices(inv_tab.clone(), inv_data, window, cx));
            open_panels.insert(inv_tab, inv_panel.clone());
            center_tabs = center_tabs.panel_view(panel_handle(inv_panel.clone()), cx);
            initial_panel_entities.push(inv_panel);

            let doc_tab = WorkspaceTab::new(
                first_comp.id.clone(),
                first_comp.name.clone(),
                CompanyItemKind::Documents,
            );
            let doc_data = workspace.documents_for_company(&first_comp.id);
            let doc_panel =
                cx.new(|cx| DataViewPanel::new_documents(doc_tab.clone(), doc_data, window, cx));
            open_panels.insert(doc_tab, doc_panel.clone());
            center_tabs = center_tabs.panel_view(panel_handle(doc_panel.clone()), cx);
            initial_panel_entities.push(doc_panel);
        }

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

        for panel in initial_panel_entities {
            root.subscribe_panel(&panel, cx);
        }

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

    fn subscribe_panel(&mut self, panel: &Entity<DataViewPanel>, cx: &mut Context<Self>) {
        let sub_activated = cx.subscribe(panel, |root, _, event: &PanelActivated, cx| {
            root.explorer.update(cx, |exp, cx| {
                exp.set_active_target(Some(&event.0), cx);
            });
        });
        let sub_closed = cx.subscribe(panel, |root, _, event: &PanelClosed, _cx| {
            root.open_panels.remove(&event.0);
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
        let panel = select_or_add_tab(
            &self.dock_area,
            &mut self.open_panels,
            tab,
            &self.workspace,
            window,
            cx,
        );
        self.subscribe_panel(&panel, cx);
    }
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.dock_area.clone())
    }
}
