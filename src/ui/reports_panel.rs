//! Per-company "Báo cáo & Tờ khai" tab.
//!
//! XML declarations need an in-app form page (the XML cannot be edited safely
//! after export); Excel-only appendices are one click: export and open.

use std::collections::HashMap;

use chrono::Local;
use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::date_picker::{DatePicker, DatePickerEvent, DatePickerState, DateTime};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Disableable as _, Icon, IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::application::{ReportPreview, WorkspaceTab};
use crate::domain::{DateRange, Period, PeriodKind, ReportTemplate};
use crate::ui::data_view::{PanelActivated, PanelClosed, quick_periods};

/// A declaration type was selected: open its form page and load defaults.
pub struct ReportOpenRequested {
    pub target: WorkspaceTab,
    pub template: ReportTemplate,
    pub range: DateRange,
}

/// The form page's preview button: generate the real files into a temp folder
/// and open them with the system app.
pub struct ReportPreviewRequested {
    pub target: WorkspaceTab,
    pub template: ReportTemplate,
    pub range: DateRange,
    pub edits: HashMap<String, String>,
}

/// Export the selected declaration (or a one-click Excel appendix).
pub struct ReportExportRequested {
    pub target: WorkspaceTab,
    pub template: ReportTemplate,
    pub range: DateRange,
    pub edits: HashMap<String, String>,
}

pub struct ReportsPanel {
    focus_handle: FocusHandle,
    pub target: WorkspaceTab,
    period: Period,
    busy: bool,
    status: Option<String>,
    files: Vec<String>,
    selected_template: Option<ReportTemplate>,
    preview_range: Option<DateRange>,
    warnings: Vec<String>,
    /// Editable fields for the selected declaration: (key, label, hint, input).
    fields: Vec<(String, String, String, Entity<InputState>)>,
    custom_range: Entity<DatePickerState>,
    _subscriptions: Vec<Subscription>,
}

impl ReportsPanel {
    pub fn new(target: WorkspaceTab, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let period = Period::of(PeriodKind::Month, Local::now().date_naive());
        let custom_range = cx.new(|cx| {
            let mut state = DatePickerState::range(window, cx);
            state.set_date((period.range.from, period.range.to), window, cx);
            state
        });
        let subscription = cx.subscribe(&custom_range, |panel, _, event: &DatePickerEvent, cx| {
            if let DatePickerEvent::Change(DateTime::Range(Some(from), Some(to))) = event {
                panel.period = Period {
                    kind: PeriodKind::Custom,
                    range: DateRange::new(from.date(), to.date()),
                };
                panel.clear_selection();
                cx.notify();
            }
        });
        Self {
            focus_handle: cx.focus_handle(),
            target,
            period,
            busy: false,
            status: None,
            files: Vec::new(),
            selected_template: None,
            preview_range: None,
            warnings: Vec::new(),
            fields: Vec::new(),
            custom_range,
            _subscriptions: vec![subscription],
        }
    }

    fn edits(&self, cx: &App) -> HashMap<String, String> {
        self.fields
            .iter()
            .map(|(key, _, _, input)| (key.clone(), input.read(cx).value().to_string()))
            .collect()
    }

    pub fn set_preview(
        &mut self,
        preview: ReportPreview,
        template: ReportTemplate,
        range: DateRange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same = self.selected_template == Some(template) && self.preview_range == Some(range);
        let same_fields = self.fields.len() == preview.fields.len()
            && self
                .fields
                .iter()
                .zip(&preview.fields)
                .all(|((key, ..), field)| key == &field.key);
        if !same || !same_fields {
            let mut fields = Vec::new();
            for field in &preview.fields {
                let input = cx.new(|cx| InputState::new(window, cx));
                input.update(cx, |state, cx| {
                    state.set_value(field.value.clone(), window, cx)
                });
                fields.push((
                    field.key.clone(),
                    field.label.clone(),
                    field.hint.clone(),
                    input,
                ));
            }
            self.fields = fields;
        } else {
            for ((_, label, hint, _), field) in self.fields.iter_mut().zip(&preview.fields) {
                *label = field.label.clone();
                *hint = field.hint.clone();
            }
        }
        self.selected_template = Some(template);
        self.preview_range = Some(range);
        self.warnings = preview.warnings;
        self.status = None;
        cx.notify();
    }

    pub fn target(&self) -> &WorkspaceTab {
        &self.target
    }

    pub fn set_busy(&mut self, busy: bool, status: Option<String>, cx: &mut Context<Self>) {
        self.busy = busy;
        if let Some(status) = status {
            self.status = Some(status);
        }
        cx.notify();
    }

    pub fn set_done(&mut self, status: String, files: Vec<String>, cx: &mut Context<Self>) {
        self.busy = false;
        self.status = Some(status);
        self.files = files;
        cx.notify();
    }

