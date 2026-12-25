//! The invoice detail view: one invoice, in its own dock tab, so several can be
//! open at once and dragged or split like any other tab.
//!
//! Deliberately flat — a header, two parties, the item table, the totals. No
//! nested cards: the only heavy element is the table itself.

use gpui_kit::base::{ElementExt as _, h_flex, v_flex};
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
use crate::domain::{Invoice, InvoiceDetail, InvoiceSide, Party, RelatedInvoice, format_vnd};

use crate::ui::detail_items_table::DetailItemsDelegate;
use crate::ui::webview::EmbeddedWebView;

/// The user closed the detail tab: the root drops it from its open tabs.
pub struct DetailClosed(pub String);

/// The three ways to look at one invoice, in the same tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PanelView {
    /// The working view: parties, lines, totals, the file actions.
    #[default]
    Detail,
    /// `Bản thuế`: the tax authority's own rendition, drawn by its generator.
    Rendition,
    /// `Bản gốc`: the seller's PDF, shown by the system's PDF engine.
    Original,
}

/// What one native document in the panel shows.
enum WebSource {
    /// An HTML page — the official rendition.
    Page(String),
    /// A file on disk — the seller's PDF.
    File(PathBuf),
}

/// One native document: what it loads, and the web view once the panel has laid
/// one out for it.
struct WebDoc {
    source: WebSource,
    web: std::rc::Rc<std::cell::RefCell<Option<EmbeddedWebView>>>,
    /// A line under the header when the document needs explaining (a stand-in,
    /// say).
    note: Option<String>,
}

impl WebDoc {
    fn page(html: String) -> Self {
        Self {
            source: WebSource::Page(html),
            web: std::rc::Rc::new(std::cell::RefCell::new(None)),
            note: None,
        }
    }

    fn file(path: PathBuf, note: Option<String>) -> Self {
        Self {
            source: WebSource::File(path),
            web: std::rc::Rc::new(std::cell::RefCell::new(None)),
            note,
        }
    }

    fn has_note(&self) -> bool {
        self.note.is_some()
    }
}

/// One invoice's rendition, ready to show: the official page, dated the way the
/// table and the detail view date it.
fn rendition_of(detail_json: String, issued_on: chrono::NaiveDate, background: &str) -> WebDoc {
    WebDoc::page(crate::ui::official::page_with_background(
        &detail_json,
        Some(issued_on),
        background,
    ))
}

/// What `Bản gốc` shows: the real PDF when it is on disk, otherwise the one
/// action that brings it there.
enum OriginalState {
    Missing,
    Loading,
    Ready(WebDoc),
    Failed(String),
}

/// The seller's document when it was already saved or dropped beside the
/// invoice; otherwise the empty state that offers to fetch it.
fn original_of(invoice: &Invoice) -> OriginalState {
    match crate::ui::reveal::pdf_path(invoice) {
        Some(path) => OriginalState::Ready(WebDoc::file(path, None)),
        None => OriginalState::Missing,
    }
}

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

/// The reload button on a detail tab: read this invoice's detail again.
pub struct DetailReloadRequested(pub Invoice);

/// The user asked to fetch and show this invoice's original PDF.
pub struct PdfRequested(pub Invoice);

/// The user asked to find this invoice's original PDF in the company's Gmail.
pub struct GmailPdfRequested(pub Invoice);

/// The user asked to open the original invoice a replacement/adjustment
/// refers to.
pub struct RelatedInvoiceRequested {
    pub invoice: Invoice,
    pub related: RelatedInvoice,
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
    /// `Some` when this invoice can be rendered the official way: the detail JSON
    /// is what the generator reads, whether the invoice is in the store or came
    /// from a file.
    rendition: Option<WebDoc>,
    /// The seller's document: the PDF when it is there, the empty/loading/error
    /// state that offers to fetch it otherwise.
    original: OriginalState,
    /// Whether this tab is the one on screen; the web view hides when it is not.
    active: bool,
    table: Entity<TableState<DetailItemsDelegate>>,
}

