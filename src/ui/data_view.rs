//! The center panel: one table per tab. An invoice tab also gets a period, one
//! side filter and a search box, because a real company has far too many
//! invoices to read unfiltered, and because "is this period even on my machine?"
//! has to be answerable without guessing.

use std::rc::Rc;
use std::time::Duration;

use chrono::Local;
use chrono::Datelike as _;
use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::date_picker::{DatePicker, DatePickerEvent, DatePickerState, DateTime};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::table::{DataTable, TableEvent, TableState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Disableable as _, Icon, IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::application::{
    DetailCoverage, DocumentPage, DocumentQuery, InvoicePage, InvoiceQuery, InvoiceSort, PAGE_SIZE,
    RepositoryError, WorkspaceTab,
};
use crate::domain::{
    CompanyItemKind, DateRange, EXPORT_TAX_PDF, InvoiceSide, KIND_HTML, KIND_PDF, KIND_XML, Period,
    PeriodKind, RangeCoverage, format_vnd,
};

use crate::ui::document_table::DocumentTableDelegate;
use crate::ui::detail_panel::{PdfRequested, RelatedInvoiceRequested};
use crate::ui::invoice_table::{InvoiceTableDelegate, PdfCallback, RelatedCallback, SortCallback};

pub struct PanelClosed(pub WorkspaceTab);
pub struct PanelActivated(pub WorkspaceTab);

/// The tab's period or filter changed: re-run its query.
pub struct FilterChanged(pub WorkspaceTab);

/// The user asked to read the shown range from the tax portal.
pub struct FetchRangeRequested(pub WorkspaceTab);

/// The user asked for the shown range's missing details (line items), without
/// reading the list again.
pub struct DetailPassRequested(pub WorkspaceTab);

/// The user asked for the shown range's missing original PDFs (one bulk pass).
pub struct PdfPassRequested(pub WorkspaceTab);

/// The user asked to scan Gmail for the shown range's missing original PDFs.
pub struct GmailPassRequested(pub WorkspaceTab);

/// The user wants to open an invoice XML from disk and, if it belongs here,
/// import it into this book.
pub struct ImportXmlRequested(pub WorkspaceTab);

/// Which days a tab shows, and the one filter that matters when even a quarter
/// holds thousands of invoices. The side is not a filter: each tab *is* one book.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvoiceFilter {
    /// A month, a quarter, a year, or days the user picked.
    pub period: Period,
    pub search: String,
    /// The column the table is ordered by.
    pub sort: InvoiceSort,
}

impl InvoiceFilter {
    pub fn current() -> Self {
        Self {
            period: Period::current(Local::now().date_naive()),
            search: String::new(),
            sort: InvoiceSort::default(),
        }
    }

    /// The store query this filter describes, for one book.
    ///
    /// The whole period is shown so a row the portal returned and stored inside
    /// this month is never hidden just because its date is past the machine's
    /// today; the repository clips only the coverage check to today, so future
    /// days still do not read as "chưa tải".
    pub fn to_query(&self, company_id: &str, side: InvoiceSide, offset: usize) -> InvoiceQuery {
        InvoiceQuery {
            company_id: company_id.to_string(),
            range: self.period.range,
            sides: vec![side],
            statuses: Vec::new(),
            search: self.search.clone(),
            offset,
            sort: self.sort,
        }
    }

    /// The declaration query this filter describes, for a company's "Chứng từ"
    /// tab. The range is cut at today, exactly like an invoice tab.
    pub fn to_document_query(&self, company_id: &str) -> DocumentQuery {
        let today = Local::now().date_naive();
        DocumentQuery {
            company_id: company_id.to_string(),
            range: DateRange::new(
                self.period.range.from.min(today),
                self.period.range.to.min(today),
            ),
            search: self.search.clone(),
        }
    }
}

/// What the current read is doing, as the header states it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchState {
    Idle,
    Loading {
        /// The range being read, so the button knows whether it is *this* one.
        range: DateRange,
        /// The month being read, and how far the whole read has got.
        label: String,
        done: usize,
        total: usize,
        /// Invoices received so far, moved by the read as its pages arrive.
        invoices: usize,
        /// How many the portal says the range holds; `0` while unknown.
        expected: usize,
    },
    Failed(String),
}

/// What the user has for the range on screen, in the order they meet it. Every
/// piece of chrome reads this one value — the status line, the button's label
/// and the button's action — so they can never tell different stories.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncState {
    /// Never read from the portal.
    Missing,
    /// Some days are on disk, some are not.
    Partial { missing: usize },
    /// The list is complete; some invoices still have no detail.
    Details { loaded: usize, total: usize },
    /// Everything this tab shows is on disk.
    Complete,
}

/// A running read's bar: exact when a total is known, sliding when it is not.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ProgressState {
    Determinate(f32),
    Indeterminate,
}

impl ProgressState {
    fn percent(self) -> Option<f32> {
        match self {
            Self::Determinate(value) => Some(value),
            Self::Indeterminate => None,
        }
    }
}

/// The rule behind [`SyncState`], kept on its own so it can be checked without a
/// window: days first, then details, then done.
pub fn sync_state_for(coverage: &RangeCoverage, details: DetailCoverage) -> SyncState {
    if coverage.is_empty() {
        return SyncState::Missing;
    }
    if !coverage.is_complete() {
        return SyncState::Partial {
            missing: coverage.missing(),
        };
    }
    if !details.complete() {
        return SyncState::Details {
            loaded: details.loaded,
            total: details.total,
        };
    }
    SyncState::Complete
}

/// Quick-pick values for a period kind: recent months/quarters/years, newest
/// first, so the menu can jump straight to e.g. `Năm 2024` without stepping.
/// Months always reach back to January 2024, even after the calendar rolls on.
pub(crate) fn quick_periods(kind: PeriodKind, today: chrono::NaiveDate) -> Vec<Period> {
    let count = match kind {
        PeriodKind::Month => {
            let through_2024 =
                (today.year().max(2024) - 2024) as usize * 12 + today.month() as usize;
            through_2024.max(24)
        }
        PeriodKind::Quarter => 12,
        PeriodKind::Year => 12,
        PeriodKind::Custom => return Vec::new(),
    };
    let mut period = Period::of(kind, today);
    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        values.push(period);
        period = period.step(-1);
    }
    values
}

/// What a panel shows: one loaded table, or why loading failed.
pub enum ViewData {
    Invoices(Entity<TableState<InvoiceTableDelegate>>),
    Documents(Entity<TableState<DocumentTableDelegate>>),
    Failed(RepositoryError),
}

impl ViewData {
    pub fn invoices(
        page: Result<InvoicePage, RepositoryError>,
        side: InvoiceSide,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        match page {
            Ok(page) => Self::Invoices(
                cx.new(|cx| TableState::new(InvoiceTableDelegate::new(page, side), window, cx)),
            ),
            Err(error) => Self::Failed(error),
        }
    }

    pub fn documents(
        page: Result<DocumentPage, RepositoryError>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        match page {
            Ok(page) => Self::Documents(
                cx.new(|cx| TableState::new(DocumentTableDelegate::new(page.rows), window, cx)),
            ),
            Err(error) => Self::Failed(error),
        }
    }
}

