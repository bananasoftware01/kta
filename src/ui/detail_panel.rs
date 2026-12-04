//! The invoice detail view: one invoice, in its own dock tab, so several can be
//! open at once and dragged or split like any other tab.
//!
//! Deliberately flat — a header, two parties, the item table, the totals. No
//! nested cards: the only heavy element is the table itself.

use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::description_list::DescriptionList;
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::tag::{Tag, TagVariant};
use gpui_kit::component::{ActiveTheme, Disableable as _, Icon, IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::application::WorkspaceTab;
use crate::domain::{Invoice, InvoiceDetail, InvoiceStatus, Party};

use crate::ui::detail_items_table::DetailItemsDelegate;

/// The user closed the detail tab: the root drops it from its open tabs.
pub struct DetailClosed(pub String);

/// This invoice's tab came to the front, with the list it was opened from, so
/// the title bar can point back there.
pub struct DetailActivated {
    pub target: WorkspaceTab,
    pub invoice: Invoice,
}

/// What the panel has to say about the invoice it was handed.
#[derive(Clone, Debug, PartialEq)]
pub enum DetailState {
    /// The detail is being read from the portal.
    Loading,
    Ready,
    Failed(String),
}

pub struct InvoiceDetailPanel {
    focus_handle: FocusHandle,
    /// The list this invoice was opened from: what "back" means here.
    target: WorkspaceTab,
    invoice: Invoice,
    detail: Option<InvoiceDetail>,
    state: DetailState,
    table: Entity<TableState<DetailItemsDelegate>>,
}

impl InvoiceDetailPanel {
    pub fn new(
        invoice: Invoice,
        target: WorkspaceTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let table = cx.new(|cx| TableState::new(DetailItemsDelegate::new(Vec::new()), window, cx));
        Self {
            focus_handle: cx.focus_handle(),
            target,
            invoice,
            detail: None,
            state: DetailState::Loading,
            table,
        }
    }

    pub fn set_detail(&mut self, detail: InvoiceDetail, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            *table.delegate_mut() = DetailItemsDelegate::new(detail.items.clone());
            table.refresh(cx);
        });
        self.detail = Some(detail);
        self.state = DetailState::Ready;
        cx.notify();
    }

    pub fn set_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.state = DetailState::Failed(message);
        cx.notify();
    }

    pub fn invoice(&self) -> &Invoice {
        &self.invoice
    }

    pub fn state(&self) -> &DetailState {
        &self.state
    }

    /// The small uppercase caption above a block.
    fn caption(&self, text: impl Into<String>, cx: &App) -> AnyElement {
        div()
            .text_size(px(10.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.theme().muted_foreground)
            .child(text.into())
            .into_any_element()
    }

    /// One party as a native description list: themed label colour, labels and
    /// values aligned without a card around them.
    fn party(&self, title: &str, party: &Party, cx: &App) -> AnyElement {
        let mut list = DescriptionList::vertical().columns(1).bordered(false);
        list = list.item("Tên", party.name.clone(), 1);
        if !party.person.is_empty() {
            list = list.item("Người mua", party.person.clone(), 1);
        }
        if !party.tax_code.is_empty() {
            list = list.item("MST", party.tax_code.clone(), 1);
        }
        if !party.address.is_empty() {
            list = list.item("Địa chỉ", party.address.clone(), 1);
        }

        v_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(self.caption(title, cx))
            .child(list)
            .into_any_element()
    }

    /// The totals as one native description list, figures right-aligned.
    fn totals(&self, detail: &InvoiceDetail, cx: &App) -> AnyElement {
        let money = |value: String| div().w_full().text_right().child(value).into_any_element();
        let mut list = DescriptionList::horizontal()
            .columns(1)
            .bordered(false)
            .label_width(px(160.));

        list = list.item(
            "Cộng tiền hàng",
            money(InvoiceDetail::money(detail.before_tax)),
            1,
        );
        if detail.tax_groups.is_empty() {
            if detail.tax > 0.0 {
                list = list.item("Tiền thuế GTGT", money(InvoiceDetail::money(detail.tax)), 1);
            }
        } else {
            for group in &detail.tax_groups {
                list = list.item(
                    format!("Thuế GTGT {}", group.rate),
                    money(InvoiceDetail::money(group.tax)),
                    1,
                );
            }
        }
        list = list.item(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Tổng thanh toán")
                .into_any_element(),
            money(InvoiceDetail::money(detail.total)),
            1,
        );

        v_flex()
            .w_full()
            .max_w(px(360.))
            .ml_auto()
            .child(list)
            .when(!detail.total_words.is_empty(), |block| {
                block.child(
                    div()
                        .pt_1()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("Bằng chữ: {}", detail.total_words)),
                )
            })
            .into_any_element()
    }

    /// The status as a native outline tag, coloured by what it means.
    fn status(&self, status: InvoiceStatus) -> AnyElement {
        let variant = match status {
            InvoiceStatus::New | InvoiceStatus::Replacement | InvoiceStatus::Adjustment => {
                TagVariant::Success
            }
            InvoiceStatus::Replaced | InvoiceStatus::Adjusted => TagVariant::Warning,
            InvoiceStatus::Cancelled => TagVariant::Danger,
        };
        Tag::new()
            .with_variant(variant)
            .outline()
            .rounded_full()
            .child(status.to_string())
            .into_any_element()
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let has_file = self.invoice.file_path.is_some();
        let has_detail = self.detail.is_some();
        // A PDF is not fetched by the app, but it is where the others are: if
        // one was dropped into the month's `pdf/` folder, offer it.
        let has_pdf = crate::ui::reveal::has_pdf(&self.invoice);
        let invoice = &self.invoice;

        let date = self
            .detail
            .as_ref()
            .and_then(|detail| detail.issued_on)
            .unwrap_or(invoice.issued_on);
        let mut meta = format!(
            "{} · {} · {}",
            invoice.symbol,
            invoice.number,
            date.format("%d/%m/%Y")
        );
        if let Some(form) = self
            .detail
            .as_ref()
            .map(|detail| detail.form.clone())
            .filter(|form| !form.is_empty())
        {
            meta.push_str(&format!(" · {form}"));
        }

        h_flex()
            .w_full()
            .gap_3()
            .px_5()
            .py_3()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Hóa đơn {}", invoice.number)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(meta),
                    ),
            )
            .child(self.status(invoice.status))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .child(
                        Button::new("detail-xml")
                            .small()
                            .with_variant(ButtonVariant::Ghost)
                            .icon(IconName::SquareTerminal)
                            .label("XML")
                            .disabled(!has_file)
                            .tooltip(if has_file {
                                "Mở bản gốc bằng ứng dụng mặc định"
                            } else {
                                "Chưa tải bản gốc của hóa đơn này"
                            })
                            .on_click(cx.listener(|panel, _, _, _| {
                                if let Some(path) = panel.invoice.file_path.clone() {
                                    crate::ui::reveal::open(&path);
                                }
                            })),
                    )
                    .child(
                        Button::new("detail-pdf")
                            .small()
                            .with_variant(ButtonVariant::Ghost)
                            .icon(IconName::File)
                            .label("PDF")
                            .disabled(!has_pdf)
                            .tooltip(if has_pdf {
                                "Mở bản PDF trong thư mục pdf/ của kỳ"
                            } else {
                                "Chưa có PDF: thả tệp vào thư mục pdf/ của kỳ"
                            })
                            .on_click(cx.listener(|panel, _, _, _| {
                                crate::ui::reveal::open_sibling(
                                    &panel.invoice,
                                    crate::domain::KIND_PDF,
                                );
                            })),
                    )
                    .child(
                        Button::new("detail-folder")
                            .small()
                            .with_variant(ButtonVariant::Ghost)
                            .icon(IconName::FolderOpen)
                            .label("Thư mục")
                            .tooltip("Mở thư mục chứa các tệp của hóa đơn này")
                            .on_click(cx.listener(|panel, _, _, _| {
                                crate::ui::reveal::open_invoice_folder(&panel.invoice);
                            })),
                    )
                    .child(
                        Button::new("detail-html")
                            .small()
                            .with_variant(ButtonVariant::Secondary)
                            .icon(IconName::FileText)
                            .label("HTML")
                            .disabled(!has_detail)
                            .tooltip("Mở bản thể hiện HTML (in được) trong trình duyệt")
                            .on_click(cx.listener(|panel, _, _, cx| {
                                let Some(detail) = panel.detail.clone() else {
                                    return;
                                };
                                match crate::ui::reveal::write_derived(
                                    &panel.invoice,
                                    "html",
                                    &detail.to_html(),
                                ) {
                                    Some(path) => crate::ui::reveal::open(&path),
                                    None => panel.set_error("Không ghi được bản HTML".into(), cx),
                                }
                            })),
                    ),
            )
            .into_any_element()
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();

        if let DetailState::Failed(message) = &self.state {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .p_6()
                .child(
                    div()
                        .w_full()
                        .max_w(px(480.))
                        .child(Alert::error("detail-failed", message.clone())),
                )
                .into_any_element();
        }

        let Some(detail) = &self.detail else {
            return h_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(Spinner::new().small().color(theme.primary))
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("Đang tải chi tiết…"),
                )
                .into_any_element();
        };

        // The table takes the height its rows need, so a one-line invoice does
        // not leave a scrolling hole and a long one still scrolls in place.
        let table_height = (detail.items.len() as f32 * 32.0 + 40.0).clamp(80.0, 420.0);

        v_flex()
            .id("invoice-detail")
            .size_full()
            .gap_6()
            .px_5()
            .py_4()
            .overflow_y_scroll()
            .child(
                h_flex()
                    .w_full()
                    .gap_10()
                    .items_start()
                    .child(self.party("Người bán", &detail.seller, cx))
                    .child(self.party("Người mua", &detail.buyer, cx)),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(self.caption("Hàng hóa, dịch vụ", cx))
                    .child(
                        div()
                            .w_full()
                            .h(px(table_height))
                            .child(DataTable::new(&self.table).stripe(true).bordered(false)),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(Separator::horizontal())
                    .child(self.totals(detail, cx)),
            )
            .when(
                detail.signed_by.is_some() || detail.signed_at.is_some(),
                |panel| {
                    panel.child(
                        h_flex()
                            .gap_2()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .when_some(detail.signed_by.clone(), |row, name| {
                                row.child(format!("Ký bởi {name}"))
                            })
                            .when_some(detail.signed_at.clone(), |row, at| {
                                row.child(format!("· {at}"))
                            }),
                    )
                },
            )
            .into_any_element()
    }
}

