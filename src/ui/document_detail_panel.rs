//! One submitted declaration in its own dock tab: metadata, the declaration
//! XML, its notifications and attachments each have their own tab.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use gpui_kit::base::{ElementExt as _, h_flex, v_flex};
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::list::ListItem;
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable};
use gpui_kit::component::{h_resizable, resizable_panel};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::application::WorkspaceTab;
use crate::domain::{Document, DocumentSource, document_folder};

use crate::ui::document_table::status_color;
use crate::ui::webview::EmbeddedWebView;

/// The user closed the document detail tab.
pub struct DocumentDetailClosed(pub String);

/// This declaration's tab came to the front, with the list it was opened from.
pub struct DocumentDetailActivated {
    pub target: WorkspaceTab,
    pub document: Document,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Info,
    Files,
}

#[derive(Clone, Debug)]
struct FileEntry {
    /// Relative to the declaration folder, with forward slashes.
    name: String,
    path: std::path::PathBuf,
    bytes: u64,
}

#[derive(Clone, Debug)]
struct Preview {
    /// The relative file name, so the list can mark the row being shown.
    entry_name: String,
    title: String,
    page: String,
}

fn collect_files(dir: &std::path::Path, base: &std::path::Path, out: &mut Vec<FileEntry>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, base, out);
        } else {
            let name = path
                .strip_prefix(base)
                .ok()
                .and_then(|relative| relative.to_str())
                .map(|value| value.replace('\\', "/"))
                .unwrap_or_default();
            if name.is_empty() || name.ends_with(".DS_Store") {
                continue;
            }
            out.push(FileEntry {
                name,
                bytes: entry.metadata().map(|meta| meta.len()).unwrap_or(0),
                path,
            });
        }
    }
}

fn declaration_files(document: &Document) -> Vec<FileEntry> {
    let folder = document_folder(&document.company_id, document.submitted_on, &document.id);
    let root = crate::ui::reveal::root(&document.company_id).join(folder);
    let mut files = Vec::new();
    collect_files(&root, &root, &mut files);
    files.sort_by(|a, b| a.name.cmp(&b.name));
    files
}

fn is_xml(entry: &FileEntry) -> bool {
    entry.name.to_ascii_lowercase().ends_with(".xml")
}

/// Root files come first; files inside a subfolder are grouped under a parent
/// node named for the folder ("Thông báo", "Tài liệu đính kèm").
fn grouped_files(entries: &[FileEntry]) -> Vec<(String, Vec<FileEntry>)> {
    let mut root = Vec::new();
    let mut folders: BTreeMap<String, Vec<FileEntry>> = BTreeMap::new();
    for entry in entries {
        if entry.name == "ToKhai.xml" {
            root.push(entry.clone());
            continue;
        }
        let folder = match entry.name.split_once('/') {
            Some(("thong_bao", _)) => "thong_bao",
            Some(_) | None => "tai_lieu",
        };
        folders
            .entry(folder.to_string())
            .or_default()
            .push(entry.clone());
    }
    let mut groups = Vec::new();
    if !root.is_empty() {
        groups.push((String::new(), root));
    }
    let rank = |folder: &str| match folder {
        "thong_bao" => 0,
        "tai_lieu" => 1,
        _ => 2,
    };
    let mut ordered: Vec<(String, Vec<FileEntry>)> = folders.into_iter().collect();
    ordered.sort_by(|a, b| rank(&a.0).cmp(&rank(&b.0)).then_with(|| a.0.cmp(&b.0)));
    groups.extend(ordered);
    groups
}

fn group_label(folder: &str) -> String {
    match folder {
        "thong_bao" => "Thông báo".to_string(),
        "tai_lieu" => "Tài liệu đính kèm".to_string(),
        other => other.to_string(),
    }
}

/// One label/value pair in the document info grid.
fn info_fact(
    label: &'static str,
    value: impl IntoElement,
    cx: &App,
) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w(px(180.))
        .gap_0p5()
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().foreground)
                .child(value),
        )
        .into_any_element()
}

pub struct DocumentDetailPanel {
    focus_handle: FocusHandle,
    target: WorkspaceTab,
    document: Document,
    tab: Tab,
    /// Every file in the declaration's folder.
    files: Vec<FileEntry>,
    /// The XML file currently rendered in the right-hand pane.
    file_preview: Option<Preview>,
    /// Folder nodes the user has collapsed in the file tree.
    collapsed: HashSet<String>,
    web: Rc<RefCell<Option<EmbeddedWebView>>>,
    active: bool,
}

