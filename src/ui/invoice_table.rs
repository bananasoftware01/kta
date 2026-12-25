use std::rc::Rc;

use crate::application::{InvoicePage, InvoiceSort, InvoiceSortKey};
use crate::domain::{Invoice, InvoiceSide, RelatedInvoice, format_vnd};
use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::hover_card::HoverCard;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::prelude::*;
use gpui_kit::*;

/// The callback the table calls when a header click changes the sort order.
pub type SortCallback = Rc<dyn Fn(InvoiceSort, &mut App)>;

/// The callback the table calls when the row menu asks to view/download the
/// invoice's original PDF.
pub type PdfCallback = Rc<dyn Fn(Invoice, &mut App)>;

/// The callback the table calls when the row menu opens an invoice's related
/// (original) invoice.
pub type RelatedCallback = Rc<dyn Fn(Invoice, RelatedInvoice, &mut App)>;

pub struct InvoiceTableDelegate {
    data: Rc<[Invoice]>,
    /// Every invoice the filter matched, which can exceed the rows loaded.
    total: usize,
    /// Sum of every matched invoice, in whole đồng.
    total_vnd: u64,
    /// The filter matched more rows than the store loads into the table.
    truncated: bool,
    columns: Vec<Column>,
    sort: InvoiceSort,
    /// The panel that owns the query: a header click re-reads the rows in the
    /// new order instead of sorting the page that happens to be loaded.
    on_sort: Option<SortCallback>,
    /// The panel's handler for the row menu's original-PDF action.
    on_pdf: Option<PdfCallback>,
    /// The panel's handler for opening the related invoice.
    on_related: Option<RelatedCallback>,
}

/// The column key the store can sort by, if it sorts at all.
fn sort_key(column: &str) -> Option<InvoiceSortKey> {
    match column {
        "number" => Some(InvoiceSortKey::Number),
        "symbol" => Some(InvoiceSortKey::Symbol),
        "issued_on" => Some(InvoiceSortKey::IssuedOn),
        "partner" => Some(InvoiceSortKey::Partner),
        "total" => Some(InvoiceSortKey::Total),
        "status" => Some(InvoiceSortKey::Status),
        _ => None,
    }
}

/// The order a header click asks for. GPUI cycles a sortable column
/// `Default -> Descending -> Ascending -> Default`; the third click means "back
/// to the table's own order", not "ascending again".
fn invoice_sort(key: InvoiceSortKey, sort: ColumnSort) -> InvoiceSort {
    match sort {
        ColumnSort::Descending => InvoiceSort {
            key,
            descending: true,
        },
        ColumnSort::Ascending => InvoiceSort {
            key,
            descending: false,
        },
        ColumnSort::Default => InvoiceSort::default(),
    }
}

/// The partner column names the other party: for a purchase invoice that is the
/// seller, for a sold invoice the buyer.
fn partner_column(side: InvoiceSide) -> &'static str {
    match side {
        InvoiceSide::Sold => "Người mua",
        InvoiceSide::Purchase => "Người bán",
    }
}

/// One invoice as plain text, for the clipboard: the line a user would retype
/// into a message.
fn invoice_copy_text(invoice: &Invoice) -> String {
    format!(
        "{} · {} · {} · {} · {}",
        invoice.number,
        invoice.symbol,
        invoice.issued_on.format("%d/%m/%Y"),
        invoice.partner_label(),
        format_vnd(invoice.total_vnd)
    )
}

/// The table's own horizontal gap, with no vertical padding: columns keep the
/// breathing room between them, while each cell's content (the status band
/// especially) reaches the row's top and bottom edges.
fn column_gap() -> Edges<Pixels> {
    Edges {
        left: px(8.),
        right: px(8.),
        top: px(0.),
        bottom: px(0.),
    }
}

impl InvoiceTableDelegate {
    /// `side` is the book this table holds: it decides nothing about the rows,
    /// only that the partner column names the other party correctly — a purchase
    /// invoice's partner is the seller, a sold invoice's is the buyer.
    pub fn new(page: InvoicePage, side: InvoiceSide) -> Self {
        Self::with_sort(page, side, InvoiceSort::default(), None)
    }