/// An individual data view panel that integrates natively into the GPUI Kit Dock system.
///
/// Because this is a genuine dock panel, it participates in dock tab dragging, reordering,
/// splitting, zooming, and closing.
pub struct DataViewPanel {
    pub target: WorkspaceTab,
    focus_handle: FocusHandle,
    pub(crate) data: ViewData,
    filter: InvoiceFilter,
    /// How much of the shown range the store has read.
    coverage: RangeCoverage,
    /// Which page of the filtered rows the table is showing (rows skipped). A
    /// page is `PAGE_SIZE` rows, so a company with a hundred thousand invoices
    /// costs one page at a time — the table scrolls and draws only what fits.
    offset: usize,
    fetch: FetchState,
    /// Details (line items) read so far, and how many the pass intended to read.
    details: (usize, usize),
    /// A detail pass is running for this tab's book.
    detailing: bool,
    /// Original PDFs downloaded so far and how many the running pass intends
    /// to fetch. Zero while no PDF pass is running.
    pdf: (usize, usize),
    /// An original-PDF pass is running for this tab's book.
    pdfing: bool,
    /// How many of the shown range's invoices have their detail on disk, from
    /// the last page the store answered. The rows alone cannot say it: they are
    /// capped and filtered, this is the whole range.
    detail_coverage: DetailCoverage,
    /// Ranges of this company waiting behind the one in flight.
    queued: usize,
    search: Option<Entity<InputState>>,
    /// The calendar opened by "Tùy chọn", drawn where the period label sits.
    custom_range: Option<Entity<DatePickerState>>,
    /// A header click: tells the panel to re-read the rows in the new order.
    on_sort: SortCallback,
    /// A row menu click: asks for this invoice's original PDF.
    on_pdf: PdfCallback,
    /// A row menu click: opens the invoice this one refers to.
    on_related: RelatedCallback,
    _subscriptions: Vec<Subscription>,
}

impl DataViewPanel {
    /// The period the tab is showing, for the title bar's breadcrumb.
    pub fn period_label(&self) -> String {
        self.filter.period.label()
    }

