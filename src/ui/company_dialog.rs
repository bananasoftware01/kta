//! The one dialog that adds a company and edits its settings: name, tax code,
//! the hoadondientu and dichvucong accounts, what to import from each, and how
//! often.
//!
//! The settings are split into tabs so each screen stays short: a company tab
//! with two fields, then one tab per service holding an account card, a "what
//! to sync" card and a "when to sync" card. Rows put the label and its one-line
//! description on the left and the control on the right, like the system
//! settings panes they imitate.
//!
//! The hoadondientu values drive the invoice import that runs in the
//! background; the dichvucong ones are stored until that import exists.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Sizable, WindowExt as _,
    button::{Button, ButtonVariant, ButtonVariants as _},
    input::{Input, InputState},
};
use gpui_kit::*;

use crate::domain::{
    Account, Company, CompanySettings, DocumentSync, DocumentType, InvoiceSync, toggle_type,
};

type SaveHandler = Rc<dyn Fn(&Company, &mut App)>;

/// Writes one on/off setting, so a checkbox row stays a plain tuple.
type SetFlag = fn(&mut CompanySettings, bool);

/// Auto-sync cadence choices, in minutes.
const SYNC_CHOICES: [(u32, &str); 4] = [
    (15, "15 phút"),
    (30, "30 phút"),
    (60, "1 giờ"),
    (1440, "1 ngày"),
];

/// The dialog body. A view, so tabs, switches, checkboxes and cadence buttons
/// redraw themselves when the user changes them.
pub struct CompanyForm {
    /// Selected tab: 0 company, 1 hoadondientu, 2 dichvucong.
    tab: usize,
    draft: Company,
    name: Entity<InputState>,
    tax_code: Entity<InputState>,
    invoice_username: Entity<InputState>,
    invoice_password: Entity<InputState>,
    document_username: Entity<InputState>,
    document_password: Entity<InputState>,
}

impl CompanyForm {
    fn new(draft: Company, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = text_input(window, cx, draft.name.clone(), "Chưa có tên", false);
        let tax_code = text_input(
            window,
            cx,
            draft.settings.tax_code.clone(),
            "Ví dụ: 0101248141",
            false,
        );
        let invoice_username = text_input(
            window,
            cx,
            draft.settings.invoices.account.username.clone(),
            "Tên đăng nhập",
            false,
        );
        let invoice_password = text_input(
            window,
            cx,
            draft.settings.invoices.account.password.clone(),
            "Chưa đặt mật khẩu",
            true,
        );
        let document_username = text_input(
            window,
            cx,
            draft.settings.documents.account.username.clone(),
            "Tên đăng nhập",
            false,
        );
        let document_password = text_input(
            window,
            cx,
            draft.settings.documents.account.password.clone(),
            "Chưa đặt mật khẩu",
            true,
        );
        Self {
            tab: 0,
            draft,
            name,
            tax_code,
            invoice_username,
            invoice_password,
            document_username,
            document_password,
        }
    }

    /// What the dialog saves right now. An empty name falls back to
    /// `Công ty mới` so saving is never blocked.
    pub fn company(&self, cx: &App) -> Company {
        let mut company = self.draft.clone();
        let name = value(&self.name, cx);
        company.name = if name.is_empty() {
            "Công ty mới".to_string()
        } else {
            name
        };

        let account = |username: &Entity<InputState>, password: &Entity<InputState>| Account {
            username: value(username, cx),
            password: value(password, cx),
        };
        company.settings = CompanySettings {
            tax_code: value(&self.tax_code, cx),
            invoices: InvoiceSync {
                account: account(&self.invoice_username, &self.invoice_password),
                ..self.draft.settings.invoices.clone()
            },
            documents: DocumentSync {
                account: account(&self.document_username, &self.document_password),
                ..self.draft.settings.documents.clone()
            },
        };
        company
    }

    fn tabs(&self, cx: &mut Context<Self>) -> TabBar {
        TabBar::new("company-settings-tabs")
            .segmented()
            .children(
                ["Công ty", "Hóa đơn điện tử", "Dịch vụ công"]
                    .into_iter()
                    .map(|label| Tab::new().label(label)),
            )
            .selected_index(self.tab)
            .on_click(cx.listener(|this, index, _, cx| {
                this.tab = *index;
                cx.notify();
            }))
    }