    /// The table ordered by `sort`, with header clicks reported to `on_sort` so
    /// the query can run again.
    pub fn with_sort(
        page: InvoicePage,
        side: InvoiceSide,
        sort: InvoiceSort,
        on_sort: Option<SortCallback>,
    ) -> Self {
        let mut delegate = Self {
            data: page.rows.into(),
            total: page.total,
            total_vnd: page.total_vnd,
            truncated: page.truncated,
            columns: vec![
                Column::new("number", "Số HĐ")
                    .width(100.)
                    .sortable()
                    .paddings(column_gap()),
                Column::new("symbol", "Ký hiệu")
                    .width(90.)
                    .sortable()
                    .paddings(column_gap()),
                Column::new("issued_on", "Ngày lập")
                    .width(110.)
                    .sortable()
                    .paddings(column_gap()),
                Column::new("partner", partner_column(side))
                    .width(320.)
                    .sortable()
                    .paddings(column_gap()),
                Column::new("total", "Tổng tiền")
                    .width(130.)
                    .text_right()
                    .sortable()
                    .paddings(column_gap()),
                Column::new("related", "HĐ liên quan")
                    .width(190.)
                    .paddings(column_gap()),
                Column::new("status", "Trạng thái")
                    .width(120.)
                    .text_right()
                    .sortable()
                    .paddings(column_gap()),
            ],
            sort,
            on_sort,
            on_pdf: None,
            on_related: None,
        };
        delegate.show_sort();
        delegate
    }

    /// Puts the header's sort mark on the column the rows are ordered by.
    fn show_sort(&mut self) {
        for column in &mut self.columns {
            if sort_key(&column.key).is_some() {
                column.sort = Some(if sort_key(&column.key) == Some(self.sort.key) {
                    if self.sort.descending {
                        ColumnSort::Descending
                    } else {
                        ColumnSort::Ascending
                    }
                } else {
                    ColumnSort::Default
                });
            }
        }
    }

    /// Lets the panel hear a header click.
    pub fn set_on_sort(&mut self, on_sort: Option<SortCallback>) {
        self.on_sort = on_sort;
    }

    /// Lets the panel hear the row menu's PDF action.
    pub fn set_on_pdf(&mut self, on_pdf: Option<PdfCallback>) {
        self.on_pdf = on_pdf;
    }

    /// Lets the panel hear the row menu's related-invoice action.
    pub fn set_on_related(&mut self, on_related: Option<RelatedCallback>) {
        self.on_related = on_related;
    }

    /// Orders the rows by `sort` from the next read on.
    pub fn set_sort(&mut self, sort: InvoiceSort) {
        self.sort = sort;
        self.show_sort();
    }

    /// Rows handed to the table (virtualized, so this is not "how much the user
    /// sees at once").
    pub fn count(&self) -> usize {
        self.data.len()
    }

    pub fn total(&self) -> usize {
        self.total
    }

    /// Header total in whole đồng, so it can never round. Comes from the same
    /// filter as the rows, so it stays true when the table is capped.
    pub fn total_vnd(&self) -> u64 {
        self.total_vnd
    }

    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// Where row `row_ix`'s original file sits, relative to the file store root.
    pub fn file_path(&self, row_ix: usize) -> Option<String> {
        self.data.get(row_ix)?.file_path.clone()
    }

    /// The invoice at `row_ix`, for the detail view.
    pub fn invoice(&self, row_ix: usize) -> Option<Invoice> {
        self.data.get(row_ix).cloned()
    }
}