impl Render for InvoiceDetailPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let header = self.header(cx);
        let body = self.body(cx);
        v_flex()
            .size_full()
            .bg(theme.background)
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
    }
}

impl Focusable for InvoiceDetailPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for InvoiceDetailPanel {
    fn panel_name(&self) -> &'static str {
        "InvoiceDetail"
    }

    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        if active {
            cx.emit(DetailActivated {
                target: self.target.clone(),
                invoice: self.invoice.clone(),
            });
        }
    }

    fn on_removed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DetailClosed(self.invoice.id.clone()));
    }
}

impl Panel for InvoiceDetailPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        h_flex()
            .gap_1p5()
            .items_center()
            .child(
                Icon::new(IconName::FileText)
                    .small()
                    .text_color(theme.primary),
            )
            .child(format!("HĐ {}", self.invoice.number))
    }

    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some(format!("HĐ {}", self.invoice.number).into())
    }

    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        Some(PanelControl::Toolbar)
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }
}

impl EventEmitter<PanelEvent> for InvoiceDetailPanel {}
impl EventEmitter<DetailClosed> for InvoiceDetailPanel {}
impl EventEmitter<DetailActivated> for InvoiceDetailPanel {}

#[cfg(test)]
mod tests {
    use super::{DetailState, InvoiceDetailPanel};
    use crate::domain::{Invoice, InvoiceDetail, InvoiceSide, InvoiceStatus};
    use chrono::NaiveDate;
    use gpui_kit::{AppContext as _, Context, Entity, IntoElement, Render, TestAppContext, Window};