impl InvoiceDetailPanel {
    pub fn new(
        invoice: Invoice,
        target: WorkspaceTab,
        detail_json: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let table = cx.new(|cx| TableState::new(DetailItemsDelegate::new(Vec::new()), window, cx));
        let original = original_of(&invoice);
        let background = cx.theme().background.to_string();
        let rendition =
            detail_json.map(|json| rendition_of(json, invoice.issued_on, &background));
        Self {
            focus_handle: cx.focus_handle(),
            target,
            invoice,
            detail: None,
            state: DetailState::Loading,
            pending: None,
            import_error: None,
            view: PanelView::Detail,
            rendition,
            original,
            active: false,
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
        detail_json: String,
        pending: PendingImport,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let table = cx
            .new(|cx| TableState::new(DetailItemsDelegate::new(detail.items.clone()), window, cx));
        let original = original_of(&invoice);
        let issued_on = detail.issued_on.unwrap_or(invoice.issued_on);
        let background = cx.theme().background.to_string();
        let rendition = Some(rendition_of(detail_json, issued_on, &background));
        Self {
            focus_handle: cx.focus_handle(),
            target,
            invoice,
            detail: Some(detail),
            state: DetailState::Ready,
            pending: Some(pending),
            import_error: None,
            view: PanelView::Detail,
            rendition,
            original,
            active: false,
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
                // carries its file path, so the original becomes openable.
                self.invoice = invoice.clone();
                self.pending = None;
                self.import_error = None;
                cx.emit(XmlImported(invoice));
            }
            Err(error) => self.import_error = Some(error.to_string()),
        }
        cx.notify();
    }

    /// The detail arrived. `detail_json` is the same record in the portal's
    /// shape, which is what the official rendition generator reads: without it a
    /// tab that opened before the read could never offer `Bản thuế` until it was
    /// closed and opened again.
    pub fn set_detail(
        &mut self,
        detail: InvoiceDetail,
        detail_json: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.table.update(cx, |table, cx| {
            *table.delegate_mut() = DetailItemsDelegate::new(detail.items.clone());
            table.refresh(cx);
        });
        let issued_on = detail.issued_on.unwrap_or(self.invoice.issued_on);
        self.detail = Some(detail);
        if let Some(json) = detail_json {
            let background = cx.theme().background.to_string();
            self.rendition = Some(rendition_of(json, issued_on, &background));
        }
        self.state = DetailState::Ready;
        cx.notify();
    }

    /// Back to the spinner: a read of this invoice's detail was asked for.
    pub fn set_loading(&mut self, cx: &mut Context<Self>) {
        self.state = DetailState::Loading;
        cx.notify();
    }