    pub fn new(
        target: WorkspaceTab,
        data: ViewData,
        coverage: RangeCoverage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let is_documents = matches!(target.item_kind, CompanyItemKind::Documents);
        let period = Period::current(Local::now().date_naive());

        let placeholder = if is_documents {
            "Tìm mã hồ sơ, tờ khai, kỳ tính thuế, trạng thái"
        } else {
            "Tìm số HĐ, ký hiệu, MST, tên đối tác"
        };
        let search = Some(cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value("")
        }));
        // Only for "Tùy chọn", but created up front so the calendar keeps its
        // place (and its state) while the user switches periods.
        let custom_range = Some(cx.new(|cx| {
            let mut state = DatePickerState::range(window, cx);
            state.set_date((period.range.from, period.range.to), window, cx);
            state
        }));

        let table = match &data {
            ViewData::Invoices(state) => Some(state.clone()),
            _ => None,
        };
        let document_table = match &data {
            ViewData::Documents(state) => Some(state.clone()),
            _ => None,
        };

        let on_sort: SortCallback = {
            let panel = cx.weak_entity();
            Rc::new(move |sort, cx| {
                panel
                    .update(cx, |panel, cx| {
                        panel.filter.sort = sort;
                        panel.filter_changed(cx);
                    })
                    .ok();
            })
        };

        let on_pdf: PdfCallback = {
            let panel = cx.weak_entity();
            Rc::new(move |invoice, cx| {
                panel
                    .update(cx, |_, cx| cx.emit(PdfRequested(invoice)))
                    .ok();
            })
        };

        let on_related: RelatedCallback = {
            let panel = cx.weak_entity();
            Rc::new(move |invoice, related, cx| {
                panel
                    .update(cx, |_, cx| {
                        cx.emit(RelatedInvoiceRequested { invoice, related })
                    })
                    .ok();
            })
        };

        let mut panel = Self {
            target,
            focus_handle: cx.focus_handle(),
            data,
            filter: InvoiceFilter::current(),
            coverage,
            offset: 0,
            fetch: FetchState::Idle,
            details: (0, 0),
            detailing: false,
            pdf: (0, 0),
            pdfing: false,
            detail_coverage: DetailCoverage::default(),
            queued: 0,
            search: search.clone(),
            custom_range: custom_range.clone(),
            on_sort: on_sort.clone(),
            on_pdf: on_pdf.clone(),
            on_related: on_related.clone(),
            _subscriptions: Vec::new(),
        };

        // The table was built before the panel existed, so the callbacks that
        // turn a header click into a query and a row menu click into a PDF
        // request are attached here.
        if let Some(table) = &table {
            table.update(cx, |state, _| {
                state.delegate_mut().set_on_sort(Some(on_sort.clone()));
                state.delegate_mut().set_on_pdf(Some(on_pdf.clone()));
                state.delegate_mut().set_on_related(Some(on_related.clone()));
            });
        }

        if let Some(input) = search {
            let subscription = cx.subscribe(&input, |panel, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(input) = &panel.search
                {
                    panel.filter.search = input.read(cx).value().to_string();
                    panel.filter_changed(cx);
                }
            });
            panel._subscriptions.push(subscription);
        }
        if let Some(picker) = custom_range {
            let subscription = cx.subscribe(&picker, |panel, _, event: &DatePickerEvent, cx| {
                if let DatePickerEvent::Change(DateTime::Range(Some(from), Some(to))) = event {
                    panel.filter.period = Period {
                        kind: PeriodKind::Custom,
                        range: DateRange::new(from.date(), to.date()),
                    };
                    panel.filter_changed(cx);
                }
            });
            panel._subscriptions.push(subscription);
        }
        // One click is enough to read an invoice: the table selects the row and
        // the detail follows, so walking the list with the arrow keys works too.
        // The original file stays on the row menu.
        if let Some(table) = table {
            let subscription = cx.subscribe(&table, |_panel, table, event: &TableEvent, cx| {
                if let TableEvent::SelectRow(row_ix) = event
                    && let Some(invoice) = table.read(cx).delegate().invoice(*row_ix)
                {
                    cx.emit(DetailRequested(invoice));
                }
            });
            panel._subscriptions.push(subscription);
        }
        if let Some(table) = document_table {
            let subscription = cx.subscribe(&table, |_panel, table, event: &TableEvent, cx| {
                if let TableEvent::SelectRow(row_ix) = event
                    && let Some(document) = table.read(cx).delegate().document(*row_ix)
                {
                    cx.emit(DocumentDetailRequested(document));
                }
            });
            panel._subscriptions.push(subscription);
        }
        panel
    }

    /// Keeps the calendar showing the days the tab shows, so opening "Tùy chọn"
    /// continues from where the user is instead of starting blank.
    fn sync_calendar(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picker) = &self.custom_range {
            let range = self.filter.period.range;
            picker.update(cx, |state, cx| {
                state.set_date((range.from, range.to), window, cx)
            });
        }
    }

    /// How many ranges are waiting behind the running one.
    pub fn set_queued(&mut self, queued: usize, cx: &mut Context<Self>) {
        if self.queued != queued {
            self.queued = queued;
            cx.notify();
        }
    }

    /// The detail pass reported how far it has got, and whether it is still
    /// running — a cancelled pass leaves `done < total` behind, which must not
    /// read as "still working".
    pub fn set_details(
        &mut self,
        done: usize,
        total: usize,
        running: bool,
        cx: &mut Context<Self>,
    ) {
        if self.details != (done, total) || self.detailing != running {
            self.details = (done, total);
            self.detailing = running;
            cx.notify();
        }
    }

    /// The original-PDF pass reported how far it has got, and whether it is
    /// still running.
    pub fn set_pdf(
        &mut self,
        done: usize,
        total: usize,
        running: bool,
        cx: &mut Context<Self>,
    ) {
        if self.pdf != (done, total) || self.pdfing != running {
            self.pdf = (done, total);
            self.pdfing = running;
            cx.notify();
        }
    }

    /// A page counter moved: the row count, and the portal's expected total.
    pub fn set_fetch_invoices(&mut self, invoices: usize, expected: usize, cx: &mut Context<Self>) {
        if let FetchState::Loading {
            invoices: current,
            expected: current_expected,
            ..
        } = &mut self.fetch
            && (*current != invoices || *current_expected != expected)
        {
            *current = invoices;
            *current_expected = expected;
            cx.notify();
        }
    }

    pub fn filter(&self) -> &InvoiceFilter {
        &self.filter
    }

    /// Puts the cursor in this tab's search box, for ⌘F.
    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.search {
            input.read(cx).focus_handle(cx).focus(window, cx);
        }
    }

    /// Applies a new page, which carries both the rows and how much of the range
    /// is on disk.
    pub fn set_page(&mut self, page: Result<InvoicePage, RepositoryError>, cx: &mut Context<Self>) {
        match page {
            Ok(page) => {
                // The list can shrink under the page on screen (a re-read that
                // found fewer rows, a cancelled month): land on the last page that
                // still has something instead of showing an empty one.
                if page.rows.is_empty() && page.offset > 0 && page.total > 0 {
                    self.offset = page.total.saturating_sub(1) / PAGE_SIZE * PAGE_SIZE;
                    cx.emit(FilterChanged(self.target.clone()));
                    cx.notify();
                    return;
                }
                self.coverage = page.coverage.clone();
                self.detail_coverage = page.details;
                if let ViewData::Invoices(state) = &self.data {
                    let side = self.side();
                    let on_sort = self.on_sort.clone();
                    let on_pdf = self.on_pdf.clone();
                    let on_related = self.on_related.clone();
                    let sort = self.filter.sort;
                    state.update(cx, |state, cx| {
                        let mut delegate =
                            InvoiceTableDelegate::with_sort(page, side, sort, Some(on_sort));
                        delegate.set_on_pdf(Some(on_pdf));
                        delegate.set_on_related(Some(on_related));
                        *state.delegate_mut() = delegate;
                        state.refresh(cx);
                    });
                }
            }
            // Keep the rows that are already drawn; the header says what failed.
            Err(error) => self.fetch = FetchState::Failed(error.0),
        }
        cx.notify();
    }

    /// Whether this tab lists invoices (either book) rather than declarations.
    fn is_invoices(&self) -> bool {
        matches!(self.target.item_kind, CompanyItemKind::Invoices(_))
    }

    fn is_documents(&self) -> bool {
        matches!(self.target.item_kind, CompanyItemKind::Documents)
    }

    /// The word the status line and tooltips use for rows in this tab.
    fn unit(&self) -> &'static str {
        if self.is_documents() {
            "tờ khai"
        } else {
            "hóa đơn"
        }
    }

    /// Applies a declaration page (rows, coverage and file progress), keeping
    /// the open table and swapping only its rows and summary.
    pub fn set_document_page(
        &mut self,
        page: Result<DocumentPage, RepositoryError>,
        cx: &mut Context<Self>,
    ) {
        match page {
            Ok(page) => {
                self.coverage = page.coverage;
                self.detail_coverage = page.files;
                let state = match &self.data {
                    ViewData::Documents(state) => Some(state.clone()),
                    _ => None,
                };
                if let Some(state) = state {
                    state.update(cx, |state, cx| {
                        *state.delegate_mut() = DocumentTableDelegate::new(page.rows);
                        state.refresh(cx);
                    });
                }
            }
            Err(error) => self.fetch = FetchState::Failed(error.0),
        }
        cx.notify();
    }

    pub fn set_fetch_state(&mut self, state: FetchState, cx: &mut Context<Self>) {
        self.fetch = state;
        cx.notify();
    }

    pub fn fetch_state(&self) -> &FetchState {
        &self.fetch
    }

    /// How much of the shown range's detail is on disk, as the last page said.
    pub fn detail_coverage(&self) -> DetailCoverage {
        self.detail_coverage
    }

    /// The header line, for tests that assert what the user is told.
    #[cfg(test)]
    pub(crate) fn header_note(&self) -> String {
        self.note()
    }

    /// A filter change the way a click would make it, for tests.
    #[cfg(test)]
    pub(crate) fn set_period(&mut self, period: Period, cx: &mut Context<Self>) {
        self.filter.period = period;
        self.filter_changed(cx);
    }

    /// Shows another period, the way the period control would. Used after an
    /// import lands an invoice outside the month on screen: the row is put in
    /// front of the user instead of being silently stored elsewhere.
    pub fn show_period(&mut self, period: Period, cx: &mut Context<Self>) {
        self.filter.period = period;
        // The calendar is refreshed from the filter when it is next drawn, so
        // this needs no window.
        self.filter_changed(cx);
    }

    /// The rows skipped: which page the tab is on, for the query Root runs.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Any change to what is being listed goes back to the first page: page 5 of
    /// the previous period is not page 5 of this one.
    fn filter_changed(&mut self, cx: &mut Context<Self>) {
        self.offset = 0;
        cx.emit(FilterChanged(self.target.clone()));
        cx.notify();
    }

    /// One page further (`1`) or back (`-1`). `has_more` comes from the page the
    /// store just answered with, so the last page cannot overshoot.
    pub(crate) fn turn_page(&mut self, direction: isize, cx: &mut Context<Self>) {
        let next = if direction < 0 {
            self.offset.saturating_sub(PAGE_SIZE)
        } else {
            self.offset + PAGE_SIZE
        };
        if next != self.offset {
            self.offset = next;
            cx.emit(FilterChanged(self.target.clone()));
            cx.notify();
        }
    }

    fn loading(&self) -> bool {
        matches!(self.fetch, FetchState::Loading { .. })
    }

    /// What the user has for the range on screen, from the two facts the store
    /// answers: how many of its days were read, and how many of its invoices
    /// have a detail on disk.
    pub fn sync_state(&self) -> SyncState {
        sync_state_for(&self.coverage, self.detail_coverage)
    }

    /// One line for the header: what the last read did, or how much of the shown
    /// period is on disk. It is always on screen, because "do I have this
    /// month?" is a question the tab has to answer without being asked.
    fn note(&self) -> String {
        match &self.fetch {
            FetchState::Loading {
                label,
                done,
                total,
                invoices,
                expected,
                ..
            } => {
                let progress = if *total > 1 {
                    format!("{label} ({}/{total})", done + 1)
                } else {
                    label.clone()
                };
                let unit = self.unit();
                if *invoices == 0 {
                    format!("Đang tải {progress}…")
                } else if *expected > 0 {
                    format!("Đang tải {progress} · {invoices}/{expected} {unit}…")
                } else {
                    format!("Đang tải {progress} · {invoices} {unit}…")
                }
            }
            FetchState::Failed(error) => format!("Tải lỗi: {error}"),
            // The list is on disk; the second, slower phase is what is running.
            FetchState::Idle if self.pdfing => match self.pdf {
                (done, total) if total > 0 => format!("Đang tải PDF gốc {done}/{total}…"),
                _ => "Đang tải PDF gốc…".to_string(),
            },
            FetchState::Idle if self.detailing => {
                let noun = if self.is_documents() {
                    "tệp"
                } else {
                    "chi tiết"
                };
                match self.details {
                    (done, total) if total > 0 => format!("Đang tải {noun} {done}/{total}…"),
                    _ => format!("Đang tải {noun}…"),
                }
            }
            FetchState::Idle => {
                let mut note = match self.sync_state() {
                    SyncState::Missing => format!("{} chưa tải", self.filter.period.label()),
                    SyncState::Partial { missing } => format!(
                        "Đã tải {}/{} ngày · còn {missing} ngày",
                        self.coverage.covered, self.coverage.days
                    ),
                    SyncState::Details { .. } => {
                        let noun = if self.is_documents() {
                            "tệp"
                        } else {
                            "chi tiết"
                        };
                        format!(
                            "Đã tải danh sách · còn {} {noun}",
                            self.detail_coverage.missing()
                        )
                    }
                    SyncState::Complete => match self.coverage.last_at {
                        Some(at) => format!("Đã tải đủ lúc {}", at.format("%H:%M %d/%m")),
                        None => "Đã tải đủ".to_string(),
                    },
                };
                if self.queued > 0 {
                    note.push_str(&format!(" · chờ {} khoảng", self.queued));
                }
                note
            }
        }
    }

    /// How far the running work has got, or `None` when nothing runs. The list
    /// read counts invoices against the portal's own total, the detail pass
    /// counts invoices against the ones it set out to read — and until a total
    /// is known the bar slides instead of pretending to be at zero.
    fn running_progress(&self) -> Option<ProgressState> {
        match &self.fetch {
            FetchState::Loading {
                invoices, expected, ..
            } => Some(if *expected == 0 {
                ProgressState::Indeterminate
            } else {
                ProgressState::Determinate(((*invoices as f32 / *expected as f32) * 100.).min(100.))
            }),
            _ if self.pdfing => Some(match self.pdf {
                (_, 0) => ProgressState::Indeterminate,
                (done, total) => ProgressState::Determinate((done as f32 / total as f32) * 100.),
            }),
            _ if self.detailing => Some(match self.details {
                (_, 0) => ProgressState::Indeterminate,
                (done, total) => ProgressState::Determinate((done as f32 / total as f32) * 100.),
            }),
            _ => None,
        }
    }

    /// Two short facts for the bar: how many rows, and what they add up to.
    pub(crate) fn summary(&self, cx: &App) -> (String, String) {
        match &self.data {
            ViewData::Invoices(state) => {
                let delegate = state.read(cx).delegate();
                let total = delegate.total();
                let summary = format!("{} ₫", format_vnd(delegate.total_vnd()));
                (format!("{total} hóa đơn"), summary)
            }
            ViewData::Documents(state) => {
                let delegate = state.read(cx).delegate();
                (
                    format!("{} tờ khai", delegate.count()),
                    format!("{} đã tải tệp", delegate.downloaded_count()),
                )
            }
            ViewData::Failed(_) => ("—".into(), "Không tải được dữ liệu".into()),
        }
    }

    /// `‹ Tháng 11/2026 ▾ ›` — stepping moves a month at a time, and the label
    /// opens the period kinds so four buttons do not have to sit in the bar.
    fn period_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let today = Local::now().date_naive();
        let custom = self.filter.period.kind == PeriodKind::Custom;

        if custom {
            let picker = self.custom_range.clone();
            return h_flex()
                .flex_shrink_0()
                .gap_1()
                .items_center()
                .when_some(picker, |row, picker| {
                    row.child(
                        div()
                            .w(px(250.))
                            .child(DatePicker::new(&picker).number_of_months(2)),
                    )
                })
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
                .tooltip(if units < 0 {
                    "Kỳ trước"
                } else {
                    "Kỳ sau"
                })
                .accessibility_label(if units < 0 {
                    "Kỳ trước"
                } else {
                    "Kỳ sau"
                })
                .disabled(units > 0 && self.filter.period.range.to >= today)
                .on_click(move |_, _, cx| {
                    panel.update(cx, |panel, cx| {
                        panel.filter.period = panel.filter.period.step(units);
                        panel.filter_changed(cx);
                    })
                })
        };

        h_flex()
            .flex_shrink_0()
            .gap_0p5()
            .items_center()
            .child(step("period-prev", -1, cx))
            .child(self.period_menu(cx, IconName::ChevronDown, Some(self.filter.period.label())))
            .child(step("period-next", 1, cx))
            .into_any_element()
    }

    /// The period's label and the kinds behind it.
    fn period_menu(
        &self,
        cx: &mut Context<Self>,
        icon: IconName,
        label: Option<String>,
    ) -> AnyElement {
        let panel = cx.entity();
        let kind = self.filter.period.kind;
        let button = Button::new("period-label")
            .xsmall()
            .with_variant(ButtonVariant::Ghost)
            .tooltip("Chọn kỳ: tháng, quý, năm hoặc những ngày tự chọn")
            .accessibility_label("Chọn kỳ");
        let button = match label {
            Some(label) => button.label(label).dropdown_caret(true),
            None => button.icon(icon),
        };
        let current = self.filter.period;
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
                                            panel.filter.period = picked;
                                            panel.sync_calendar(window, cx);
                                            panel.filter_changed(cx);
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

    /// The one button that talks to the tax portal, labelled by what it will do
    /// to the period already named beside it.
    /// The one action the tab offers, labelled with what it will do: read a
    /// range nobody has read, top up a range with missing days, read the details
    /// that are still missing, or re-read a range that is already complete.
    fn fetch_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let range = self.filter.period.range;
        let period = self.filter.period.label();
        let reading_any_document =
            self.is_documents() && matches!(self.fetch, FetchState::Loading { .. });
        let reading_this = matches!(&self.fetch, FetchState::Loading { range: reading, .. } if *reading == range)
            || reading_any_document;
        let target = self.target.clone();
        let documents = self.is_documents();
        let noun = if documents { "tệp" } else { "chi tiết" };

        let (label, icon, variant, enabled, details, tooltip) = if reading_this {
            (
                "Đang tải…".to_string(),
                IconName::ArrowDown,
                ButtonVariant::Primary,
                false,
                false,
                format!("Đang đọc {period} từ máy chủ thuế"),
            )
        } else if let FetchState::Failed(error) = &self.fetch {
            (
                "Thử lại".to_string(),
                IconName::RefreshCw,
                ButtonVariant::Primary,
                true,
                false,
                format!("Lần đọc trước lỗi: {error}"),
            )
        } else {
            match self.sync_state() {
                SyncState::Missing => (
                    format!("Tải {period}"),
                    IconName::ArrowDown,
                    ButtonVariant::Primary,
                    true,
                    false,
                    if documents {
                        format!("Đọc {period} trên Cổng DVC và Thuế điện tử")
                    } else {
                        format!("Đọc {period} từ máy chủ thuế")
                    },
                ),
                SyncState::Partial { missing } => (
                    format!("Tải nốt {missing} ngày"),
                    IconName::ArrowDown,
                    ButtonVariant::Primary,
                    true,
                    false,
                    format!(
                        "{period}: {} ngày đã có, {missing} ngày chưa. \
                         Đọc lại kỳ sẽ bù những ngày còn thiếu.",
                        self.coverage.covered
                    ),
                ),
                SyncState::Details { loaded, total } if self.detailing => (
                    format!("Đang tải {noun}…"),
                    IconName::FileText,
                    ButtonVariant::Primary,
                    false,
                    true,
                    if documents {
                        format!("Đang đọc tệp tờ khai {loaded}/{total}")
                    } else {
                        format!("Đang đọc chi tiết hóa đơn {loaded}/{total}")
                    },
                ),
                SyncState::Details { loaded, total } => (
                    if documents {
                        "Tải tệp".to_string()
                    } else {
                        "Tải chi tiết".to_string()
                    },
                    IconName::FileText,
                    ButtonVariant::Primary,
                    true,
                    true,
                    if documents {
                        format!(
                            "{} tờ khai của kỳ chưa có tệp trên máy (đã có {loaded}/{total})",
                            self.detail_coverage.missing()
                        )
                    } else {
                        format!(
                            "{} hóa đơn của kỳ chưa có chi tiết trên máy (đã có {loaded}/{total})",
                            self.detail_coverage.missing()
                        )
                    },
                ),
                SyncState::Complete => (
                    "Cập nhật".to_string(),
                    IconName::RefreshCw,
                    ButtonVariant::Ghost,
                    true,
                    false,
                    format!("Đã tải đủ {period} · đọc lại để lấy thay đổi"),
                ),
            }
        };

        Button::new("fetch-range")
            .small()
            .with_variant(variant)
            .icon(icon)
            .label(label)
            .tooltip(tooltip)
            .disabled(!enabled)
            .on_click(cx.listener(move |_, _, _, cx| {
                if details {
                    cx.emit(DetailPassRequested(target.clone()));
                } else {
                    cx.emit(FetchRangeRequested(target.clone()));
                }
            }))
            .into_any_element()
    }

    /// Every export format in one place: Excel, XML, both PDFs (tax and
    /// original), HTML and bulk print, each with its own file-type icon.
    fn export_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let panel = cx.entity();
        let excel_panel = panel.clone();
        let xml_panel = panel.clone();
        let tax_pdf_panel = panel.clone();
        let pdf_panel = panel.clone();
        let html_panel = panel.clone();
        let print_panel = panel.clone();
        Button::new("data-view-export")
            .small()
            .with_variant(ButtonVariant::Ghost)
            .label("Xuất")
            .dropdown_caret(true)
            .tooltip("Xuất danh sách hóa đơn")
            .accessibility_label("Xuất")
            .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                let excel_panel = excel_panel.clone();
                let xml_panel = xml_panel.clone();
                let tax_pdf_panel = tax_pdf_panel.clone();
                let pdf_panel = pdf_panel.clone();
                let html_panel = html_panel.clone();
                let print_panel = print_panel.clone();
                menu.item(
                    PopupMenuItem::new("Xuất Excel…")
                        .icon(IconName::ChartPie)
                        .on_click(move |_, _, cx| {
                            excel_panel.update(cx, |panel, cx| {
                                cx.emit(ExportRequested(panel.target.clone()))
                            })
                        }),
                )
                .item(
                    PopupMenuItem::new("Xuất XML…")
                        .icon(IconName::File)
                        .on_click(move |_, _, cx| {
                            xml_panel.update(cx, |panel, cx| {
                                cx.emit(ExportFilesRequested {
                                    target: panel.target.clone(),
                                    kind: KIND_XML,
                                })
                            })
                        }),
                )
                .item(
                    PopupMenuItem::new("Xuất PDF hoá đơn thuế…")
                        .icon(IconName::FileText)
                        .on_click(move |_, _, cx| {
                            tax_pdf_panel.update(cx, |panel, cx| {
                                cx.emit(ExportFilesRequested {
                                    target: panel.target.clone(),
                                    kind: EXPORT_TAX_PDF,
                                })
                            })
                        }),
                )
                .item(
                    PopupMenuItem::new("Xuất PDF hoá đơn gốc…")
                        .icon(IconName::FileText)
                        .on_click(move |_, _, cx| {
                            pdf_panel.update(cx, |panel, cx| {
                                cx.emit(ExportFilesRequested {
                                    target: panel.target.clone(),
                                    kind: KIND_PDF,
                                })
                            })
                        }),
                )
                .item(
                    PopupMenuItem::new("Xuất HTML…")
                        .icon(IconName::Globe)
                        .on_click(move |_, _, cx| {
                            html_panel.update(cx, |panel, cx| {
                                cx.emit(ExportFilesRequested {
                                    target: panel.target.clone(),
                                    kind: KIND_HTML,
                                })
                            })
                        }),
                )
                .item(
                    PopupMenuItem::new("In hàng loạt…")
                        .icon(IconName::FileText)
                        .on_click(move |_, _, cx| {
                            print_panel.update(cx, |panel, cx| {
                                cx.emit(PrintFilesRequested {
                                    target: panel.target.clone(),
                                })
                            })
                        }),
                )
            })
            .into_any_element()
    }

    /// Whatever is not worth a button: this period's folder and importing an
    /// XML file. File location lives in company settings; the HTTP log is a
    /// dev aid and stays out of the user-facing menu.
    fn more_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let panel = cx.entity();
        let folder_panel = panel.clone();
        let import_panel = panel.clone();
        let pdf_panel = panel.clone();
        let pdfing = self.pdfing;
        let invoices = self.is_invoices();
        Button::new("data-view-more")
            .small()
            .with_variant(ButtonVariant::Ghost)
            .icon(IconName::Ellipsis)
            .tooltip("Thêm")
            .accessibility_label("Thêm")
            .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                let folder_panel = folder_panel.clone();
                let import_panel = import_panel.clone();
                let pdf_panel = pdf_panel.clone();
                let menu = if invoices {
                    let gmail_panel = pdf_panel.clone();
                    menu.item(
                        PopupMenuItem::new(if pdfing {
                            "Đang tải PDF gốc…"
                        } else {
                            "Tải PDF gốc cho kỳ này"
                        })
                        .icon(IconName::ArrowDown)
                        .disabled(pdfing)
                        .on_click(move |_, _, cx| {
                            pdf_panel.update(cx, |panel, cx| {
                                cx.emit(PdfPassRequested(panel.target.clone()))
                            })
                        }),
                    )
                    .item(
                        PopupMenuItem::new("Tải PDF từ Gmail cho kỳ này")
                            .icon(IconName::Globe)
                            .disabled(pdfing)
                            .on_click(move |_, _, cx| {
                                gmail_panel.update(cx, |panel, cx| {
                                    cx.emit(GmailPassRequested(panel.target.clone()))
                                })
                            }),
                    )
                } else {
                    menu
                };
                menu.item(
                    PopupMenuItem::new("Mở thư mục kỳ này").on_click(move |_, _, cx| {
                        folder_panel.update(cx, |panel, _| {
                            let range = panel.filter.period.range;
                            let folder = match panel.target.item_kind {
                                CompanyItemKind::Invoices(side) => {
                                    crate::domain::range_folder(
                                        &panel.target.company_id,
                                        side,
                                        range,
                                    )
                                }
                                CompanyItemKind::Documents => {
                                    crate::domain::document_range_folder(
                                        &panel.target.company_id,
                                        range,
                                    )
                                }
                                CompanyItemKind::Reports => String::new(),
                            };
                            crate::ui::reveal::open_folder(&panel.target.company_id, &folder);
                        })
                    }),
                )
                .item(PopupMenuItem::new("Mở tệp XML…").on_click(move |_, _, cx| {
                    import_panel.update(cx, |panel, cx| {
                        cx.emit(ImportXmlRequested(panel.target.clone()))
                    })
                }))
            })
            .into_any_element()
    }

    /// The page the table is showing, and the two buttons that move it. Only
    /// when there is more than one page: a footer for six rows would be noise.
    ///
    /// The table itself is virtualized, so drawing was never the slow part; a
    /// page keeps the *query* and the memory flat, which is what a hundred
    /// thousand invoices would otherwise cost on every refresh.
    fn pager(
        &self,
        theme: &gpui_kit::component::Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ViewData::Invoices(state) = &self.data else {
            return None;
        };
        let delegate = state.read(cx).delegate();
        let total = delegate.total();
        if total <= PAGE_SIZE {
            return None;
        }
        let offset = self.offset;
        let shown = delegate.count();
        let first = offset + 1;
        let last = offset + shown;
        let page = offset / PAGE_SIZE + 1;
        let pages = total.div_ceil(PAGE_SIZE);

        Some(
            h_flex()
                .w_full()
                .gap_2()
                .px_3()
                .py_1()
                .items_center()
                .border_t_1()
                .border_color(theme.border)
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(
                    Button::new("page-prev")
                        .xsmall()
                        .with_variant(ButtonVariant::Ghost)
                        .icon(IconName::ChevronLeft)
                        .tooltip("Trang trước")
                        .disabled(offset == 0)
                        .on_click(cx.listener(|panel, _, _, cx| panel.turn_page(-1, cx))),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(format!("Trang {page}/{pages}")),
                )
                .child(div().flex_shrink_0().child(format!(
                    "{first}–{last} / {} hóa đơn",
                    format_vnd(total as u64)
                )))
                .child(div().flex_1())
                .child(
                    Button::new("page-next")
                        .xsmall()
                        .with_variant(ButtonVariant::Ghost)
                        .icon(IconName::ChevronRight)
                        .tooltip("Trang sau")
                        .disabled(!delegate.truncated())
                        .on_click(cx.listener(|panel, _, _, cx| panel.turn_page(1, cx))),
                )
                .into_any_element(),
        )
    }

    /// The period status, inline in the top bar before the summary/actions.
    /// Always present on a list tab: it answers "do I have this period?" without
    /// taking a line of its own. While work runs the icon spins; the bar and the
    /// cancel button live in the queue dock.
    fn status_inline(&self, theme: &gpui_kit::component::Theme) -> AnyElement {
        let (icon, color) = match &self.fetch {
            FetchState::Loading { .. } => (IconName::ArrowDown, theme.primary),
            FetchState::Failed(_) => (IconName::TriangleAlert, theme.danger),
            FetchState::Idle if self.pdfing => (IconName::ArrowDown, theme.primary),
            FetchState::Idle if self.detailing => (IconName::FileText, theme.primary),
            FetchState::Idle => match self.sync_state() {
                SyncState::Missing => (IconName::ArrowDown, theme.muted_foreground),
                SyncState::Partial { .. } | SyncState::Details { .. } => {
                    (IconName::TriangleAlert, theme.warning)
                }
                SyncState::Complete => (IconName::Check, theme.success),
            },
        };
        let progress = self.running_progress();
        let working = matches!(self.fetch, FetchState::Loading { .. })
            || self.detailing
            || self.pdfing;
        h_flex()
            .flex_1()
            .min_w_0()
            .gap_1p5()
            .items_center()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(if working {
                Icon::new(IconName::LoaderCircle)
                    .xsmall()
                    .text_color(color)
                    .with_animation(
                        "data-view-working",
                        Animation::new(Duration::from_millis(900)).repeat(),
                        |icon, delta| icon.rotate(percentage(delta)),
                    )
                    .into_any_element()
            } else {
                Icon::new(icon)
                    .xsmall()
                    .text_color(color)
                    .into_any_element()
            })
            .child(div().min_w_0().truncate().child(self.note()))
            .children(progress.and_then(ProgressState::percent).map(|value| {
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.primary)
                    .child(format!("{value:.0}%"))
            }))
            .into_any_element()
    }

    /// Switching the period kind: the period containing the first day shown, so
    /// Tháng → Quý widens to the whole quarter. A custom range keeps the days
    /// already shown.
    fn set_period_kind(&mut self, kind: PeriodKind, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.period = match kind {
            PeriodKind::Custom => Period {
                kind: PeriodKind::Custom,
                range: self.filter.period.range,
            },
            _ => Period::of(kind, self.filter.period.range.from),
        };
        self.sync_calendar(window, cx);
        self.filter_changed(cx);
    }

    /// The book this tab shows; documents have none.
    fn side(&self) -> InvoiceSide {
        self.target
            .item_kind
            .side()
            .unwrap_or(InvoiceSide::Purchase)
    }

    /// What the table says when it has nothing to draw, and what to do about it.
    fn empty_body(&self, theme: &gpui_kit::component::Theme, cx: &mut Context<Self>) -> AnyElement {
        let label = self.filter.period.label();
        let documents = self.is_documents();
        let (title, hint): (String, String) = match &self.fetch {
            FetchState::Loading { .. } => (
                format!("Đang tải {label}"),
                "Dữ liệu sẽ hiện ra khi máy chủ thuế trả lời.".into(),
            ),
            FetchState::Failed(error) => (format!("Không tải được {label}"), error.clone()),
            FetchState::Idle if self.coverage.is_empty() => (
                format!("{label} chưa tải"),
                if documents {
                    "Ứng dụng chỉ hiện tờ khai đã tải về máy. Bấm tải để lấy khoảng này.".into()
                } else {
                    "Ứng dụng chỉ hiện hóa đơn đã tải về máy. Bấm tải để lấy khoảng này.".into()
                },
            ),
            FetchState::Idle => (
                if documents {
                    "Không có tờ khai nào khớp bộ lọc".to_string()
                } else {
                    "Không có hóa đơn nào khớp bộ lọc".to_string()
                },
                if documents {
                    format!(
                        "{label}: {} ngày đã tải, không có tờ khai nào khớp. Thử xóa ô tìm kiếm.",
                        self.coverage.covered
                    )
                } else {
                    format!(
                        "{label}: {} ngày đã tải, không có hóa đơn nào khớp. Thử bỏ lọc bên bán/mua hoặc xóa ô tìm kiếm.",
                        self.coverage.covered
                    )
                },
            ),
        };

        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .p_6()
            .child(
                Icon::new(IconName::FileText)
                    .text_color(theme.muted_foreground)
                    .size(px(28.)),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(title),
            )
            .child(
                div()
                    .text_xs()
                    .text_center()
                    .max_w(px(440.))
                    .text_color(theme.muted_foreground)
                    .child(hint),
            )
            // Reading is the only fix when the range is missing; otherwise the
            // hint above is the fix, so no button.
            .when(!self.loading() && self.coverage.is_empty(), |empty| {
                empty.child(
                    Button::new("empty-fetch")
                        .small()
                        .with_variant(ButtonVariant::Primary)
                        .icon(IconName::ArrowDown)
                        .label("Tải khoảng này")
                        .on_click(cx.listener(|panel, _, _, cx| {
                            cx.emit(FetchRangeRequested(panel.target.clone()))
                        })),
                )
            })
            .into_any_element()
    }
}