    fn company_page(&self, cx: &App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        card(
            "company-card",
            "Thông tin chung",
            [
                row(
                    "Tên công ty",
                    "Tên này hiện ở danh sách bên trái.",
                    input(&self.name, 260.),
                    muted,
                )
                .into_any_element(),
                row(
                    "Mã số thuế",
                    "Dùng khi tra cứu hóa đơn và chứng từ.",
                    input(&self.tax_code, 200.),
                    muted,
                )
                .into_any_element(),
            ],
        )
    }

    fn invoice_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let sync = &self.draft.settings.invoices;

        v_flex()
            .gap_3()
            .child(card(
                "invoice-account-card",
                "Tài khoản hoadondientu",
                [
                    row(
                        "Tài khoản",
                        "hoadondientu.gdt.gov.vn · tài khoản demo: dữ liệu mẫu",
                        input(&self.invoice_username, 220.),
                        muted,
                    )
                    .into_any_element(),
                    row(
                        "Mật khẩu",
                        "",
                        password_input(&self.invoice_password, 220.),
                        muted,
                    )
                    .into_any_element(),
                ],
            ))
            .child(card(
                "invoice-scope-card",
                "Hóa đơn cần tải",
                [
                    block(
                        "Loại hóa đơn",
                        "Hóa đơn công ty phát hành và hóa đơn nhận được.",
                        checkboxes(
                            [
                                ("invoice-sale", "Bán ra", sync.sale, |s, on| {
                                    s.invoices.sale = on
                                }),
                                ("invoice-buy", "Mua vào", sync.buy, |s, on| {
                                    s.invoices.buy = on
                                }),
                            ],
                            cx,
                        ),
                        muted,
                    )
                    .into_any_element(),
                    block(
                        "Nguồn hóa đơn",
                        "Hóa đơn điện tử và hóa đơn máy tính tiền.",
                        checkboxes(
                            [
                                (
                                    "invoice-source-e",
                                    "Hóa đơn điện tử",
                                    sync.e_invoice,
                                    |s, on| s.invoices.e_invoice = on,
                                ),
                                (
                                    "invoice-source-pos",
                                    "Hóa đơn máy tính tiền",
                                    sync.pos_invoice,
                                    |s, on| s.invoices.pos_invoice = on,
                                ),
                            ],
                            cx,
                        ),
                        muted,
                    )
                    .into_any_element(),
                ],
            ))
            .child(card(
                "invoice-schedule-card",
                "Lịch đồng bộ",
                self.schedule(
                    "invoices",
                    sync.auto_sync_minutes,
                    |settings, minutes| settings.invoices.auto_sync_minutes = minutes,
                    muted,
                    cx,
                ),
            ))
    }

    fn document_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let sync = &self.draft.settings.documents;
        let types = &sync.types;

        v_flex()
            .gap_3()
            .child(card(
                "document-account-card",
                "Tài khoản dichvucong",
                [
                    row(
                        "Tài khoản",
                        "dichvucong.gdt.gov.vn",
                        input(&self.document_username, 220.),
                        muted,
                    )
                    .into_any_element(),
                    row(
                        "Mật khẩu",
                        "",
                        password_input(&self.document_password, 220.),
                        muted,
                    )
                    .into_any_element(),
                ],
            ))
            .child(card(
                "document-scope-card",
                "Chứng từ cần tải",
                [block(
                    "Loại chứng từ",
                    "Chứng từ thuộc các loại được chọn.",
                    h_flex().flex_wrap().gap_4().children(
                        DocumentType::ALL
                            .iter()
                            .enumerate()
                            .map(|(index, doc_type)| {
                                let doc_type = *doc_type;
                                Checkbox::new(("doc-type", index))
                                    .label(doc_type.to_string())
                                    .checked(types.contains(&doc_type))
                                    .on_change(cx.listener(move |this, on, _, cx| {
                                        toggle_type(
                                            &mut this.draft.settings.documents.types,
                                            doc_type,
                                            *on,
                                        );
                                        cx.notify();
                                    }))
                            }),
                    ),
                    muted,
                )
                .into_any_element()],
            ))
            .child(card(
                "document-schedule-card",
                "Lịch đồng bộ",
                self.schedule(
                    "documents",
                    sync.auto_sync_minutes,
                    |settings, minutes| settings.documents.auto_sync_minutes = minutes,
                    muted,
                    cx,
                ),
            ))
    }

    /// The auto-sync switch plus its cadence buttons. `set` writes the cadence
    /// into the right service's settings.
    fn schedule(
        &self,
        scope: &'static str,
        minutes: u32,
        set: fn(&mut CompanySettings, u32),
        muted: Hsla,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut fields = vec![
            row(
                "Tự động cập nhật",
                "Cập nhật lại tháng hiện tại mà không cần bấm tay.",
                Switch::new(scope)
                    .checked(minutes > 0)
                    .on_change(cx.listener(move |this, on, _, cx| {
                        // Turning it on starts from a listed cadence, so a run
                        // is always scheduled.
                        set(&mut this.draft.settings, if *on { 60 } else { 0 });
                        cx.notify();
                    })),
                muted,
            )
            .into_any_element(),
        ];
        if minutes > 0 {
            fields.push(
                block(
                    "Tần suất",
                    "Cập nhật tháng hiện tại sau mỗi:",
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .children(SYNC_CHOICES.iter().map(|(choice, label)| {
                            Button::new((scope, *choice))
                                .label(*label)
                                .small()
                                .with_variant(if minutes == *choice {
                                    ButtonVariant::Primary
                                } else {
                                    ButtonVariant::Secondary
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    set(&mut this.draft.settings, *choice);
                                    cx.notify();
                                }))
                        })),
                    muted,
                )
                .into_any_element(),
            );
        }
        fields
    }
}