impl TableDelegate for InvoiceTableDelegate {
    /// The row menu hands the original file to Finder or the default app. A row
    /// with no file says so instead of hiding the action, so the feature is
    /// discoverable before it has data.
    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        _window: &mut Window,
        _cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let Some(invoice) = self.data.get(row_ix).cloned() else {
            return menu;
        };
        // The folder is offered whether or not the file is there: it is where
        // the original, the HTML rendition and any PDF live.
        let copy_text = invoice_copy_text(&invoice);
        let menu = menu.item(
            PopupMenuItem::new("Sao chép thông tin").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()))
            }),
        );
        let menu = if !invoice.related.is_empty() && invoice.related.has_invoice() {
            match self.on_related.clone() {
                Some(on_related) => {
                    let open_invoice = invoice.clone();
                    let related = invoice.related.clone();
                    menu.item(
                        PopupMenuItem::new(format!("Mở hóa đơn liên quan ({})", related.short()))
                            .on_click(move |_, _, cx| {
                                on_related(open_invoice.clone(), related.clone(), cx)
                            }),
                    )
                }
                None => menu,
            }
        } else {
            menu
        };
        let folder_invoice = invoice.clone();
        let menu = menu.item(
            PopupMenuItem::new("Mở thư mục")
                .on_click(move |_, _, _| crate::ui::reveal::open_invoice_folder(&folder_invoice)),
        );
        // The original PDF is fetched on request only; an existing one opens
        // straight in the detail tab's `Bản gốc` view. The row menu is where a
        // user asks for one invoice without first opening its detail.
        let menu = match self.on_pdf.clone() {
            Some(on_pdf) => {
                let label = if crate::ui::reveal::has_pdf(&invoice) {
                    "Xem PDF gốc"
                } else {
                    "Tải PDF gốc"
                };
                let pdf_invoice = invoice.clone();
                menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                    on_pdf(pdf_invoice.clone(), cx)
                }))
            }
            None => menu,
        };
        let Some(path) = invoice.file_path.clone() else {
            return menu.item(PopupMenuItem::new("Chưa tải XML").disabled(true));
        };
        let open_path = path.clone();
        let reveal_path = path;
        let (open_company, reveal_company) =
            (invoice.company_id.clone(), invoice.company_id.clone());
        menu.item(
            PopupMenuItem::new("Mở XML")
                .on_click(move |_, _, _| crate::ui::reveal::open(&open_company, &open_path)),
        )
        .item(
            PopupMenuItem::new("Hiện trong thư mục")
                .on_click(move |_, _, _| crate::ui::reveal::reveal(&reveal_company, &reveal_path)),
        )
    }

    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.data.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    /// A header click: take the column and direction, then let the panel run
    /// the query again. Sorting only the loaded page would be a lie as soon as
    /// the list is longer than one page.
    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let Some(key) = self
            .columns
            .get(col_ix)
            .and_then(|column| sort_key(&column.key))
        else {
            return;
        };
        self.sort = invoice_sort(key, sort);
        if let Some(on_sort) = self.on_sort.clone() {
            on_sort(self.sort, cx);
        }
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let row = &self.data[row_ix];

        let cell: AnyElement = match self.columns[col_ix].key.as_ref() {
            "number" => {
                let theme = cx.theme();
                // The list arrives before the details, so each row carries the
                // one fact the removed column used to hold: a theme green dot
                // when this invoice can be read offline, a muted one until the
                // detail pass reaches it.
                let (loaded, pending) = (theme.success, theme.muted_foreground);
                let dot = if row.detail_loaded { loaded } else { pending };
                h_flex()
                    .items_center()
                    .gap_1p5()
                    // Hovering the dot says what the two colours mean — the
                    // column that used to spell it out is gone. The wrapper is
                    // a 12px target so a 6px dot is still easy to hit.
                    .child(
                        HoverCard::new(("detail-dot", row_ix))
                            .trigger(
                                div()
                                    .size(px(12.))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(div().size(px(6.)).rounded_full().bg(dot)),
                            )
                            .content(move |_, _, _| {
                                v_flex()
                                    .gap_1()
                                    .text_xs()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .child(div().size(px(6.)).rounded_full().bg(loaded))
                                            .child("Đã tải chi tiết — mở được offline"),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .child(div().size(px(6.)).rounded_full().bg(pending))
                                            .child("Chưa tải chi tiết — bấm dòng để tải"),
                                    )
                            }),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.primary)
                            .child(row.number.clone()),
                    )
                    .into_any_element()
            }
            "symbol" => div().child(row.symbol.clone()).into_any_element(),
            "issued_on" => div()
                .child(row.issued_on.format("%d/%m/%Y").to_string())
                .into_any_element(),
            "partner" => {
                // A retail sale has no buyer, and an empty tax code must not
                // leave a bare "()" behind.
                let tax_code = row.partner_tax_code.trim().to_string();
                h_flex()
                    .gap_1p5()
                    .child(div().child(row.partner_label().to_string()))
                    .when(!tax_code.is_empty(), |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("({tax_code})")),
                        )
                    })
                    .into_any_element()
            }
            "related" => {
                if row.related.is_empty() {
                    div().into_any_element()
                } else {
                    div()
                        .min_w_0()
                        .truncate()
                        .child(row.related.short())
                        .into_any_element()
                }
            }
            // The status is plain coloured text, right-aligned with the
            // amount: a scan down the column still reads the mix of new,
            // replaced and cancelled invoices, without a heavy tinted band.
            "status" => {
                let color = crate::ui::status_color(row.status, cx.theme());
                div()
                    .w_full()
                    .text_right()
                    .text_color(color)
                    .child(row.status.short())
                    .into_any_element()
            }
            "total" => div()
                .w_full()
                .text_right()
                .font_weight(FontWeight::MEDIUM)
                .child(format_vnd(row.total_vnd))
                .into_any_element(),
            _ => div().into_any_element(),
        };

        // The columns ask for no padding, so every cell content is centred in
        // the row it owns rather than left at the top of it.
        h_flex().w_full().h_full().child(cell).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // No `use super::*`: that glob pulls GPUI's `test` attribute in, which
    // shadows Rust's `#[test]`.
    use super::{InvoicePage, InvoiceTableDelegate, invoice_sort, partner_column};
    use crate::application::{InvoiceSort, InvoiceSortKey};
    use crate::domain::{Invoice, InvoiceSide, RangeCoverage};
    use gpui_kit::component::table::ColumnSort;

    fn page(rows: Vec<Invoice>, total: usize, total_vnd: u64) -> InvoicePage {
        InvoicePage {
            truncated: total > rows.len(),
            offset: 0,
            rows,
            total,
            total_vnd,
            coverage: RangeCoverage::default(),
            details: crate::application::DetailCoverage::default(),
        }
    }

    /// The third click must return to the default order, not repeat ascending.
    #[test]
    fn a_header_click_cycles_descending_ascending_then_default() {
        let key = InvoiceSortKey::Total;
        assert_eq!(
            invoice_sort(key, ColumnSort::Descending),
            InvoiceSort {
                key,
                descending: true
            }
        );
        assert_eq!(
            invoice_sort(key, ColumnSort::Ascending),
            InvoiceSort {
                key,
                descending: false
            }
        );
        assert_eq!(
            invoice_sort(key, ColumnSort::Default),
            InvoiceSort::default(),
            "third click goes back to newest first"
        );
    }

    #[test]
    fn the_partner_column_names_the_other_party() {
        assert_eq!(partner_column(InvoiceSide::Purchase), "Người bán");
        assert_eq!(partner_column(InvoiceSide::Sold), "Người mua");
    }

    /// The table is one book now, so a "Loại" column would repeat the tab title.
    #[gpui_kit::test]
    fn the_table_has_no_side_column(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::component::table::TableDelegate as _;

        let delegate = InvoiceTableDelegate::new(page(vec![], 0, 0), InvoiceSide::Purchase);
        let columns: Vec<String> = cx.update(|cx| {
            (0..delegate.columns_count(cx))
                .map(|index| delegate.column(index, cx).name.to_string())
                .collect()
        });
        assert_eq!(
            columns,
            vec![
                "Số HĐ",
                "Ký hiệu",
                "Ngày lập",
                "Người bán",
                "Tổng tiền",
                "HĐ liên quan",
                "Trạng thái",
            ]
        );
    }
}