impl BasePanel for DataViewPanel {
    fn panel_name(&self) -> &'static str {
        "DataViewPanel"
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

impl Panel for DataViewPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let icon = match self.target.item_kind {
            CompanyItemKind::Invoices(_) => IconName::FileText,
            CompanyItemKind::Documents => IconName::File,
            CompanyItemKind::Reports => IconName::ChartPie,
        };
        let panel = cx.entity();
        let close_panel = panel.clone();
        let full_title = self.target.title();
        let company = self.target.company_name.clone();
        let kind = self.target.item_kind.to_string();
        // The progress rides in the title, so a tab you are not looking at still
        // says it is working, and the title is also what the tab bar draws (a
        // `tab_name` string would replace this element and lose the menu).
        crate::ui::tab_menu::tab_menu(
            h_flex()
                .gap_1p5()
                .items_center()
                .min_w_0()
                .child(Icon::new(icon).small().text_color(theme.primary))
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .child({
                            let tooltip = full_title.clone();
                            div()
                                .id(SharedString::from(format!(
                                    "tab-title-{:?}",
                                    cx.entity_id()
                                )))
                                .min_w_0()
                                .max_w(px(140.))
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .tooltip(move |window, cx| {
                                    Tooltip::new(tooltip.clone()).build(window, cx)
                                })
                                .child(company)
                        })
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .child(format!(" · {kind}")),
                        ),
                )
                .children(
                    self.running_progress()
                        .and_then(ProgressState::percent)
                        .map(|value| {
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!("{value:.0}%"))
                        }),
                ),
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

