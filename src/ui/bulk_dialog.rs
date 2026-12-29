//! The bulk invoice download dialog: pick companies, books and a period, then
//! start the same read each company tab's download button would start.

use chrono::{Local, NaiveDate};
use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::date_picker::{DatePicker, DatePickerEvent, DatePickerState, DateTime};
use gpui_kit::component::radio::Radio;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::domain::{DateRange, InvoiceSide, Period, PeriodKind};
use crate::ui::data_view::quick_periods;

/// One company row in the bulk dialog. A company without an invoice account
/// cannot be selected: the action would only fail for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BulkCompany {
    pub id: String,
    pub name: String,
    pub available: bool,
}

/// What the user confirmed in the bulk dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BulkSelection {
    pub company_ids: Vec<String>,
    pub sides: Vec<InvoiceSide>,
    pub range: DateRange,
}

/// The dialog body. A view, so its checkboxes, radios and calendar redraw
/// themselves.
pub struct BulkForm {
    companies: Vec<BulkCompany>,
    company_checked: Vec<bool>,
    today: NaiveDate,
    period_kind: PeriodKind,
    period_index: usize,
    custom_range: DateRange,
    custom_picker: Entity<DatePickerState>,
    sides: Vec<InvoiceSide>,
    _subscriptions: Vec<Subscription>,
}

impl BulkForm {
    pub fn new(
        companies: Vec<BulkCompany>,
        today: NaiveDate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let company_checked = companies.iter().map(|company| company.available).collect();
        let initial = Period::of(PeriodKind::Year, today);
        let custom_range = Period::current(today).range;
        let custom_picker = cx.new(|cx| {
            let mut state = DatePickerState::range(window, cx);
            state.set_date((custom_range.from, custom_range.to), window, cx);
            state
        });
        let subscription = cx.subscribe(&custom_picker, |this, _, event: &DatePickerEvent, cx| {
            if let DatePickerEvent::Change(DateTime::Range(Some(from), Some(to))) = event {
                this.custom_range = DateRange::new(from.date(), to.date());
                cx.notify();
            }
        });
        Self {
            companies,
            company_checked,
            today,
            period_kind: initial.kind,
            period_index: 0,
            custom_range,
            custom_picker,
            sides: InvoiceSide::ALL.to_vec(),
            _subscriptions: vec![subscription],
        }
    }

    /// The selected period's range.
    fn range(&self) -> DateRange {
        match self.period_kind {
            PeriodKind::Custom => self.custom_range,
            kind => quick_periods(kind, self.today)
                .get(self.period_index)
                .map_or(self.custom_range, |period| period.range),
        }
    }

    /// The confirmed selection, or `None` while nothing selectable is chosen.
    pub fn selection(&self) -> Option<BulkSelection> {
        let company_ids: Vec<String> = self
            .companies
            .iter()
            .zip(&self.company_checked)
            .filter(|(company, checked)| company.available && **checked)
            .map(|(company, _)| company.id.clone())
            .collect();
        let sides: Vec<InvoiceSide> = InvoiceSide::ALL
            .into_iter()
            .filter(|side| self.sides.contains(side))
            .collect();
        if company_ids.is_empty() || sides.is_empty() {
            return None;
        }
        Some(BulkSelection {
            company_ids,
            sides,
            range: self.range(),
        })
    }

    fn set_period_kind(
        &mut self,
        kind: PeriodKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.period_kind == kind {
            return;
        }
        let previous = self.range();
        self.period_kind = kind;
        self.period_index = 0;
        if kind == PeriodKind::Custom {
            self.custom_range = previous;
            self.custom_picker.update(cx, |picker, cx| {
                picker.set_date((previous.from, previous.to), window, cx);
            });
        }
        cx.notify();
    }

    fn all_available_checked(&self) -> bool {
        let available: Vec<usize> = self
            .companies
            .iter()
            .enumerate()
            .filter(|(_, company)| company.available)
            .map(|(index, _)| index)
            .collect();
        !available.is_empty() && available.iter().all(|index| self.company_checked[*index])
    }

    fn any_available(&self) -> bool {
        self.companies.iter().any(|company| company.available)
    }
}

fn section(title: &str, muted: Hsla, body: impl IntoElement) -> AnyElement {
    v_flex()
        .w_full()
        .gap_1p5()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted)
                .child(title.to_string()),
        )
        .child(body)
        .into_any_element()
}

