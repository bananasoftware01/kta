//! App-wide settings: the theme and the captcha solver credentials used by
//! original-PDF downloads. It opens in its own normal window, like the company
//! settings, so the form scrolls while the footer stays put.
//!
//! Theme changes apply immediately and are remembered by `theme`; captcha
//! fields are saved to `<user data dir>/kta/settings.json` and handed to the
//! in-process PDF downloader, so the next download uses the new keys without a
//! restart.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable, Theme,
    input::{Input, InputState},
};
use gpui_kit::*;

use crate::application::{AppSettings, CaptchaSettings};
use crate::ui::theme;

type SaveHandler = Rc<dyn Fn(&AppSettings, &mut App) -> Result<(), String>>;

/// The verdict of one settings check (`Kiểm tra` button).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum CheckState {
    #[default]
    Idle,
    Testing,
    Ok(String),
    Failed(String),
}

/// The editable body. A view so the theme label redraws when it changes.
pub struct SettingsForm {
    ocr_endpoint: Entity<InputState>,
    ocr_api_key: Entity<InputState>,
    capsolver_key: Entity<InputState>,
    nopecha_keys: Entity<InputState>,
    proxy_url: Entity<InputState>,
    /// The less common solvers stay behind one toggle; most users only paste
    /// their NopeCHA key.
    advanced: bool,
    nopecha_check: CheckState,
    proxy_check: CheckState,
}

impl SettingsForm {
    fn new(settings: AppSettings, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let captcha = settings.captcha;
        Self {
            ocr_endpoint: text_input(
                window,
                cx,
                captcha.ocr_endpoint,
                "https://ocr.example.com/solve",
                false,
            ),
            ocr_api_key: text_input(window, cx, captcha.ocr_api_key, "Tùy chọn", true),
            capsolver_key: text_input(window, cx, captcha.capsolver_key, "CAP-SOLVER-KEY", true),
            nopecha_keys: text_input(window, cx, captcha.nopecha_keys, "key1, key2", true),
            proxy_url: text_input(
                window,
                cx,
                captcha.proxy_url,
                "http://host:port hoặc socks5://host:port",
                false,
            ),
            advanced: false,
            nopecha_check: CheckState::Idle,
            proxy_check: CheckState::Idle,
        }
    }

    /// The settings to save, with surrounding whitespace trimmed.
    pub(crate) fn settings(&self, cx: &App) -> AppSettings {
        AppSettings {
            captcha: CaptchaSettings {
                ocr_endpoint: value(&self.ocr_endpoint, cx),
                ocr_api_key: value(&self.ocr_api_key, cx),
                capsolver_key: value(&self.capsolver_key, cx),
                nopecha_keys: value(&self.nopecha_keys, cx),
                proxy_url: value(&self.proxy_url, cx),
            },
        }
    }