    fn clear_selection(&mut self) {
        self.selected_template = None;
        self.preview_range = None;
        self.warnings.clear();
        self.fields.clear();
    }

    fn back_to_list(&mut self, cx: &mut Context<Self>) {
        self.clear_selection();
        self.status = None;
        self.files.clear();
        cx.notify();
    }

    fn sync_calendar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let range = self.period.range;
        self.custom_range.update(cx, |state, cx| {
            state.set_date((range.from, range.to), window, cx)
        });
    }

    fn set_period_kind(&mut self, kind: PeriodKind, window: &mut Window, cx: &mut Context<Self>) {
        self.period = match kind {
            PeriodKind::Custom => Period {
                kind: PeriodKind::Custom,
                range: self.period.range,
            },
            _ => Period::of(kind, self.period.range.from),
        };
        self.sync_calendar(window, cx);
        self.clear_selection();
        cx.notify();
    }

    fn period_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let today = Local::now().date_naive();
        if self.period.kind == PeriodKind::Custom {
            let picker = self.custom_range.clone();
            return h_flex()
                .flex_shrink_0()
                .gap_1()
                .items_center()
                .child(
                    div()
                        .w(px(250.))
                        .child(DatePicker::new(&picker).number_of_months(2)),
                )
                .child(self.period_menu(cx, IconName::ChevronDown, None))
                .into_any_element();
        }
        let step = |id: &'static str, units: i32, cx: &mut Context<Self>| {
            let panel = cx.entity();
            Button::new(id)
                .xsmall()
                .with_variant(ButtonVariant::Ghost)
                .icon(if units < 0 {
                    IconName::ChevronLeft
                } else {
                    IconName::ChevronRight
                })
                .tooltip(if units < 0 { "Kỳ trước" } else { "Kỳ sau" })
                .accessibility_label(if units < 0 { "Kỳ trước" } else { "Kỳ sau" })
                .disabled(units > 0 && self.period.range.to >= today)
                .on_click(move |_, _, cx| {
                    panel.update(cx, |panel, cx| {
                        panel.period = panel.period.step(units);
                        panel.clear_selection();
                        cx.notify();
                    })
                })
        };
        h_flex()
            .flex_shrink_0()
            .gap_0p5()
            .items_center()
            .child(step("report-period-prev", -1, cx))
            .child(self.period_menu(cx, IconName::ChevronDown, Some(self.period.label())))
            .child(step("report-period-next", 1, cx))
            .into_any_element()
    }

    fn period_menu(
        &self,
        cx: &mut Context<Self>,
        icon: IconName,
        label: Option<String>,
    ) -> AnyElement {
        let panel = cx.entity();
        let kind = self.period.kind;
        let button = Button::new("report-period-label")
            .xsmall()
            .with_variant(ButtonVariant::Ghost)
            .tooltip("Chọn kỳ: tháng, quý, năm hoặc những ngày tự chọn")
            .accessibility_label("Chọn kỳ");
        let button = match label {
            Some(label) => button.label(label).dropdown_caret(true),
            None => button.icon(icon),
        };
        let current = self.period;
        let today = Local::now().date_naive();
        button
            .dropdown_menu(move |menu, window, cx| {
                let mut menu = menu;
                for choice in PeriodKind::ALL {
                    if choice == PeriodKind::Custom {
                        let panel = panel.clone();
                        menu = menu.item(
                            PopupMenuItem::new(choice.label())
                                .checked(kind == choice)
                                .on_click(move |_, window, cx| {
                                    panel.update(cx, |panel, cx| {
                                        panel.set_period_kind(choice, window, cx)
                                    })
                                }),
                        );
                        continue;
                    }
                    let panel = panel.clone();
                    menu = menu.submenu(choice.label(), window, cx, move |submenu, _, _| {
                        let mut submenu = submenu.scrollable(true);
                        for period in quick_periods(choice, today) {
                            let label = period.label();
                            let picked = period;
                            let panel = panel.clone();
                            submenu = submenu.item(
                                PopupMenuItem::new(label)
                                    .checked(current == period)
                                    .on_click(move |_, window, cx| {
                                        panel.update(cx, |panel, cx| {
                                            panel.period = picked;
                                            panel.sync_calendar(window, cx);
                                            panel.clear_selection();
                                            cx.notify();
                                        })
                                    }),
                            );
                        }
                        submenu
                    });
                }
                menu
            })
            .into_any_element()
    }

    fn status_box(&self, theme: &gpui_kit::component::Theme) -> Option<AnyElement> {
        let status = self.status.as_ref()?;
        Some(
            v_flex()
                .gap_1()
                .px_4()
                .py_3()
                .rounded_md()
                .bg(theme.primary.opacity(0.08))
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.foreground)
                        .child(status.clone()),
                )
                .when(!self.files.is_empty(), |box_| {
                    box_.children(self.files.iter().map(|file| {
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("• {file}"))
                    }))
                })
                .into_any_element(),
        )
    }

    fn template_row(
        &self,
        template: ReportTemplate,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let range = self.period.range;
        let busy = self.busy;
        let target_open = self.target.clone();
        let target_export = self.target.clone();
        h_flex()
            .w_full()
            .gap_4()
            .items_center()
            .justify_between()
            .px_4()
            .py_3()
            .rounded_md()
            .border_1()
            .border_color(theme.border.opacity(0.6))
            .bg(theme.muted.opacity(0.08))
            .child(
                v_flex()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(template.label()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(template.description()),
                    ),
            )
            .when(template.has_xml(), |row| {
                row.child(
                    Button::new(SharedString::from(format!(
                        "report-open-{}",
                        template.label()
                    )))
                    .small()
                    .with_variant(ButtonVariant::Primary)
                    .icon(IconName::FileText)
                    .label("Mở biểu mẫu")
                    .tooltip("Mở trang kê khai để sửa thông tin, xem trước và lưu XML")
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.clear_selection();
                        this.selected_template = Some(template);
                        this.preview_range = Some(range);
                        this.status = Some("Đang chuẩn bị biểu mẫu…".into());
                        cx.notify();
                        cx.emit(ReportOpenRequested {
                            target: target_open.clone(),
                            template,
                            range,
                        });
                    })),
                )
            })
            .when(!template.has_xml(), |row| {
                row.child(
                    Button::new(SharedString::from(format!(
                        "report-export-{}",
                        template.label()
                    )))
                    .small()
                    .with_variant(ButtonVariant::Primary)
                    .icon(IconName::ArrowDown)
                    .label(if busy { "Đang xuất…" } else { "Xuất & mở" })
                    .tooltip("Tạo tệp Excel và mở ngay bằng ứng dụng của máy")
                    .disabled(busy)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ReportExportRequested {
                            target: target_export.clone(),
                            template,
                            range,
                            edits: HashMap::new(),
                        });
                    })),
                )
            })
    }

    fn declaration_page(
        &self,
        template: ReportTemplate,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let range = self.preview_range.unwrap_or(self.period.range);
        let target_preview = self.target.clone();
        let target_export = self.target.clone();
        let edits = self.edits(cx);
        let preview_edits = edits.clone();
        let export_edits = edits;
        let busy = self.busy;
        let field_rows: Vec<AnyElement> = self
            .fields
            .iter()
            .map(|(_, label, hint, input)| {
                h_flex()
                    .w_full()
                    .gap_4()
                    .items_start()
                    .child(
                        v_flex()
                            .w(px(390.))
                            .flex_shrink_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(label.clone()),
                            )
                            .when(!hint.is_empty(), |cell| {
                                cell.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(hint.clone()),
                                )
                            }),
                    )
                    .child(div().w(px(260.)).child(Input::new(input).small()))
                    .into_any_element()
            })
            .collect();

        v_flex()
            .id("report-declaration-scroll")
            .size_full()
            .overflow_y_scroll()
            .bg(theme.background)
            .text_color(theme.foreground)
            .p_6()
            .gap_4()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        Button::new("report-back")
                            .xsmall()
                            .with_variant(ButtonVariant::Ghost)
                            .icon(IconName::ChevronLeft)
                            .label("Danh sách tờ khai")
                            .on_click(cx.listener(|this, _, _, cx| this.back_to_list(cx))),
                    )
                    .child(div().flex_1())
                    .child(self.period_controls(cx)),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{} · {}", template.label(), range_label(range))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(
                                "Tờ khai có XML nên không sửa trực tiếp sau khi xuất. \
                                 Điền/chỉnh các thông tin bên dưới, mở bản xem trước để kiểm tra, rồi lưu báo cáo.",
                            ),
                    ),
            )
            .children(self.status_box(&theme))
            .when(!self.warnings.is_empty(), |page| {
                page.child(
                    v_flex()
                        .gap_1()
                        .px_4()
                        .py_3()
                        .rounded_md()
                        .bg(theme.warning.opacity(0.12))
                        .children(self.warnings.iter().map(|warning| {
                            h_flex()
                                .gap_2()
                                .items_start()
                                .child(
                                    Icon::new(IconName::TriangleAlert)
                                        .xsmall()
                                        .text_color(theme.warning),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.warning)
                                        .child(warning.clone()),
                                )
                        })),
                )
            })
            .child(
                v_flex()
                    .gap_3()
                    .p_4()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border.opacity(0.6))
                    .bg(theme.muted.opacity(0.08))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Thông tin tờ khai"),
                    )
                    .when(field_rows.is_empty(), |card| {
                        card.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Đang tải thông tin tờ khai…"),
                        )
                    })
                    .children(field_rows)
                    .child(
                        h_flex()
                            .gap_2()
                            .justify_end()
                            .child(
                                Button::new("report-preview-open")
                                    .small()
                                    .with_variant(ButtonVariant::Secondary)
                                    .icon(IconName::FileText)
                                    .label("Mở bản xem trước")
                                    .tooltip("Tạo tệp Excel/XML tạm và mở bằng ứng dụng của máy")
                                    .disabled(busy)
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(ReportPreviewRequested {
                                            target: target_preview.clone(),
                                            template,
                                            range,
                                            edits: preview_edits.clone(),
                                        });
                                    })),
                            )
                            .child(
                                Button::new("report-save")
                                    .small()
                                    .with_variant(ButtonVariant::Primary)
                                    .icon(IconName::ArrowDown)
                                    .label(if busy { "Đang lưu báo cáo…" } else { "Lưu báo cáo" })
                                    .disabled(busy)
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(ReportExportRequested {
                                            target: target_export.clone(),
                                            template,
                                            range,
                                            edits: export_edits.clone(),
                                        });
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}

