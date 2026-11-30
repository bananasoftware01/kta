use std::rc::Rc;

use crate::domain::{Document, DocumentStatus};
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::prelude::*;
use gpui_kit::*;

pub struct DocumentTableDelegate {
    data: Rc<[Document]>,
    columns: Vec<Column>,
}

impl DocumentTableDelegate {
    pub fn new(data: Vec<Document>) -> Self {
        Self {
            data: data.into(),
            columns: vec![
                Column::new("title", "Document Name").width(280.),
                Column::new("doc_type", "Type").width(150.),
                Column::new("created_at", "Date").width(120.),
                Column::new("file_size", "Size").width(100.),
                Column::new("status", "Status").width(130.),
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
    fn header_total_sums_file_sizes() {
        let delegate = DocumentTableDelegate::new(vec![document(245), document(120), document(0)]);
        assert_eq!(delegate.count(), 3);
        assert_eq!(delegate.total_size_kb(), 365);
    }
}
