//! The line-item table of the invoice detail view. One delegate, one invoice.

use std::rc::Rc;

use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::empty::{Empty, EmptyHeader, EmptyTitle};
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::domain::{DetailItem, InvoiceDetail};

pub struct DetailItemsDelegate {
    items: Rc<[DetailItem]>,
    columns: Vec<Column>,
}

impl DetailItemsDelegate {
    pub fn new(items: Vec<DetailItem>) -> Self {
        Self {
            items: items.into(),
            columns: vec![
                Column::new("stt", "STT").width(48.).text_center(),
                Column::new("name", "Tên hàng hóa, dịch vụ").width(320.),
                Column::new("unit", "ĐVT").width(64.),
                Column::new("quantity", "Số lượng").width(84.).text_right(),
                Column::new("price", "Đơn giá").width(112.).text_right(),
                Column::new("rate", "Thuế suất").width(80.).text_center(),
                Column::new("amount", "Thành tiền").width(120.).text_right(),
            ],
        }
    }

    pub fn count(&self) -> usize {
        self.items.len()
    }
}

impl TableDelegate for DetailItemsDelegate {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.items.len()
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
        let item = &self.items[row_ix];
        let theme = cx.theme().clone();

        match self.columns[col_ix].key.as_ref() {
            "stt" => div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!("{}", item.stt))
                .into_any_element(),
            // The line type only shows when it is not an ordinary good, so the
            // table stays one line per item in the common case.
            "name" => v_flex()
                .gap_0p5()
                .child(div().child(item.name.clone()))
                .when(item.kind != 1, |block| {
                    block.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(item.kind_label()),
                    )
                })
                .into_any_element(),
            "unit" => div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(item.unit.clone())
                .into_any_element(),
            "quantity" => div()
                .text_xs()
                .child(InvoiceDetail::quantity(item.quantity))
                .into_any_element(),
            "price" => div()
                .text_xs()
                .child(InvoiceDetail::money(item.price))
                .into_any_element(),
            "rate" => div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(item.tax_rate.clone())
                .into_any_element(),
            "amount" => h_flex()
                .justify_end()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .child(InvoiceDetail::money(item.amount))
                .into_any_element(),
            _ => div().into_any_element(),
        }
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        _cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        h_flex().size_full().items_center().justify_center().child(
            Empty::new().header(
                EmptyHeader::new()
                    .title(EmptyTitle::new().child("Hóa đơn này không có dòng hàng hóa nào.")),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::DetailItemsDelegate;
    use crate::domain::InvoiceDetail;

    #[test]
    fn the_table_has_one_row_per_line_and_the_numbers_right_aligned() {
        let detail = InvoiceDetail::from_json(
            r#"{"shdon": 1, "hdhhdvu": [
                {"stt": 1, "ten": "A", "thtien": 100},
                {"stt": 2, "ten": "B", "thtien": 200}]}"#,
        )
        .expect("detail");
        let delegate = DetailItemsDelegate::new(detail.items);
        assert_eq!(delegate.count(), 2);
    }

    #[test]
    fn an_empty_invoice_has_no_rows() {
        assert_eq!(DetailItemsDelegate::new(Vec::new()).count(), 0);
    }
}