impl Render for BulkForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let all_checked = self.all_available_checked();
        let any_available = self.any_available();

        let companies = v_flex()
            .id("bulk-companies-scroll")
            .w_full()
            .gap_1p5()
            .max_h(px(180.))
            .overflow_y_scroll()
            .child(
                Checkbox::new("bulk-companies-all")
                    .label("Chọn tất cả")
                    .checked(all_checked)
                    .disabled(!any_available)
                    .on_change(cx.listener(|this, on, _, cx| {
                        for (index, company) in this.companies.iter().enumerate() {
                            this.company_checked[index] = company.available && *on;
                        }
                        cx.notify();
                    })),
            )
            .children(self.companies.iter().enumerate().map(|(index, company)| {
                let label = if company.available {
                    company.name.clone()
                } else {
                    format!("{} (chưa có tài khoản hóa đơn)", company.name)
                };
                Checkbox::new(("bulk-company", index))
                    .label(label)
                    .checked(company.available && self.company_checked[index])
                    .disabled(!company.available)
                    .on_change(cx.listener(move |this, on, _, cx| {
                        if this
                            .companies
                            .get(index)
                            .is_some_and(|company| company.available)
                        {
                            this.company_checked[index] = *on;
                        }
                        cx.notify();
                    }))
            }));

        let sides = h_flex()
            .flex_wrap()
            .gap_4()
            .children(InvoiceSide::ALL.into_iter().enumerate().map(|(index, side)| {
                let checked = self.sides.contains(&side);
                Checkbox::new(("bulk-side", index))
                    .label(side.to_string())
                    .checked(checked)
                    .on_change(cx.listener(move |this, on, _, cx| {
                        if *on {
                            if !this.sides.contains(&side) {
                                this.sides.push(side);
                            }
                        } else {
                            this.sides.retain(|kept| *kept != side);
                        }
                        cx.notify();
                    }))
            }));

        let kinds = h_flex()
            .flex_wrap()
            .gap_4()
            .children(PeriodKind::ALL.into_iter().enumerate().map(|(index, kind)| {
                Radio::new(("bulk-kind", index))
                    .label(kind.label())
                    .checked(self.period_kind == kind)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_period_kind(kind, window, cx);
                    }))
            }));

        let period_picker: AnyElement = if self.period_kind == PeriodKind::Custom {
            h_flex()
                .w_full()
                .child(
                    div()
                        .w(px(300.))
                        .child(DatePicker::new(&self.custom_picker).number_of_months(2)),
                )
                .into_any_element()
        } else {
            v_flex()
                .id("bulk-periods-scroll")
                .w_full()
                .max_h(px(140.))
                .overflow_y_scroll()
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_4()
                        .children(
                            quick_periods(self.period_kind, self.today)
                                .into_iter()
                                .enumerate()
                                .map(|(index, period)| {
                                    Radio::new(("bulk-period", index))
                                        .label(period.label())
                                        .checked(index == self.period_index)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.period_index = index;
                                            cx.notify();
                                        }))
                                }),
                        ),
                )
                .into_any_element()
        };

        v_flex()
            .w_full()
            .gap_3()
            .child(section("Công ty", muted, companies))
            .child(section("Loại hóa đơn", muted, sides))
            .child(section("Kỳ", muted, kinds))
            .child(period_picker)
            .children(self.selection().is_none().then(|| {
                div()
                    .text_xs()
                    .text_color(theme.warning)
                    .child("Chọn ít nhất một công ty, một loại hóa đơn và một kỳ.")
            }))
    }
}

/// Opens the bulk download dialog; `on_confirm` receives the chosen companies,
/// books and period range.
pub fn open_bulk_download_dialog(
    companies: Vec<BulkCompany>,
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl Fn(BulkSelection, &mut Window, &mut App) + 'static,
) {
    let today = Local::now().date_naive();
    let form = cx.new(|cx| BulkForm::new(companies, today, window, cx));
    let on_confirm = std::rc::Rc::new(on_confirm);

    window.open_alert_dialog(cx, move |alert, _, _| {
        let form_body = form.clone();
        let form_ok = form.clone();
        let on_confirm = on_confirm.clone();

        alert
            .title("Tải hóa đơn nhiều công ty")
            .description("Chọn công ty, loại hóa đơn và kỳ cần tải.")
            .ok_text("Tải hóa đơn")
            .cancel_text("Hủy")
            .show_cancel(true)
            .width(px(520.))
            .content(move |content, _, _| content.child(form_body.clone()))
            .on_ok(move |_, window, cx| {
                let Some(selection) = form_ok.read(cx).selection() else {
                    return false;
                };
                on_confirm(selection, window, cx);
                true
            })
    });
}