    /// The reload button: the panel does not read the portal itself, it asks for
    /// the read and says so while it waits.
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.set_loading(cx);
        cx.emit(DetailReloadRequested(self.invoice.clone()));
    }

    pub fn set_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.state = DetailState::Failed(message);
        cx.notify();
    }

    /// Switches this tab to the seller's PDF, the way the row menu's "Xem PDF
    /// gốc" or the list's request asks.
    pub fn show_original(&mut self, cx: &mut Context<Self>) {
        self.show_view(PanelView::Original, cx);
    }

    /// A PDF download is in flight for this invoice: keep the user on the
    /// document view and show that it is working.
    pub fn set_original_loading(&mut self, cx: &mut Context<Self>) {
        self.original = OriginalState::Loading;
        cx.notify();
    }

    /// The PDF landed: drop any old native view and point the document view at
    /// the new file, so the web engine loads the real bytes.
    pub fn set_original_ready(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let OriginalState::Ready(doc) = &self.original {
            *doc.web.borrow_mut() = None;
        }
        self.original = OriginalState::Ready(WebDoc::file(path, None));
        cx.notify();
    }

    pub fn set_original_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.original = OriginalState::Failed(message);
        cx.notify();
    }

    /// The user asked for the original PDF: the root owns the download, the tab
    /// only says which invoice it is for.
    fn request_original(&self, cx: &mut Context<Self>) {
        cx.emit(PdfRequested(self.invoice.clone()));
    }

    /// The user asked to look for the original PDF in Gmail instead of the
    /// provider portal.
    fn request_gmail_original(&self, cx: &mut Context<Self>) {
        cx.emit(GmailPdfRequested(self.invoice.clone()));
    }

    /// A bulk pass may have downloaded this invoice's PDF while the tab was
    /// open: pick it up from disk without disturbing a ready or in-flight view.
    pub fn refresh_original_pdf(&mut self, cx: &mut Context<Self>) {
        if matches!(self.original, OriginalState::Missing | OriginalState::Failed(_))
            && let Some(path) = crate::ui::reveal::pdf_path(&self.invoice)
        {
            self.set_original_ready(path, cx);
        }
    }

    pub fn invoice(&self) -> &Invoice {
        &self.invoice
    }

    /// Whether the tax rendition is the view on screen.
    #[cfg(test)]
    pub(crate) fn is_rendition(&self) -> bool {
        self.view == PanelView::Rendition
    }

    /// Whether the seller's document is the view on screen.
    #[cfg(test)]
    pub(crate) fn is_original(&self) -> bool {
        self.view == PanelView::Original
    }

    /// Whether the seller's real PDF is ready to show.
    #[cfg(test)]
    pub(crate) fn has_original(&self) -> bool {
        matches!(self.original, OriginalState::Ready(_))
    }

    /// Whether this invoice can be rendered the official way at all.
    #[cfg(test)]
    pub(crate) fn has_rendition(&self) -> bool {
        self.rendition.is_some()
    }

    /// Switches views, for tests.
    #[cfg(test)]
    pub(crate) fn show_rendition(&mut self, cx: &mut Context<Self>) {
        self.show_view(PanelView::Rendition, cx);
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

    /// The document's own identity: who it is from (or to), and the four facts
    /// that name it — số, ký hiệu, ngày, tổng. `Hóa đơn 210` said nothing the
    /// number did not; a name is what a user recognises the invoice by.
    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let invoice = &self.invoice;

        let title = {
            let partner = invoice.partner_label();
            if partner.is_empty() {
                self.detail
                    .as_ref()
                    .map(|detail| detail.seller.name.clone())
                    .unwrap_or_else(|| format!("Hóa đơn {}", invoice.number))
            } else {
                partner.to_string()
            }
        };
        let date = self
            .detail
            .as_ref()
            .and_then(|detail| detail.issued_on)
            .unwrap_or(invoice.issued_on);
        let mut meta = format!(
            "Số {} · {} · {}",
            invoice.number,
            invoice.symbol,
            date.format("%d/%m/%Y")
        );
        if invoice.total_vnd > 0 {
            meta.push_str(&format!(" · {} ₫", format_vnd(invoice.total_vnd)));
        }

        h_flex()
            .w_full()
            .gap_3()
            .px_4()
            .py_2()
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
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(meta),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(crate::ui::status_color(invoice.status, &theme))
                    .child(invoice.status.short()),
            )
            // Where the record came from: the portal, or a file the user opened.
            // Both can hold the same invoice, so the detail says which one this is.
            .when_some(
                self.detail.as_ref().map(|detail| detail.source),
                |row, source| {
                    row.child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(source.label().to_lowercase()),
                    )
                },
            )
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
                h_flex().flex_shrink_0().into_any_element()
            })
            .into_any_element()
    }

    /// `Chi tiết | Bản thuế` and, on the rendition, the one action that leaves the
    /// app: the printer. The invoice is the same either way.
    fn view_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let rendition = self.view == PanelView::Rendition;
        let original = self.view == PanelView::Original;
        let has_pdf = matches!(self.original, OriginalState::Ready(_));
        let can_original = has_pdf || self.pending.is_none();
        let available = self.rendition.is_some();
        h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .px_4()
            .py_1p5()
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
                                panel.show_view(PanelView::Detail, cx);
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
                            .disabled(!available)
                            .tooltip(if available {
                                "Bản thể hiện hóa đơn — bản chuẩn Tổng cục Thuế"
                            } else {
                                "Chưa có chi tiết hóa đơn để dựng bản thể hiện"
                            })
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.show_view(PanelView::Rendition, cx);
                            })),
                    ),
            )
            .child(
                Button::new("detail-view-original")
                    .xsmall()
                    .with_variant(if original {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .label("Bản gốc")
                    .disabled(!can_original)
                    .tooltip(if has_pdf {
                        "Bản gốc (PDF) của hóa đơn"
                    } else if self.pending.is_some() {
                        "Nhập hóa đơn vào công ty trước khi tải PDF gốc"
                    } else {
                        "Chưa có PDF gốc — bấm để xem và tải"
                    })
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.show_view(PanelView::Original, cx);
                    })),
            )
            // A file that is not in the store has nothing to read again: the
            // reload reads this invoice's detail from the portal.
            .when(self.pending.is_none(), |row| {
                row.child(
                    Button::new("detail-reload")
                        .xsmall()
                        .with_variant(ButtonVariant::Ghost)
                        .icon(IconName::RefreshCw)
                        .label("Tải lại")
                        // A read is already running: a second one would only ask
                        // the portal the same question twice.
                        .disabled(matches!(self.state, DetailState::Loading))
                        .tooltip("Đọc lại chi tiết hóa đơn này từ hoadondientu")
                        .on_click(cx.listener(|panel, _, _, cx| panel.reload(cx))),
                )
            })
            .child(div().flex_1())
            // The invoice's folder: where its files live, whichever view is on
            // screen.
            .child(
                Button::new("detail-folder")
                    .xsmall()
                    .with_variant(ButtonVariant::Ghost)
                    .icon(IconName::FolderOpen)
                    .label("Thư mục")
                    .tooltip("Mở thư mục chứa các tệp của hóa đơn này")
                    .on_click(cx.listener(|panel, _, _, _| {
                        crate::ui::reveal::open_invoice_folder(&panel.invoice);
                    })),
            )
            .when(rendition, |row| {
                row.child(
                    Button::new("detail-browser")
                        .xsmall()
                        .with_variant(ButtonVariant::Ghost)
                        .icon(IconName::Globe)
                        .label("Trình duyệt")
                        .tooltip("Mở bản thể hiện trong trình duyệt")
                        .on_click(cx.listener(|panel, _, _, _| panel.open_rendition_in_browser())),
                )
                .child(
                    Button::new("detail-print")
                        .xsmall()
                        .with_variant(ButtonVariant::Ghost)
                        .icon(IconName::FileText)
                        .label("In…")
                        .tooltip("In bản thể hiện — hộp thoại in của hệ thống")
                        .on_click(cx.listener(|panel, _, _, _| panel.print_rendition())),
                )
            })
            .when(original && has_pdf, |row| {
                row.child(
                    Button::new("detail-original-out")
                        .xsmall()
                        .with_variant(ButtonVariant::Ghost)
                        .icon(IconName::FolderOpen)
                        .label("Mở ngoài")
                        .tooltip("Mở tệp PDF bằng ứng dụng mặc định")
                        .on_click(cx.listener(|panel, _, _, _| {
                            if let OriginalState::Ready(doc) = &panel.original
                                && let WebSource::File(path) = &doc.source
                            {
                                crate::ui::reveal::open_path(path);
                            }
                        })),
                )
                .child(
                    Button::new("detail-original-print")
                        .xsmall()
                        .with_variant(ButtonVariant::Ghost)
                        .icon(IconName::FileText)
                        .label("In…")
                        .tooltip("In bản gốc — hộp thoại in của hệ thống")
                        .on_click(cx.listener(|panel, _, _, _| panel.print_original())),
                )
            })
            .into_any_element()
    }

    /// A line under the header when the document on screen needs explaining.
    fn view_note(&self, theme: &gpui_kit::component::Theme) -> Option<AnyElement> {
        let doc = match self.view {
            PanelView::Rendition => self.rendition.as_ref(),
            PanelView::Original => match &self.original {
                OriginalState::Ready(doc) => Some(doc),
                _ => None,
            },
            PanelView::Detail => None,
        }?;
        if !doc.has_note() {
            return None;
        }
        Some(
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .px_4()
                .py_1p5()
                .bg(theme.warning.opacity(0.12))
                .text_xs()
                .text_color(theme.warning)
                .child(Icon::new(IconName::TriangleAlert).xsmall())
                .child(div().flex_1().min_w_0().child(doc.note.clone()?))
                .into_any_element(),
        )
    }

    /// Switches what the tab shows. Leaving the rendition hides the native view:
    /// it floats above the GPUI scene, so it must never outlive its turn.
    fn show_view(&mut self, view: PanelView, cx: &mut Context<Self>) {
        self.view = view;
        self.set_web_visible(view);
        cx.notify();
    }

    /// Shows the native view of `view` (when this tab is on screen) and hides the
    /// other one: a child view floats above the GPUI scene, so only the document
    /// on screen may be visible.
    fn set_web_visible(&self, view: PanelView) {
        let original_doc = match &self.original {
            OriginalState::Ready(doc) => Some(doc),
            _ => None,
        };
        for (doc_view, doc) in [
            (PanelView::Rendition, self.rendition.as_ref()),
            (PanelView::Original, original_doc),
        ] {
            if let Some(doc) = doc
                && let Some(web) = doc.web.borrow().as_ref()
            {
                web.set_visible(self.active && doc_view == view);
            }
        }
    }

    /// Prints the sheet through the system's print panel: the web view prints
    /// itself (`printOperationWithPrintInfo:`), so no browser and no PDF writer.
    ///
    /// shortcut: only the macOS backend can print today; elsewhere the page is
    /// written to a temp file and opened, which is where the print dialog lives.
    fn print_rendition(&mut self) {
        let printed = self
            .rendition
            .as_ref()
            .and_then(|doc| doc.web.borrow().as_ref().map(EmbeddedWebView::print))
            .unwrap_or(false);
        if !printed {
            self.open_rendition_in_browser();
        }
    }

    /// Prints the seller's document — the PDF prints through the same panel.
    fn print_original(&mut self) {
        if let OriginalState::Ready(doc) = &self.original
            && let Some(web) = doc.web.borrow().as_ref()
        {
            web.print();
        }
    }

    /// The same sheet, in the browser: for a second screen, a bigger window, or a
    /// machine whose print panel the app cannot reach.
    fn open_rendition_in_browser(&mut self) {
        let Some(rendition) = &self.rendition else {
            return;
        };
        let path = std::env::temp_dir().join(format!("kta-hoadon-{}.html", self.invoice.number));
        let WebSource::Page(page) = &rendition.source else {
            return;
        };
        if std::fs::write(&path, page).is_ok() {
            crate::ui::reveal::open_path(&path);
        }
    }

    /// The rendition body: the native web view sits in this rectangle. It is
    /// created on the first layout (a web view needs one), follows the rectangle
    /// every frame, and shows only while this view and this tab are on screen.
    /// A native document's body: the web view sits in this rectangle. It is
    /// created on the first layout of its view (a web view needs one), follows the
    /// rectangle every frame, and shows only while this view and this tab are on
    /// screen.
    fn web_body(&self, doc: &WebDoc, view: PanelView, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let web = doc.web.clone();
        let source = match &doc.source {
            WebSource::Page(html) => WebSource::Page(html.clone()),
            WebSource::File(path) => WebSource::File(path.clone()),
        };
        let active = self.active && self.view == view;
        let background = crate::ui::webview::rgba(theme.background);
        let ready = std::rc::Rc::new(std::cell::Cell::new(web.borrow().is_some()));

        v_flex()
            .relative()
            .size_full()
            .child(
                // Under the native view: the first frame, and any platform that
                // refuses to make one.
                v_flex()
                    .absolute()
                    .inset_0()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .when(!ready.get(), |hint| {
                        hint.child(
                            Icon::new(IconName::FileText)
                                .size(px(28.))
                                .text_color(theme.muted_foreground),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(match view {
                                    PanelView::Original => "Đang mở bản gốc…",
                                    _ => "Đang dựng bản thể hiện…",
                                }),
                        )
                    }),
            )
            // Breathing room around the document: the page is the paper, the
            // space around it is the app's. The padding sits on this wrapper and
            // the web view is measured on the inner box.
            .child(div().flex_1().min_h_0().px_4().pt_3().pb_4().child(
                div().size_full().on_prepaint(move |bounds, window, _cx| {
                    let mut web = web.borrow_mut();
                    if web.is_none() {
                        *web = match &source {
                            WebSource::Page(html) => {
                                EmbeddedWebView::html(window, html, bounds, background)
                            }
                            WebSource::File(path) => {
                                EmbeddedWebView::file(window, path, bounds, background)
                            }
                        };
                    }
                    if let Some(view) = web.as_ref() {
                        view.set_bounds(bounds);
                        view.set_visible(active);
                    }
                }),
            ))
            .into_any_element()
    }

    /// What `Bản gốc` draws before there is a PDF to show: the explicit
    /// download button, a spinner while it is fetched, or why it failed.
    fn original_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        match &self.original {
            OriginalState::Ready(doc) => self.web_body(doc, PanelView::Original, cx),
            OriginalState::Loading => h_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(Spinner::new().small().color(theme.primary))
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("Đang tải PDF gốc…"),
                )
                .into_any_element(),
            OriginalState::Failed(message) => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .p_6()
                .child(
                    div()
                        .w_full()
                        .max_w(px(520.))
                        .child(Alert::error("pdf-failed", message.clone())),
                )
                .child(
                    Button::new("detail-pdf-retry")
                        .small()
                        .with_variant(ButtonVariant::Primary)
                        .icon(IconName::ArrowDown)
                        .label("Thử lại")
                        .on_click(cx.listener(|panel, _, _, cx| panel.request_original(cx))),
                )
                .into_any_element(),
            OriginalState::Missing => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .p_6()
                .child(
                    Icon::new(IconName::FileText)
                        .size(px(32.))
                        .text_color(theme.muted_foreground),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child("Chưa có PDF gốc"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_center()
                        .max_w(px(440.))
                        .text_color(theme.muted_foreground)
                        .child(if self.pending.is_some() {
                            "Nhập hóa đơn vào công ty trước, rồi tải bản gốc từ nhà cung cấp."
                        } else {
                            "Tải bản gốc (PDF) của hóa đơn từ nhà cung cấp. Việc này có thể mất vài giây."
                        }),
                )
                .when(self.pending.is_none(), |state| {
                    state.child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("detail-pdf-download")
                                    .small()
                                    .with_variant(ButtonVariant::Primary)
                                    .icon(IconName::ArrowDown)
                                    .label("Tải PDF gốc")
                                    .on_click(cx.listener(|panel, _, _, cx| {
                                        panel.request_original(cx)
                                    })),
                            )
                            .child(
                                Button::new("detail-pdf-gmail")
                                    .small()
                                    .with_variant(ButtonVariant::Secondary)
                                    .icon(IconName::Globe)
                                    .label("Tìm trong Gmail")
                                    .tooltip("Quét hộp thư Gmail của công ty để lấy PDF gốc")
                                    .on_click(cx.listener(|panel, _, _, cx| {
                                        panel.request_gmail_original(cx)
                                    })),
                            ),
                    )
                })
                .into_any_element(),
        }
    }

    /// The related/original invoice, from the detail when it has one and from
    /// the list row otherwise.
    fn related(&self) -> Option<&RelatedInvoice> {
        if let Some(detail) = &self.detail
            && !detail.export.related.is_empty()
        {
            return Some(&detail.export.related);
        }
        (!self.invoice.related.is_empty()).then_some(&self.invoice.related)
    }

    fn related_block(&self, related: &RelatedInvoice, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut list = DescriptionList::horizontal()
            .columns(1)
            .bordered(false)
            .label_width(px(110.));
        if !related.template.is_empty() {
            list = list.item("Mẫu số", related.template.clone(), 1);
        }
        if !related.symbol.is_empty() {
            list = list.item("Ký hiệu", related.symbol.clone(), 1);
        }
        if !related.number.is_empty() {
            list = list.item("Số", related.number.clone(), 1);
        }
        if let Some(day) = related.issued_on {
            list = list.item("Ngày", day.format("%d/%m/%Y").to_string(), 1);
        }
        if !related.reason.is_empty() {
            list = list.item("Lý do", related.reason.clone(), 1);
        }
        let related_click = related.clone();
        let mut block = v_flex()
            .w_full()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(theme.muted.opacity(0.25))
            .child(self.caption("Hóa đơn liên quan", cx))
            .child(list);
        if related.has_invoice() {
            block = block.child(
                Button::new("detail-related-open")
                    .xsmall()
                    .with_variant(ButtonVariant::Secondary)
                    .icon(IconName::ChevronRight)
                    .label(format!("Mở hóa đơn liên quan ({})", related.short()))
                    .tooltip("Mở hóa đơn gốc mà hóa đơn này thay thế hoặc điều chỉnh")
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        cx.emit(RelatedInvoiceRequested {
                            invoice: panel.invoice.clone(),
                            related: related_click.clone(),
                        })
                    })),
            );
        }
        block.into_any_element()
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
        let related = self.related().cloned();

        v_flex()
            .id("invoice-detail")
            .size_full()
            .gap_5()
            .px_4()
            .py_3()
            .overflow_y_scroll()
            .child(
                h_flex()
                    .w_full()
                    .gap_8()
                    .items_start()
                    .child(self.party("Người bán", &detail.seller, cx))
                    .child(self.party("Người mua", &detail.buyer, cx)),
            )
            .when_some(related, |panel, related| {
                panel.child(self.related_block(&related, cx))
            })
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(self.caption("Hàng hóa, dịch vụ", cx))
                    .child(
                        div()
                            .w_full()
                            .h(px(table_height))
                            .child(DataTable::new(&self.table).stripe(false).bordered(false)),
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
        let body = match self.view {
            PanelView::Rendition => match &self.rendition {
                Some(doc) => self.web_body(doc, PanelView::Rendition, cx),
                None => self.body(cx),
            },
            PanelView::Original => self.original_body(cx),
            PanelView::Detail => self.body(cx),
        };
        v_flex()
            .size_full()
            .bg(theme.background)
            .child(header)
            .child(self.view_strip(cx))
            .children(self.view_note(&theme))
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
        self.active = active;
        self.set_web_visible(self.view);
        if active {
            cx.emit(DetailActivated {
                target: self.target.clone(),
                invoice: self.invoice.clone(),
            });
        }
    }

    fn on_removed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.active = false;
        self.set_web_visible(PanelView::Detail);
        if let Some(doc) = &self.rendition {
            *doc.web.borrow_mut() = None;
        }
        if let OriginalState::Ready(doc) = &self.original {
            *doc.web.borrow_mut() = None;
        }
        cx.emit(DetailClosed(self.invoice.id.clone()));
    }
}