impl Render for DataViewPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let is_invoices = self.is_invoices();
        let is_list = is_invoices || self.is_documents();
        let (count_label, summary) = self.summary(cx);

        // One row of chrome: the period, the search box, the figures and the two
        // actions. Everything rarer than that lives behind the "⋯" menu, and the
        // panel's own tab already says which company and book this is.
        let header = h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.background)
            .when(is_list, |row| {
                row.child(self.period_control(cx))
                    .child(self.status_inline(&theme))
            })
            .when(!is_list, |row| row.child(div().flex_1()))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1p5()
                    .items_center()
                    .text_xs()
                    .debug_selector(|| "data-view-actions".to_string())
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.muted_foreground)
                            .child(count_label),
                    )
                    .child(
                        div()
                            .text_color(theme.muted_foreground.opacity(0.6))
                            .child("·"),
                    )
                    .child(
                        div()
                            .max_w(px(220.))
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(summary),
                    ),
            )
            .when(is_invoices, |row| row.child(self.export_menu(cx)))
            .when(is_invoices, |row| row.child(self.more_menu(cx)))
            .when(is_list, |row| row.child(self.fetch_button(cx)));

        let body: AnyElement = match &self.data {
            ViewData::Invoices(state) => {
                if state.read(cx).delegate().count() == 0 {
                    // Nothing to draw: say why, and offer the one action that helps.
                    self.empty_body(&theme, cx)
                } else {
                    DataTable::new(state)
                        .stripe(false)
                        .bordered(false)
                        .into_any_element()
                }
            }
            ViewData::Documents(state) => {
                if state.read(cx).delegate().count() == 0 {
                    // Nothing to draw: say why, and offer the one action that helps.
                    self.empty_body(&theme, cx)
                } else {
                    DataTable::new(state)
                        .stripe(false)
                        .bordered(false)
                        .into_any_element()
                }
            }
            ViewData::Failed(error) => v_flex()
                .size_full()
                .p_6()
                .gap_2()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(Icon::new(IconName::TriangleAlert).text_color(theme.danger))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child("Không tải được dữ liệu"),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(error.to_string()),
                )
                .into_any_element(),
        };

        let search_bar = h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .px_3()
            .py_1p5()
            .border_b_1()
            .border_color(theme.border)
            .when_some(self.search.as_ref(), |row, state| {
                row.child(
                    div()
                        .flex_1()
                        .max_w(px(360.))
                        .child(Input::new(state).small().bordered(false).appearance(false)),
                )
            });

        v_flex()
            .size_full()
            .bg(theme.background)
            .child(header)
            .when(is_list, |panel| panel.child(search_bar))
            .child(div().flex_1().min_h_0().size_full().child(body))
            .children(self.pager(&theme, cx))
    }
}