impl DocumentDetailPanel {
    pub fn new(
        document: Document,
        target: WorkspaceTab,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let files = declaration_files(&document);
        Self {
            focus_handle: cx.focus_handle(),
            target,
            document,
            tab: Tab::Info,
            files,
            file_preview: None,
            collapsed: HashSet::new(),
            web: Rc::new(RefCell::new(None)),
            active: false,
        }
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    #[cfg(test)]
    pub(crate) fn current_tab(&self) -> Tab {
        self.tab
    }

    #[cfg(test)]
    pub(crate) fn has_file_preview(&self) -> bool {
        self.file_preview.is_some()
    }

    #[cfg(test)]
    pub(crate) fn show_tab_for_test(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.show_tab(tab, cx);
    }

    /// Re-reads the folder so a file downloaded after the tab opened appears
    /// without closing it.
    fn refresh_files(&mut self) {
        self.files = declaration_files(&self.document);
    }

    fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.refresh_files();
        self.tab = tab;
        if tab == Tab::Files && self.file_preview.is_none() {
            if let Some(entry) = self
                .files
                .iter()
                .find(|entry| entry.name == "ToKhai.xml")
                .cloned()
            {
                self.open_file(&entry, cx);
                return;
            }
        }
        self.sync_web_visible();
        cx.notify();
    }

    fn open_file(&mut self, entry: &FileEntry, cx: &mut Context<Self>) {
        if !is_xml(entry) {
            crate::ui::reveal::open_path(&entry.path);
            return;
        }
        let background = cx.theme().background.to_string();
        match crate::ui::document_xml::render_file_on(&entry.path, &background) {
            Ok(page) => {
                self.file_preview = Some(Preview {
                    entry_name: entry.name.clone(),
                    title: entry.name.clone(),
                    page,
                });
                *self.web.borrow_mut() = None;
                self.sync_web_visible();
                cx.notify();
            }
            Err(_) => crate::ui::reveal::open_path(&entry.path),
        }
    }

    fn current_preview(&self) -> Option<(&str, &str)> {
        if self.tab != Tab::Files {
            return None;
        }
        self.file_preview
            .as_ref()
            .map(|preview| (preview.title.as_str(), preview.page.as_str()))
    }