fn range_label(range: DateRange) -> String {
    Period {
        kind: PeriodKind::Custom,
        range,
    }
    .label()
}

impl Render for ReportsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if let Some(template) = self.selected_template {
            return self.declaration_page(template, cx);
        }
        let company_name = self.target.company_name.clone();
        let mut template_rows = Vec::new();
        for template in ReportTemplate::ALL {
            template_rows.push(self.template_row(template, cx).into_any_element());
        }
        v_flex()
            .id("reports-panel-scroll")
            .size_full()
            .overflow_y_scroll()
            .bg(theme.background)
            .text_color(theme.foreground)
            .p_6()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Báo cáo & Tờ khai · {company_name}")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(
                                "Chọn kỳ kế toán, sau đó chọn loại tờ khai. Tờ khai có XML mở trang biểu mẫu để điền thông tin; phụ lục Excel xuất và mở ngay.",
                            ),
                    ),
            )
            .child(self.period_controls(cx))
            .children(self.status_box(&theme))
            .child(v_flex().gap_2().children(template_rows))
            .into_any_element()
    }
}

impl Focusable for ReportsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for ReportsPanel {}
impl EventEmitter<PanelActivated> for ReportsPanel {}
impl EventEmitter<PanelClosed> for ReportsPanel {}
impl EventEmitter<ReportOpenRequested> for ReportsPanel {}
impl EventEmitter<ReportPreviewRequested> for ReportsPanel {}
impl EventEmitter<ReportExportRequested> for ReportsPanel {}
impl EventEmitter<crate::ui::tab_menu::CloseTabRequested> for ReportsPanel {}
impl EventEmitter<crate::ui::tab_menu::CloseOtherTabsRequested> for ReportsPanel {}