    fn invoice() -> Invoice {
        Invoice {
            id: "i1".into(),
            company_id: "c1".into(),
            side: InvoiceSide::Purchase,
            number: "00000783".into(),
            symbol: "C26TLV".into(),
            symbol_template: "1".into(),
            seller_tax_code: "0106180909".into(),
            issued_on: NaiveDate::from_ymd_opt(2026, 8, 14).unwrap(),
            partner_name: "CÔNG TY TNHH TƯ VẤN THUẾ LONG VIỆT".into(),
            partner_tax_code: "0106180909".into(),
            status: InvoiceStatus::New,
            total_vnd: 1_200_000,
            detail_loaded: true,
            file_path: None,
        }
    }

    /// Hosts the panel in a window; the panel itself needs a window to build.
    struct Host(Entity<InvoiceDetailPanel>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }

    #[gpui_kit::test]
    fn the_panel_loads_then_shows_the_detail_it_is_given(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            Host(cx.new(|cx| {
                let target = crate::application::WorkspaceTab::new(
                    "c1",
                    "Acme",
                    crate::domain::CompanyItemKind::Invoices(crate::domain::InvoiceSide::Purchase),
                );
                InvoiceDetailPanel::new(invoice(), target, window, cx)
            }))
        });
        window
            .update(cx, |host, _, cx| {
                let panel = host.0.clone();
                assert_eq!(panel.read(cx).state(), &DetailState::Loading);
                let detail = InvoiceDetail::from_json(
                    r#"{"shdon": 783, "khhdon": "C26TLV", "nbten": "Bên bán",
                        "hdhhdvu": [{"stt": 1, "ten": "Phí tư vấn", "thtien": 1111111}],
                        "tgtttbso": 1200000}"#,
                )
                .expect("detail");
                panel.update(cx, |panel, cx| panel.set_detail(detail, cx));
                assert_eq!(panel.read(cx).state(), &DetailState::Ready);
                assert_eq!(panel.read(cx).invoice().id, "i1");
            })
            .unwrap();
        // Drawing is on in this test: the whole body is laid out once.
        cx.run_until_parked();
    }
}