#[cfg(test)]
mod tests {
    use super::{BulkCompany, BulkForm};
    use crate::domain::{DateRange, InvoiceSide, Period, PeriodKind};
    use chrono::NaiveDate;
    use gpui_kit::{AppContext as _, Context, Entity, IntoElement, Render, TestAppContext, Window};

    struct Host(Entity<BulkForm>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }

    fn company(id: &str, name: &str, available: bool) -> BulkCompany {
        BulkCompany {
            id: id.into(),
            name: name.into(),
            available,
        }
    }

    fn make_form(
        cx: &mut TestAppContext,
        companies: Vec<BulkCompany>,
        today: NaiveDate,
    ) -> (gpui_kit::WindowHandle<Host>, Entity<BulkForm>) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(move |window, cx| {
            let form = cx.new(|cx| BulkForm::new(companies, today, window, cx));
            Host(form)
        });
        let entity = window.update(cx, |host, _, _| host.0.clone()).unwrap();
        (window, entity)
    }

    #[gpui_kit::test]
    fn the_dialog_starts_with_every_available_company_both_books_and_this_year(
        cx: &mut TestAppContext,
    ) {
        let today = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let (_window, form) = make_form(
            cx,
            vec![
                company("c1", "Acme", true),
                company("c2", "Beta", true),
                company("c3", "Missing", false),
            ],
            today,
        );
        let selection = form.read_with(cx, |form, _| form.selection())
            .expect("valid by default");
        assert_eq!(selection.company_ids, vec!["c1", "c2"]);
        assert_eq!(selection.sides, InvoiceSide::ALL.to_vec());
        assert_eq!(selection.range, Period::of(PeriodKind::Year, today).range);
    }

    #[gpui_kit::test]
    fn month_quarter_and_custom_range_can_be_selected(cx: &mut TestAppContext) {
        let today = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let (window, form) = make_form(cx, vec![company("c1", "Acme", true)], today);

        window
            .update(cx, |_, window, cx| {
                form.update(cx, |form, cx| {
                    form.set_period_kind(PeriodKind::Month, window, cx);
                    form.period_index = 1;
                });
                let month = form.read(cx).selection().expect("month selected");
                assert_eq!(
                    month.range,
                    Period::of(PeriodKind::Month, today).step(-1).range
                );

                form.update(cx, |form, cx| {
                    form.set_period_kind(PeriodKind::Quarter, window, cx);
                });
                let quarter = form.read(cx).selection().expect("quarter selected");
                assert_eq!(quarter.range, Period::of(PeriodKind::Quarter, today).range);

                form.update(cx, |form, cx| {
                    form.set_period_kind(PeriodKind::Custom, window, cx);
                    form.custom_range = DateRange::new(
                        NaiveDate::from_ymd_opt(2026, 2, 10).unwrap(),
                        NaiveDate::from_ymd_opt(2026, 4, 20).unwrap(),
                    );
                });
                let custom = form.read(cx).selection().expect("custom selected");
                assert_eq!(
                    custom.range,
                    DateRange::new(
                        NaiveDate::from_ymd_opt(2026, 2, 10).unwrap(),
                        NaiveDate::from_ymd_opt(2026, 4, 20).unwrap()
                    )
                );
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn no_selected_side_or_no_available_company_is_not_confirmable(
        cx: &mut TestAppContext,
    ) {
        let today = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let (_window, form) = make_form(cx, vec![company("c1", "Acme", true)], today);
        form.update(cx, |form, cx| {
            form.sides.clear();
            cx.notify();
        });
        assert!(
            form.read_with(cx, |form, _| form.selection()).is_none(),
            "a side is required"
        );

        let (_window, form) = make_form(cx, vec![company("c3", "Missing", false)], today);
        form.update(cx, |form, cx| {
            form.sides = InvoiceSide::ALL.to_vec();
            cx.notify();
        });
        assert!(
            form.read_with(cx, |form, _| form.selection()).is_none(),
            "no available company"
        );
    }
}
