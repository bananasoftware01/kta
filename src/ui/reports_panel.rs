//! Per-company "Báo cáo & Tài liệu" tab: pick a period, then generate a tax
//! declaration or appendix from the stored invoices.

use std::collections::HashMap;

use chrono::Local;
use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Disableable as _, Icon, IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::application::{ReportPreview, WorkspaceTab};
use crate::domain::{DateRange, Period, PeriodKind, ReportTemplate};
use crate::ui::data_view::{PanelActivated, PanelClosed};

/// A report row's preview button was clicked.
pub struct ReportPreviewRequested {
    pub target: WorkspaceTab,
    pub template: ReportTemplate,
    pub range: DateRange,
    pub edits: HashMap<String, String>,
}

/// A report row's export button was clicked.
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
    preview: Option<ReportPreview>,
    preview_template: Option<ReportTemplate>,
    preview_range: Option<DateRange>,
    /// Editable fields for the current preview: (key, label, input state).
    fields: Vec<(String, String, Entity<InputState>)>,
}

impl ReportsPanel {
    pub fn new(target: WorkspaceTab, cx: &mut Context<Self>) -> Self {
        let period = Period::of(PeriodKind::Month, Local::now().date_naive());
        Self {
            focus_handle: cx.focus_handle(),
            target,
            period,
            busy: false,
            status: None,
            files: Vec::new(),
            preview: None,
            preview_template: None,
            preview_range: None,
            fields: Vec::new(),
        }
    }

    fn edits(&self, cx: &App) -> HashMap<String, String> {
        self.fields
            .iter()
            .map(|(key, _, input)| (key.clone(), input.read(cx).value().to_string()))
            .collect()
    }

    fn preview_edits(
        &self,
        template: ReportTemplate,
        range: DateRange,
        cx: &App,
    ) -> HashMap<String, String> {
        if self.preview_template == Some(template) && self.preview_range == Some(range) {
            self.edits(cx)
        } else {
            HashMap::new()
        }
    }

    pub fn set_preview(
        &mut self,
        preview: ReportPreview,
        template: ReportTemplate,
        range: DateRange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same = self.preview_template == Some(template) && self.preview_range == Some(range);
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
                fields.push((field.key.clone(), field.label.clone(), input));
            }
            self.fields = fields;
        } else {
            for ((_, label, _), field) in self.fields.iter_mut().zip(&preview.fields) {
                *label = field.label.clone();
            }
        }
        self.preview = Some(preview);
        self.preview_template = Some(template);
        self.preview_range = Some(range);
        self.busy = false;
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


    fn clear_preview(&mut self) {
        self.preview = None;
        self.preview_template = None;
        self.preview_range = None;
        self.fields.clear();
    }

    fn set_kind(&mut self, kind: PeriodKind, cx: &mut Context<Self>) {
        if self.period.kind != kind {
            self.period = Period::of(kind, Local::now().date_naive());
            self.clear_preview();
            cx.notify();
        }
    }

    fn step(&mut self, units: i32, cx: &mut Context<Self>) {
        self.period = self.period.step(units);
        self.clear_preview();
        cx.notify();
    }

    fn period_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let kinds = [PeriodKind::Month, PeriodKind::Quarter, PeriodKind::Year];
        let chips = kinds.into_iter().map(|kind| {
            let selected = self.period.kind == kind;
            Button::new(SharedString::from(format!("report-period-{}", kind.label())))
                .xsmall()
                .with_variant(if selected {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Ghost
                })
                .label(kind.label())
                .on_click(cx.listener(move |this, _, _, cx| this.set_kind(kind, cx)))
        });
        let today = Local::now().date_naive();
        let next_period = self.period.step(1);
        h_flex()
            .gap_1()
            .items_center()
            .child(
                Button::new("report-period-prev")
                    .xsmall()
                    .with_variant(ButtonVariant::Ghost)
                    .icon(IconName::ChevronLeft)
                    .tooltip("Kỳ trước")
                    .on_click(cx.listener(|this, _, _, cx| this.step(-1, cx))),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(self.period.label()),
            )
            .child(
                Button::new("report-period-next")
                    .xsmall()
                    .with_variant(ButtonVariant::Ghost)
                    .icon(IconName::ChevronRight)
                    .tooltip("Kỳ sau")
                    .disabled(next_period.range.from > today)
                    .on_click(cx.listener(|this, _, _, cx| this.step(1, cx))),
            )
            .child(div().w(px(12.)))
            .children(chips)
    }

    fn template_row(
        &self,
        template: ReportTemplate,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let range = self.period.range;
        let busy = self.busy;
        let preview_edits = self.preview_edits(template, range, cx);
        let export_edits = preview_edits.clone();
        let preview_target = self.target.clone();
        let export_target = self.target.clone();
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
            .bg(theme.muted.opacity(0.12))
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
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new(SharedString::from(format!(
                            "report-preview-{}",
                            template.label()
                        )))
                        .small()
                        .with_variant(ButtonVariant::Secondary)
                        .icon(IconName::FileText)
                        .label("Xem trước")
                        .disabled(busy)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ReportPreviewRequested {
                                target: preview_target.clone(),
                                template,
                                range,
                                edits: preview_edits.clone(),
                            });
                        })),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "report-export-{}",
                            template.label()
                        )))
                        .small()
                        .with_variant(ButtonVariant::Primary)
                        .icon(IconName::ArrowDown)
                        .label(if busy { "Đang xuất…" } else { "Xuất báo cáo" })
                        .disabled(busy)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ReportExportRequested {
                                target: export_target.clone(),
                                template,
                                range,
                                edits: export_edits.clone(),
                            });
                        })),
                    ),
            )
    }
}