impl Panel for InvoiceDetailPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let panel = cx.entity();
        let close_panel = panel.clone();
        crate::ui::tab_menu::tab_menu(
            h_flex()
                .gap_1p5()
                .items_center()
                .child(
                    Icon::new(IconName::FileText)
                        .small()
                        .text_color(theme.primary),
                )
                .child(tab_label(&self.invoice)),
            format!("tab-menu-{:?}", cx.entity_id()),
            move |cx| {
                close_panel.update(cx, |_, cx| cx.emit(crate::ui::tab_menu::CloseTabRequested))
            },
            move |cx| {
                panel.update(cx, |_, cx| {
                    cx.emit(crate::ui::tab_menu::CloseOtherTabsRequested)
                })
            },
        )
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
impl EventEmitter<DetailReloadRequested> for InvoiceDetailPanel {}
impl EventEmitter<PdfRequested> for InvoiceDetailPanel {}
impl EventEmitter<GmailPdfRequested> for InvoiceDetailPanel {}
impl EventEmitter<RelatedInvoiceRequested> for InvoiceDetailPanel {}
impl EventEmitter<XmlImported> for InvoiceDetailPanel {}
impl EventEmitter<DetailActivated> for InvoiceDetailPanel {}
impl EventEmitter<crate::ui::tab_menu::CloseTabRequested> for InvoiceDetailPanel {}
impl EventEmitter<crate::ui::tab_menu::CloseOtherTabsRequested> for InvoiceDetailPanel {}

