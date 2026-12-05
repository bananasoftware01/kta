//! The bar along the bottom of the window: what you can hide, and which theme
//! is on. Like an editor's status bar, it is always there and it is where the
//! app-wide switches live rather than in a panel.

use gpui_kit::base::h_flex;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme, IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::ui::theme;

/// The explorer dock was asked for.
pub struct ToggleExplorer;

/// The bottom (sync log) dock was asked for.
pub struct ToggleHistory;

/// The user wants to point the app at another folder for the invoice files.
pub struct ChooseFileRoot;

#[derive(Default)]
pub struct StatusBar;

impl StatusBar {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self
    }
}

impl Render for StatusBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let current = theme::current(cx);
        let choices = theme::choices(cx);
        let checked = current.clone();

        h_flex()
            .w_full()
            .h(px(26.))
            .px_1p5()
            .gap_0p5()
            .items_center()
            .bg(theme.title_bar)
            .border_t_1()
            .border_color(theme.border.opacity(0.5))
            .text_color(theme.muted_foreground)
            .child(
                Button::new("toggle-explorer")
                    .xsmall()
                    .with_variant(ButtonVariant::Ghost)
                    .icon(IconName::PanelLeft)
                    .tooltip("Hiện/ẩn danh sách công ty")
                    .accessibility_label("Hiện/ẩn danh sách công ty")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ToggleExplorer))),
            )
            .child(
                Button::new("toggle-history")
                    .xsmall()
                    .with_variant(ButtonVariant::Ghost)
                    .icon(IconName::SquareTerminal)
                    .tooltip("Hiện/ẩn nhật ký đồng bộ")
                    .accessibility_label("Hiện/ẩn nhật ký đồng bộ")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ToggleHistory))),
            )
            .child(
                Button::new("file-root")
                    .xsmall()
                    .with_variant(ButtonVariant::Ghost)
                    .icon(IconName::FolderOpen)
                    .tooltip(format!(
                        "Thư mục lưu tệp: {} · bấm để đổi",
                        crate::ui::reveal::root()
                            .map(|root| root.display().to_string())
                            .unwrap_or_else(|| "mặc định".into())
                    ))
                    .accessibility_label("Đổi thư mục lưu tệp hóa đơn")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ChooseFileRoot))),
            )
            .child(div().flex_1())
            .child(
                Button::new("theme-picker")
                    .xsmall()
                    .with_variant(ButtonVariant::Ghost)
                    .icon(IconName::Palette)
                    .label(current)
                    .dropdown_caret(true)
                    .tooltip("Chọn giao diện")
                    .accessibility_label("Chọn giao diện")
                    .dropdown_menu(move |menu, _, _| {
                        // The catalog is longer than a popup is tall.
                        let mut menu = menu.scrollable(true);
                        let mut mode = None;
                        for (name, this_mode) in &choices {
                            if mode != Some(*this_mode) {
                                mode = Some(*this_mode);
                                menu = menu.separator().label(if this_mode.is_dark() {
                                    "Tối"
                                } else {
                                    "Sáng"
                                });
                            }
                            let name = name.clone();
                            let picked = name.clone();
                            menu = menu.item(
                                PopupMenuItem::new(name)
                                    .checked(picked == checked)
                                    .on_click(move |_, _, cx| theme::pick(&picked, cx)),
                            );
                        }
                        menu
                    }),
            )
    }
}

impl EventEmitter<ToggleExplorer> for StatusBar {}
impl EventEmitter<ToggleHistory> for StatusBar {}
impl EventEmitter<ChooseFileRoot> for StatusBar {}
