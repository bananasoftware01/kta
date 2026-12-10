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
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme, Disableable as _, Icon, IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use std::path::PathBuf;
use std::sync::Arc;

use crate::application::{WorkspaceTab, XmlImport};
use crate::domain::{Invoice, InvoiceDetail, InvoiceSide, Party};

use crate::ui::detail_items_table::DetailItemsDelegate;

/// The two ways to look at one invoice: the working view, and the sheet the tax
/// authority would recognise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PanelView {
    #[default]
    Detail,
    /// `Bản thuế`: the invoice as the tax authority's rendition prints it, drawn
    /// by this app — no file, no browser.
    Rendition,
}

/// The user closed the detail tab: the root drops it from its open tabs.
pub struct DetailClosed(pub String);

/// The file a preview is showing was imported: the invoice is in the store now,
/// so the tab can turn into an ordinary detail tab and the book can show it.
pub struct XmlImported(pub Invoice);

/// A file waiting to be imported. The panel shows it exactly like a stored
/// invoice and offers the one action that writes it.
pub struct PendingImport {
    pub path: PathBuf,
    /// Known when the file was opened from a book tab; `None` when it was opened
    /// on its own, like any document — then the user picks where it goes, and
    /// only that click can validate anything.
    pub target: Option<(crate::domain::Company, crate::domain::InvoiceSide)>,
    /// Every company, for that picker.
    pub companies: Vec<crate::domain::Company>,
    pub import: Arc<dyn XmlImport>,
}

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
    /// Set while this invoice came from a file and is not in the store yet.
    pending: Option<PendingImport>,
    /// Why the last import attempt failed, shown above the invoice.
    import_error: Option<String>,
    view: PanelView,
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
            pending: None,
            import_error: None,
            view: PanelView::Detail,
            table,
        }
    }

    /// The same panel, for an invoice that came from a file and is not in the
    /// store yet: the detail is already parsed, so it draws immediately, and the
    /// header offers the import instead of the file actions.
    pub fn preview(
        invoice: Invoice,
        target: WorkspaceTab,
        detail: InvoiceDetail,
        pending: PendingImport,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let table = cx
            .new(|cx| TableState::new(DetailItemsDelegate::new(detail.items.clone()), window, cx));
        Self {
            focus_handle: cx.focus_handle(),
            target,
            invoice,
            detail: Some(detail),
            state: DetailState::Ready,
            pending: Some(pending),
            import_error: None,
            view: PanelView::Detail,
            table,
        }
    }

    /// Writes what the preview shows: the file, the row, the detail. A local file
    /// and one database write are fast enough to stay on this thread.
    fn import_now(
        &mut self,
        target: crate::domain::Company,
        side: crate::domain::InvoiceSide,
        cx: &mut Context<Self>,
    ) {
        // The chosen place is remembered, so retrying after a refusal does not
        // ask again.
        if let Some(pending) = &mut self.pending {
            pending.target = Some((target.clone(), side));
        }
        let Some(pending) = &self.pending else {
            return;
        };
        match pending.import.import(&target, side, &pending.path) {
            Ok(invoice) => {
                // The tab becomes an ordinary detail tab: the stored invoice
                // carries its file path, so `Bản gốc` lights up.
                self.invoice = invoice.clone();
                self.pending = None;
                self.import_error = None;
                cx.emit(XmlImported(invoice));
            }
            Err(error) => self.import_error = Some(error.to_string()),
        }
        cx.notify();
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

    /// Whether the tax rendition is the view on screen.
    #[cfg(test)]
    pub(crate) fn is_rendition(&self) -> bool {
        self.view == PanelView::Rendition
    }

    /// Switches to the tax rendition, for tests.
    #[cfg(test)]
    pub(crate) fn show_rendition(&mut self, cx: &mut Context<Self>) {
        self.view = PanelView::Rendition;
        cx.notify();
    }

    /// Whether this tab is still showing a file that is not in the store.
    #[cfg(test)]
    pub(crate) fn has_pending_import(&self) -> bool {
        self.pending.is_some()
    }

    /// The import button, for tests: a click without a window.
    #[cfg(test)]
    pub(crate) fn import_pending(
        &mut self,
        company: crate::domain::Company,
        side: crate::domain::InvoiceSide,
        cx: &mut Context<Self>,
    ) {
        self.import_now(company, side, cx);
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

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let has_file = self.invoice.file_path.is_some();
        let has_detail = self.detail.is_some();
        // A PDF is not fetched by the app, but it is where the others are: a
        // PDF dropped in (or saved there from the HTML rendition's print
        // dialog) is opened, and when there is none the folder it belongs in
        // opens instead of a dead button.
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
        // Where the record came from: the portal, or a file the user opened.
        // Both can hold the same invoice, so the detail says which one this is.
        if let Some(source) = self.detail.as_ref().map(|detail| detail.source) {
            meta.push_str(&format!(" · nguồn: {}", source.label().to_lowercase()));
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
            .child(crate::ui::status_tag(invoice.status, &theme))
            .child(if let Some(pending) = &self.pending {
                // A file that is not in the store yet has no original or
                // rendition to open: the one action that matters is the write —
                // and when the file was opened on its own, the user picks the
                // company and the book first.
                let file = pending
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                let panel = cx.entity();
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .items_center()
                    .child(match &pending.target {
                        Some((company, side)) => {
                            let company = company.clone();
                            let side = *side;
                            Button::new("detail-import")
                                .small()
                                .with_variant(ButtonVariant::Primary)
                                .icon(IconName::ArrowDown)
                                .label("Nhập vào")
                                .tooltip(format!(
                                    "Nhập hóa đơn này vào {} · {} từ tệp {file}",
                                    company.name,
                                    book(side),
                                ))
                                .on_click(cx.listener(move |panel, _, _, cx| {
                                    panel.import_now(company.clone(), side, cx)
                                }))
                                .into_any_element()
                        }
                        None => {
                            let companies = pending.companies.clone();
                            let entity = panel.clone();
                            Button::new("detail-import")
                                .small()
                                .with_variant(ButtonVariant::Primary)
                                .icon(IconName::ArrowDown)
                                .label("Nhập vào…")
                                .tooltip(format!(
                                    "Chọn công ty và sổ để nhập hóa đơn từ tệp {file}"
                                ))
                                .dropdown_menu(move |menu, _, _| {
                                    let mut menu = menu.scrollable(companies.len() > 8);
                                    for company in &companies {
                                        menu = menu.separator().label(company.name.clone());
                                        for side in [InvoiceSide::Sold, InvoiceSide::Purchase] {
                                            let company = company.clone();
                                            let entity = entity.clone();
                                            menu =
                                                menu.item(PopupMenuItem::new(book(side)).on_click(
                                                    move |_, _, cx| {
                                                        entity.update(cx, |panel, cx| {
                                                            panel.import_now(
                                                                company.clone(),
                                                                side,
                                                                cx,
                                                            )
                                                        });
                                                    },
                                                ));
                                        }
                                    }
                                    menu
                                })
                                .into_any_element()
                        }
                    })
                    .into_any_element()
            } else {
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .child(
                        // The original: the seller's PDF when there is one, else
                        // the XML, which is the legal record. One word for both,
                        // because to the user it is the same document.
                        Button::new("detail-original")
                            .small()
                            .with_variant(ButtonVariant::Ghost)
                            .icon(IconName::File)
                            .label("Bản gốc")
                            .disabled(!has_file && !has_pdf)
                            .tooltip(match (has_pdf, has_file) {
                                (true, _) => "Mở bản gốc (PDF) của hóa đơn",
                                (false, true) => "Mở bản gốc (XML) của hóa đơn",
                                (false, false) => "Chưa có bản gốc của hóa đơn này",
                            })
                            .on_click(cx.listener(move |panel, _, _, _| {
                                if has_pdf {
                                    crate::ui::reveal::open_sibling(
                                        &panel.invoice,
                                        crate::domain::KIND_PDF,
                                    );
                                } else if let Some(path) = panel.invoice.file_path.clone() {
                                    crate::ui::reveal::open(&panel.invoice.company_id, &path);
                                }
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
                        // `Bản thuế`: the invoice as the tax authority's
                        // rendition prints it. A view, not a file.
                        Button::new("detail-rendition")
                            .small()
                            .with_variant(ButtonVariant::Secondary)
                            .icon(IconName::FileText)
                            .label("Bản thuế")
                            .disabled(!has_detail)
                            .tooltip("Xem bản thể hiện hóa đơn — bản mà cơ quan thuế đọc")
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.view = PanelView::Rendition;
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            })
            .into_any_element()
    }

    /// `Chi tiết | Bản thuế` and, on the rendition, the one thing that leaves the
    /// app: the printer. The invoice is the same either way — this only changes
    /// how it is read.
    fn view_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let rendition = self.view == PanelView::Rendition;
        h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .px_5()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("detail-view-detail")
                            .xsmall()
                            .with_variant(if rendition {
                                ButtonVariant::Ghost
                            } else {
                                ButtonVariant::Secondary
                            })
                            .label("Chi tiết")
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.view = PanelView::Detail;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("detail-view-rendition")
                            .xsmall()
                            .with_variant(if rendition {
                                ButtonVariant::Secondary
                            } else {
                                ButtonVariant::Ghost
                            })
                            .label("Bản thuế")
                            .disabled(self.detail.is_none())
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.view = PanelView::Rendition;
                                cx.notify();
                            })),
                    ),
            )
            .child(div().flex_1())
            // Printing writes the rendition beside the invoice, so a file that
            // has not been imported yet has nowhere to put it.
            .when(rendition && self.pending.is_none(), |row| {
                row.child(
                    Button::new("detail-print")
                        .xsmall()
                        .with_variant(ButtonVariant::Ghost)
                        .icon(IconName::FileText)
                        .label("In…")
                        .tooltip("In bản thuế — mở bản thể hiện để hệ thống in")
                        .on_click(cx.listener(|panel, _, _, cx| panel.print(cx))),
                )
            })
            .into_any_element()
    }

    /// Hands the rendition to the system's print path.
    ///
    /// shortcut: no PDF writer in this build, so the sheet is written as the HTML
    /// rendition and opened in the browser, where ⌘P prints it. Add a PDF writer
    /// (and send it to `lp`) when printing must not leave the app.
    fn print(&mut self, cx: &mut Context<Self>) {
        let Some(detail) = self.detail.clone() else {
            return;
        };
        if self.pending.is_some() {
            return;
        }
        match crate::ui::reveal::write_derived(&self.invoice, "html", &detail.to_html()) {
            Some(path) => crate::ui::reveal::open(&self.invoice.company_id, &path),
            None => self.set_error("Không ghi được bản thể hiện để in".into(), cx),
        }
    }

    /// The invoice as the tax authority's rendition prints it: a sheet, centred,
    /// with the title, the parties, the lines, the totals, the words and the
    /// signature — the same facts as the detail, in the order a paper invoice
    /// puts them.
    fn rendition(&self, detail: &InvoiceDetail, _cx: &mut Context<Self>) -> AnyElement {
        // The official rendition's own colours, not the app's: an invoice is a
        // paper document, so it looks the same in every theme — white sheet, black
        // ink, the gold double rule the GDT template draws, Times New Roman. None
        // of these come from `cx.theme()` on purpose (see `xml-to-html.ts` in the
        // hddt project, which this mirrors).
        let page = v_flex()
            .w_full()
            .max_w(px(794.)) // A4 at 96 dpi, the width of the GDT template
            .mx_auto()
            .p(px(24.))
            .bg(rgb(0xffffff))
            .font_family("Times New Roman")
            .text_color(rgb(0x111111))
            .text_size(px(13.))
            .border_2()
            .border_color(rgb(0x915715));

        let mut sheet = page
            // -- heading: the invoice's own name, then số/ký hiệu/ngày
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(17.))
                            .font_weight(FontWeight::BOLD)
                            .child(detail.form.to_uppercase()),
                    )
                    .child(div().w_full().text_center().child(format!(
                        "Số: {} · Ký hiệu: {}",
                        detail.number, detail.symbol
                    )))
                    .child(div().w_full().text_center().child(match detail.issued_on {
                        Some(date) => date.format("Ngày %d tháng %m năm %Y").to_string(),
                        None => String::new(),
                    })),
            )
            // -- the two parties, as the paper prints them
            .child(rule())
            .child(party_lines(
                "Người bán",
                vec![
                    ("Đơn vị bán hàng", detail.seller.name.clone()),
                    ("Mã số thuế", detail.seller.tax_code.clone()),
                    ("Địa chỉ", detail.seller.address.clone()),
                ],
            ))
            .child(rule())
            .child(party_lines(
                "Người mua",
                vec![
                    ("Họ tên người mua", detail.buyer.person.clone()),
                    ("Tên đơn vị", detail.buyer.name.clone()),
                    ("Mã số thuế", detail.buyer.tax_code.clone()),
                    ("Địa chỉ", detail.buyer.address.clone()),
                ],
            ))
            .child(rule())
            .child(
                h_flex()
                    .w_full()
                    .gap_8()
                    .child(format!("Hình thức thanh toán: {}", detail.payment))
                    .child(format!("Đồng tiền thanh toán: {}", detail.currency)),
            )
            // -- the lines, in the official column order
            .child(items_table(detail));

        // -- the totals block: cộng tiền hàng, each VAT rate, then the total
        let money_line = |label: String, value: f64, bold: bool| {
            h_flex()
                .w_full()
                .gap_2()
                .child(
                    div()
                        .w(px(260.))
                        .map(|cell| {
                            if bold {
                                cell.font_weight(FontWeight::BOLD)
                            } else {
                                cell
                            }
                        })
                        .child(label),
                )
                .child(
                    div()
                        .w(px(120.))
                        .text_right()
                        .child(InvoiceDetail::money(value)),
                )
        };
        sheet = sheet.child(rule()).child(money_line(
            "Cộng tiền hàng".into(),
            detail.before_tax,
            false,
        ));
        for group in &detail.tax_groups {
            sheet = sheet.child(money_line(
                format!("Tiền thuế GTGT ({})", group.rate),
                group.tax,
                false,
            ));
        }
        sheet = sheet.child(money_line(
            "Tổng cộng tiền thanh toán".into(),
            detail.total,
            true,
        ));
        if !detail.total_words.is_empty() {
            sheet = sheet.child(
                div()
                    .w_full()
                    .italic()
                    .child(format!("Số tiền viết bằng chữ: {}", detail.total_words)),
            );
        }
        sheet = sheet.child(rule());

        // -- the signature block, and the note that the signed original is the file
        let sheet = sheet
            .child(
                h_flex()
                    .w_full()
                    .gap_8()
                    .justify_between()
                    .py_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .items_center()
                            .child("Người mua hàng".to_string()),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .items_center()
                            .child("Người bán hàng".to_string())
                            .children(detail.signed_by.clone().map(|name| {
                                div().text_size(px(11.)).child(format!("Ký bởi: {name}"))
                            })),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .pt_2()
                    .text_size(px(10.))
                    .child(
                        "Bản thể hiện tạo từ dữ liệu chi tiết đã lưu; bản gốc có chữ ký số là tệp XML đi kèm.",
                    ),
            );

        // The sheet scrolls; the page around it is the app's, the paper is not.
        v_flex()
            .id("invoice-rendition")
            .size_full()
            .p_6()
            .overflow_y_scroll()
            .bg(rgb(0xf4f1ee))
            .child(sheet)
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
        let body = match (self.view, self.detail.as_ref()) {
            (PanelView::Rendition, Some(detail)) => self.rendition(&detail.clone(), cx),
            _ => body,
        };
        let strip = self.detail.as_ref().map(|_| self.view_strip(cx));
        v_flex()
            .size_full()
            .bg(theme.background)
            .child(header)
            .children(strip)
            .children(self.import_error.as_ref().map(|error| {
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .px_5()
                    .py_2()
                    .bg(theme.danger.opacity(0.12))
                    .text_xs()
                    .text_color(theme.danger)
                    .child(Icon::new(IconName::TriangleAlert).xsmall())
                    .child(div().flex_1().min_w_0().child(error.clone()))
            }))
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
impl EventEmitter<XmlImported> for InvoiceDetailPanel {}
impl EventEmitter<DetailActivated> for InvoiceDetailPanel {}