impl Focusable for DataViewPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.data {
            ViewData::Invoices(state) => state.focus_handle(cx),
            ViewData::Documents(state) => state.focus_handle(cx),
            ViewData::Failed(_) => self.focus_handle.clone(),
        }
    }
}

/// A row was picked: the detail view should show this invoice.
pub struct DetailRequested(pub crate::domain::Invoice);

/// A declaration row was picked: open its document detail tab.
pub struct DocumentDetailRequested(pub crate::domain::Document);

/// The user asked for this tab's list as a spreadsheet.
pub struct ExportRequested(pub WorkspaceTab);

/// The user asked for this tab's invoices as files of one kind: the original
/// XML, the seller's PDF, or the HTML rendition.
pub struct ExportFilesRequested {
    pub target: WorkspaceTab,
    pub kind: &'static str,
}

/// The user asked to print this tab's invoices in bulk.
pub struct PrintFilesRequested {
    pub target: WorkspaceTab,
}

impl EventEmitter<PanelEvent> for DataViewPanel {}
impl EventEmitter<DetailRequested> for DataViewPanel {}
impl EventEmitter<DocumentDetailRequested> for DataViewPanel {}
impl EventEmitter<ExportRequested> for DataViewPanel {}
impl EventEmitter<ExportFilesRequested> for DataViewPanel {}
impl EventEmitter<PrintFilesRequested> for DataViewPanel {}
impl EventEmitter<PanelClosed> for DataViewPanel {}
impl EventEmitter<PanelActivated> for DataViewPanel {}
impl EventEmitter<FilterChanged> for DataViewPanel {}
impl EventEmitter<FetchRangeRequested> for DataViewPanel {}
impl EventEmitter<DetailPassRequested> for DataViewPanel {}
impl EventEmitter<PdfPassRequested> for DataViewPanel {}
impl EventEmitter<GmailPassRequested> for DataViewPanel {}
impl EventEmitter<PdfRequested> for DataViewPanel {}
impl EventEmitter<RelatedInvoiceRequested> for DataViewPanel {}
impl EventEmitter<ImportXmlRequested> for DataViewPanel {}
impl EventEmitter<crate::ui::tab_menu::CloseTabRequested> for DataViewPanel {}
impl EventEmitter<crate::ui::tab_menu::CloseOtherTabsRequested> for DataViewPanel {}