/// A trimmed input value, so stored settings never keep stray whitespace.
fn value(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_string()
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

fn input(state: &Entity<InputState>, width: f32) -> impl IntoElement {
    div().w(px(width)).child(Input::new(state))
}

fn password_input(state: &Entity<InputState>, width: f32) -> impl IntoElement {
    div().w(px(width)).child(Input::new(state).mask_toggle())
}

/// A row of checkboxes that each write one on/off setting.
fn checkboxes(
    flags: [(&'static str, &'static str, bool, SetFlag); 2],
    cx: &mut Context<CompanyForm>,
) -> impl IntoElement {
    h_flex()
        .flex_wrap()
        .gap_4()
        .children(flags.into_iter().map(|(id, label, checked, set)| {
            Checkbox::new(id)
                .label(label)
                .checked(checked)
                .on_change(cx.listener(move |this, on, _, cx| {
                    set(&mut this.draft.settings, *on);
                    cx.notify();
                }))
        }))
}

/// A titled card holding settings rows.
fn card(
    id: &'static str,
    title: &'static str,
    children: impl IntoIterator<Item = AnyElement>,
) -> impl IntoElement {
    GroupBox::new()
        .id(id)
        .outline()
        .title(title)
        .child(v_flex().gap_4().children(children))
}

/// A settings row: label and description on the left, control on the right.
fn row(
    title: &'static str,
    description: &'static str,
    control: impl IntoElement,
    muted: Hsla,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .gap_4()
        .items_center()
        .justify_between()
        .child(
            v_flex()
                .flex_1()
                .gap_1()
                .child(div().text_sm().child(title))
                .children(
                    (!description.is_empty())
                        .then(|| div().text_xs().text_color(muted).child(description)),
                ),
        )
        .child(control)
}

/// A settings row whose control needs the full width, so it sits underneath.
fn block(
    title: &'static str,
    description: &'static str,
    control: impl IntoElement,
    muted: Hsla,
) -> impl IntoElement {
    v_flex()
        .w_full()
        .gap_2()
        .child(div().text_sm().child(title))
        .children(
            (!description.is_empty()).then(|| div().text_xs().text_color(muted).child(description)),
        )
        .child(control)
}

impl Render for CompanyForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = match self.tab {
            1 => self.invoice_page(cx).into_any_element(),
            2 => self.document_page(cx).into_any_element(),
            _ => self.company_page(cx).into_any_element(),
        };

        v_flex().w_full().gap_4().child(self.tabs(cx)).child(page)
    }
}

/// Opens the company dialog. `is_new` only changes the wording; `on_save` gets
/// the company as filled in when the user confirms.
pub fn open_company_dialog(
    draft: Company,
    is_new: bool,
    window: &mut Window,
    cx: &mut App,
    on_save: impl Fn(&Company, &mut App) + 'static,
) {
    // The dialog builder may run again while open, so the inputs outlive it.
    let form = cx.new(|cx| CompanyForm::new(draft, window, cx));
    let on_save: SaveHandler = Rc::new(on_save);
    // Focus the name field once, on the first build, so the user can type.
    let focus_name = Rc::new(Cell::new(true));

    window.open_alert_dialog(cx, move |alert, _window, _cx| {
        let form_for_body = form.clone();
        let form_for_save = form.clone();
        let on_save = on_save.clone();
        let focus_name = focus_name.clone();

        alert
            .title(if is_new {
                "Thêm công ty"
            } else {
                "Thông tin công ty"
            })
            .description("Thông tin, tài khoản và lịch tải dữ liệu của công ty.")
            .ok_text("Lưu")
            .cancel_text("Hủy")
            .show_cancel(true)
            .width(px(560.))
            .content(move |content, window, cx| {
                if focus_name.replace(false) {
                    form_for_body
                        .read(cx)
                        .name
                        .focus_handle(cx)
                        .focus(window, cx);
                }
                content.child(form_for_body.clone())
            })
            .on_ok(move |_, _, cx| {
                let company = form_for_save.read(cx).company(cx);
                on_save(&company, cx);
                true
            })
    });
}