/// A hairline on the paper. Grey ink, not the theme's border: the sheet must
/// look the same in every theme.
fn rule() -> AnyElement {
    div()
        .w_full()
        .h(px(1.))
        .bg(rgb(0xbbbbbb))
        .into_any_element()
}

/// One party as the printed invoice has it: a heading, then label/value rows.
/// Empty values are left out — a retail buyer has no name and no tax code, and a
/// blank row would look like a missing fact.
fn party_lines(title: &str, rows: Vec<(&str, String)>) -> AnyElement {
    let mut block = v_flex()
        .w_full()
        .gap_0p5()
        .child(div().font_weight(FontWeight::BOLD).child(title.to_string()));
    for (label, value) in rows {
        if value.trim().is_empty() {
            continue;
        }
        block = block.child(
            h_flex()
                .w_full()
                .gap_1()
                .items_start()
                .child(div().w(px(150.)).flex_shrink_0().child(label.to_string()))
                .child(div().flex_1().min_w_0().child(value)),
        );
    }
    block.into_any_element()
}

/// One bordered cell of the item table.
fn cell(width: Option<f32>, align_right: bool, text: String) -> AnyElement {
    cell_styled(width, align_right, false, text)
}

/// A cell, optionally bold (the table's heading row).
fn cell_styled(width: Option<f32>, align_right: bool, bold: bool, text: String) -> AnyElement {
    let cell = h_flex()
        .when_some(width, |cell, width| cell.w(px(width)).flex_shrink_0())
        .map(|cell| if width.is_none() { cell.flex_1() } else { cell })
        .px_1()
        .py_1()
        .border_r_1()
        .border_b_1()
        .border_color(rgb(0x333333))
        .items_center()
        .child(
            div()
                .w_full()
                .map(|text_div| {
                    if align_right {
                        text_div.text_right()
                    } else {
                        text_div
                    }
                })
                .map(|text_div| {
                    if bold {
                        text_div.font_weight(FontWeight::BOLD)
                    } else {
                        text_div
                    }
                })
                .child(text),
        );
    cell.into_any_element()
}