#[cfg(test)]
mod tests {
    use super::{InvoiceFilter, SyncState, sync_state_for};
    use crate::application::{DetailCoverage, InvoiceSort};
    use crate::domain::RangeCoverage;
    use crate::domain::{InvoiceSide, Period, PeriodKind};
    use chrono::{Datelike, NaiveDate};

    #[test]
    fn a_new_tab_starts_on_the_current_month_with_no_narrowing() {
        let filter = InvoiceFilter::current();
        assert_eq!(filter.period.kind, PeriodKind::Month);
        assert_eq!(filter.period.range.from.day(), 1);
        assert!(filter.search.is_empty());
    }

    #[test]
    fn quick_period_values_include_recent_years_and_months() {
        use super::quick_periods;
        use crate::domain::{Period, PeriodKind};
        use chrono::NaiveDate;

        let today = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let years = quick_periods(PeriodKind::Year, today);
        assert_eq!(years.len(), 12);
        assert_eq!(years[0], Period::of(PeriodKind::Year, today));
        assert_eq!(years[1].label(), "Năm 2025");

        let months = quick_periods(PeriodKind::Month, today);
        assert_eq!(months[0].label(), "Tháng 12/2026");
        assert_eq!(months[1].label(), "Tháng 11/2026");
        assert!(
            months.iter().any(|month| month.label() == "Tháng 01/2024"),
            "months reach back to January 2024: {:?}",
            months.last().map(|month| month.label())
        );
        assert!(months.iter().any(|month| month.label() == "Tháng 12/2024"));
        let quarters = quick_periods(PeriodKind::Quarter, today);
        assert_eq!(quarters[0].label(), "Quý 4/2026");
        assert_eq!(quarters[1].label(), "Quý 3/2026");
    }

