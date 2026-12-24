//! The bar along the bottom of the window: what you can hide, and which theme
//! is on. Like an editor's status bar, it is always there and it is where the
//! app-wide switches live rather than in a panel.

use gpui_kit::base::h_flex;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme, Disableable as _, IconName, Selectable as _, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::ui::theme;

/// The explorer dock was asked for.
pub struct ToggleExplorer;

/// The bottom (sync log) dock was asked for.
pub struct ToggleHistory;

/// The right-hand invoice detail dock was asked for.
pub struct ToggleRightPanel;

/// The update button was clicked.
pub struct InstallUpdateRequested;

/// The manual update-check icon was clicked.
pub struct CheckUpdateRequested;

/// Which docks are on screen, so their switches can look pressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PanelVisibility {
    pub explorer: bool,
    pub history: bool,
    pub right: bool,
}

#[derive(Default)]
pub struct StatusBar {
    panels: PanelVisibility,
    /// Version of the newer release found on startup, if any.
    update_version: Option<String>,
    update_installing: bool,
    update_checking: bool,
    update_status: Option<String>,
}

impl StatusBar {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            // The explorer starts visible, like the sidebar in an editor.
            panels: PanelVisibility {
                explorer: true,
                ..PanelVisibility::default()
            },
            update_version: None,
            update_installing: false,
            update_checking: false,
            update_status: None,
        }
    }

    /// Tells the bar which switches should read as on. Called by the root after
    /// every dock change, so the icon never disagrees with what is on screen.
    pub fn set_panels(&mut self, panels: PanelVisibility, cx: &mut Context<Self>) {
        if self.panels != panels {
            self.panels = panels;
            cx.notify();
        }
    }

    /// Shows (or hides) the update button and whether its download is running.
    pub fn set_update(
        &mut self,
        version: Option<String>,
        installing: bool,
        cx: &mut Context<Self>,
    ) {
        if self.update_version != version || self.update_installing != installing {
            self.update_version = version;
            self.update_installing = installing;
            cx.notify();
        }
    }

    /// Shows the manual check in progress and its latest result message.
    pub fn set_update_check(
        &mut self,
        checking: bool,
        status: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.update_checking != checking || self.update_status != status {
            self.update_checking = checking;
            self.update_status = status;
            cx.notify();
        }
    }

    #[cfg(test)]
    pub(crate) fn panels(&self) -> PanelVisibility {
        self.panels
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
            .h(px(24.))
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
                    .selected(self.panels.explorer)
                    .toggled(self.panels.explorer)
                    .icon(IconName::PanelLeft)
                    .tooltip("Hiện/ẩn danh sách công ty")
                    .accessibility_label("Hiện/ẩn danh sách công ty")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ToggleExplorer))),
            )
            .child(
                Button::new("toggle-history")
                    .xsmall()
                    .with_variant(ButtonVariant::Ghost)
                    .selected(self.panels.history)
                    .toggled(self.panels.history)
                    .icon(IconName::SquareTerminal)
                    .tooltip("Hiện/ẩn nhật ký đồng bộ")
                    .accessibility_label("Hiện/ẩn nhật ký đồng bộ")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ToggleHistory))),
            )
            .child(div().flex_1())
            .children(self.update_status.as_ref().map(|status| {
                div()
                    .max_w(px(240.))
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(status.clone())
            }))
            .child(
                Button::new("check-update")
                    .xsmall()
                    .with_variant(ButtonVariant::Ghost)
                    .icon(if self.update_checking {
                        IconName::LoaderCircle
                    } else {
                        IconName::RefreshCw
                    })
                    .disabled(self.update_checking)
                    .tooltip("Kiểm tra bản cập nhật")
                    .accessibility_label("Kiểm tra bản cập nhật")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(CheckUpdateRequested))),
            )
            .children(self.update_version.as_ref().map(|version| {
                let installing = self.update_installing;
                let label = if installing {
                    "Đang tải bản cập nhật…".to_string()
                } else {
                    format!("Bản mới {version} · Cài đặt ngay")
                };
                Button::new("install-update")
                    .xsmall()
                    .with_variant(ButtonVariant::Primary)
                    .icon(IconName::ArrowDown)
                    .label(label.clone())
                    .disabled(installing)
                    .tooltip("Tải bản cập nhật mới và mở bộ cài đặt")
                    .accessibility_label(label)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(InstallUpdateRequested)))
            }))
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
            // The right dock's switch sits at the right end, where the panel it
            // opens is — the left buttons are for the left and bottom docks.
            .child(
                Button::new("toggle-right")
                    .xsmall()
                    .with_variant(ButtonVariant::Ghost)
                    .selected(self.panels.right)
                    .toggled(self.panels.right)
                    .icon(IconName::PanelRight)
                    .tooltip("Hiện/ẩn bảng chi tiết hóa đơn bên phải")
                    .accessibility_label("Hiện/ẩn bảng chi tiết hóa đơn bên phải")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ToggleRightPanel))),
            )
    }
}

impl EventEmitter<ToggleExplorer> for StatusBar {}
impl EventEmitter<ToggleHistory> for StatusBar {}
impl EventEmitter<ToggleRightPanel> for StatusBar {}
impl EventEmitter<InstallUpdateRequested> for StatusBar {}
impl EventEmitter<CheckUpdateRequested> for StatusBar {}