    /// Tests the NopeCHA keys currently typed in the field (no Save needed).
    fn test_nopecha(&mut self, cx: &mut Context<Self>) {
        let keys = value(&self.nopecha_keys, cx);
        if keys.is_empty() {
            self.nopecha_check = CheckState::Failed("Chưa nhập khóa NopeCHA".into());
            cx.notify();
            return;
        }
        self.nopecha_check = CheckState::Testing;
        cx.notify();
        cx.spawn(async move |form, cx| {
            let result = cx
                .background_spawn(async move {
                    crate::infrastructure::check_nopecha_keys(&keys)
                })
                .await;
            form.update(cx, |form, cx| {
                form.nopecha_check = match result {
                    Ok(message) => CheckState::Ok(message),
                    Err(error) => CheckState::Failed(error),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Tests the proxy currently typed in the field by opening NopeCHA through it.
    fn test_proxy(&mut self, cx: &mut Context<Self>) {
        let proxy = value(&self.proxy_url, cx);
        if proxy.is_empty() {
            self.proxy_check = CheckState::Failed("Chưa nhập proxy".into());
            cx.notify();
            return;
        }
        self.proxy_check = CheckState::Testing;
        cx.notify();
        cx.spawn(async move |form, cx| {
            let result = cx
                .background_spawn(async move { crate::infrastructure::check_proxy(&proxy) })
                .await;
            form.update(cx, |form, cx| {
                form.proxy_check = match result {
                    Ok(message) => CheckState::Ok(message),
                    Err(error) => CheckState::Failed(error),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn theme_row(&self, muted: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let current = theme::current(cx);
        let choices = theme::choices(cx);
        let checked = current.clone();
        let form = cx.weak_entity();
        row(
            "Giao diện",
            "Đổi giao diện áp dụng ngay cho toàn bộ cửa sổ.",
            Button::new("settings-theme")
                .small()
                .with_variant(ButtonVariant::Secondary)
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
                        let form = form.clone();
                        menu = menu.item(
                            PopupMenuItem::new(name)
                                .checked(picked == checked)
                                .on_click(move |_, _, cx| {
                                    theme::pick(&picked, cx);
                                    form.update(cx, |_, cx| cx.notify()).ok();
                                }),
                        );
                    }
                    menu
                })
                .into_any_element(),
            muted,
        )
    }
}

impl Render for SettingsForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let nopecha_testing = self.nopecha_check == CheckState::Testing;
        let proxy_testing = self.proxy_check == CheckState::Testing;
        let nopecha_control = v_flex()
            .gap_1()
            .items_end()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .w(px(250.))
                            .child(Input::new(&self.nopecha_keys).mask_toggle()),
                    )
                    .child(
                        Button::new("settings-test-nopecha")
                            .small()
                            .with_variant(ButtonVariant::Secondary)
                            .label(if nopecha_testing {
                                "Đang kiểm tra…"
                            } else {
                                "Kiểm tra"
                            })
                            .disabled(nopecha_testing)
                            .on_click(cx.listener(|form, _, _, cx| form.test_nopecha(cx))),
                    ),
            )
            .children(check_note(
                &self.nopecha_check,
                muted,
                theme.success,
                theme.danger,
            ));
        let proxy_control = v_flex()
            .gap_1()
            .items_end()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().w(px(250.)).child(Input::new(&self.proxy_url)))
                    .child(
                        Button::new("settings-test-proxy")
                            .small()
                            .with_variant(ButtonVariant::Secondary)
                            .label(if proxy_testing {
                                "Đang kiểm tra…"
                            } else {
                                "Kiểm tra"
                            })
                            .disabled(proxy_testing)
                            .on_click(cx.listener(|form, _, _, cx| form.test_proxy(cx))),
                    ),
            )
            .children(check_note(
                &self.proxy_check,
                muted,
                theme.success,
                theme.danger,
            ));
        let mut captcha_rows: Vec<AnyElement> = vec![
            row(
                "NopeCHA keys",
                "Một hoặc nhiều khóa, cách nhau bằng dấu phẩy hoặc xuống dòng.",
                nopecha_control,
                muted,
            ),
            row(
                "Proxy cho Turnstile",
                "Tùy chọn. Để trống sẽ thử kết nối trực tiếp; một số nhà cung cấp Turnstile (ví dụ XInvoice) có thể cần proxy. Định dạng socks5://user:pass@host:port hoặc http://host:port.",
                proxy_control,
                muted,
            ),
        ];
        if self.advanced {
            captcha_rows.extend([
                row(
                    "Máy giải captcha ảnh (OCR)",
                    "Địa chỉ nhận ảnh captcha và trả về chữ đã đọc.",
                    div().w(px(320.)).child(Input::new(&self.ocr_endpoint)),
                    muted,
                ),
                row(
                    "Khóa OCR",
                    "Nếu máy giải captcha yêu cầu xác thực.",
                    div()
                        .w(px(320.))
                        .child(Input::new(&self.ocr_api_key).mask_toggle()),
                    muted,
                ),
                row(
                    "CapSolver",
                    "Tùy chọn thay thế nếu không dùng proxy cho Turnstile.",
                    div()
                        .w(px(320.))
                        .child(Input::new(&self.capsolver_key).mask_toggle()),
                    muted,
                ),
            ]);
        }
        captcha_rows.push(
            h_flex()
                .w_full()
                .justify_end()
                .child(
                    Button::new("settings-advanced")
                        .xsmall()
                        .with_variant(ButtonVariant::Ghost)
                        .icon(if self.advanced {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .label(if self.advanced {
                            "Thu gọn"
                        } else {
                            "Nâng cao"
                        })
                        .on_click(cx.listener(|form, _, _, cx| {
                            form.advanced = !form.advanced;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        );

        v_flex()
            .w_full()
            .gap_0()
            .child(section(
                &theme,
                "settings-appearance-card",
                "Giao diện",
                "",
                [self.theme_row(muted, cx)],
            ))
            .child(section(
                &theme,
                "settings-captcha-card",
                "Giải mã captcha",
                "Dán khóa NopeCHA để tự giải captcha khi tải PDF gốc. Ô để trống sẽ dùng biến môi trường nếu có.",
                captcha_rows,
            ))
    }
}

/// One settings window: the form, the save callback and the fixed footer.
pub struct SettingsWindow {
    form: Entity<SettingsForm>,
    on_save: SaveHandler,
    error: Option<String>,
    focused: Cell<bool>,
}

impl SettingsWindow {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.form.read(cx).settings(cx);
        match (self.on_save)(&settings, cx) {
            Ok(()) => window.remove_window(),
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused.replace(true) {
            let form = self.form.read(cx);
            form.ocr_endpoint.focus_handle(cx).focus(window, cx);
        }
        let theme = cx.theme().clone();

        v_flex()
            .size_full()
            .bg(theme.background)
            .child(
                div()
                    .w_full()
                    .px_4()
                    .pt_2p5()
                    .pb_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Giao diện và khóa NopeCHA khi tải PDF gốc."),
            )
            .child(
                div()
                    .id("app-settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .max_w(px(680.))
                            .mx_auto()
                            .px_4()
                            .py_3()
                            .child(self.form.clone()),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .children(self.error.as_ref().map(|error| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme.danger)
                            .child(error.clone())
                    }))
                    .child(div().flex_1())
                    .child(
                        Button::new("settings-cancel")
                            .small()
                            .with_variant(ButtonVariant::Secondary)
                            .label("Hủy")
                            .on_click(cx.listener(|_, _, window, _| window.remove_window())),
                    )
                    .child(
                        Button::new("settings-save")
                            .small()
                            .with_variant(ButtonVariant::Primary)
                            .label("Lưu")
                            .on_click(cx.listener(|window, _, win, cx| window.save(win, cx))),
                    ),
            )
    }
}

/// Opens the app-wide settings window. `on_save` returns why saving failed, so
/// the window can keep the form open instead of dropping unsaved input.
pub fn open_settings_window(
    settings: AppSettings,
    cx: &mut App,
    on_save: impl Fn(&AppSettings, &mut App) -> Result<(), String> + 'static,
) -> Result<()> {
    let window_size = size(px(720.), px(620.));
    let bounds = cx
        .primary_display()
        .map(|display| {
            let area = display.visible_bounds();
            Bounds {
                origin: area.center() - point(window_size.width / 2., window_size.height / 2.),
                size: window_size,
            }
        })
        .unwrap_or_else(|| Bounds {
            origin: point(px(120.), px(120.)),
            size: window_size,
        });
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Cài đặt".into()),
            ..Default::default()
        }),
        kind: WindowKind::Normal,
        window_min_size: Some(size(px(580.), px(460.))),
        ..Default::default()
    };

    let on_save: SaveHandler = Rc::new(on_save);
    open_window(options, cx, move |window, cx| {
        let form = cx.new(|cx| SettingsForm::new(settings, window, cx));
        cx.new(move |_| SettingsWindow {
            form,
            on_save,
            error: None,
            focused: Cell::new(false),
        })
    })?;
    Ok(())
}

/// The small line under a test button: nothing until tested, then the result.
fn check_note(
    state: &CheckState,
    muted: Hsla,
    success: Hsla,
    danger: Hsla,
) -> Option<AnyElement> {
    let (color, message) = match state {
        CheckState::Idle => return None,
        CheckState::Testing => (muted, "Đang kiểm tra…".to_string()),
        CheckState::Ok(message) => (success, message.clone()),
        CheckState::Failed(message) => (danger, message.clone()),
    };
    Some(
        div()
            .max_w(px(380.))
            .text_xs()
            .text_color(color)
            .child(message)
            .into_any_element(),
    )
}

fn text_input(
    window: &mut Window,
    cx: &mut App,
    value: String,
    placeholder: &'static str,
    masked: bool,
) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .masked(masked)
            .placeholder(placeholder)
            .default_value(value)
    })
}

fn value(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_string()
}

/// A settings row: label and description on the left, control on the right.
fn row(
    title: &'static str,
    description: &'static str,
    control: impl IntoElement,
    muted: Hsla,
) -> AnyElement {
    h_flex()
        .w_full()
        .gap_3()
        .items_center()
        .justify_between()
        .py_2()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .child(title),
                )
                .children(
                    (!description.is_empty())
                        .then(|| div().text_xs().text_color(muted).child(description)),
                ),
        )
        .child(div().flex_shrink_0().child(control))
        .into_any_element()
}