/// The line items, in the official column order and with the official headings:
/// a bordered grid drawn by the app, so no theme colour leaks into the paper.
fn items_table(detail: &InvoiceDetail) -> AnyElement {
    let widths: [Option<f32>; 10] = [
        Some(38.),
        Some(84.),
        Some(70.),
        None,
        Some(46.),
        Some(62.),
        Some(84.),
        Some(74.),
        Some(64.),
        Some(96.),
    ];
    let headings = [
        "STT",
        "Tính chất",
        "Mã hàng",
        "Tên hàng hóa, dịch vụ",
        "ĐVT",
        "Số lượng",
        "Đơn giá",
        "Chiết khấu",
        "Thuế suất",
        "Thành tiền",
    ];
    let right = [
        false, false, false, false, false, true, true, true, false, true,
    ];

    let mut table = v_flex()
        .w_full()
        .border_t_1()
        .border_l_1()
        .border_color(rgb(0x333333));
    table = table.child(
        h_flex().w_full().children(
            headings
                .iter()
                .enumerate()
                .map(|(ix, heading)| cell_styled(widths[ix], right[ix], true, heading.to_string()))
                .collect::<Vec<_>>(),
        ),
    );
    for item in &detail.items {
        let kind = match item.kind {
            2 => "Khuyến mại",
            3 => "Chiết khấu",
            4 => "Ghi chú",
            5 => "Đặc trưng",
            _ => "Hàng hóa, dịch vụ",
        };
        let quantity = if item.quantity_absent {
            String::new()
        } else {
            InvoiceDetail::quantity(item.quantity)
        };
        let values = [
            item.stt.to_string(),
            kind.to_string(),
            item.code.clone(),
            item.name.clone(),
            item.unit.clone(),
            quantity,
            InvoiceDetail::money(item.price),
            InvoiceDetail::money(item.discount),
            item.tax_label(),
            InvoiceDetail::money(item.amount),
        ];
        table = table.child(
            h_flex().w_full().children(
                values
                    .into_iter()
                    .enumerate()
                    .map(|(ix, value)| cell(widths[ix], right[ix], value))
                    .collect::<Vec<_>>(),
            ),
        );
    }
    table.into_any_element()
}