    fn sync_web_visible(&self) {
        let visible = self.active && self.current_preview().is_some();
        if let Some(web) = self.web.borrow().as_ref() {
            web.set_visible(visible);
        }
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let document = &self.document;
        let meta = format!(
            "{} · {} · {}",
            document.id,
            document.source.badge(),
            document.submitted_on.format("%d/%m/%Y")
        );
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
                            .child(document.title().to_string()),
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
                    .flex_shrink_0()
                    .max_w(px(260.))
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(status_color(&document.status, &theme))
                    .child(document.status.clone()),
            )
            .into_any_element()
    }

    fn tab_button(
        &self,
        id: &'static str,
        tab: Tab,
        label: String,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id)
            .xsmall()
            .with_variant(if self.tab == tab {
                ButtonVariant::Secondary
            } else {
                ButtonVariant::Ghost
            })
            .label(label)
            .on_click(cx.listener(move |panel, _, _, cx| panel.show_tab(tab, cx)))
    }

    fn view_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let file_count = self.files.len();
        let has_preview = self.current_preview().is_some();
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
                    .child(self.tab_button("document-tab-info", Tab::Info, "Thông tin".into(), cx))
                    .child(self.tab_button(
                        "document-tab-files",
                        Tab::Files,
                        if file_count > 0 {
                            format!("Tệp ({file_count})")
                        } else {
                            "Tệp".into()
                        },
                        cx,
                    )),
            )
            .child(div().flex_1())
            .child(
                Button::new("document-folder")
                    .xsmall()
                    .with_variant(ButtonVariant::Ghost)
                    .icon(IconName::FolderOpen)
                    .label("Thư mục")
                    .tooltip("Mở thư mục chứa các tệp của hồ sơ này")
                    .on_click(cx.listener(|panel, _, _, _| {
                        crate::ui::reveal::open_document_folder(&panel.document);
                    })),
            )
            .when(has_preview, |row| {
                row.child(
                    Button::new("document-xml-browser")
                        .xsmall()
                        .with_variant(ButtonVariant::Ghost)
                        .icon(IconName::Globe)
                        .label("Trình duyệt")
                        .tooltip("Mở bản thể hiện trong trình duyệt")
                        .on_click(cx.listener(|panel, _, _, _| panel.open_preview_in_browser())),
                )
                .child(
                    Button::new("document-xml-print")
                        .xsmall()
                        .with_variant(ButtonVariant::Ghost)
                        .icon(IconName::FileText)
                        .label("In…")
                        .tooltip("In bản thể hiện")
                        .on_click(cx.listener(|panel, _, _, _| panel.print_preview())),
                )
            })
            .into_any_element()
    }

    fn open_preview_in_browser(&self) {
        let Some((title, page)) = self.current_preview() else {
            return;
        };
        let safe: String = title
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '-' {
                    ch
                } else {
                    '_'
                }
            })
            .collect();
        let path = std::env::temp_dir().join(format!("kta-{safe}.html"));
        if std::fs::write(&path, page).is_ok() {
            crate::ui::reveal::open_path(&path);
        }
    }

    fn print_preview(&self) {
        let printed = self
            .web
            .borrow()
            .as_ref()
            .is_some_and(EmbeddedWebView::print);
        if !printed {
            self.open_preview_in_browser();
        }
    }

    fn info_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let document = &self.document;
        let theme = cx.theme().clone();
        let date = if document.submitted_at.trim().is_empty() {
            document.submitted_on.format("%d/%m/%Y").to_string()
        } else {
            document.submitted_at.clone()
        };
        let submission = if document.lan_bo_sung.trim().is_empty() || document.lan_bo_sung == "0" {
            document.lan_nop.clone()
        } else {
            format!("{} · BS {}", document.lan_nop, document.lan_bo_sung)
        };
        let files = if !document.downloaded {
            "Chưa tải tệp".to_string()
        } else if document.has_xml {
            format!("{} tệp · có XML gốc", document.file_count)
        } else {
            format!("{} tệp · thiếu XML gốc", document.file_count)
        };

        let mut facts = vec![
            info_fact("Tờ khai", document.title().to_string(), cx),
        ];
        if !document.ten_tthc.trim().is_empty() {
            facts.push(info_fact("Tên thủ tục", document.ten_tthc.clone(), cx));
        }

        v_flex()
            .id("document-info")
            .size_full()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .w_full()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .child(v_flex().w_full().gap_4().children(facts))
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .gap_4()
                            .items_start()
                            .pt_3()
                            .border_t_1()
                            .border_color(theme.border)
                            .child(info_fact("Mã hồ sơ", document.id.clone(), cx))
                            .child(info_fact("Ngày nộp", date, cx))
                            .child(info_fact("Nguồn", document.source.to_string(), cx)),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .gap_4()
                            .items_start()
                            .child(info_fact("Kỳ tính thuế", document.ky_tinh_thue.clone(), cx))
                            .child(info_fact("Loại tờ khai", document.loai_to_khai.clone(), cx))
                            .child(info_fact("Lần nộp", submission, cx)),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_0p5()
                            .pt_3()
                            .border_t_1()
                            .border_color(theme.border)
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("Tệp"),
                            )
                            .child(
                                div()
                                    .id("document-info-files")
                                    .text_sm()
                                    .text_color(theme.primary)
                                    .cursor_pointer()
                                    .hover(|style| style.underline())
                                    .on_click(cx.listener(|panel, _, _, cx| {
                                        panel.show_tab(Tab::Files, cx)
                                    }))
                                    .child(files),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn empty_state(&self, message: String, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .p_6()
            .child(
                Icon::new(IconName::FileText)
                    .size(px(28.))
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .text_sm()
                    .text_center()
                    .max_w(px(440.))
                    .text_color(theme.muted_foreground)
                    .child(message),
            )
            .into_any_element()
    }

    fn file_row(
        &self,
        entry: FileEntry,
        index: usize,
        id_prefix: &'static str,
        indent: bool,
        selected: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shown = entry
            .name
            .rsplit('/')
            .next()
            .unwrap_or(&entry.name)
            .to_string();
        let entry_for_click = entry.clone();
        let active = selected == Some(entry.name.as_str());
        ListItem::new(SharedString::from(format!(
            "document-file-{id_prefix}-{index}"
        )))
        .selected(active)
        .w_full()
        .py_0p5()
        .px_1()
        .on_click(cx.listener(move |panel, _, _, cx| {
            panel.open_file(&entry_for_click, cx);
        }))
        .child(
            h_flex()
                .w_full()
                .gap_1p5()
                .items_center()
                .pl(px(6. + if indent { 16. } else { 0. }))
                .child(Icon::new(IconName::FileText).small().text_color(if active {
                    cx.theme().primary
                } else {
                    cx.theme().muted_foreground
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(if active {
                            cx.theme().foreground
                        } else {
                            cx.theme().muted_foreground
                        })
                        .child(shown),
                ),
        )
        .into_any_element()
    }

    fn toggle_group(&mut self, folder: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(folder) {
            self.collapsed.insert(folder.to_string());
        }
        cx.notify();
    }

    fn file_tree(
        &self,
        entries: Vec<FileEntry>,
        selected: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let mut index = 0usize;
        for (folder, group_entries) in grouped_files(&entries) {
            if folder.is_empty() {
                for entry in group_entries {
                    rows.push(self.file_row(entry, index, "document-files", false, selected, cx));
                    index += 1;
                }
                continue;
            }
            let collapsed = self.collapsed.contains(&folder);
            let count = group_entries.len();
            let folder_for_click = folder.clone();
            rows.push(
                ListItem::new(SharedString::from(format!("document-group-{folder}")))
                    .w_full()
                    .py_0p5()
                    .px_1()
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        panel.toggle_group(&folder_for_click, cx);
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .gap_1p5()
                            .items_center()
                            .pl(px(6.))
                            .child(
                                Icon::new(if collapsed {
                                    IconName::ChevronRight
                                } else {
                                    IconName::ChevronDown
                                })
                                .xsmall()
                                .text_color(cx.theme().muted_foreground),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(cx.theme().foreground)
                                    .child(format!("{} ({count})", group_label(&folder))),
                            ),
                    )
                    .into_any_element(),
            );
            if !collapsed {
                for entry in group_entries {
                    rows.push(self.file_row(entry, index, "document-files", true, selected, cx));
                    index += 1;
                }
            }
        }
        rows
    }

    /// A master-detail view for the file tree: the tree stays on the left so
    /// another file is one click away while one is open on the right.
    fn split_body(
        &self,
        entries: Vec<FileEntry>,
        empty_message: &'static str,
        preview: Option<Preview>,
        preview_hint: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if entries.is_empty() {
            return self.empty_state(empty_message.to_string(), cx);
        }
        let theme = cx.theme().clone();
        let selected = preview.as_ref().map(|item| item.entry_name.clone());
        let rows = self.file_tree(entries, selected.as_deref(), cx);
        let right = match preview {
            Some(preview) => self.web_body(preview.page, cx),
            None => self.empty_state(preview_hint.to_string(), cx),
        };
        h_resizable("document-files-split")
            .child(
                resizable_panel()
                    .size(px(280.))
                    .size_range(px(180.)..px(520.))
                    .fixed()
                    .child(
                        v_flex()
                            .id("document-file-list")
                            .size_full()
                            .gap_0p5()
                            .px_1p5()
                            .py_1p5()
                            .overflow_y_scroll()
                            .border_r_1()
                            .border_color(theme.border)
                            .children(rows),
                    ),
            )
            .child(resizable_panel().child(div().size_full().child(right)))
            .into_any_element()
    }

    fn web_body(&self, html: String, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let background = crate::ui::webview::rgba(theme.background);
        let web = self.web.clone();
        let active = self.active;
        let ready = Rc::new(Cell::new(web.borrow().is_some()));
        v_flex()
            .relative()
            .size_full()
            .child(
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
                                .child("Đang dựng tài liệu…"),
                        )
                    }),
            )
            .child(div().flex_1().min_h_0().px_4().pt_3().pb_4().child(
                div().size_full().on_prepaint(move |bounds, window, _cx| {
                    let mut web = web.borrow_mut();
                    if web.is_none() {
                        *web = EmbeddedWebView::html(window, &html, bounds, background);
                    }
                    if let Some(view) = web.as_ref() {
                        view.set_bounds(bounds);
                        view.set_visible(active);
                    }
                }),
            ))
            .into_any_element()
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.tab {
            Tab::Info => self.info_body(cx),
            Tab::Files => self.split_body(
                self.files.clone(),
                "Chưa có tệp nào — bấm \"Tải tệp\" để tải về.",
                self.file_preview.clone(),
                "Chọn một tệp XML để xem, hoặc bấm Mở để mở tệp bằng ứng dụng mặc định",
                cx,
            ),
        }
    }
}

