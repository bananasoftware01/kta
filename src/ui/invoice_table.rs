use std::rc::Rc;

use crate::application::InvoicePage;
use crate::domain::{Invoice, InvoiceSide, InvoiceStatus, format_vnd};
use gpui_kit::base::h_flex;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

pub struct InvoiceTableDelegate {
    data: Rc<[Invoice]>,
    /// Every invoice the filter matched, which can exceed the rows loaded.
    total: usize,
    /// Sum of every matched invoice, in whole đồng.
    total_vnd: u64,
    /// The filter matched more rows than the store loads into the table.
    truncated: bool,
    columns: Vec<Column>,
}

/// The partner column names the other party: for a purchase invoice that is the
/// seller, for a sold invoice the buyer.
fn partner_column(side: InvoiceSide) -> &'static str {
    match side {
        InvoiceSide::Sold => "Người mua",
        InvoiceSide::Purchase => "Người bán",
    }
}

impl InvoiceTableDelegate {
    /// `side` is the book this table holds: it decides nothing about the rows,
    /// only that the partner column names the other party correctly — a purchase
    /// invoice's partner is the seller, a sold invoice's is the buyer.
    pub fn new(page: InvoicePage, side: InvoiceSide) -> Self {
        Self {
            data: page.rows.into(),
            total: page.total,
            total_vnd: page.total_vnd,
            truncated: page.truncated,
            columns: vec![
                Column::new("number", "Số HĐ").width(90.),
                Column::new("symbol", "Ký hiệu").width(90.),
                Column::new("issued_on", "Ngày lập").width(110.),
                Column::new("partner", partner_column(side)).width(320.),
                Column::new("total", "Tổng tiền").width(130.).text_right(),
                Column::new("status", "Trạng thái").width(190.),
                // Whether this invoice's detail is on disk; the list arrives
                // first and the details fill in behind it.
                Column::new("detail", "Chi tiết").width(90.),
            ],
        }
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
        let folder_invoice = invoice.clone();
        let menu = menu.item(
            PopupMenuItem::new("Mở thư mục")
                .on_click(move |_, _, _| crate::ui::reveal::open_invoice_folder(&folder_invoice)),
        );
        let Some(path) = invoice.file_path.clone() else {
            return menu.item(PopupMenuItem::new("Chưa tải bản gốc").disabled(true));
        };
        let open_path = path.clone();
        let reveal_path = path;
        menu.item(
            PopupMenuItem::new("Mở bản gốc")
                .on_click(move |_, _, _| crate::ui::reveal::open(&open_path)),
        )
        .item(
            PopupMenuItem::new("Hiện trong Finder")
                .on_click(move |_, _, _| crate::ui::reveal::reveal(&reveal_path)),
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

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let row = &self.data[row_ix];

        match self.columns[col_ix].key.as_ref() {
            "number" => div()
                .font_weight(FontWeight::MEDIUM)
                .child(row.number.clone())
                .into_any_element(),
            "symbol" => div().child(row.symbol.clone()).into_any_element(),
            "issued_on" => div()
                .child(row.issued_on.format("%d/%m/%Y").to_string())
                .into_any_element(),
            "partner" => h_flex()
                .gap_1p5()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(row.partner_name.clone()),
                )
                .child(div().text_xs().child(format!("({})", row.partner_tax_code)))
                .into_any_element(),
            "status" => {
                let theme = cx.theme();
                let color = match row.status {
                    InvoiceStatus::New | InvoiceStatus::Replacement | InvoiceStatus::Adjustment => {
                        theme.success
                    }
                    InvoiceStatus::Replaced | InvoiceStatus::Adjusted => theme.warning,
                    InvoiceStatus::Cancelled => theme.danger,
                };
                // Let the table own cell padding; only the small dot is colored.
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(theme.foreground)
                    .child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(color))
                    .child(row.status.to_string())
                    .into_any_element()
            }
            "total" => div()
                .w_full()
                .text_right()
                .font_weight(FontWeight::MEDIUM)
                .child(format_vnd(row.total_vnd))
                .into_any_element(),
            "detail" => {
                let theme = cx.theme();
                if row.detail_loaded {
                    h_flex()
                        .gap_1()
                        .items_center()
                        .text_xs()
                        .text_color(theme.success)
                        .child(Icon::new(IconName::Check).xsmall())
                        .child("Đã tải")
                        .into_any_element()
                } else {
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("—")
                        .into_any_element()
                }
            }
            _ => div().into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    // No `use super::*`: that glob pulls GPUI's `test` attribute in, which
    // shadows Rust's `#[test]`.
    use super::{InvoicePage, InvoiceTableDelegate, partner_column};
    use crate::domain::{Invoice, InvoiceSide, RangeCoverage};

    fn page(rows: Vec<Invoice>, total: usize, total_vnd: u64) -> InvoicePage {
        InvoicePage {
            truncated: total > rows.len(),
            rows,
            total,
            total_vnd,
            coverage: RangeCoverage::default(),
        }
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
                "Trạng thái",
                "Chi tiết",
            ]
        );
    }
}