impl BasePanel for ReportsPanel {
    fn panel_name(&self) -> &'static str {
        "ReportsPanel"
    }

    fn closable(&self, _: &App) -> bool {
        true
    }

    fn zoomable(&self, _: &App) -> bool {
        true
    }

    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        if active {
            cx.emit(PanelActivated(self.target.clone()));
        }
    }

    fn on_removed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(PanelClosed(self.target.clone()));
    }
}

impl Panel for ReportsPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let panel = cx.entity();
        let close_panel = panel.clone();
        let full_title = self.target.title();
        let company = self.target.company_name.clone();
        let kind = self.target.item_kind.to_string();
        crate::ui::tab_menu::tab_menu(
            h_flex()
                .gap_1p5()
                .items_center()
                .min_w_0()
                .child(Icon::new(IconName::ChartPie).small().text_color(theme.primary))
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .child({
                            let tooltip = full_title.clone();
                            div()
                                .id(SharedString::from(format!("tab-title-{:?}", cx.entity_id())))
                                .min_w_0()
                                .max_w(px(140.))
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                                .child(company)
                        })
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .child(format!(" · {kind}")),
                        ),
                ),
            format!("tab-menu-{:?}", cx.entity_id()),
            move |cx| close_panel.update(cx, |_, cx| cx.emit(crate::ui::tab_menu::CloseTabRequested)),
            move |cx| panel.update(cx, |_, cx| cx.emit(crate::ui::tab_menu::CloseOtherTabsRequested)),
        )
    }

    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        Some(PanelControl::Toolbar)
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::ReportsPanel;
    use crate::application::WorkspaceTab;
    use crate::domain::{CompanyItemKind, PeriodKind};

    #[test]
    fn reports_tab_title_names_the_section() {
        let tab = WorkspaceTab::new("c1", "Acme", CompanyItemKind::Reports);
        assert_eq!(tab.title(), "Acme · Báo cáo & Tờ khai");
        assert_eq!(PeriodKind::Month.label(), "Tháng");
        let _ = std::mem::size_of::<ReportsPanel>();
    }
}