impl Render for DocumentDetailPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let header = self.header(cx);
        let strip = self.view_strip(cx);
        let body = self.body(cx);
        v_flex()
            .size_full()
            .bg(theme.background)
            .child(header)
            .child(strip)
            .child(div().flex_1().min_h_0().child(body))
    }
}

impl Focusable for DocumentDetailPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for DocumentDetailPanel {
    fn panel_name(&self) -> &'static str {
        "DocumentDetail"
    }

    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.active = active;
        self.sync_web_visible();
        if active {
            cx.emit(DocumentDetailActivated {
                target: self.target.clone(),
                document: self.document.clone(),
            });
        }
    }

    fn on_removed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.active = false;
        self.sync_web_visible();
        *self.web.borrow_mut() = None;
        cx.emit(DocumentDetailClosed(self.document.id.clone()));
    }
}

impl Panel for DocumentDetailPanel {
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
                .child(tab_label(&self.document)),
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

impl EventEmitter<PanelEvent> for DocumentDetailPanel {}
impl EventEmitter<DocumentDetailClosed> for DocumentDetailPanel {}
impl EventEmitter<DocumentDetailActivated> for DocumentDetailPanel {}
impl EventEmitter<crate::ui::tab_menu::CloseTabRequested> for DocumentDetailPanel {}
impl EventEmitter<crate::ui::tab_menu::CloseOtherTabsRequested> for DocumentDetailPanel {}

pub(crate) fn tab_label(document: &Document) -> String {
    let source = match document.source {
        DocumentSource::DichVuCong => "DVC",
        DocumentSource::ThueDienTu => "TDT",
    };
    let title = document.title();
    let short: String = if title.chars().count() > 32 {
        title.chars().take(31).collect::<String>() + "…"
    } else {
        title.to_string()
    };
    format!("{source} · {short}")
}

#[cfg(test)]
mod tests {
    use super::{DocumentDetailPanel, Tab};
    use crate::application::WorkspaceTab;
    use crate::domain::{CompanyItemKind, Document, DocumentSource};
    use chrono::NaiveDate;
    use gpui_kit::{
        AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
        TestAppContext, Window, div,
    };

