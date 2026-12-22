use std::rc::Rc;

use crate::domain::{Document, DocumentSource};
use gpui_kit::base::h_flex;
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::hover_card::HoverCard;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::prelude::*;
use gpui_kit::*;

/// Orders `data` by one column key, the way the header click asked.
fn sort_documents(data: &mut [Document], key: &str, descending: bool) {
    data.sort_by(|a, b| {
        let order = match key {
            "id" => a.id.to_lowercase().cmp(&b.id.to_lowercase()),
            "title" => a.title().to_lowercase().cmp(&b.title().to_lowercase()),
            "ky_tinh_thue" => a.ky_tinh_thue.cmp(&b.ky_tinh_thue),
            "loai_to_khai" => a.loai_to_khai.cmp(&b.loai_to_khai),
            "lan_nop" => a.lan_nop.cmp(&b.lan_nop),
            "submitted_on" => a.submitted_on.cmp(&b.submitted_on),
            "status" => a.status.to_lowercase().cmp(&b.status.to_lowercase()),
            "source" => a.source.as_str().cmp(b.source.as_str()),
            _ => std::cmp::Ordering::Equal,
        };
        if descending { order.reverse() } else { order }
    });
}

/// Which theme token a portal status reads as: accepted is success, a refusal
/// is danger, anything in progress is warning.
fn status_tone(status: &str) -> StatusTone {
    let lower = status.to_lowercase();
    if [
        "không chấp nhận",
        "từ chối",
        "thất bại",
        "hủy",
        "huỷ",
        "lỗi",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        StatusTone::Danger
    } else if ["chấp nhận", "thành công", "đã nhận", "đã nộp"]
        .iter()
        .any(|needle| lower.contains(needle))
    {
        StatusTone::Success
    } else {
        StatusTone::Warning
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatusTone {
    Success,
    Warning,
    Danger,
}

/// The theme colour a portal status reads as, shared with the detail view.
pub(crate) fn status_color(status: &str, theme: &gpui_kit::component::Theme) -> Hsla {
    match status_tone(status) {
        StatusTone::Success => theme.success,
        StatusTone::Warning => theme.warning,
        StatusTone::Danger => theme.danger,
    }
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
                Column::new("id", "Mã hồ sơ").width(190.).sortable(),
                Column::new("source", "Nguồn").width(70.).sortable(),
                Column::new("title", "Tờ khai").width(230.).sortable(),
                Column::new("ky_tinh_thue", "Kỳ tính thuế")
                    .width(85.)
                    .sortable(),
                Column::new("loai_to_khai", "Loại tờ khai")
                    .width(90.)
                    .sortable(),
                Column::new("lan_nop", "Lần nộp").width(65.).sortable(),
                Column::new("submitted_on", "Ngày nộp")
                    .width(95.)
                    .sortable(),
                Column::new("status", "Trạng thái")
                    .width(160.)
                    .text_right()
                    .sortable(),
            ],
        }
    }

    pub fn count(&self) -> usize {
        self.data.len()
    }

    /// The declaration at `row_ix`, for the detail view.
    pub fn document(&self, row_ix: usize) -> Option<Document> {
        self.data.get(row_ix).cloned()
    }

    /// How many declarations on screen already have their files on disk.
    pub fn downloaded_count(&self) -> usize {
        self.data
            .iter()
            .filter(|document| document.downloaded)
            .count()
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

    /// A declaration is a folder on disk: the menu opens that folder, or the
    /// original XML when the portal supplied one. A row without files says so
    /// instead of hiding the action.
    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        _window: &mut Window,
        _cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let Some(document) = self.data.get(row_ix).cloned() else {
            return menu;
        };
        let copy_text = document.copy_text();
        let menu = menu.item(
            PopupMenuItem::new("Sao chép thông tin").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()))
            }),
        );
        let folder_doc = document.clone();
        let menu = menu.item(
            PopupMenuItem::new("Mở thư mục")
                .on_click(move |_, _, _| crate::ui::reveal::open_document_folder(&folder_doc)),
        );
        if document.downloaded {
            if document.has_xml {
                let xml_doc = document.clone();
                menu.item(
                    PopupMenuItem::new("Mở tờ khai XML")
                        .on_click(move |_, _, _| crate::ui::reveal::open_document_xml(&xml_doc)),
                )
            } else {
                menu.item(PopupMenuItem::new("Thiếu file XML gốc").disabled(true))
            }
        } else {
            menu.item(PopupMenuItem::new("Chưa tải tệp").disabled(true))
        }
    }

    /// All rows are loaded for the shown range, so the order is applied in place.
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
            ColumnSort::Default => sort_documents(data, "submitted_on", true),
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
        let theme = cx.theme();

        match self.columns[col_ix].key.as_ref() {
            "id" => div()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(row.id.clone())
                .into_any_element(),
            "source" => {
                let (bg, fg) = match row.source {
                    DocumentSource::DichVuCong => (theme.primary.opacity(0.14), theme.primary),
                    DocumentSource::ThueDienTu => (theme.muted, theme.muted_foreground),
                };
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded_md()
                    .bg(bg)
                    .text_color(fg)
                    .text_xs()
                    .child(row.source.badge())
                    .into_any_element()
            }
            "title" => h_flex()
                .gap_1()
                .items_center()
                .child(div().truncate().child(row.title().to_string()))
                .into_any_element(),
            "ky_tinh_thue" => div().child(row.ky_tinh_thue.clone()).into_any_element(),
            "loai_to_khai" => div().child(row.loai_to_khai.clone()).into_any_element(),
            "lan_nop" => {
                let label = if row.lan_bo_sung.trim().is_empty() || row.lan_bo_sung == "0" {
                    row.lan_nop.clone()
                } else {
                    format!("{} · BS {}", row.lan_nop, row.lan_bo_sung)
                };
                div().child(label).into_any_element()
            }
            "submitted_on" => div()
                .child(row.submitted_on.format("%d/%m/%Y").to_string())
                .into_any_element(),
            "status" => {
                let color = status_color(&row.status, theme);
                let status = row.status.clone();
                let shown = status.clone();
                HoverCard::new(("document-status", row_ix))
                    .trigger(
                        div()
                            .w_full()
                            .text_right()
                            .text_color(color)
                            .truncate()
                            .child(shown),
                    )
                    .content(move |_, _, _| div().max_w(px(360.)).text_xs().child(status.clone()))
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
    use super::{DocumentTableDelegate, status_tone};
    use crate::domain::{Document, DocumentSource};
    use chrono::NaiveDate;

    fn document(id: &str, day: u32, downloaded: bool, files: u32) -> Document {
        Document {
            id: id.into(),
            company_id: "c1".into(),
            source: DocumentSource::DichVuCong,
            title: format!("Tờ khai {id}"),
            ten_tthc: String::new(),
            ky_tinh_thue: "2025".into(),
            loai_to_khai: "Chính thức".into(),
            lan_nop: "1".into(),
            lan_bo_sung: "0".into(),
            submitted_on: NaiveDate::from_ymd_opt(2025, 3, day).unwrap(),
            submitted_at: String::new(),
            status: "Đã chấp nhận".into(),
            has_xml: downloaded,
            file_count: files,
            file_bytes: 0,
            downloaded,
        }
    }

    #[test]
    fn a_column_click_orders_the_documents_both_ways() {
        let mut rows = vec![
            document("b", 10, false, 0),
            document("a", 12, true, 3),
            document("c", 11, true, 1),
        ];
        super::sort_documents(&mut rows, "id", false);
        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "b", "c"]
        );
        super::sort_documents(&mut rows, "submitted_on", true);
        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "c", "b"]
        );
    }

    #[test]
    fn summary_counts_rows_and_downloaded_ones() {
        let delegate = DocumentTableDelegate::new(vec![
            document("a", 1, true, 2),
            document("b", 2, false, 0),
            document("c", 3, true, 1),
        ]);
        assert_eq!(delegate.count(), 3);
        assert_eq!(delegate.downloaded_count(), 2);
    }

    #[test]
    fn statuses_pick_the_meaningful_theme_tone() {
        assert_eq!(
            status_tone("Cơ quan thuế chấp nhận hồ sơ"),
            super::StatusTone::Success
        );
        assert_eq!(
            status_tone("Không chấp nhận hồ sơ"),
            super::StatusTone::Danger
        );
        assert_eq!(status_tone("Đang xử lý"), super::StatusTone::Warning);
    }
}