#[cfg(test)]
mod tests {
    // No `use super::*`: that glob pulls GPUI's `test` attribute in.
    use super::CompanyForm;
    use crate::domain::{Account, Company, CompanySettings, DocumentType, InvoiceSync};
    use gpui_kit::{
        AppContext as _, Context, Entity, IntoElement, Render, TestAppContext, Window, WindowHandle,
    };

    /// Hosts the form in a window; the form itself needs a window to build.
    struct FormHost(Entity<CompanyForm>);

    impl Render for FormHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }

    fn open_form(cx: &mut TestAppContext, draft: Company) -> WindowHandle<FormHost> {
        cx.update(gpui_kit::init);
        cx.add_window(|window, cx| {
            let form = cx.new(|cx| CompanyForm::new(draft, window, cx));
            FormHost(form)
        })
    }

    #[gpui_kit::test]
    fn form_returns_the_edited_fields_and_keeps_the_sync_choices(cx: &mut TestAppContext) {
        let mut draft = Company::new("c1", "Acme");
        draft.settings.invoices.auto_sync_minutes = 60;
        draft.settings.documents.auto_sync_minutes = 1440;
        draft.settings.invoices.pos_invoice = false;
        draft.settings.documents.types = vec![DocumentType::TaxDocument];
        let window = open_form(cx, draft);

        window
            .update(cx, |host, window, cx| {
                let form = host.0.clone();
                form.update(cx, |form, cx| {
                    for (input, text) in [
                        (&form.name, "  Acme Việt Nam  "),
                        (&form.tax_code, " 0101248141 "),
                        (&form.invoice_username, "hddt-user"),
                        (&form.invoice_password, "hddt-pass"),
                        (&form.document_username, "dvc-user"),
                        (&form.document_password, "dvc-pass"),
                    ] {
                        input.update(cx, |state, cx| state.set_value(text, window, cx));
                    }

                    let company = form.company(cx);
                    assert_eq!(company.id, "c1");
                    assert_eq!(company.name, "Acme Việt Nam");
                    assert_eq!(company.settings.tax_code, "0101248141");
                    assert_eq!(
                        company.settings.invoices,
                        InvoiceSync {
                            account: Account {
                                username: "hddt-user".into(),
                                password: "hddt-pass".into(),
                            },
                            pos_invoice: false,
                            auto_sync_minutes: 60,
                            ..InvoiceSync::default()
                        }
                    );
                    assert_eq!(
                        company.settings.documents.account,
                        Account {
                            username: "dvc-user".into(),
                            password: "dvc-pass".into(),
                        }
                    );
                    assert_eq!(
                        company.settings.documents.types,
                        vec![DocumentType::TaxDocument]
                    );
                    assert_eq!(company.settings.documents.auto_sync_minutes, 1440);
                });
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn switching_tabs_keeps_what_was_typed(cx: &mut TestAppContext) {
        let window = open_form(cx, Company::new("c1", "Acme"));

        window
            .update(cx, |host, window, cx| {
                let form = host.0.clone();
                form.update(cx, |form, cx| {
                    form.name
                        .update(cx, |state, cx| state.set_value("Acme", window, cx));
                    form.tax_code
                        .update(cx, |state, cx| state.set_value("0101248141", window, cx));
                    // A tab switch only changes which page reads the inputs.
                    form.tab = 2;
                    cx.notify();
                    assert_eq!(form.company(cx).name, "Acme");
                    assert_eq!(form.company(cx).settings.tax_code, "0101248141");
                });
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn an_empty_name_falls_back_to_the_default(cx: &mut TestAppContext) {
        let window = open_form(cx, Company::new("", ""));

        window
            .update(cx, |host, _, cx| {
                let company = host.0.read(cx).company(cx);
                assert_eq!(company.name, "Công ty mới");
                assert_eq!(company.settings, CompanySettings::default());
            })
            .unwrap();
    }
}
