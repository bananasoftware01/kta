//! The right-click menu on a tab: close it, or close everything beside it.
//!
//! A tab's title element is what the dock draws in the tab bar, so the menu
//! rides on that element instead of requiring a custom tab renderer.

use std::rc::Rc;

use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::*;

/// A tab asked to close itself.
pub struct CloseTabRequested;

/// A tab asked to close every other tab in the center dock.
pub struct CloseOtherTabsRequested;

/// Wraps a panel title with the tab's context menu. `id` must be unique per
/// tab, or the open/closed state of one menu is shared by every tab.
pub fn tab_menu(
    element: Div,
    id: impl Into<ElementId>,
    close: impl Fn(&mut App) + 'static,
    close_others: impl Fn(&mut App) + 'static,
) -> AnyElement {
    let close = Rc::new(close);
    let close_others = Rc::new(close_others);
    element
        .id(id)
        .context_menu(move |menu, _, _| {
            let close = close.clone();
            let close_others = close_others.clone();
            menu.item(PopupMenuItem::new("Đóng tab").on_click(move |_, _, cx| close(cx)))
                .item(
                    PopupMenuItem::new("Đóng các tab khác")
                        .on_click(move |_, _, cx| close_others(cx)),
                )
        })
        .into_any_element()
}
