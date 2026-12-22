//! The one place that adds a company and edits its settings: name, tax code,
//! the hoadondientu and dichvucong accounts, what to import from each, how often,
//! and where its files live. It opens in its own window (`WindowKind::Normal`, a
//! real top-level `NSWindow`: movable, resizable, in the Window menu), not a
//! fixed-size popup and not a sheet: the content scrolls and the footer stays
//! put, so a long folder path or a small screen cannot push the buttons out of
//! reach.
//!
//! The settings are split into tabs so each screen stays short: a company tab
//! with two fields, then one tab per service holding an account card, a "what
//! to sync" card and a "when to sync" card. Rows put the label and its one-line
//! description on the left and the control on the right, like the system
//! settings panes they imitate.
//!
//! The hoadondientu values drive the invoice import; the dichvucong ones drive
//! the submitted-declaration ("Chứng từ") import from Cổng DVC and Thuế điện tử.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::group_box::GroupBox;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable, WindowExt as _,
    button::{Button, ButtonVariant, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::*;

use crate::application::{CaptchaChallenge, DocumentSync as DocumentSyncPort};
use crate::domain::{
    Account, Company, CompanySettings, DocumentSync, GmailSettings, InvoiceSync,
};

type SaveHandler = Rc<dyn Fn(&Company, &mut App)>;

/// Removes a company by id, from the window that owns the workspace.
type DeleteHandler = Rc<dyn Fn(&str, &mut App)>;

/// Writes one on/off setting, so a checkbox row stays a plain tuple.
type SetFlag = fn(&mut CompanySettings, bool);

/// Auto-sync cadence choices, in minutes.
const SYNC_CHOICES: [(u32, &str); 4] = [
    (15, "15 phút"),
    (30, "30 phút"),
    (60, "1 giờ"),
    (1440, "1 ngày"),
];

/// What the "check login" button last found for the hoadondientu account.
#[derive(Clone, Debug, Default, PartialEq)]
enum LoginCheck {
    #[default]
    Idle,
    Checking,
    Ok,
    Failed(String),
}

/// The dialog body. A view, so tabs, switches, checkboxes and cadence buttons
/// redraw themselves when the user changes them.
pub struct CompanyForm {
    /// Selected tab: 0 company, 1 hoadondientu, 2 dichvucong.
    tab: usize,
    draft: Company,
    /// Where this company's invoice files live, as the last pick left it. The
    /// setting itself lives beside the database (`FileStore`), so this mirrors
    /// it: changing it applies at once, not on Save.
    files_root: String,
    /// Why the last folder pick or move failed, shown under the row.
    files_error: Option<String>,
    name: Entity<InputState>,
    tax_code: Entity<InputState>,
    invoice_username: Entity<InputState>,
    invoice_password: Entity<InputState>,
    document_username: Entity<InputState>,
    document_password: Entity<InputState>,
    gmail_username: Entity<InputState>,
    gmail_password: Entity<InputState>,
    /// The tax code the accounts were last filled from, so editing it moves an
    /// untouched username along without overwriting one the user typed.
    last_tax_code: String,
    /// The last result of the account check, shown beside its button.
    login_check: LoginCheck,
    /// The last result of the dichvucong/thuedientu account check.
    document_login_check: LoginCheck,
    /// The declarations port, used by the dichvucong "check login" button.
    document_sync: Option<Arc<dyn DocumentSyncPort + Send + Sync>>,
    _subscriptions: Vec<Subscription>,
}

impl CompanyForm {
    #[cfg(test)]
    fn new(draft: Company, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_at_tab(draft, 0, None, window, cx)
    }

    /// Builds the form on `tab` (0 company, 1 dichvucong/hoadondientu, 2
    /// dichvucong): a sync that finds no account opens the settings straight
    /// on the account page the user has to fill in.
    fn new_at_tab(
        draft: Company,
        tab: usize,
        document_sync: Option<Arc<dyn DocumentSyncPort + Send + Sync>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = text_input(window, cx, draft.name.clone(), "Chưa có tên", false);
        let tax_code = text_input(
            window,
            cx,
            draft.settings.tax_code.clone(),
            "Ví dụ: 0101248141",
            false,
        );
        let tax_code_value = draft.settings.tax_code.clone();
        let invoice_username = account_input(
            window,
            cx,
            account_username(&draft.settings.invoices.account.username, &tax_code_value),
        );
        let invoice_password = text_input(
            window,
            cx,
            draft.settings.invoices.account.password.clone(),
            "Chưa đặt mật khẩu",
            true,
        );
        let document_username = account_input(
            window,
            cx,
            account_username(&draft.settings.documents.account.username, &tax_code_value),
        );
        let document_password = text_input(
            window,
            cx,
            draft.settings.documents.account.password.clone(),
            "Chưa đặt mật khẩu",
            true,
        );
        let gmail_username = text_input(
            window,
            cx,
            draft.settings.gmail.account.username.clone(),
            "ten@gmail.com",
            false,
        );
        let gmail_password = text_input(
            window,
            cx,
            draft.settings.gmail.account.password.clone(),
            "Mật khẩu ứng dụng Gmail",
            true,
        );
        let files_root = shown_root(&draft);
        let last_tax_code = tax_code_value;
        let mut form = Self {
            tab: tab.min(3),
            draft,
            files_root,
            files_error: None,
            name,
            tax_code,
            invoice_username,
            invoice_password,
            document_username,
            document_password,
            gmail_username,
            gmail_password,
            last_tax_code,
            login_check: LoginCheck::default(),
            document_login_check: LoginCheck::default(),
            document_sync,
            _subscriptions: Vec::new(),
        };

        // The account usually is the tax code: fill it in as the user types it,
        // but never clobber a username that is not the old tax code.
        let subscription = cx.subscribe_in(
            &form.tax_code,
            window,
            |form, _, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let tax_code = value(&form.tax_code, cx);
                if tax_code == form.last_tax_code {
                    return;
                }
                for input in [&form.invoice_username, &form.document_username] {
                    let current = value(input, cx);
                    if current.is_empty() || current == form.last_tax_code {
                        let tax_code = tax_code.clone();
                        input.update(cx, |state, cx| state.set_value(tax_code, window, cx));
                    }
                }
                form.last_tax_code = tax_code;
            },
        );
        form._subscriptions.push(subscription);
        form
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
            gmail: GmailSettings {
                account: account(&self.gmail_username, &self.gmail_password),
            },
        };
        company
    }

    fn tabs(&self, cx: &mut Context<Self>) -> TabBar {
        TabBar::new("company-settings-tabs")
            .segmented()
            .children(
                ["Công ty", "Hóa đơn điện tử", "Dịch vụ công", "Gmail"]
                    .into_iter()
                    .map(|label| Tab::new().label(label)),
            )
            .selected_index(self.tab)
            .on_click(cx.listener(|this, index, _, cx| {
                this.tab = *index;
                cx.notify();
            }))
    }

    fn company_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_5()
            .child(card(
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
            ))
            .child(card(
                "company-files-card",
                "Tệp hóa đơn",
                [self.files_row(muted, cx).into_any_element()],
            ))
    }

    /// Where this company's XML, HTML and PDF files sit, with the buttons that
    /// change it. Per company, so two clients can live on two disks.
    fn files_row(&self, muted: Hsla, cx: &mut Context<Self>) -> impl IntoElement {
        let known = !self.draft.id.trim().is_empty();
        let custom = self.files_root
            != crate::infrastructure::FileStore::default_root_path()
                .display()
                .to_string();
        let mut controls = h_flex().flex_shrink_0().gap_1().items_center().child(
            Button::new("files-pick")
                .small()
                .with_variant(ButtonVariant::Secondary)
                .icon(IconName::FolderOpen)
                .label("Chọn…")
                .disabled(!known)
                .tooltip(if known {
                    "Chọn thư mục khác cho công ty này — tệp đã tải được chuyển theo"
                } else {
                    "Lưu công ty trước, rồi đổi thư mục"
                })
                .on_click(cx.listener(|form, _, _, cx| form.pick_files_root(cx))),
        );
        if custom {
            controls = controls.child(
                Button::new("files-default")
                    .small()
                    .with_variant(ButtonVariant::Ghost)
                    .label("Mặc định")
                    .disabled(!known)
                    .tooltip("Chuyển về thư mục mặc định của ứng dụng")
                    .on_click(cx.listener(|form, _, _, cx| form.use_default_files_root(cx))),
            );
        }

        v_flex()
            .w_full()
            .gap_1()
            // The path gets its own line and may shrink: a deep folder name must
            // never push the buttons out of the card.
            .child(block(
                "Thư mục lưu tệp",
                "Nơi để XML, HTML và PDF của công ty này.",
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(self.files_root.clone()),
                    )
                    .child(controls),
                muted,
            ))
            .children(self.files_error.as_ref().map(|error| {
                div()
                    .w_full()
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(error.clone())
            }))
    }

    /// Tries the hoadondientu account as typed, off the UI thread: a wrong
    /// password is better found here than at the first invoice read. The demo
    /// account is served by the app, and an empty password is not sent at all,
    /// because a failed login counts against the real tax account.
    fn check_invoice_login(&mut self, cx: &mut Context<Self>) {
        let username = value(&self.invoice_username, cx);
        let password = value(&self.invoice_password, cx);
        if username.is_empty() {
            self.login_check = LoginCheck::Failed("Chưa có tài khoản".into());
            cx.notify();
            return;
        }
        if crate::infrastructure::is_demo_account(&username) {
            self.login_check = LoginCheck::Ok;
            cx.notify();
            return;
        }
        if password.is_empty() {
            self.login_check = LoginCheck::Failed("Chưa đặt mật khẩu".into());
            cx.notify();
            return;
        }
        self.login_check = LoginCheck::Checking;
        cx.notify();
        cx.spawn(async move |form, cx| {
            let result = cx
                .background_spawn(async move {
                    crate::infrastructure::GdtClient::default().login(&username, &password)
                })
                .await;
            form.update(cx, |form, cx| {
                form.login_check = match result {
                    Ok(_) => LoginCheck::Ok,
                    Err(error) => LoginCheck::Failed(error.0),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Tries the dichvucong/thuedientu account as typed. Unlike hoadondientu's
    /// auto-solved SVG captcha, this portal's login captcha is an image the
    /// user has to read and type in.
    fn check_document_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let company = self.company(cx);
        let username = company
            .settings
            .documents
            .account
            .username
            .trim()
            .to_string();
        if username.is_empty() {
            self.document_login_check = LoginCheck::Failed("Chưa có tài khoản".into());
            cx.notify();
            return;
        }
        if crate::infrastructure::is_demo_account(&username) {
            self.document_login_check = LoginCheck::Ok;
            cx.notify();
            return;
        }
        if company.settings.documents.account.password.is_empty() {
            self.document_login_check = LoginCheck::Failed("Chưa đặt mật khẩu".into());
            cx.notify();
            return;
        }
        let Some(sync) = self.document_sync.clone() else {
            self.document_login_check = LoginCheck::Failed("Chưa cấu hình đồng bộ chứng từ".into());
            cx.notify();
            return;
        };
        self.document_login_check = LoginCheck::Checking;
        cx.notify();

        let handle = window.window_handle();
        let company_bg = company.clone();
        cx.spawn(async move |form, cx| {
            let challenge = cx
                .background_spawn(async move { sync.login_challenge(&company_bg) })
                .await;
            match challenge {
                Ok(challenge) => {
                    let form_weak = form.clone();
                    let form_for_cancel = form.clone();
                    let company_for_ok = company.clone();
                    let opened = handle.update(cx, |_, window, cx| {
                        Self::prompt_document_captcha(
                            challenge,
                            company_for_ok,
                            form_weak,
                            form_for_cancel,
                            window,
                            cx,
                        );
                    });
                    if opened.is_err() {
                        form.update(cx, |form, cx| {
                            form.document_login_check =
                                LoginCheck::Failed("Không mở được hộp thoại mã xác nhận".into());
                            cx.notify();
                        })
                        .ok();
                    }
                }
                Err(error) => {
                    form.update(cx, |form, cx| {
                        form.document_login_check = LoginCheck::Failed(error.0);
                        cx.notify();
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    /// Shows the portal's login captcha image in the settings window and
    /// submits the typed code. The answer is read by the user, never solved.
    fn prompt_document_captcha(
        challenge: CaptchaChallenge,
        company: Company,
        form_weak: WeakEntity<CompanyForm>,
        form_for_cancel: WeakEntity<CompanyForm>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let image_path = std::env::temp_dir().join(format!(
            "kta-captcha-{}.png",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default()
        ));
        if std::fs::write(&image_path, &challenge.image_png).is_err() {
            form_weak
                .update(cx, |form, cx| {
                    form.document_login_check =
                        LoginCheck::Failed("Không lưu được ảnh mã xác nhận.".into());
                    cx.notify();
                })
                .ok();
            return;
        }
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Nhập mã xác nhận trong ảnh"));
        let focus_once = Rc::new(Cell::new(true));
        window.open_alert_dialog(cx, move |alert, _, _| {
            let input = input.clone();
            let image_path = image_path.clone();
            let focus_once = focus_once.clone();
            let input_for_ok = input.clone();
            let form_weak = form_weak.clone();
            let form_for_cancel = form_for_cancel.clone();
            let company = company.clone();
            let title = challenge.title.clone();
            let description = challenge.description.clone();
            alert
                .title(title)
                .description(description)
                .confirm()
                .ok_text("Đăng nhập")
                .cancel_text("Hủy")
                .show_cancel(true)
                .content(move |content, window, cx| {
                    if focus_once.replace(false) {
                        input.focus_handle(cx).focus(window, cx);
                    }
                    content.child(
                        v_flex()
                            .gap_2()
                            .child(gpui_kit::img(image_path.clone()).w(px(190.)).h(px(48.)))
                            .child(Input::new(&input).small()),
                    )
                })
                .on_ok(move |_, _, cx| {
                    let answer = input_for_ok.read(cx).value().trim().to_string();
                    if answer.is_empty() {
                        return false;
                    }
                    form_weak
                        .update(cx, |form, cx| {
                            form.submit_document_login(company.clone(), answer, cx);
                        })
                        .ok();
                    true
                })
                .on_cancel(move |_, _, cx| {
                    form_for_cancel
                        .update(cx, |form, cx| {
                            if form.document_login_check == LoginCheck::Checking {
                                form.document_login_check = LoginCheck::Idle;
                                cx.notify();
                            }
                        })
                        .ok();
                    true
                })
        });
    }

    /// Sends the typed captcha to dichvucong and reports the result beside the
    /// check button.
    fn submit_document_login(&mut self, company: Company, answer: String, cx: &mut Context<Self>) {
        let Some(sync) = self.document_sync.clone() else {
            self.document_login_check = LoginCheck::Failed("Chưa cấu hình đồng bộ chứng từ".into());
            cx.notify();
            return;
        };
        self.document_login_check = LoginCheck::Checking;
        cx.notify();
        cx.spawn(async move |form, cx| {
            let result = cx
                .background_spawn(async move { sync.login(&company, &answer) })
                .await;
            form.update(cx, |form, cx| {
                form.document_login_check = match result {
                    Ok(()) => LoginCheck::Ok,
                    Err(error) => LoginCheck::Failed(error.0),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The check button and its verdict, in the account card's last row.
    fn login_check_control(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (success, danger, muted) = {
            let theme = cx.theme();
            (theme.success, theme.danger, theme.muted_foreground)
        };
        let color = match &self.login_check {
            LoginCheck::Idle | LoginCheck::Checking => muted,
            LoginCheck::Ok => success,
            LoginCheck::Failed(_) => danger,
        };
        let message = match &self.login_check {
            LoginCheck::Idle => String::new(),
            LoginCheck::Checking => "Đang đăng nhập…".to_string(),
            LoginCheck::Ok => "Đăng nhập được".to_string(),
            LoginCheck::Failed(message) => message.clone(),
        };
        let checking = self.login_check == LoginCheck::Checking;

        h_flex()
            .gap_2()
            .items_center()
            .justify_end()
            .child(
                Button::new("check-invoice-login")
                    .small()
                    .with_variant(ButtonVariant::Secondary)
                    .label("Kiểm tra")
                    .disabled(checking)
                    .on_click(cx.listener(|form, _, _, cx| form.check_invoice_login(cx))),
            )
            .children((!message.is_empty()).then(|| {
                div()
                    .text_xs()
                    .max_w(px(200.))
                    .text_color(color)
                    .child(message)
            }))
    }

    /// The dichvucong account's check button and verdict.
    fn document_login_check_control(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (success, danger, muted) = {
            let theme = cx.theme();
            (theme.success, theme.danger, theme.muted_foreground)
        };
        let color = match &self.document_login_check {
            LoginCheck::Idle | LoginCheck::Checking => muted,
            LoginCheck::Ok => success,
            LoginCheck::Failed(_) => danger,
        };
        let message = match &self.document_login_check {
            LoginCheck::Idle => String::new(),
            LoginCheck::Checking => "Đang đăng nhập…".to_string(),
            LoginCheck::Ok => "Đăng nhập được".to_string(),
            LoginCheck::Failed(message) => message.clone(),
        };
        let checking = self.document_login_check == LoginCheck::Checking;

        h_flex()
            .gap_2()
            .items_center()
            .justify_end()
            .child(
                Button::new("check-document-login")
                    .small()
                    .with_variant(ButtonVariant::Secondary)
                    .label("Kiểm tra")
                    .disabled(checking)
                    .on_click(
                        cx.listener(|form, _, window, cx| form.check_document_login(window, cx)),
                    ),
            )
            .children((!message.is_empty()).then(|| {
                div()
                    .text_xs()
                    .max_w(px(200.))
                    .text_color(color)
                    .child(message)
            }))
    }

    /// Asks the OS for a folder and points this company at it.
    fn pick_files_root(&mut self, cx: &mut Context<Self>) {
        if self.draft.id.trim().is_empty() {
            return;
        }
        cx.spawn(async move |form, cx| {
            let picked = cx
                .background_spawn(async {
                    crate::ui::export_dialog::ask_folder("Chọn thư mục lưu tệp hóa đơn")
                })
                .await;
            let Some(path) = picked else {
                return;
            };
            form.update(cx, |form, cx| form.apply_files_root(path, cx))
                .ok();
        })
        .detach();
    }

    /// Puts the company back on the app's own folder.
    fn use_default_files_root(&mut self, cx: &mut Context<Self>) {
        self.apply_files_root(crate::infrastructure::FileStore::default_root_path(), cx);
    }

    /// Points the company at `root`. The move happens here, not on Save (the
    /// folder is a disk fact, not a form field), and off the UI thread, because a
    /// store can hold thousands of files.
    fn apply_files_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let company_id = self.draft.id.clone();
        if company_id.is_empty() {
            return;
        }
        let shown = root.display().to_string();
        cx.spawn(async move |form, cx| {
            let moved = cx
                .background_spawn(async move {
                    crate::infrastructure::FileStore::set_root(&company_id, &root)
                })
                .await;
            form.update(cx, |form, cx| {
                match moved {
                    Ok(()) => {
                        form.files_root = shown;
                        form.files_error = None;
                    }
                    Err(error) => form.files_error = Some(error.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn invoice_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let sync = &self.draft.settings.invoices;

        v_flex()
            .gap_5()
            .child(card(
                "invoice-account-card",
                "Tài khoản hoadondientu",
                [
                    row(
                        "Tài khoản",
                        "hoadondientu.gdt.gov.vn",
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
                    row(
                        "Kiểm tra đăng nhập",
                        "Đăng nhập thử ngay, để biết tài khoản đúng trước khi tải.",
                        self.login_check_control(cx),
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

        v_flex()
            .gap_5()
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
                    row(
                        "Kiểm tra đăng nhập",
                        "Đăng nhập thử vào Cổng DVC và Thuế điện tử. Cần nhập mã xác nhận trong ảnh.",
                        self.document_login_check_control(cx),
                        muted,
                    )
                    .into_any_element(),
                ],
            ))
            .child(card(
                "document-scope-card",
                "Nguồn dữ liệu",
                [block(
                    "Tờ khai đã nộp",
                    "Hồ sơ từ 01/07/2025 trên dichvucong.gdt.gov.vn (Cổng DVC) và \
                     hồ sơ trước 01/07/2025 trên Thuế điện tử (eTax).",
                    div(),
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

    fn gmail_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;

        v_flex()
            .gap_5()
            .child(card(
                "gmail-account-card",
                "Hộp thư Gmail",
                [
                    row(
                        "Email",
                        "Địa chỉ Gmail nhận hóa đơn điện tử.",
                        input(&self.gmail_username, 240.),
                        muted,
                    )
                    .into_any_element(),
                    row(
                        "Mật khẩu ứng dụng",
                        "Tạo trong Tài khoản Google → Bảo mật → Mật khẩu ứng dụng (cần bật xác minh 2 bước).",
                        password_input(&self.gmail_password, 240.),
                        muted,
                    )
                    .into_any_element(),
                ],
            ))
            .child(card(
                "gmail-scan-card",
                "Tải PDF từ Gmail",
                [block(
                    "Cách hoạt động",
                    "Khi bấm “Tải PDF từ Gmail cho kỳ này” (hoặc “Tìm trong Gmail” trên một hóa đơn),                      ứng dụng quét thư có tệp đính kèm trong khoảng thời gian đó và lưu PDF vào đúng                      hóa đơn đang thiếu bản gốc. Thư có XML được nhận diện chính xác; thư chỉ có PDF                      được đối chiếu theo số hóa đơn, ký hiệu và MST người bán.",
                    div(),
                    muted,
                )
                .into_any_element()],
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

/// The account to show for `username`: the stored one, or the tax code, which
/// is what most logins use.
fn account_username(username: &str, tax_code: &str) -> String {
    if username.trim().is_empty() {
        tax_code.trim().to_string()
    } else {
        username.to_string()
    }
}

/// A trimmed input value, so stored settings never keep stray whitespace.
fn value(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_string()
}

/// Portal account logins are free text: some carry a letter suffix or a
/// branch/hyphen part (e.g. `2456456456-001`, `45645645-QL`), so the account
/// fields deliberately set no numeric mask, pattern or validator. Only
/// surrounding whitespace is trimmed when the form is saved.
fn account_input(window: &mut Window, cx: &mut App, value: String) -> Entity<InputState> {
    text_input(window, cx, value, "Tên đăng nhập", false)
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

/// A titled section holding settings rows, flat like an editor's settings
/// pane: a muted heading over the rows, no box around them.
fn card(
    id: &'static str,
    title: &'static str,
    children: impl IntoIterator<Item = AnyElement>,
) -> impl IntoElement {
    GroupBox::new()
        .id(id)
        .title(div().text_xs().font_weight(FontWeight::MEDIUM).child(title))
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
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .child(title),
        )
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
            3 => self.gmail_page(cx).into_any_element(),
            _ => self.company_page(cx).into_any_element(),
        };

        v_flex().w_full().gap_4().child(self.tabs(cx)).child(page)
    }
}

/// The folder the row shows: what the store resolves for this company, or the
/// app's default while the company has no id yet.
fn shown_root(draft: &Company) -> String {
    if draft.id.trim().is_empty() {
        crate::infrastructure::FileStore::default_root_path()
    } else {
        crate::infrastructure::FileStore::company_root(&draft.id)
    }
    .display()
    .to_string()
}

/// The company settings in their own window: the same form, with room to
/// breathe, a scroll region and a fixed footer. A popup sized itself to a fixed
/// width, so a long folder path or a small screen could push the controls out of
/// reach — a window that scrolls cannot.
struct CompanyWindow {
    form: Entity<CompanyForm>,
    on_save: SaveHandler,
    /// `None` while adding a company: there is nothing to delete yet.
    on_delete: Option<DeleteHandler>,
    /// The name field takes the focus once, when the window first draws.
    focused: Cell<bool>,
}

impl CompanyWindow {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let company = self.form.read(cx).company(cx);
        (self.on_save)(&company, cx);
        window.remove_window();
    }

    /// Asks once, then removes the company and closes this window. The
    /// confirmation lives here, next to the settings being edited, instead of on
    /// a row in the sidebar where a mis-click is one pixel away.
    fn ask_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(on_delete) = self.on_delete.clone() else {
            return;
        };
        let company = self.form.read(cx).company(cx);
        let id = company.id.clone();
        let name = company.name.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let on_delete = on_delete.clone();
            let id = id.clone();
            alert
                .title(format!("Xóa công ty “{name}”?"))
                .description(
                    "Hóa đơn, chứng từ và chi tiết đã lưu của công ty sẽ bị xóa khỏi \
                     cơ sở dữ liệu. Tệp XML, HTML, PDF trong thư mục vẫn được giữ lại.",
                )
                .confirm()
                .ok_text("Xóa")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("Hủy")
                .on_ok(move |_, window, cx| {
                    on_delete(&id, cx);
                    window.remove_window();
                    true
                })
        });
    }
}

impl Render for CompanyWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Ready to type the moment it opens, on the field that belongs to the
        // tab it opened on.
        if !self.focused.replace(true) {
            let form = self.form.read(cx);
            let input = match form.tab {
                1 if value(&form.invoice_username, cx).is_empty() => &form.invoice_username,
                1 => &form.invoice_password,
                2 if value(&form.document_username, cx).is_empty() => &form.document_username,
                2 => &form.document_password,
                3 if value(&form.gmail_username, cx).is_empty() => &form.gmail_username,
                3 => &form.gmail_password,
                _ => &form.name,
            };
            input.focus_handle(cx).focus(window, cx);
        }
        let theme = cx.theme().clone();

        v_flex()
            .size_full()
            .bg(theme.background)
            // The window's own title bar names it ("Thêm công ty" / "Thông tin
            // công ty"), so the content does not repeat it — one line of context
            // is enough.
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
                    .child("Thông tin, tài khoản, tệp và lịch tải dữ liệu của công ty."),
            )
            // The only scrollable part, so the footer never leaves the window.
            .child(
                div()
                    .id("company-settings-scroll")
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
                    .children(self.on_delete.as_ref().map(|_| {
                        Button::new("company-delete")
                            .small()
                            .with_variant(ButtonVariant::Danger)
                            .icon(IconName::Delete)
                            .label("Xóa công ty…")
                            .tooltip("Xóa công ty này và dữ liệu đã tải về máy")
                            .on_click(cx.listener(|window, _, win, cx| window.ask_delete(win, cx)))
                    }))
                    .child(div().flex_1())
                    .child(
                        Button::new("company-cancel")
                            .small()
                            .with_variant(ButtonVariant::Secondary)
                            .label("Hủy")
                            .on_click(cx.listener(|_, _, window, _| window.remove_window())),
                    )
                    .child(
                        Button::new("company-save")
                            .small()
                            .with_variant(ButtonVariant::Primary)
                            .label("Lưu")
                            .on_click(cx.listener(|window, _, win, cx| window.save(win, cx))),
                    ),
            )
    }
}

/// Opens the company settings in their own window. `is_new` only changes the
/// wording; `on_save` gets the company as filled in when the user confirms.
pub fn open_company_window(
    draft: Company,
    is_new: bool,
    tab: usize,
    document_sync: Option<Arc<dyn DocumentSyncPort + Send + Sync>>,
    cx: &mut App,
    on_save: impl Fn(&Company, &mut App) + 'static,
    on_delete: impl Fn(&str, &mut App) + 'static,
) -> Result<()> {
    let title = if is_new {
        "Thêm công ty"
    } else {
        "Thông tin công ty"
    };
    // Centred on the screen, with a readable minimum: the form scrolls inside.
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
            title: Some(title.into()),
            ..Default::default()
        }),
        // A free-standing window, not `WindowKind::Dialog`: that one is a panel
        // presented as a sheet attached to the main window — it cannot be moved,
        // does not resize on its own and blocks the window behind it, which is
        // not what "settings in a window" should feel like.
        kind: WindowKind::Normal,
        window_min_size: Some(size(px(560.), px(420.))),
        ..Default::default()
    };

    let on_save: SaveHandler = Rc::new(on_save);
    // A new company has no row yet, so there is nothing to delete.
    let on_delete: Option<DeleteHandler> = (!is_new).then(|| Rc::new(on_delete) as DeleteHandler);
    // `gpui_kit::open_window`, not `cx.open_window`: the kit puts its own window
    // `Root` around the view, which is what supplies tooltips, overlays and
    // focus coordination. Without it the settings window would look right and
    // quietly lose its tooltips.
    open_window(options, cx, move |window, cx| {
        let form = cx.new(|cx| CompanyForm::new_at_tab(draft, tab, document_sync, window, cx));
        cx.new(move |_| CompanyWindow {
            form,
            on_save,
            on_delete,
            focused: Cell::new(false),
        })
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    // No `use super::*`: that glob pulls GPUI's `test` attribute in.
    use super::{CompanyForm, LoginCheck, shown_root};
    use crate::domain::{Account, Company, CompanySettings, InvoiceSync};
    use gpui_kit::{
        AppContext as _, Context, Entity, IntoElement, Render, TestAppContext, Window, WindowHandle,
    };

    #[test]
    fn a_company_without_an_id_shows_the_app_s_default_folder() {
        assert_eq!(
            shown_root(&Company::new("", "Công ty mới")),
            crate::infrastructure::FileStore::default_root_path()
                .display()
                .to_string()
        );
    }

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

    fn open_form_at(cx: &mut TestAppContext, draft: Company, tab: usize) -> WindowHandle<FormHost> {
        cx.update(gpui_kit::init);
        cx.add_window(|window, cx| {
            let form = cx.new(|cx| CompanyForm::new_at_tab(draft, tab, None, window, cx));
            FormHost(form)
        })
    }

    #[gpui_kit::test]
    fn account_inputs_accept_letters_and_hyphens_as_typed(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let form_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let slot = form_slot.clone();
        let window = cx.add_window(move |window, cx| {
            let form = cx
                .new(|cx| CompanyForm::new_at_tab(Company::new("c1", "Acme"), 1, None, window, cx));
            *slot.borrow_mut() = Some(form.clone());
            gpui_kit::component::Root::new(form, window, cx)
        });
        let form = form_slot.borrow().clone().expect("form");
        let mut visual = gpui_kit::VisualTestContext::from_window(window.into(), cx);
        let draw = |visual: &mut gpui_kit::VisualTestContext| {
            visual.run_until_parked();
            visual.update(|window, cx| window.draw(cx).clear(cx));
        };
        visual.update(|window, cx| {
            form.update(cx, |form, cx| {
                form.invoice_username
                    .update(cx, |state, cx| state.focus(window, cx));
            });
        });
        draw(&mut visual);
        visual.simulate_input("45645645-QL");
        visual.update(|window, cx| {
            form.update(cx, |form, cx| {
                assert_eq!(
                    super::value(&form.invoice_username, cx),
                    "45645645-QL",
                    "an account with a letter suffix must be typed as written"
                );
                form.tab = 2;
                cx.notify();
                form.document_username
                    .update(cx, |state, cx| state.focus(window, cx));
            });
        });
        draw(&mut visual);
        visual.simulate_input("2456456456-001");
        visual.update(|_, cx| {
            let form = form.read(cx);
            assert_eq!(super::value(&form.document_username, cx), "2456456456-001");
            let company = form.company(cx);
            assert_eq!(company.settings.invoices.account.username, "45645645-QL");
            assert_eq!(
                company.settings.documents.account.username,
                "2456456456-001"
            );
        });
    }

    #[gpui_kit::test]
    fn opening_settings_for_a_missing_account_selects_that_account_tab(cx: &mut TestAppContext) {
        for (tab, expected) in [(1usize, 1usize), (2, 2)] {
            let window = open_form_at(cx, Company::new("c1", "Acme"), tab);
            window
                .update(cx, |host, _, cx| {
                    assert_eq!(host.0.read(cx).tab, expected);
                })
                .unwrap();
        }
        // An out-of-range tab falls back to the last tab (Gmail).
        let window = open_form_at(cx, Company::new("c1", "Acme"), 9);
        window
            .update(cx, |host, _, cx| {
                assert_eq!(host.0.read(cx).tab, 3, "clamped to the last tab");
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn form_returns_the_edited_fields_and_keeps_the_sync_choices(cx: &mut TestAppContext) {
        let mut draft = Company::new("c1", "Acme");
        draft.settings.invoices.auto_sync_minutes = 60;
        draft.settings.documents.auto_sync_minutes = 1440;
        draft.settings.invoices.pos_invoice = false;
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
                        (&form.gmail_username, " ketoan@gmail.com "),
                        (&form.gmail_password, "gmail-app-pass"),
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
                    assert_eq!(company.settings.documents.auto_sync_minutes, 1440);
                    assert_eq!(
                        company.settings.gmail.account,
                        Account {
                            username: "ketoan@gmail.com".into(),
                            password: "gmail-app-pass".into(),
                        }
                    );
                });
            })
            .unwrap();
    }

    /// The tax code usually is the login: a new company shows it in both
    /// accounts instead of leaving them blank.
    #[gpui_kit::test]
    fn an_empty_account_starts_from_the_tax_code(cx: &mut TestAppContext) {
        let mut draft = Company::new("", "Acme");
        draft.settings.tax_code = " 0101248141 ".into();
        let window = open_form(cx, draft);

        window
            .update(cx, |host, _, cx| {
                let company = host.0.read(cx).company(cx);
                assert_eq!(company.settings.tax_code, "0101248141");
                assert_eq!(
                    company.settings.invoices.account.username, "0101248141",
                    "the login is the tax code"
                );
                assert_eq!(company.settings.documents.account.username, "0101248141");
            })
            .unwrap();
    }

    #[test]
    fn a_typed_username_is_kept_over_the_tax_code() {
        assert_eq!(super::account_username("", "0101248141"), "0101248141");
        assert_eq!(
            super::account_username("hddt-user", "0101248141"),
            "hddt-user"
        );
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
    fn checking_document_login_validates_before_calling_the_portal(cx: &mut TestAppContext) {
        let window = open_form_at(cx, Company::new("c1", "Acme"), 2);
        window
            .update(cx, |host, window, cx| {
                let form = host.0.clone();
                form.update(cx, |form, cx| {
                    form.document_username
                        .update(cx, |state, cx| state.set_value("", window, cx));
                    form.check_document_login(window, cx);
                    assert_eq!(
                        form.document_login_check,
                        LoginCheck::Failed("Chưa có tài khoản".into())
                    );

                    form.document_username
                        .update(cx, |state, cx| state.set_value("dvc-user", window, cx));
                    form.document_password
                        .update(cx, |state, cx| state.set_value("", window, cx));
                    form.check_document_login(window, cx);
                    assert_eq!(
                        form.document_login_check,
                        LoginCheck::Failed("Chưa đặt mật khẩu".into())
                    );

                    form.document_password
                        .update(cx, |state, cx| state.set_value("secret", window, cx));
                    form.check_document_login(window, cx);
                    assert_eq!(
                        form.document_login_check,
                        LoginCheck::Failed("Chưa cấu hình đồng bộ chứng từ".into())
                    );

                    form.document_username
                        .update(cx, |state, cx| state.set_value("demo", window, cx));
                    form.check_document_login(window, cx);
                    assert_eq!(form.document_login_check, LoginCheck::Ok);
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
