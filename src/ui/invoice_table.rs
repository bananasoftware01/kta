use std::rc::Rc;

use crate::domain::{Invoice, InvoiceStatus, format_vnd};
use gpui_kit::base::h_flex;
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::prelude::*;
use gpui_kit::*;

pub struct InvoiceTableDelegate {
    data: Rc<[Invoice]>,
    columns: Vec<Column>,
}

impl InvoiceTableDelegate {
    pub fn new(data: Vec<Invoice>) -> Self {
        Self {
            data: data.into(),
            columns: vec![
                Column::new("number", "Số HĐ").width(90.),
                Column::new("symbol", "Ký hiệu").width(90.),
                Column::new("issued_on", "Ngày lập").width(110.),
                Column::new("partner", "Bên bán / Bên mua").width(340.),
                Column::new("total", "Tổng tiền").width(130.).text_right(),
                Column::new("status", "Trạng thái").width(190.),
                Column::new("tax_xml", "Bản thuế / XML").width(140.),
                Column::new("pdf", "PDF gốc").width(100.),
            ],
        }
    }

    pub fn count(&self) -> usize {
        self.data.len()
    }

    /// Header total in whole đồng, so it can never round.
    pub fn total_vnd(&self) -> u64 {
        self.data.iter().map(|invoice| invoice.total_vnd).sum()
    }
}

impl TableDelegate for InvoiceTableDelegate {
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
            // Display-only placeholders: demo rows have no backing files.
            "tax_xml" => div().text_xs().child("— / —").into_any_element(),
            "pdf" => div().text_xs().child("Chưa tải").into_any_element(),
            _ => div().into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    // No `use super::*`: that glob pulls GPUI's `test` attribute in, which
    // shadows Rust's `#[test]`.
    use super::{InvoiceTableDelegate, format_vnd};
    use crate::domain::{Invoice, InvoiceStatus};
    use chrono::NaiveDate;

    fn invoice(total_vnd: u64) -> Invoice {
        Invoice {
            id: "id".into(),
            company_id: "c1".into(),
            number: "1000".into(),
            symbol: "K25THA".into(),
            issued_on: NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
            partner_name: "CÔNG TY MOCK A".into(),
            partner_tax_code: "0109744141".into(),
            status: InvoiceStatus::New,
            total_vnd,
        }
    }

    #[test]
    fn header_total_sums_whole_dong() {
        let delegate =
            InvoiceTableDelegate::new(vec![invoice(1_100_000), invoice(2_200_000), invoice(0)]);
        assert_eq!(delegate.count(), 3);
        assert_eq!(delegate.total_vnd(), 3_300_000);
        assert_eq!(format_vnd(delegate.total_vnd()), "3.300.000");
    }

    #[test]
    fn empty_table_totals_to_zero() {
        let delegate = InvoiceTableDelegate::new(vec![]);
        assert_eq!(delegate.count(), 0);
        assert_eq!(delegate.total_vnd(), 0);
    }
}