impl Render for ReportsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let company_name = self.target.company_name.clone();
        let mut template_rows = Vec::new();
        for template in ReportTemplate::ALL {
            template_rows.push(self.template_row(template, cx).into_any_element());
        }
        let mut status_line = None;
        if let Some(status) = &self.status {
            status_line = Some(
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
                    }),
            );
        }

        let mut preview_card = None;
        if let Some(preview) = &self.preview {
            let summary_rows: Vec<AnyElement> = preview
                .summary
                .iter()
                .map(|(label, value)| {
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_start()
                        .child(
                            div()
                                .w(px(340.))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(label.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(theme.foreground)
                                .child(value.clone()),
                        )
                        .into_any_element()
                })
                .collect();
            let field_rows: Vec<AnyElement> = self
                .fields
                .iter()
                .map(|(_, label, input)| {
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_center()
                        .child(
                            div()
                                .w(px(340.))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(label.clone()),
                        )
                        .child(div().w(px(280.)).child(Input::new(input).small()))
                        .into_any_element()
                })
                .collect();
            let xml_block = preview.xml.as_ref().map(|xml| {
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.muted_foreground)
                            .child("Xem trước XML"),
                    )
                    .child(
                        div()
                            .id("report-xml-preview")
                            .max_h(px(260.))
                            .overflow_y_scroll()
                            .p_3()
                            .rounded_md()
                            .border_1()
                            .border_color(theme.border.opacity(0.6))
                            .bg(theme.muted.opacity(0.12))
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.foreground)
                            .child(xml.clone()),
                    )
                    .into_any_element()
            });
            preview_card = Some(
                v_flex()
                    .gap_3()
                    .p_4()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border.opacity(0.6))
                    .bg(theme.background)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Xem trước báo cáo"),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .children(summary_rows),
                    )
                    .when(!field_rows.is_empty(), |card| {
                        card.child(
                            v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.muted_foreground)
                                        .child("Chỉnh sửa thông tin trước khi xuất"),
                                )
                                .children(field_rows),
                        )
                    })
                    .children(xml_block),
            );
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
                            .child(format!("Báo cáo & Tài liệu · {company_name}")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(
                                "Tạo tờ khai và phụ lục từ hóa đơn đã tải của công ty. \
                                 Nếu còn hóa đơn thiếu chi tiết, ứng dụng sẽ tải chi tiết trước khi xuất.",
                            ),
                    ),
            )
            .child(self.period_controls(cx))
            .children(status_line)
            .child(v_flex().gap_2().children(template_rows))
            .children(preview_card)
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
impl EventEmitter<ReportExportRequested> for ReportsPanel {}
impl EventEmitter<ReportPreviewRequested> for ReportsPanel {}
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
        assert_eq!(tab.title(), "Acme · Báo cáo & Tài liệu");
        assert_eq!(PeriodKind::Month.label(), "Tháng");
        let _ = std::mem::size_of::<ReportsPanel>();
    }
}