    fn document() -> Document {
        Document {
            id: "hs-1".into(),
            company_id: "c1".into(),
            source: DocumentSource::DichVuCong,
            title: "Tờ khai GTGT".into(),
            ten_tthc: "Khai thuế GTGT".into(),
            ky_tinh_thue: "Q4/2026".into(),
            loai_to_khai: "Chính thức".into(),
            lan_nop: "1".into(),
            lan_bo_sung: "0".into(),
            submitted_on: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            submitted_at: "01/12/2026 09:00".into(),
            status: "Đã chấp nhận".into(),
            has_xml: false,
            file_count: 0,
            file_bytes: 0,
            downloaded: false,
        }
    }

    struct Host(Entity<DocumentDetailPanel>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    #[test]
    fn folder_files_are_listed_recursively() {
        let root = std::env::temp_dir().join(format!("kta-doc-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("thong_bao")).unwrap();
        std::fs::write(root.join("ToKhai.xml"), "<x/>").unwrap();
        std::fs::write(root.join("thong_bao/TB1.xml"), "<y/>").unwrap();
        std::fs::write(root.join(".DS_Store"), "junk").unwrap();
        let mut files = Vec::new();
        super::collect_files(&root, &root, &mut files);
        let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
        assert!(names.contains(&"ToKhai.xml"));
        assert!(names.contains(&"thong_bao/TB1.xml"));
        assert!(!names.contains(&".DS_Store"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn non_declaration_files_live_under_the_attachment_node() {
        let entries = vec![
            super::FileEntry {
                name: "ToKhai.xml".into(),
                path: "ToKhai.xml".into(),
                bytes: 1,
            },
            super::FileEntry {
                name: "thong_bao/TB1.xml".into(),
                path: "thong_bao/TB1.xml".into(),
                bytes: 1,
            },
            super::FileEntry {
                name: "extra.pdf".into(),
                path: "extra.pdf".into(),
                bytes: 1,
            },
        ];
        let groups = super::grouped_files(&entries);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].0, "");
        assert_eq!(groups[1].0, "thong_bao");
        assert_eq!(groups[2].0, "tai_lieu");
        assert_eq!(groups[2].1[0].name, "extra.pdf");
    }

    #[gpui_kit::test]
    fn the_detail_view_starts_on_info_and_switches_tabs(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            Host(cx.new(|cx| {
                let target = WorkspaceTab::new("c1", "Acme", CompanyItemKind::Documents);
                DocumentDetailPanel::new(document(), target, window, cx)
            }))
        });
        window
            .update(cx, |host, _, cx| {
                let panel = host.0.clone();
                assert_eq!(panel.read(cx).current_tab(), Tab::Info);
                assert!(!panel.read(cx).has_file_preview());
                panel.update(cx, |panel, cx| {
                    panel.show_tab_for_test(Tab::Files, cx);
                    assert_eq!(panel.current_tab(), Tab::Files);
                });
            })
            .unwrap();
        cx.run_until_parked();
    }
}