/// A flat settings section with a small muted heading and a hairline separator,
/// matching the editor-settings look rather than a boxed card.
fn section(
    theme: &Theme,
    id: &'static str,
    title: &'static str,
    description: &'static str,
    rows: impl IntoIterator<Item = AnyElement>,
) -> AnyElement {
    v_flex()
        .id(id)
        .w_full()
        .gap_1()
        .py_3()
        .border_b_1()
        .border_color(theme.border)
        .child(
            v_flex()
                .gap_0p5()
                .pb_1()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(title),
                )
                .children((!description.is_empty()).then(|| {
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(description)
                })),
        )
        .children(rows)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::SettingsForm;
    use crate::application::{AppSettings, CaptchaSettings};
    use gpui_kit::{
        AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
        TestAppContext, Window, div,
    };

    struct Host(Entity<SettingsForm>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    #[gpui_kit::test]
    fn the_form_round_trips_the_captcha_fields(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let draft = AppSettings {
            captcha: CaptchaSettings {
                ocr_endpoint: "https://ocr.example/solve".into(),
                capsolver_key: "cap-key".into(),
                ..CaptchaSettings::default()
            },
        };
        let window = cx.add_window(|window, cx| {
            Host(cx.new(|cx| SettingsForm::new(draft.clone(), window, cx)))
        });
        window
            .update(cx, |host, window, cx| {
                let form = host.0.clone();
                form.update(cx, |form, cx| {
                    assert!(
                        !form.advanced,
                        "the extra solvers stay behind the advanced toggle"
                    );
                    assert_eq!(form.nopecha_check, super::CheckState::Idle);
                    assert_eq!(form.proxy_check, super::CheckState::Idle);
                    form.proxy_url.update(cx, |state, cx| {
                        state.set_value("", window, cx)
                    });
                    form.test_proxy(cx);
                    assert_eq!(
                        form.proxy_check,
                        super::CheckState::Failed("Chưa nhập proxy".into())
                    );
                    assert_eq!(
                        form.settings(cx).captcha.ocr_endpoint,
                        "https://ocr.example/solve"
                    );
                    form.nopecha_keys.update(cx, |state, cx| {
                        state.set_value(" key1, key2 ", window, cx)
                    });
                    form.proxy_url.update(cx, |state, cx| {
                        state.set_value("http://proxy:8080", window, cx)
                    });
                    let settings = form.settings(cx);
                    assert_eq!(settings.captcha.nopecha_keys, "key1, key2");
                    assert_eq!(settings.captcha.proxy_url, "http://proxy:8080");
                });
            })
            .unwrap();
    }
}