/// How one invoice is named in a tab and in the breadcrumb: the number a user
/// reads out, and the ký hiệu that tells two invoices of one number apart.
pub(crate) fn tab_label(invoice: &Invoice) -> String {
    if invoice.symbol.is_empty() {
        format!("HĐ {}", invoice.number)
    } else {
        format!("HĐ {} · {}", invoice.number, invoice.symbol)
    }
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
            related: Default::default(),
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

    /// The rendition is a view of the same tab, not another tab: the same panel
    /// switches between the working view and the tax sheet, and the sheet is the
    /// official generator's page.
    #[gpui_kit::test]
    fn the_rendition_lives_in_the_same_tab_as_the_detail(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            Host(cx.new(|cx| {
                let target = crate::application::WorkspaceTab::new(
                    "c1",
                    "Acme",
                    crate::domain::CompanyItemKind::Invoices(crate::domain::InvoiceSide::Purchase),
                );
                InvoiceDetailPanel::new(
                    invoice(),
                    target,
                    Some(r#"{"shdon":"00000783","nbten":"Bên bán","hdhhdvu":[]}"#.into()),
                    window,
                    cx,
                )
            }))
        });
        window
            .update(cx, |host, window, cx| {
                let panel = host.0.clone();
                let detail = InvoiceDetail::from_json(
                    r#"{"shdon": 783, "khhdon": "C26TLV", "nbten": "Bên bán",
                        "hdhhdvu": [{"stt": 1, "ten": "Phí tư vấn", "thtien": 1111111}],
                        "tgtttbso": 1200000}"#,
                )
                .expect("detail");
                panel.update(cx, |panel, cx| panel.set_detail(detail, None, cx));
                assert!(panel.read(cx).has_rendition(), "the JSON is what it needs");
                assert!(!panel.read(cx).is_rendition(), "the working view first");

                panel.update(cx, |panel, cx| panel.show_rendition(cx));
                assert!(panel.read(cx).is_rendition());
                // A test window cannot make a native view: the panel draws its
                // placeholder instead of panicking.
                window.draw(cx).clear(cx);

                // The seller's document is a third view of the same tab: with no
                // PDF on disk it shows the download state instead of a fake file.
                assert!(!panel.read(cx).has_original());
                panel.update(cx, |panel, cx| {
                    panel.show_view(super::PanelView::Original, cx)
                });
                assert!(panel.read(cx).is_original());
                window.draw(cx).clear(cx);

                // Once the PDF lands, the same view shows the real file.
                panel.update(cx, |panel, cx| {
                    panel.set_original_ready(std::path::PathBuf::from("/tmp/mock.pdf"), cx)
                });
                assert!(panel.read(cx).has_original());
                window.draw(cx).clear(cx);

                panel.update(cx, |panel, cx| {
                    panel.show_view(super::PanelView::Detail, cx)
                });
                assert!(!panel.read(cx).is_rendition() && !panel.read(cx).is_original());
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
                InvoiceDetailPanel::new(invoice(), target, None, window, cx)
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
                panel.update(cx, |panel, cx| panel.set_detail(detail, None, cx));
                assert_eq!(panel.read(cx).state(), &DetailState::Ready);
                assert_eq!(panel.read(cx).invoice().id, "i1");
            })
            .unwrap();
        // Drawing is on in this test: the whole body is laid out once.
        cx.run_until_parked();
    }

    /// The reload button asks for the invoice again and shows that it is doing
    /// so: the detail on screen is never mistaken for a fresh read.
    #[gpui_kit::test]
    fn a_reload_asks_for_the_invoice_and_shows_the_spinner(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let asked = std::rc::Rc::new(std::cell::Cell::new(0));
        let window = cx.add_window(|window, cx| {
            Host(cx.new(|cx| {
                let target = crate::application::WorkspaceTab::new(
                    "c1",
                    "Acme",
                    crate::domain::CompanyItemKind::Invoices(crate::domain::InvoiceSide::Purchase),
                );
                InvoiceDetailPanel::new(invoice(), target, None, window, cx)
            }))
        });
        window
            .update(cx, |host, _, cx| {
                let panel = host.0.clone();
                let detail = InvoiceDetail::from_json(
                    r#"{"shdon": 783, "khhdon": "C26TLV", "nbten": "Bên bán",
                        "hdhhdvu": [{"stt": 1, "ten": "Phí tư vấn", "thtien": 1111111}],
                        "tgtttbso": 1200000}"#,
                )
                .expect("detail");
                panel.update(cx, |panel, cx| panel.set_detail(detail, None, cx));

                let seen = asked.clone();
                cx.subscribe(&panel, move |_, _, _: &super::DetailReloadRequested, _| {
                    seen.set(seen.get() + 1)
                })
                .detach();
                panel.update(cx, |panel, cx| panel.reload(cx));
                assert_eq!(
                    panel.read(cx).state(),
                    &DetailState::Loading,
                    "the old detail is replaced by the spinner"
                );
            })
            .unwrap();
        // The event is delivered on the next tick.
        cx.run_until_parked();
        assert_eq!(asked.get(), 1, "the tab asked for its invoice again");
    }

    /// Asking for the original PDF is an explicit event to the root; the tab
    /// itself never touches the network.
    #[gpui_kit::test]
    fn a_pdf_request_asks_the_root_for_the_original(cx: &mut gpui_kit::TestAppContext) {
        cx.update(gpui_kit::init);
        let asked = std::rc::Rc::new(std::cell::Cell::new(0));
        let window = cx.add_window(|window, cx| {
            Host(cx.new(|cx| {
                let target = crate::application::WorkspaceTab::new(
                    "c1",
                    "Acme",
                    crate::domain::CompanyItemKind::Invoices(crate::domain::InvoiceSide::Purchase),
                );
                InvoiceDetailPanel::new(invoice(), target, None, window, cx)
            }))
        });
        window
            .update(cx, |host, _, cx| {
                let panel = host.0.clone();
                assert!(!panel.read(cx).has_original());
                let seen = asked.clone();
                cx.subscribe(&panel, move |_, _, _: &super::PdfRequested, _| {
                    seen.set(seen.get() + 1)
                })
                .detach();
                panel.update(cx, |panel, cx| panel.request_original(cx));
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(asked.get(), 1, "the tab asked for its original PDF");
    }
}
