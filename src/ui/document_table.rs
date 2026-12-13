use std::rc::Rc;

use crate::domain::{Document, DocumentStatus};
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::prelude::*;
use gpui_kit::*;

/// Orders `data` by one column key, the way the header click asked.
fn sort_documents(data: &mut [Document], key: &str, descending: bool) {
    data.sort_by(|a, b| {
        let order = match key {
            "title" => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
            "doc_type" => a.doc_type.as_str().cmp(b.doc_type.as_str()),
            "created_at" => a.created_at.cmp(&b.created_at),
            "file_size" => a.file_size_kb.cmp(&b.file_size_kb),
            "status" => a.status.as_str().cmp(b.status.as_str()),
            _ => std::cmp::Ordering::Equal,
        };
        if descending { order.reverse() } else { order }
    });
}

pub struct DocumentTableDelegate {
    data: Rc<[Document]>,
    columns: Vec<Column>,
}

impl DocumentTableDelegate {
    pub fn new(data: Vec<Document>) -> Self {
        Self {
            data: data.into(),
            columns: vec![
                Column::new("title", "Tên chứng từ").width(280.).sortable(),
                Column::new("doc_type", "Loại").width(150.).sortable(),
                Column::new("created_at", "Ngày").width(120.).sortable(),
                Column::new("file_size", "Dung lượng")
                    .width(100.)
                    .sortable(),
                Column::new("status", "Trạng thái").width(130.).sortable(),
            ],
        }
    }

    pub fn count(&self) -> usize {
        self.data.len()
    }

    pub fn total_size_kb(&self) -> u32 {
        self.data.iter().map(|document| document.file_size_kb).sum()
    }
}

impl TableDelegate for DocumentTableDelegate {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.data.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    /// All documents are already loaded, so the order is applied in place.
    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) {
        let Some(column) = self.columns.get(col_ix) else {
            return;
        };
        let data = Rc::make_mut(&mut self.data);
        match sort {
            // The third click means "back to the table's own order": the newest
            // first, not ascending by the column the user left.
            ColumnSort::Default => sort_documents(data, "created_at", true),
            other => sort_documents(
                data,
                column.key.as_ref(),
                matches!(other, ColumnSort::Descending),
            ),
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

        match self.columns[col_ix].key.as_ref() {
            "title" => div()
                .font_weight(FontWeight::MEDIUM)
                .child(row.title.clone())
                .into_any_element(),
            "doc_type" => div().child(row.doc_type.to_string()).into_any_element(),
            "created_at" => div().child(row.created_at.to_string()).into_any_element(),
            "file_size" => div()
                .child(format!("{} KB", row.file_size_kb))
                .into_any_element(),
            "status" => {
                // Follow the active theme like the invoice badges do.
                let theme = cx.theme();
                let (badge_bg, badge_fg) = match row.status {
                    DocumentStatus::Active | DocumentStatus::Verified => {
                        (theme.success.opacity(0.15), theme.success)
                    }
                    DocumentStatus::PendingReview => (theme.warning.opacity(0.15), theme.warning),
                    DocumentStatus::Archived => (theme.muted, theme.muted_foreground),
                };
                div()
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .bg(badge_bg)
                    .text_color(badge_fg)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .child(row.status.to_string())
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    // No `use super::*`: that glob pulls GPUI's `test` attribute in, which
    // shadows Rust's `#[test]`.
    use super::DocumentTableDelegate;
    use crate::domain::{Document, DocumentStatus, DocumentType};
    use chrono::NaiveDate;

    fn document(file_size_kb: u32) -> Document {
        Document {
            id: "d1".into(),
            company_id: "c1".into(),
            title: "Doc".into(),
            doc_type: DocumentType::Contract,
            created_at: NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
            file_size_kb,
            status: DocumentStatus::Active,
        }
    }

    #[test]
    fn a_column_click_orders_the_documents_both_ways() {
        let mut rows = vec![document(245), document(120), document(365)];
        super::sort_documents(&mut rows, "file_size", true);
        assert_eq!(
            rows.iter().map(|row| row.file_size_kb).collect::<Vec<_>>(),
            vec![365, 245, 120]
        );
        super::sort_documents(&mut rows, "file_size", false);
        assert_eq!(
            rows.iter().map(|row| row.file_size_kb).collect::<Vec<_>>(),
            vec![120, 245, 365]
        );
    }

    #[test]
    fn header_total_sums_file_sizes() {
        let delegate = DocumentTableDelegate::new(vec![document(245), document(120), document(0)]);
        assert_eq!(delegate.count(), 3);
        assert_eq!(delegate.total_size_kb(), 365);
    }
}
