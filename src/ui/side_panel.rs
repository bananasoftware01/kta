//! The right dock's resting state: a detail panel is shown there only after a
//! row is picked, so until then it says what it is for instead of opening blank.

use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::*;

pub struct EmptyDetailPanel {
    focus_handle: FocusHandle,
}

impl EmptyDetailPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
        }
    }
}

impl Render for EmptyDetailPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .p_6()
            .child(
                Icon::new(IconName::FileText)
                    .size(px(28.))
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child("Chi tiết hóa đơn"),
            )
            .child(
                div()
                    .text_xs()
                    .text_center()
                    .max_w(px(260.))
                    .text_color(theme.muted_foreground)
                    .child("Chọn một hóa đơn trong danh sách để xem chi tiết ở đây."),
            )
    }
}

impl Focusable for EmptyDetailPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for EmptyDetailPanel {}

impl BasePanel for EmptyDetailPanel {
    fn panel_name(&self) -> &'static str {
        "EmptyDetailPanel"
    }

    fn closable(&self, _: &App) -> bool {
        false
    }

    fn zoomable(&self, _: &App) -> bool {
        false
    }
}

impl Panel for EmptyDetailPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .gap_1p5()
            .items_center()
            .child(
                Icon::new(IconName::FileText)
                    .small()
                    .text_color(theme.primary),
            )
            .child("Chi tiết")
    }

    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        None
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }
}