/// `Hóa đơn bán ra` / `Hóa đơn mua vào`, for the picker and the tooltip.
fn book(side: InvoiceSide) -> &'static str {
    match side {
        InvoiceSide::Sold => "Hóa đơn bán ra",
        InvoiceSide::Purchase => "Hóa đơn mua vào",
    }
}

#[cfg(test)]
mod tests {
    use super::{DetailState, InvoiceDetailPanel};
    use crate::domain::{Invoice, InvoiceDetail, InvoiceSide, InvoiceStatus};
    use chrono::NaiveDate;
    use gpui_kit::{
        AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
        TestAppContext, Window, div,
    };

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
            // Full size, or the panel lays out at zero and draws no text.
            div().size_full().child(self.0.clone())
        }
    }

    /// `Bản thuế` is a second view of the same invoice, not another file: the
    /// same parsed detail, the same line items, drawn the way a paper invoice
    /// reads. The old file-chrome words are gone — nobody knows what "HTML" is.
    #[gpui_kit::test]
    fn the_rendition_is_a_view_of_the_same_invoice(cx: &mut TestAppContext) {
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
            .update(cx, |host, window, cx| {
                let panel = host.0.clone();
                let detail = InvoiceDetail::from_json(
                    r#"{"shdon": 783, "khhdon": "C26TLV", "thdon": "Hóa đơn GTGT",
                        "nbten": "Bên bán", "nmmst": "0304043037",
                        "hdhhdvu": [{"stt": 1, "ten": "Phí tư vấn", "thtien": 1111111}],
                        "tgtttbso": 1200000, "tgtttbchu": "Một triệu hai trăm nghìn"}"#,
                )
                .expect("detail");
                panel.update(cx, |panel, cx| panel.set_detail(detail, cx));
                assert!(!panel.read(cx).is_rendition(), "the working view first");

                // The rendition lays out from the same parsed detail.
                panel.update(cx, |panel, cx| panel.show_rendition(cx));
                assert!(panel.read(cx).is_rendition());
                let rows = panel.read(cx).table.read(cx).delegate().count();
                assert_eq!(rows, 1, "the same line items, whichever view");
                window.draw(cx).clear(cx);
            })
            .unwrap();
        cx.run_until_parked();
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