    #[test]
    fn the_filter_becomes_a_range_scoped_query_for_one_book() {
        let query = InvoiceFilter::current().to_query("c1", InvoiceSide::Sold, 0);
        assert_eq!(query.company_id, "c1");
        // The whole period is queried; rows stored past today still belong to it.
        assert_eq!(query.range.to, InvoiceFilter::current().period.range.to);
        assert_eq!(query.sides, vec![InvoiceSide::Sold], "one book only");
        assert!(query.statuses.is_empty(), "every status by default");

        let filter = InvoiceFilter {
            period: Period {
                kind: PeriodKind::Custom,
                range: crate::domain::DateRange::new(
                    NaiveDate::from_ymd_opt(2025, 3, 5).unwrap(),
                    NaiveDate::from_ymd_opt(2025, 3, 7).unwrap(),
                ),
            },
            search: "0109744141".into(),
            sort: InvoiceSort::default(),
        };
        let query = filter.to_query("c2", InvoiceSide::Purchase, 0);
        assert_eq!(query.sides, vec![InvoiceSide::Purchase]);
        assert_eq!(query.search, "0109744141");
        assert_eq!(query.range.days(), 3);
        assert_eq!(filter.period.label(), "05/03 – 07/03/2025");
    }

    #[test]
    fn a_quarter_filter_asks_for_the_whole_quarter() {
        let filter = InvoiceFilter {
            period: Period::of(
                PeriodKind::Quarter,
                NaiveDate::from_ymd_opt(2025, 2, 10).unwrap(),
            ),
            search: String::new(),
            sort: InvoiceSort::default(),
        };
        let query = filter.to_query("c1", InvoiceSide::Purchase, 0);
        assert_eq!(query.range.days(), 90);
        assert_eq!(filter.period.label(), "Quý 1/2025");
    }

    #[test]
    fn switching_the_period_widens_to_the_period_containing_the_first_day() {
        let march = NaiveDate::from_ymd_opt(2025, 3, 17).unwrap();
        let month = Period::of(PeriodKind::Month, march);

        // Tháng → Quý widens to the quarter that contains the day shown.
        let quarter = Period::of(PeriodKind::Quarter, month.range.from);
        assert_eq!(quarter.label(), "Quý 1/2025");
        assert_eq!(
            quarter.range.from,
            NaiveDate::from_ymd_opt(2025, 1, 1).unwrap()
        );

        // Quý → Năm widens again, and never loses the first day.
        let year = Period::of(PeriodKind::Year, quarter.range.from);
        assert_eq!(
            year.range.from,
            NaiveDate::from_ymd_opt(2025, 1, 1).unwrap()
        );
        assert_eq!(
            year.range.to,
            NaiveDate::from_ymd_opt(2025, 12, 31).unwrap()
        );
    }

    fn coverage(covered: usize, days: usize) -> RangeCoverage {
        RangeCoverage {
            covered,
            days,
            last_at: None,
        }
    }

    #[test]
    fn the_tab_says_what_it_has_day_by_day_and_then_detail_by_detail() {
        // Nothing read.
        assert_eq!(
            sync_state_for(&coverage(0, 31), DetailCoverage::default()),
            SyncState::Missing
        );
        // A range read in part, whatever details exist.
        assert_eq!(
            sync_state_for(
                &coverage(12, 31),
                DetailCoverage {
                    loaded: 0,
                    total: 0
                }
            ),
            SyncState::Partial { missing: 19 }
        );
        // The list is complete, the details are not.
        assert_eq!(
            sync_state_for(
                &coverage(31, 31),
                DetailCoverage {
                    loaded: 300,
                    total: 1_200
                }
            ),
            SyncState::Details {
                loaded: 300,
                total: 1_200
            }
        );
        // A range with no invoices is complete: there is nothing left to read.
        assert_eq!(
            sync_state_for(&coverage(31, 31), DetailCoverage::default()),
            SyncState::Complete
        );
        // Every day and every detail.
        assert_eq!(
            sync_state_for(
                &coverage(31, 31),
                DetailCoverage {
                    loaded: 1_200,
                    total: 1_200
                }
            ),
            SyncState::Complete
        );
    }
}
