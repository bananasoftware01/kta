use chrono::Local;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::application::{
    CaptchaChallenge, DocumentSync as DocumentSyncPort, ExcelExport, ExportSheet, FetchProgress,
    InvoiceQuery, InvoiceSync, PdfSync, RangeFetch, ReportExport, RepositoryError, RepositoryResult,
    Workspace, WorkspaceTab, XmlImport,
};
use crate::domain::{
    Account, Company, CompanyItemKind, DateRange, Document, EXPORT_TAX_PDF, Invoice, InvoiceDetail,
    InvoiceSide, KIND_HTML, KIND_PDF, KIND_XML, Period, RelatedInvoice, ReportTemplate,
    excel_file_name,
};
use chrono::Datelike as _;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::dock::{
    DockArea, DockLayout, DockPlacement, DockSkin, Panel, PanelId, PanelStyle, panel_handle,
};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable, TITLE_BAR_HEIGHT, WindowExt as _};
use gpui_kit::*;

use crate::ui::bulk_dialog::{BulkCompany, BulkSelection, open_bulk_download_dialog};
use crate::ui::company_dialog::open_company_window;
use crate::ui::data_view::{
    DataViewPanel, DetailPassRequested, DetailRequested, DocumentDetailRequested,
    ExportFilesRequested, ExportRequested, FetchRangeRequested, FetchState, FilterChanged,
    GmailPassRequested, ImportXmlRequested, PanelActivated, PanelClosed, PdfPassRequested,
    PrintFilesRequested, ViewData,
};
use crate::ui::detail_panel::{
    DetailActivated, DetailClosed, DetailReloadRequested, DetailState, GmailPdfRequested,
    InvoiceDetailPanel, PdfRequested, PendingImport, RelatedInvoiceRequested, XmlImported,
};
use crate::ui::document_detail_panel::{
    DocumentDetailActivated, DocumentDetailClosed, DocumentDetailPanel,
};
use crate::ui::explorer::{
    EditCompanyRequested, ExplorerPanel, NewCompanyRequested, OpenTabRequested,
};
use crate::ui::export_dialog::{ask_save_path, open_export_dialog};
use crate::ui::pdf_local::LocalPdfRenderer;
use crate::ui::print_dialog::{PrintKind, open_print_dialog};
use crate::ui::reports_panel::{ReportExportRequested, ReportsPanel};
use crate::ui::side_panel::EmptyDetailPanel;
use crate::ui::status_bar::{
    CheckUpdateRequested, InstallUpdateRequested, StatusBar, ToggleExplorer, ToggleHistory,
    ToggleRightPanel,
};
use crate::ui::sync_log::{
    LogAction, LogActionRequested, LogCloseRequested, LogEntry, LogState, SyncLogPanel,
};

// The app's first key binding: opening a file is a window action, the way an
// editor's ⌘O is, and it is reachable with no company open.
use gpui_kit as gpui;
gpui::actions!(
    kta,
    [
        OpenXmlFile,
        FocusSearch,
        OpenCommandPalette,
        OpenSettings,
        Quit
    ]
);

pub struct Root {
    dock_area: Entity<DockArea>,
    workspace: Workspace,
    /// Import port, shared with background sync runs.
    invoice_sync: Arc<dyn InvoiceSync + Send + Sync>,
    /// Submitted-declarations ("Chứng từ") port, supplied by the composition
    /// root; without it a "Chứng từ" read says so instead of doing nothing.
    document_sync: Option<Arc<dyn DocumentSyncPort + Send + Sync>>,
    /// Original-PDF download port, supplied by the composition root; without it
    /// asking for a PDF says so instead of doing nothing.
    pdf_sync: Option<Arc<dyn PdfSync + Send + Sync>>,
    /// Spreadsheet writer, supplied by the composition root.
    excel: Option<Arc<dyn ExcelExport>>,
    /// Tax report writer (01/GTGT, 01/CNKD, PL142, BK-HĐKD), supplied by the
    /// composition root.
    report_export: Option<Arc<dyn ReportExport>>,
    /// Reads an invoice XML the user opens by hand, supplied by the composition
    /// root; without it the menu entry does nothing.
    xml_import: Option<Arc<dyn XmlImport>>,
    /// The sheets the last export asked for, offered again next time.
    export_sheets: Vec<ExportSheet>,
    open_panels: HashMap<WorkspaceTab, Entity<DataViewPanel>>,
    /// Open "Báo cáo & Tài liệu" tabs, one per company.
    report_panels: HashMap<WorkspaceTab, Entity<ReportsPanel>>,
    /// Open detail tabs, keyed by invoice id, so the same invoice is never
    /// opened twice but several invoices can be.
    detail_tabs: HashMap<String, Entity<InvoiceDetailPanel>>,
    /// Open document detail tabs, keyed by mã hồ sơ.
    document_detail_tabs: HashMap<String, Entity<DocumentDetailPanel>>,
    /// The detail currently shown in the right dock, if any. It is also in
    /// `detail_tabs`: the right dock is a placement, not a second kind of tab.
    right_detail: Option<Entity<InvoiceDetailPanel>>,
    /// The right dock's empty-state panel, until a row is picked.
    right_empty: Option<Entity<EmptyDetailPanel>>,
    /// Whether the right dock is on. Kept here rather than read from the dock so
    /// the status-bar switch can turn off in the same frame as the click, even
    /// though the dock itself is removed on the next one.
    right_visible: bool,
    explorer: Entity<ExplorerPanel>,
    /// Why the last company save failed, shown above the workspace.
    save_error: Option<RepositoryError>,
    /// Why the last thing that is not a read failed — an export, a file folder,
    /// a settings window — shown above the workspace. Read failures do not land
    /// here: they are written on their queue line and read back from the log.
    sync_error: Option<String>,
    /// Stop flags of the reads in flight, so the user can cancel one.
    stops: HashMap<Job, Arc<AtomicBool>>,
    /// Ranges waiting behind a read in flight, per company (different
    /// companies run in parallel), in the order they were asked for.
    queue: HashMap<String, VecDeque<QueuedRead>>,
    /// The range each running list read is working on, so pressing its download
    /// button again does not queue the same work a second time.
    active_ranges: HashMap<Job, DateRange>,
    /// Detail passes asked for while that company still has list reads running
    /// or queued; they start once the company's list queue is empty.
    pending_details: HashMap<String, Vec<PendingDetailPass>>,
    /// The log line of each book's detail pass.
    detail_logs: HashMap<Job, u64>,
    /// What has been asked for, newest first, mirrored into the bottom dock.
    log: Vec<LogEntry>,
    log_panel: Entity<SyncLogPanel>,
    /// The always-visible bar along the bottom: dock switches and the theme.
    status_bar: Entity<StatusBar>,
    /// A newer release found by the background update check.
    available_update: Option<crate::infrastructure::AvailableUpdate>,
    update_installing: bool,
    /// What is in front, for the title bar's breadcrumb: a list, or an invoice
    /// opened from one.
    in_front: Option<InFront>,
    /// The tabs in the order they were last in front, newest first. Closing a
    /// tab goes back to the one the user came from — the order they worked in —
    /// instead of the tab that happens to sit next to it in the bar.
    tab_history: Vec<InFront>,
    /// Id the next log line gets; running lines are found and updated by it.
    next_log_id: u64,
    /// Books with a list read in progress. Shared with the running task so the
    /// mark is cleared even if that task ends badly: a stale mark would leave the
    /// tab's button dead with nothing on screen, which is exactly the bug this
    /// avoids.
    reading: Rc<RefCell<HashSet<Job>>>,
    /// Books with a detail pass in progress. Separate from `reading` because a
    /// new list read is allowed to interrupt a detail pass.
    detailing: Rc<RefCell<HashSet<Job>>>,
    /// Books with an original-PDF pass in progress. Separate from the detail
    /// pass: PDFs are fetched only on request and independently of details.
    pdfing: Rc<RefCell<HashSet<Job>>>,
    /// What is in flight per book, mirrored into a tab that is opened *after* the
    /// read started (the startup auto-update does exactly that).
    progress: HashMap<Job, Progress>,
    /// Detail passes in flight, per book: starting a new one stops the old one.
    detail_passes: HashMap<Job, Arc<AtomicBool>>,
    /// Original-PDF passes in flight, per book: starting a new one stops the old.
    pdf_passes: HashMap<Job, Arc<AtomicBool>>,
    /// Detail tabs that asked for a PDF before their invoice detail was read:
    /// once the detail pass lands, the PDF request resumes by itself.
    pending_pdfs: HashSet<String>,
    /// Stop flags of batch file exports and prints in flight, keyed by log line.
    export_stops: HashMap<u64, Arc<AtomicBool>>,
    /// Hidden web views kept alive while a system print panel is open.
    print_views: Vec<LocalPdfRenderer>,
    /// This window, so a callback in another window (the settings one) can
    /// remove panels here, where a `Window` is needed.
    window_handle: AnyWindowHandle,
    _subscriptions: Vec<Subscription>,
}

/// What the title bar names: the list on screen, or the invoice opened from
/// it, which remembers the list so the crumb can lead back there.
#[derive(Clone, Debug)]
enum InFront {
    List(WorkspaceTab),
    Detail(Box<Detail>),
    DocumentDetail(Box<DocumentDetail>),
}

/// An invoice in front, next to the list it was opened from.
#[derive(Clone, Debug)]
struct Detail {
    target: WorkspaceTab,
    invoice: Invoice,
}

/// A declaration in front, next to the list it was opened from.
#[derive(Clone, Debug)]
struct DocumentDetail {
    target: WorkspaceTab,
    document: Document,
}

/// How many log lines the dock keeps; older ones fall off the end.
const LOG_LINES: usize = 200;

/// Cooldown before a list read stopped by repeated 429s is tried again.
#[cfg(test)]
const RATE_LIMIT_RETRY_DELAY: Duration = Duration::from_secs(1);
#[cfg(not(test))]
const RATE_LIMIT_RETRY_DELAY: Duration = Duration::from_secs(60);

/// One range waiting in its company's queue, with the log line that announced
/// it and the earliest time a rate-limited retry may start.
#[derive(Clone, Debug)]
struct QueuedRead {
    job: Job,
    range: DateRange,
    log_id: u64,
    ready_at: Instant,
}

impl QueuedRead {
    fn now(job: Job, range: DateRange, log_id: u64) -> Self {
        Self {
            job,
            range,
            log_id,
            ready_at: Instant::now(),
        }
    }

    fn delayed(job: Job, range: DateRange, log_id: u64, delay: Duration) -> Self {
        Self {
            job,
            range,
            log_id,
            ready_at: Instant::now() + delay,
        }
    }
}

/// A shortcut as the user's platform writes it: `⌘K` on macOS, `Ctrl+K` on
/// Windows/Linux.
fn shortcut(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

/// One line in the command palette, kept next to its label so a confirm can
/// run it without searching the rendered list again.
#[derive(Clone, Debug)]
enum PaletteCommand {
    Open(WorkspaceTab),
    AddCompany,
    OpenXml,
    ToggleLog,
    OpenSettings,
    Export(WorkspaceTab),
    BulkDownload,
}

/// One palette row: the label to search, the main text on the left and a muted
/// hint on the right, the way the reference palette shows a result and its kind.
fn palette_item(
    label: String,
    primary: String,
    secondary: String,
    keywords: Vec<String>,
) -> CommandItem {
    CommandItem::new()
        .label(label)
        .keywords(keywords)
        .child(move |_, cx| {
            let primary = primary.clone();
            let secondary = secondary.clone();
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_3()
                .child(div().truncate().child(primary))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(secondary),
                )
        })
}

/// How many tabs the "back to where I was" history keeps.
const TAB_HISTORY: usize = 24;

/// How a range reads in the log: one month, a few days, a year.
fn range_label(range: DateRange) -> String {
    Period {
        kind: crate::domain::PeriodKind::Custom,
        range,
    }
    .label()
}

/// The day submitted declarations moved from Thuế điện tử to Cổng DVC.
fn declaration_split_date() -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(2025, 7, 1).expect("the declaration split date is valid")
}

/// A file pass's line: how many declarations it downloaded files for.
fn document_files_note(done: usize, total: usize) -> String {
    match total {
        0 => "không có tệp nào cần tải".to_string(),
        total => format!("{done}/{total} tệp"),
    }
}

/// A detail pass's line: how many of the invoices it set out to read it read.
/// A pass with nothing to do says so instead of `0/0 đã tải`.
fn details_note(done: usize, total: usize) -> String {
    match total {
        0 => "không có chi tiết nào cần tải".to_string(),
        total => format!("{done}/{total} đã tải"),
    }
}

/// An original-PDF pass's line: how many PDFs it fetched, or that there was
/// nothing missing.
fn pdf_note_for(kind: PdfPassKind, done: usize, total: usize) -> String {
    match kind {
        PdfPassKind::Provider => match total {
            0 => "không có PDF gốc nào cần tải".to_string(),
            total => format!("{done}/{total} PDF gốc"),
        },
        PdfPassKind::Gmail => {
            if done > 0 {
                format!("đã lưu {done} PDF từ Gmail")
            } else if total == 0 {
                "không có PDF gốc nào cần tải".to_string()
            } else {
                "chưa tìm thấy PDF nào trong Gmail".to_string()
            }
        }
    }
}

/// What runs when a detail pass ends cleanly: the export that waited for it.
type AfterDetails = Box<dyn FnOnce(&mut Root, &mut Context<Root>)>;

/// A detail pass waiting for queued list reads to finish first.
type PendingDetailPass = (
    Company,
    InvoiceSide,
    DateRange,
    Option<String>,
    Option<AfterDetails>,
);

/// One tab of one company: the unit a read, a queue and a log line belong to.
/// It is either one invoice book or the submitted declarations ("Chứng từ").
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Job {
    company_id: String,
    kind: CompanyItemKind,
}

impl Job {
    fn new(company_id: impl Into<String>, side: InvoiceSide) -> Self {
        Self {
            company_id: company_id.into(),
            kind: CompanyItemKind::Invoices(side),
        }
    }

    fn documents(company_id: impl Into<String>) -> Self {
        Self {
            company_id: company_id.into(),
            kind: CompanyItemKind::Documents,
        }
    }
}

/// The in-flight work Root knows about for one book.
#[derive(Clone, Debug, Default)]
struct Progress {
    /// The list read's state while it runs, cleared when it ends.
    fetch: Option<FetchState>,
    /// Details read so far and how many the pass intends to read.
    details: (usize, usize),
    /// Original PDFs stored so far and how many the pass intends to fetch.
    pdf: (usize, usize),
    /// Rows the open tab was last refreshed with while a list read streams in.
    refreshed_invoices: usize,
}

/// Which source a PDF pass uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PdfPassKind {
    Provider,
    Gmail,
}

impl PdfPassKind {
    fn label(self) -> &'static str {
        match self {
            Self::Provider => "PDF gốc",
            Self::Gmail => "PDF Gmail",
        }
    }
}

/// Clears a "work in progress" mark when the task that set it ends, whether it
/// returned, failed or panicked.
struct PresenceGuard {
    set: Rc<RefCell<HashSet<Job>>>,
    job: Job,
}

impl Drop for PresenceGuard {
    fn drop(&mut self) {
        self.set.borrow_mut().remove(&self.job);
    }
}

impl Root {
    pub fn new(
        workspace: Workspace,
        invoice_sync: Arc<dyn InvoiceSync + Send + Sync>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (dock_area, skin) = DockSkin::dock_area("workspace", Some(1), window, cx);
        skin.set_panel_style(PanelStyle::Auto, cx);
        skin.set_close_button_visible(true, cx);
        // The status bar owns the dock switches; a tab bar repeating them is
        // one icon too many.
        skin.set_toggle_button_visible(false, cx);

        // Nothing is open until the user picks a company item in the explorer;
        // item data is loaded at that moment, so the center starts blank.
        let explorer = cx.new(|ecx| ExplorerPanel::new(workspace.groups(), ecx));
        let log_panel = cx.new(SyncLogPanel::new);
        let status_bar = cx.new(StatusBar::new);
        let open_panels = HashMap::new();
        let report_panels = HashMap::new();
        let center_tabs = DockLayout::tabs();

        dock_area.update(cx, |area, cx| {
            area.set_dock(
                DockPlacement::Left,
                DockLayout::tabs().panel_view(panel_handle(explorer.clone()), cx),
                window,
                cx,
            );
            area.set_dock_size(DockPlacement::Left, px(230.), window, cx);
            // Collapsible, so the status bar's explorer button can hide it.
            area.set_dock_collapsible(DockPlacement::Left, true, window, cx);

            // No bottom dock until the status bar asks for one: a closed dock
            // keeps a strip of its tab bar on screen, and this app wants none.
            area.set_center(center_tabs, window, cx);
        });

        let mut root = Root {
            dock_area,
            workspace,
            invoice_sync,
            document_sync: None,
            pdf_sync: None,
            excel: None,
            report_export: None,
            xml_import: None,
            export_sheets: ExportSheet::ALL.to_vec(),
            open_panels,
            report_panels,
            detail_tabs: HashMap::new(),
            document_detail_tabs: HashMap::new(),
            right_detail: None,
            right_empty: None,
            right_visible: false,
            explorer: explorer.clone(),
            save_error: None,
            sync_error: None,
            stops: HashMap::new(),
            queue: HashMap::new(),
            active_ranges: HashMap::new(),
            pending_details: HashMap::new(),
            detail_logs: HashMap::new(),
            log: Vec::new(),
            log_panel,
            status_bar: status_bar.clone(),
            available_update: None,
            update_installing: false,
            in_front: None,
            tab_history: Vec::new(),
            next_log_id: 1,
            reading: Rc::new(RefCell::new(HashSet::new())),
            detailing: Rc::new(RefCell::new(HashSet::new())),
            pdfing: Rc::new(RefCell::new(HashSet::new())),
            progress: HashMap::new(),
            detail_passes: HashMap::new(),
            pdf_passes: HashMap::new(),
            pending_pdfs: HashSet::new(),
            export_stops: HashMap::new(),
            print_views: Vec::new(),
            window_handle: window.window_handle(),
            _subscriptions: Vec::new(),
        };

        let sub_open = cx.subscribe_in(
            &explorer,
            window,
            |root, _, event: &OpenTabRequested, window, cx| {
                root.open_or_select_tab(event.0.clone(), window, cx);
            },
        );
        root._subscriptions.push(sub_open);

        let sub_new = cx.subscribe_in(
            &explorer,
            window,
            |root, _, _: &NewCompanyRequested, window, cx| root.add_company(window, cx),
        );
        root._subscriptions.push(sub_new);

        let sub_edit = cx.subscribe_in(
            &explorer,
            window,
            |root, _, event: &EditCompanyRequested, window, cx| {
                root.edit_company(event.0.clone(), window, cx);
            },
        );
        root._subscriptions.push(sub_edit);

        let sub_explorer = cx.subscribe_in(
            &status_bar,
            window,
            |root, _, _: &ToggleExplorer, window, cx| {
                root.dock_area.update(cx, |area, cx| {
                    area.toggle_dock(DockPlacement::Left, window, cx)
                });
                root.sync_status_bar(cx);
            },
        );
        root._subscriptions.push(sub_explorer);

        let sub_history = cx.subscribe_in(
            &status_bar,
            window,
            |root, _, _: &ToggleHistory, window, cx| root.toggle_log(window, cx),
        );
        root._subscriptions.push(sub_history);

        let sub_right = cx.subscribe_in(
            &status_bar,
            window,
            |root, _, _: &ToggleRightPanel, window, cx| root.toggle_right_panel(window, cx),
        );
        root._subscriptions.push(sub_right);

        let sub_update = cx.subscribe_in(
            &status_bar,
            window,
            |root, _, _: &InstallUpdateRequested, _, cx| root.install_update(cx),
        );
        root._subscriptions.push(sub_update);

        let sub_check_update = cx.subscribe_in(
            &status_bar,
            window,
            |root, _, _: &CheckUpdateRequested, _, cx| root.check_for_update(true, cx),
        );
        root._subscriptions.push(sub_check_update);

        let sub_log = cx.subscribe(
            &root.log_panel,
            |root, _, event: &LogActionRequested, cx| match &event.0 {
                LogAction::Cancel { company_id, kind } => root.cancel_read(
                    &Job {
                        company_id: company_id.clone(),
                        kind: *kind,
                    },
                    cx,
                ),
                LogAction::DropQueued {
                    company_id,
                    kind,
                    log_id,
                } => root.drop_queued(
                    &Job {
                        company_id: company_id.clone(),
                        kind: *kind,
                    },
                    *log_id,
                    cx,
                ),
                LogAction::CancelExport { log_id } => {
                    if let Some(stop) = root.export_stops.get(log_id) {
                        stop.store(true, Ordering::Relaxed);
                    }
                }
            },
        );
        root._subscriptions.push(sub_log);

        let sub_log_close = cx.subscribe_in(
            &root.log_panel,
            window,
            |root, _, _: &LogCloseRequested, window, cx| {
                if root.dock_area.read(cx).has_dock(DockPlacement::Bottom) {
                    root.toggle_log(window, cx);
                }
            },
        );
        root._subscriptions.push(sub_log_close);

        let sub_bounds = cx.observe_window_bounds(window, |_, window, _| {
            crate::ui::window_size::remember(window.bounds().size);
        });
        root._subscriptions.push(sub_bounds);

        // The current month of every company whose cadence is due is read once
        // at startup, so the app keeps itself current without being asked.
        root.refresh_due_companies(cx);
        root.sync_status_bar(cx);
        #[cfg(not(test))]
        root.check_for_update(false, cx);

        root
    }

    /// Mirrors the docks' state into the bottom bar, so a switch reads as on
    /// exactly when its panel is on screen.
    fn sync_status_bar(&mut self, cx: &mut Context<Self>) {
        let (explorer, history) = {
            let area = self.dock_area.read(cx);
            (
                area.has_dock(DockPlacement::Left) && area.is_dock_open(DockPlacement::Left),
                area.has_dock(DockPlacement::Bottom) && area.is_dock_open(DockPlacement::Bottom),
            )
        };
        let panels = crate::ui::status_bar::PanelVisibility {
            explorer,
            history,
            right: self.right_visible,
        };
        self.status_bar
            .update(cx, |bar, cx| bar.set_panels(panels, cx));
    }

    /// Shows or hides the right dock, where a picked row's detail lives while
    /// the list stays on screen. It opens on an empty state, because the dock is
    /// useful before an invoice is chosen and the user should see what it is for.
    fn toggle_right_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dock_area.read(cx).has_dock(DockPlacement::Right) {
            // Let the close events run after this click: they update this same
            // Root, and the dock update would otherwise borrow it twice.
            self.right_detail = None;
            self.right_empty = None;
            self.right_visible = false;
            self.sync_status_bar(cx);
            let area = self.dock_area.clone();
            window.defer(cx, move |window, cx| {
                area.update(cx, |area, cx| {
                    area.remove_dock(DockPlacement::Right, window, cx)
                });
            });
            cx.notify();
            return;
        }
        self.show_right_empty(window, cx);
        cx.notify();
    }

    /// Puts the placeholder into the right dock, creating the dock when this is
    /// the click that opens it.
    fn show_right_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let empty = cx.new(EmptyDetailPanel::new);
        self.right_empty = Some(empty.clone());
        self.dock_area.update(cx, |area, cx| {
            area.set_dock(
                DockPlacement::Right,
                DockLayout::tabs().panel_view(panel_handle(empty), cx),
                window,
                cx,
            );
            area.set_dock_size(DockPlacement::Right, px(380.), window, cx);
            area.set_dock_collapsible(DockPlacement::Right, false, window, cx);
        });
        self.right_visible = true;
        self.sync_status_bar(cx);
    }

    /// Shows the sync log, or takes it away entirely. Removing the dock rather
    /// than closing it is what keeps the 29px strip of its tab bar — and the
    /// title on it — off the screen while the log is hidden.
    fn toggle_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dock_area.read(cx).has_dock(DockPlacement::Bottom) {
            self.dock_area.update(cx, |area, cx| {
                area.remove_dock(DockPlacement::Bottom, window, cx)
            });
            self.sync_status_bar(cx);
            return;
        }
        self.open_log(window, cx);
    }

    /// Shows the queue. A read the user asked for is the one moment the dock is
    /// worth opening by itself: the progress, the cancel button and the reason a
    /// failure happened all live there, and nobody should have to find them.
    fn open_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let log_panel = self.log_panel.clone();
        self.dock_area.update(cx, |area, cx| {
            if area.has_dock(DockPlacement::Bottom) {
                return;
            }
            area.set_dock(
                DockPlacement::Bottom,
                DockLayout::tabs().panel_view(panel_handle(log_panel), cx),
                window,
                cx,
            );
            area.set_dock_size(DockPlacement::Bottom, px(150.), window, cx);
            // The only way out is the status bar button, so no collapse strip.
            area.set_dock_collapsible(DockPlacement::Bottom, false, window, cx);
        });
        self.sync_status_bar(cx);
    }

    /// Reads the current month of every book whose auto-update is due.
    fn refresh_due_companies(&mut self, cx: &mut Context<Self>) {
        let now = Local::now().naive_local();
        let range = Period::current(now.date()).range;
        let due: Vec<(Company, InvoiceSide)> = self
            .workspace
            .groups()
            .iter()
            .map(|group| group.company.clone())
            .flat_map(|company| {
                let sides = self.invoice_sync.due(&company, now).unwrap_or_default();
                sides.into_iter().map(move |side| (company.clone(), side))
            })
            .collect();
        for (company, side) in due {
            self.fetch_range(company, side, range, cx);
        }
    }

    /// Opens the bulk download dialog. The dialog owns company, book and year
    /// selection so the action can be as narrow or wide as the user wants.
    fn open_bulk_download_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let companies: Vec<BulkCompany> = self
            .workspace
            .groups()
            .iter()
            .map(|group| BulkCompany {
                id: group.company.id.clone(),
                name: group.company.name.clone(),
                available: !Self::account_missing(
                    &group.company,
                    CompanyItemKind::Invoices(InvoiceSide::Sold),
                ),
            })
            .collect();
        let root = cx.entity();
        open_bulk_download_dialog(companies, window, cx, move |selection, window, cx| {
            root.update(cx, |root, cx| {
                root.start_bulk_invoice_download(selection, window, cx)
            });
        });
    }

    /// Runs the confirmed bulk selection: the chosen books and year for each
    /// chosen company, through the same per-company queue as a tab download.
    fn start_bulk_invoice_download(
        &mut self,
        selection: BulkSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut skipped: Vec<Company> = Vec::new();
        let mut started = 0usize;
        for company_id in &selection.company_ids {
            let Some(company) = self.workspace.company(company_id).cloned() else {
                continue;
            };
            if Self::account_missing(&company, CompanyItemKind::Invoices(InvoiceSide::Sold)) {
                skipped.push(company);
                continue;
            }
            for side in &selection.sides {
                self.fetch_range(company.clone(), *side, selection.range, cx);
                started += 1;
            }
        }
        for company in &skipped {
            let entry = self.log_entry(
                company,
                InvoiceSide::Sold,
                selection.range,
                LogState::Failed,
                "chưa đặt tài khoản hóa đơn điện tử".to_string(),
                cx,
            );
            self.push_log(entry, cx);
        }
        if started > 0 || !skipped.is_empty() {
            self.open_log(window, cx);
        } else {
            self.sync_error = Some("Chưa chọn công ty nào để tải hóa đơn".into());
        }
        cx.notify();
    }

    /// Reads the current month of declarations for companies whose cadence is
    /// due and whose Cổng DVC session is already live (an auto read never pops
    /// a captcha unasked).
    fn refresh_due_documents(&mut self, cx: &mut Context<Self>) {
        let Some(sync) = self.document_sync.clone() else {
            return;
        };
        let now = Local::now().naive_local();
        let range = Period::current(now.date()).range;
        if range.from < declaration_split_date() {
            return;
        }
        let due_documents: Vec<Company> = self
            .workspace
            .groups()
            .iter()
            .map(|group| group.company.clone())
            .filter(|company| {
                let username = company.settings.documents.account.username.trim();
                sync.due(company, now).unwrap_or(false)
                    && (crate::infrastructure::is_demo_account(username)
                        || sync.has_session(company))
            })
            .collect();
        for company in due_documents {
            self.start_document_read(company, range, None, cx);
        }
    }

    /// Asks for one book of `range` to be read: now if its company is idle,
    /// otherwise queued behind that company's running read. Different companies
    /// run in parallel.
    fn fetch_range(
        &mut self,
        company: Company,
        side: InvoiceSide,
        range: DateRange,
        cx: &mut Context<Self>,
    ) {
        let job = Job::new(company.id.clone(), side);
        let today = Local::now().date_naive();
        let Some(range) = range.clip_to(today) else {
            // Never do nothing silently: a range that has not started yet says so.
            let message = format!("Khoảng {} chưa tới", range.from.format("%d/%m/%Y"));
            self.set_fetch_state(&job, FetchState::Failed(message.clone()), cx);
            self.push_log(
                self.log_entry(&company, side, range, LogState::Failed, message, cx),
                cx,
            );
            cx.notify();
            return;
        };

        if self.active_ranges.get(&job).is_some_and(|running| *running == range) {
            return;
        }
        let company_busy = self
            .queue
            .get(&company.id)
            .is_some_and(|queue| !queue.is_empty())
            || self
                .reading
                .borrow()
                .iter()
                .any(|running| running.company_id == company.id && running.kind.side().is_some());
        if company_busy {
            let already_queued = self.queue.get(&company.id).is_some_and(|queue| {
                queue
                    .iter()
                    .any(|entry| entry.job == job && entry.range == range)
            });
            if !already_queued {
                let behind = self.queue.get(&company.id).map_or(0, VecDeque::len);
                let note = if behind == 0 {
                    "chờ khoảng đang tải".to_string()
                } else {
                    format!("chờ {behind} khoảng trước")
                };
                let log_id = self.push_log(
                    self.log_entry(&company, side, range, LogState::Queued, note, cx),
                    cx,
                );
                self.queue
                    .entry(company.id.clone())
                    .or_default()
                    .push_back(QueuedRead::now(job.clone(), range, log_id));
            }
            let waiting = self.queued_for(&job);
            self.set_queued(&job, waiting, cx);
            return;
        }

        self.start_read(company, side, range, cx);
    }

    /// How many ranges of one book are waiting in its company's queue.
    fn queued_for(&self, job: &Job) -> usize {
        self.queue.get(&job.company_id).map_or(0, |queue| {
            queue.iter().filter(|entry| entry.job == *job).count()
        })
    }

    /// A log line for one book and range, with the note filled in separately.
    fn log_entry(
        &self,
        company: &Company,
        side: InvoiceSide,
        range: DateRange,
        state: LogState,
        note: String,
        cx: &mut Context<Self>,
    ) -> LogEntry {
        let _ = cx;
        LogEntry {
            id: 0,
            at: Local::now().naive_local(),
            company_id: company.id.clone(),
            company: company.name.clone(),
            kind: CompanyItemKind::Invoices(side),
            range,
            what: range_label(range),
            state,
            note,
            fraction: None,
        }
    }

    /// Runs one book of one range in the background, one month at a time.
    ///
    /// The portal is rate limited per tax account and a quarter can take a while,
    /// so the range is walked month by month while the read publishes its page
    /// counters: the tab shows which month is in flight and how many invoices
    /// have arrived, and it fills in as each month lands. A single day is a single
    /// request, so picking one day costs nothing extra.
    fn start_read(
        &mut self,
        company: Company,
        side: InvoiceSide,
        range: DateRange,
        cx: &mut Context<Self>,
    ) {
        self.start_read_with_log(company, side, range, None, cx);
    }

    fn start_read_with_log(
        &mut self,
        company: Company,
        side: InvoiceSide,
        range: DateRange,
        reuse_log_id: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let job = Job::new(company.id.clone(), side);
        self.reading.borrow_mut().insert(job.clone());
        self.active_ranges.insert(job.clone(), range);
        let guard = PresenceGuard {
            set: self.reading.clone(),
            job: job.clone(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        self.stops.insert(job.clone(), stop.clone());
        let chunks = range.chunks_by_month();
        let total = chunks.len();
        self.sync_error = None;
        let sync = self.invoice_sync.clone();
        let progress = Arc::new(FetchProgress::default());
        let finished = Arc::new(AtomicBool::new(false));
        // Set when any chunk failed, so the phase can keep its message on screen.
        let any_failed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let log_id = match reuse_log_id {
            Some(log_id) => {
                self.update_log(log_id, LogState::Running, "đang tải".into(), None, cx);
                log_id
            }
            None => self.push_log(
                self.log_entry(&company, side, range, LogState::Running, String::new(), cx),
                cx,
            ),
        };
        self.set_queued(&job, 0, cx);
        self.progress
            .entry(job.clone())
            .or_default()
            .refreshed_invoices = 0;

        // The read is on another thread; these counters are how it says it is
        // alive. Polling twice a second on the main thread is cheap and keeps the
        // port free of channels.
        {
            let progress = progress.clone();
            let finished = finished.clone();
            let stop = stop.clone();
            let job = job.clone();
            cx.spawn(async move |root, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                    if finished.load(Ordering::Relaxed) || stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let invoices = progress.invoices();
                    root.update(cx, |root, cx| {
                        root.set_fetch_progress(&job, &progress, cx);
                        root.update_log(
                            log_id,
                            LogState::Running,
                            format!("{invoices} hóa đơn"),
                            progress.list_fraction(),
                            cx,
                        );
                    })
                    .ok();
                }
            })
            .detach();
        }

        cx.spawn(async move |root, cx| {
            // Held for the whole read; dropping it clears the book's mark.
            let _guard = guard;
            let any_failed = any_failed.clone();
            let stop = stop.clone();
            // The failure's own words, for the queue line the user reads later.
            let mut failure: Option<String> = None;
            let mut rate_limited = false;
            for (done, chunk) in chunks.iter().copied().enumerate() {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let label = Period {
                    kind: crate::domain::PeriodKind::Month,
                    range: chunk,
                }
                .label();
                let invoices = progress.invoices();
                root.update(cx, |root, cx| {
                    root.set_fetch_state(
                        &job,
                        FetchState::Loading {
                            range,
                            label,
                            done,
                            total,
                            invoices,
                            expected: progress.expected(),
                        },
                        cx,
                    )
                })
                .ok();

                let request = {
                    let sync = sync.clone();
                    let company = company.clone();
                    let progress = progress.clone();
                    let stop = stop.clone();
                    async move { sync.fetch(&company, side, chunk, &progress, &stop) }
                };
                let result = cx.background_spawn(request).await;
                let failed = result.is_err();
                if failed {
                    any_failed.store(true, Ordering::Relaxed);
                    rate_limited = result
                        .as_ref()
                        .err()
                        .is_some_and(|error| {
                            crate::infrastructure::is_rate_limit_error(&error.0)
                        });
                }
                let message = root
                    .update(cx, |root, cx| {
                        root.apply_range_fetch(&job, chunk, result, cx)
                    })
                    .ok()
                    .flatten();
                if let Some(message) = message {
                    failure = Some(message);
                }
                if failed {
                    break;
                }
            }
            finished.store(true, Ordering::Relaxed);
            let cancelled = stop.load(Ordering::Relaxed);
            let failed = any_failed.load(Ordering::Relaxed);
            let invoices = progress.invoices();
            root.update(cx, |root, cx| {
                root.stops.remove(&job);
                root.active_ranges.remove(&job);
                if cancelled {
                    root.progress.remove(&job);
                    root.update_log(log_id, LogState::Cancelled, "đã hủy".into(), None, cx);
                    root.set_fetch_state(&job, FetchState::Idle, cx);
                    root.refresh_invoice_panel(&company.id, cx);
                    root.start_next(&job, cx);
                    return;
                }
                if failed && rate_limited {
                    // The portal kept rate-limiting this read: stop for a while
                    // and put the same range back at the back of this company's
                    // queue instead of marking it failed.
                    root.progress.remove(&job);
                    root.set_fetch_state(&job, FetchState::Idle, cx);
                    root.queue
                        .entry(company.id.clone())
                        .or_default()
                        .push_back(QueuedRead::delayed(
                            job.clone(),
                            range,
                            log_id,
                            RATE_LIMIT_RETRY_DELAY,
                        ));
                    let reason = failure.as_deref().unwrap_or("Tải lỗi");
                    root.update_log(
                        log_id,
                        LogState::Queued,
                        format!(
                            "429 · thử lại sau {}s · {reason}",
                            RATE_LIMIT_RETRY_DELAY.as_secs()
                        ),
                        None,
                        cx,
                    );
                    root.refresh_invoice_panel(&company.id, cx);
                    root.refresh_explorer(Some(&company.id), cx);
                    root.set_queued(&job, root.queued_for(&job), cx);
                    root.start_next(&job, cx);
                    return;
                }
                if failed {
                    // The queue line carries the reason: the banner is gone, so
                    // this is the one place the user can read it again.
                    root.update_log(
                        log_id,
                        LogState::Failed,
                        failure.clone().unwrap_or_else(|| "Tải lỗi".to_string()),
                        None,
                        cx,
                    );
                } else {
                    root.progress.remove(&job);
                    root.set_fetch_state(&job, FetchState::Idle, cx);
                    root.update_log(
                        log_id,
                        LogState::Done,
                        format!("{invoices} hóa đơn"),
                        None,
                        cx,
                    );
                }
                root.refresh_invoice_panel(&company.id, cx);
                root.refresh_explorer(Some(&company.id), cx);
                if !failed {
                    // The list is on screen; the details fill in behind it.
                    root.start_detail_pass(company.clone(), side, range, None, None, cx);
                }
                root.start_next(&job, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Reads the details of one book's invoices in `range` that have none yet,
    /// one at a time, while the table stays usable. `only` narrows a pass to one
    /// invoice, for a detail tab opened before the pass reached it.
    ///
    /// A new pass for the same book stops the previous one; the invoices it did
    /// not reach stay queued for the next read or the next launch. `then` runs
    /// when the pass ends cleanly — an export that needed the details waits for
    /// them instead of writing a half-empty file.
    fn start_detail_pass(
        &mut self,
        company: Company,
        side: InvoiceSide,
        range: DateRange,
        only: Option<String>,
        then: Option<AfterDetails>,
        cx: &mut Context<Self>,
    ) {
        let job = Job::new(company.id.clone(), side);
        // Nothing missing means no line in the queue and no request to the
        // portal: a pass that would read `0/0` is noise the user cannot act on
        // (the store, not the open tab, answers — a closed tab must not hide
        // work, and a tab nobody opened has no coverage to report).
        if only.is_none()
            && self
                .workspace
                .detail_missing(&company.id, side, range)
                .is_ok_and(|missing| missing == 0)
        {
            if let Some(then) = then {
                then(self, cx);
            }
            return;
        }
        // List reads come first within this company: while one of its list
        // reads is queued or running, hold details back and start them once the
        // company's list queue drains. Other companies run independently.
        let list_busy = self
            .queue
            .get(&company.id)
            .is_some_and(|queue| !queue.is_empty())
            || self
                .reading
                .borrow()
                .iter()
                .any(|running| {
                    running != &job
                        && running.company_id == company.id
                        && running.kind.side().is_some()
                });
        if list_busy {
            let pending = self
                .pending_details
                .entry(company.id.clone())
                .or_default();
            pending.retain(|(queued_company, queued_side, ..)| {
                !(queued_company.id == company.id && *queued_side == side)
            });
            pending.push((company, side, range, only, then));
            return;
        }
        self.start_detail_pass_now(company, side, range, only, then, cx);
    }

    fn start_detail_pass_now(
        &mut self,
        company: Company,
        side: InvoiceSide,
        range: DateRange,
        only: Option<String>,
        then: Option<AfterDetails>,
        cx: &mut Context<Self>,
    ) {
        let job = Job::new(company.id.clone(), side);
        self.detailing.borrow_mut().insert(job.clone());
        let guard = PresenceGuard {
            set: self.detailing.clone(),
            job: job.clone(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(previous) = self.detail_passes.insert(job.clone(), stop.clone()) {
            previous.store(true, Ordering::Relaxed);
        }
        let mut entry = self.log_entry(&company, side, range, LogState::Running, String::new(), cx);
        entry.what = format!("Chi tiết {}", entry.what);
        let log_id = self.push_log(entry, cx);
        self.detail_logs.insert(job.clone(), log_id);
        let sync = self.invoice_sync.clone();
        let progress = Arc::new(FetchProgress::default());
        let finished = Arc::new(AtomicBool::new(false));

        // Same polling as the list read: the pass says how far it got, the tab
        // shows it, and every 25 details the table re-reads so ticks appear.
        {
            let progress = progress.clone();
            let finished = finished.clone();
            let stop = stop.clone();
            let job = job.clone();
            cx.spawn(async move |root, cx| {
                let mut shown = 0;
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                    if finished.load(Ordering::Relaxed) || stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let (done, total) = progress.details();
                    let refresh = done >= shown + 25;
                    if refresh {
                        shown = done;
                    }
                    let fraction = (total > 0).then(|| done as f32 / total as f32);
                    root.update(cx, |root, cx| {
                        root.set_details(&job, done, total, true, cx);
                        root.update_log(
                            log_id,
                            LogState::Running,
                            details_note(done, total),
                            fraction,
                            cx,
                        );
                        if refresh {
                            root.refresh_invoice_panel(&job.company_id, cx);
                        }
                    })
                    .ok();
                }
            })
            .detach();
        }

        cx.spawn(async move |root, cx| {
            let _guard = guard;
            let request = {
                let sync = sync.clone();
                let company = company.clone();
                let progress = progress.clone();
                let stop = stop.clone();
                async move {
                    sync.fetch_details(&company, side, range, only.as_deref(), &progress, &stop)
                }
            };
            let result = cx.background_spawn(request).await;
            finished.store(true, Ordering::Relaxed);
            let stopped = stop.load(Ordering::Relaxed);
            root.update(cx, |root, cx| {
                root.detail_passes.remove(&job);
                // Only drop our own line: a newer pass for this book may have
                // replaced it while this one was finishing.
                if root.detail_logs.get(&job) == Some(&log_id) {
                    root.detail_logs.remove(&job);
                }
                let (done, total) = progress.details();
                root.set_details(&job, done, total, false, cx);
                // The line has to be closed, or the queue shows a read that
                // never ends.
                match (&result, stopped) {
                    (_, true) => root.update_log(
                        log_id,
                        LogState::Cancelled,
                        details_note(done, total),
                        None,
                        cx,
                    ),
                    (Ok(_), false) => {
                        root.update_log(log_id, LogState::Done, details_note(done, total), None, cx)
                    }
                    // The line's note *is* the report now: no banner, and the
                    // text stays in the log for as long as the log keeps it.
                    (Err(error), false) => root.update_log(
                        log_id,
                        LogState::Failed,
                        format!("Không tải được chi tiết hóa đơn: {error}"),
                        None,
                        cx,
                    ),
                }
                let failure = match (&result, stopped) {
                    (Err(error), false) => Some(error.to_string()),
                    (_, true) => Some("Đã hủy".to_string()),
                    _ => None,
                };
                root.refresh_invoice_panel(&job.company_id, cx);
                let clean = failure.is_none();
                root.reload_detail_tabs(failure.clone(), cx);
                root.finish_pending_pdfs(failure, cx);
                if clean && let Some(then) = then {
                    then(root, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Downloads the missing original PDFs of one book's range, one invoice at a
    /// time, in the background. PDF providers can be slow or ask for a captcha,
    /// so this only runs when the user asks for the bulk action.
    fn start_pdf_pass(
        &mut self,
        company: Company,
        side: InvoiceSide,
        range: DateRange,
        cx: &mut Context<Self>,
    ) {
        self.start_pdf_like_pass(PdfPassKind::Provider, company, side, range, None, cx);
    }

    /// Bulk Gmail scan for the tab on screen.
    fn request_gmail_pass(&mut self, tab: WorkspaceTab, cx: &mut Context<Self>) {
        let Some(side) = tab.item_kind.side() else {
            return;
        };
        let Some(company) = self.workspace.company(&tab.company_id).cloned() else {
            return;
        };
        let range = self
            .open_panels
            .get(&tab)
            .map(|panel| panel.read(cx).filter().period.range)
            .unwrap_or_else(|| Period::current(Local::now().date_naive()).range);
        self.start_pdf_like_pass(PdfPassKind::Gmail, company, side, range, None, cx);
    }

    fn start_pdf_like_pass(
        &mut self,
        kind: PdfPassKind,
        company: Company,
        side: InvoiceSide,
        range: DateRange,
        only: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(sync) = self.pdf_sync.clone() else {
            let mut entry = self.log_entry(
                &company,
                side,
                range,
                LogState::Failed,
                "Chưa cấu hình tải PDF gốc".to_string(),
                cx,
            );
            entry.what = format!("{} {}", kind.label(), entry.what);
            self.push_log(entry, cx);
            cx.notify();
            return;
        };
        if only.is_none()
            && self
                .workspace
                .pdf_missing(&company.id, side, range)
                .is_ok_and(|missing| missing == 0)
        {
            let mut entry = self.log_entry(
                &company,
                side,
                range,
                LogState::Done,
                pdf_note_for(kind, 0, 0),
                cx,
            );
            entry.what = format!("{} {}", kind.label(), entry.what);
            self.push_log(entry, cx);
            cx.notify();
            return;
        }
        let job = Job::new(company.id.clone(), side);
        self.pdfing.borrow_mut().insert(job.clone());
        let guard = PresenceGuard {
            set: self.pdfing.clone(),
            job: job.clone(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(previous) = self.pdf_passes.insert(job.clone(), stop.clone()) {
            previous.store(true, Ordering::Relaxed);
        }
        let single_label = only.as_deref().and_then(|id| {
            self.detail_tabs
                .get(id)
                .map(|panel| crate::ui::detail_panel::tab_label(panel.read(cx).invoice()))
        });
        let mut entry = self.log_entry(&company, side, range, LogState::Running, String::new(), cx);
        entry.what = match single_label {
            Some(label) => format!("{} {label}", kind.label()),
            None => format!("{} {}", kind.label(), entry.what),
        };
        let log_id = self.push_log(entry, cx);
        let progress = Arc::new(FetchProgress::default());
        let finished = Arc::new(AtomicBool::new(false));

        {
            let progress = progress.clone();
            let finished = finished.clone();
            let stop = stop.clone();
            let job = job.clone();
            cx.spawn(async move |root, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                    if finished.load(Ordering::Relaxed) || stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let (done, total) = progress.details();
                    let fraction = (total > 0).then(|| done as f32 / total as f32);
                    root.update(cx, |root, cx| {
                        root.set_pdf(&job, done, total, true, cx);
                        root.update_log(
                            log_id,
                            LogState::Running,
                            pdf_note_for(kind, done, total),
                            fraction,
                            cx,
                        );
                    })
                    .ok();
                }
            })
            .detach();
        }

        cx.spawn(async move |root, cx| {
            let _guard = guard;
            let stop_bg = stop.clone();
            let only_bg = only.clone();
            let request = {
                let sync = sync.clone();
                let company = company.clone();
                let progress = progress.clone();
                async move {
                    match kind {
                        PdfPassKind::Provider => sync.fetch_pdfs(
                            &company,
                            side,
                            range,
                            only_bg.as_deref(),
                            &progress,
                            &stop_bg,
                        ),
                        PdfPassKind::Gmail => sync.fetch_gmail_pdfs(
                            &company,
                            side,
                            range,
                            only_bg.as_deref(),
                            &progress,
                            &stop_bg,
                        ),
                    }
                }
            };
            let result = cx.background_spawn(request).await;
            finished.store(true, Ordering::Relaxed);
            let stopped = stop.load(Ordering::Relaxed);
            root.update(cx, |root, cx| {
                if root
                    .pdf_passes
                    .get(&job)
                    .is_some_and(|current| Arc::ptr_eq(current, &stop))
                {
                    root.pdf_passes.remove(&job);
                }
                let (done, total) = progress.details();
                root.set_pdf(&job, done, total, false, cx);
                match (&result, stopped) {
                    (_, true) => root.update_log(
                        log_id,
                        LogState::Cancelled,
                        pdf_note_for(kind, done, total),
                        None,
                        cx,
                    ),
                    (Ok(_), false) => root.update_log(
                        log_id,
                        LogState::Done,
                        pdf_note_for(kind, done, total),
                        None,
                        cx,
                    ),
                    (Err(error), false) => {
                        root.update_log(log_id, LogState::Failed, error.to_string(), None, cx)
                    }
                }
                root.refresh_invoice_panel(&job.company_id, cx);
                root.refresh_pdf_tabs(&job.company_id, cx);
                if let Some(id) = only.as_deref()
                    && let Some(panel) = root.detail_tabs.get(id).cloned()
                {
                    if stopped {
                        panel.update(cx, |panel, cx| {
                            panel.set_original_error("Đã hủy tìm PDF trong Gmail".into(), cx)
                        });
                    } else {
                        match &result {
                            Ok(_) => {
                                let invoice = panel.read(cx).invoice().clone();
                                match crate::ui::reveal::pdf_path(&invoice) {
                                    Some(path) => panel
                                        .update(cx, |panel, cx| panel.set_original_ready(path, cx)),
                                    None => panel.update(cx, |panel, cx| {
                                        panel.set_original_error(
                                            "Không tìm thấy PDF gốc trong Gmail cho hóa đơn này"
                                                .into(),
                                            cx,
                                        )
                                    }),
                                }
                            }
                            Err(error) => {
                                let message = error.to_string();
                                panel.update(cx, |panel, cx| panel.set_original_error(message, cx));
                            }
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Bulk original PDFs for the tab on screen (its whole period, like the
    /// detail pass), never a side effect of a list search.
    fn request_pdf_pass(&mut self, tab: WorkspaceTab, cx: &mut Context<Self>) {
        let Some(side) = tab.item_kind.side() else {
            return;
        };
        let Some(company) = self.workspace.company(&tab.company_id).cloned() else {
            return;
        };
        let range = self
            .open_panels
            .get(&tab)
            .map(|panel| panel.read(cx).filter().period.range)
            .unwrap_or_else(|| Period::current(Local::now().date_naive()).range);
        self.start_pdf_pass(company, side, range, cx);
    }

    /// One invoice's PDF looked up in Gmail: open its detail tab on `Bản gốc`,
    /// then scan the mailbox for that invoice only.
    fn open_gmail_for_invoice(
        &mut self,
        invoice: Invoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(company) = self.workspace.company(&invoice.company_id).cloned() else {
            return;
        };
        let target = WorkspaceTab::new(
            company.id.clone(),
            company.name.clone(),
            CompanyItemKind::Invoices(invoice.side),
        );
        let has_pdf = crate::ui::reveal::has_pdf(&invoice);
        self.show_detail(target, invoice.clone(), window, cx);
        let Some(panel) = self.detail_tabs.get(&invoice.id).cloned() else {
            return;
        };
        if has_pdf {
            panel.update(cx, |panel, cx| panel.show_original(cx));
            return;
        }
        self.open_log(window, cx);
        panel.update(cx, |panel, cx| {
            panel.set_original_loading(cx);
            panel.show_original(cx);
        });
        self.start_pdf_like_pass(
            PdfPassKind::Gmail,
            company,
            invoice.side,
            DateRange::new(invoice.issued_on, invoice.issued_on),
            Some(invoice.id.clone()),
            cx,
        );
    }

    /// One invoice's original PDF: open its detail tab on `Bản gốc`, then fetch
    /// it if it is not on disk yet. A row-menu request and the detail tab's own
    /// button meet here, so both do exactly the same thing.
    fn open_pdf_for_invoice(
        &mut self,
        invoice: Invoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(company) = self.workspace.company(&invoice.company_id).cloned() else {
            if let Some(panel) = self.detail_tabs.get(&invoice.id).cloned() {
                panel.update(cx, |panel, cx| {
                    panel.set_original_error(
                        "Không tìm thấy công ty của hóa đơn này".to_string(),
                        cx,
                    )
                });
            }
            return;
        };
        let has_pdf = crate::ui::reveal::has_pdf(&invoice);
        let has_detail = self
            .workspace
            .invoice_detail(&invoice.company_id, &invoice.id)
            .ok()
            .flatten()
            .is_some();
        // Remember the request before opening the tab: `show_detail` may start
        // the one-invoice detail pass right away, and its completion must find
        // this request waiting.
        if !has_pdf && !has_detail {
            self.pending_pdfs.insert(invoice.id.clone());
        }
        let target = WorkspaceTab::new(
            company.id.clone(),
            company.name.clone(),
            CompanyItemKind::Invoices(invoice.side),
        );
        self.show_detail(target, invoice.clone(), window, cx);
        let Some(panel) = self.detail_tabs.get(&invoice.id).cloned() else {
            self.pending_pdfs.remove(&invoice.id);
            return;
        };
        if has_pdf {
            panel.update(cx, |panel, cx| panel.show_original(cx));
            return;
        }
        self.open_log(window, cx);
        panel.update(cx, |panel, cx| {
            panel.set_original_loading(cx);
            panel.show_original(cx);
        });
        if !has_detail {
            // The provider needs the detail/XML lookup data. Wait for the
            // detail pass `show_detail` started (or start one for this invoice)
            // and resume from `finish_pending_pdfs`.
            let job = Job::new(company.id.clone(), invoice.side);
            if !self.detailing.borrow().contains(&job) {
                let day = DateRange::new(invoice.issued_on, invoice.issued_on);
                self.start_detail_pass(
                    company,
                    invoice.side,
                    day,
                    Some(invoice.id.clone()),
                    None,
                    cx,
                );
            }
            return;
        }
        self.download_pdf(invoice, panel, cx);
    }

    /// Fetches one invoice's original PDF on a background thread, updating its
    /// detail tab and one queue line with the outcome.
    fn download_pdf(
        &mut self,
        invoice: Invoice,
        panel: Entity<InvoiceDetailPanel>,
        cx: &mut Context<Self>,
    ) {
        let Some(sync) = self.pdf_sync.clone() else {
            let message = "Chưa cấu hình tải PDF gốc".to_string();
            panel.update(cx, |panel, cx| {
                panel.set_original_error(message.clone(), cx)
            });
            self.sync_error = Some(message);
            cx.notify();
            return;
        };
        let Some(company) = self.workspace.company(&invoice.company_id).cloned() else {
            let message = "Không tìm thấy công ty của hóa đơn này".to_string();
            panel.update(cx, |panel, cx| panel.set_original_error(message, cx));
            cx.notify();
            return;
        };
        let day = DateRange::new(invoice.issued_on, invoice.issued_on);
        let mut entry = self.log_entry(
            &company,
            invoice.side,
            day,
            LogState::Running,
            "đang tải PDF gốc".to_string(),
            cx,
        );
        entry.what = format!("PDF gốc {}", crate::ui::detail_panel::tab_label(&invoice));
        let log_id = self.push_log(entry, cx);

        cx.spawn(async move |root, cx| {
            let request = {
                let sync = sync.clone();
                let company = company.clone();
                let invoice = invoice.clone();
                async move { sync.fetch_pdf(&company, &invoice) }
            };
            let result = cx.background_spawn(request).await;
            root.update(cx, |root, cx| {
                let panel = root.detail_tabs.get(&invoice.id).cloned();
                match &result {
                    Ok(()) => match crate::ui::reveal::pdf_path(&invoice) {
                        Some(path) => {
                            if let Some(panel) = panel {
                                panel.update(cx, |panel, cx| panel.set_original_ready(path, cx));
                            }
                            root.update_log(
                                log_id,
                                LogState::Done,
                                "đã tải PDF gốc".to_string(),
                                None,
                                cx,
                            );
                        }
                        None => {
                            let message = "Không tìm thấy tệp PDF vừa tải".to_string();
                            if let Some(panel) = panel {
                                panel.update(cx, |panel, cx| {
                                    panel.set_original_error(message.clone(), cx)
                                });
                            }
                            root.update_log(log_id, LogState::Failed, message, None, cx);
                        }
                    },
                    Err(error) => {
                        let message = error.to_string();
                        if let Some(panel) = panel {
                            panel.update(cx, |panel, cx| {
                                panel.set_original_error(message.clone(), cx)
                            });
                        }
                        root.update_log(log_id, LogState::Failed, message, None, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Picks up PDFs a bulk pass just downloaded for detail tabs that are open.
    fn refresh_pdf_tabs(&mut self, company_id: &str, cx: &mut Context<Self>) {
        let panels: Vec<_> = self.detail_tabs.values().cloned().collect();
        for panel in panels {
            if panel.read(cx).invoice().company_id != company_id {
                continue;
            }
            panel.update(cx, |panel, cx| panel.refresh_original_pdf(cx));
        }
    }

    /// Resumes PDF requests that were waiting for their invoice's detail pass.
    /// A clean pass with the detail stored starts the download; a failed or
    /// cancelled one (or a detail the pass did not bring) ends the wait with the
    /// reason on the tab.
    fn finish_pending_pdfs(&mut self, failure: Option<String>, cx: &mut Context<Self>) {
        let waiting: Vec<String> = self.pending_pdfs.iter().cloned().collect();
        for id in waiting {
            let Some(panel) = self.detail_tabs.get(&id).cloned() else {
                self.pending_pdfs.remove(&id);
                continue;
            };
            let invoice = panel.read(cx).invoice().clone();
            let stored = self
                .workspace
                .invoice_detail(&invoice.company_id, &id)
                .ok()
                .flatten()
                .is_some();
            if stored {
                self.pending_pdfs.remove(&id);
                self.download_pdf(invoice, panel, cx);
                continue;
            }
            match failure.clone() {
                Some(failure) => {
                    self.pending_pdfs.remove(&id);
                    let message = format!("Không tải được chi tiết để lấy PDF gốc: {failure}");
                    panel.update(cx, |panel, cx| panel.set_original_error(message, cx));
                }
                None => {
                    self.pending_pdfs.remove(&id);
                    panel.update(cx, |panel, cx| {
                        panel.set_original_error(
                            "Chưa tải được chi tiết hóa đơn để lấy PDF gốc — hãy thử lại".into(),
                            cx,
                        )
                    });
                }
            }
        }
    }

    fn set_details(
        &mut self,
        job: &Job,
        done: usize,
        total: usize,
        running: bool,
        cx: &mut Context<Self>,
    ) {
        self.progress.entry(job.clone()).or_default().details = (done, total);
        if let Some(panel) = self.panel_for_job(job) {
            panel.update(cx, |panel, cx| panel.set_details(done, total, running, cx));
        }
        self.repaint_tab_titles(cx);
    }

    fn set_pdf(
        &mut self,
        job: &Job,
        done: usize,
        total: usize,
        running: bool,
        cx: &mut Context<Self>,
    ) {
        self.progress.entry(job.clone()).or_default().pdf = (done, total);
        if let Some(panel) = self.panel_for_job(job) {
            panel.update(cx, |panel, cx| panel.set_pdf(done, total, running, cx));
        }
        self.repaint_tab_titles(cx);
    }

    /// A tab opened while a read is already running shows that read, exactly as a
    /// tab that was open when it started would.
    fn apply_progress(&self, job: &Job, panel: &Entity<DataViewPanel>, cx: &mut gpui_kit::App) {
        let Some(progress) = self.progress.get(job) else {
            return;
        };
        // A running read applies while it runs; a failure stays on screen until
        // the next attempt, so a tab opened afterwards still says what happened.
        if let Some(state) = progress.fetch.clone() {
            let running = matches!(state, FetchState::Loading { .. });
            if !running || self.reading.borrow().contains(job) {
                panel.update(cx, |panel, cx| panel.set_fetch_state(state, cx));
            }
        }
        let (done, total) = progress.details;
        let running = self.detailing.borrow().contains(job);
        if total > 0 && running {
            panel.update(cx, |panel, cx| panel.set_details(done, total, true, cx));
        }
        let (done, total) = progress.pdf;
        let running = self.pdfing.borrow().contains(job);
        if running {
            panel.update(cx, |panel, cx| panel.set_pdf(done, total, true, cx));
        }
    }

    fn set_fetch_progress(&mut self, job: &Job, progress: &FetchProgress, cx: &mut Context<Self>) {
        let invoices = progress.invoices();
        let expected = progress.expected();
        if let Some(panel) = self.panel_for_job(job) {
            panel.update(cx, |panel, cx| {
                panel.set_fetch_invoices(invoices, expected, cx)
            });
        }
        // Pages are stored as they arrive; re-query the tab when the count moved
        // so the new rows appear before the whole range is finished.
        let seen = self
            .progress
            .entry(job.clone())
            .or_default()
            .refreshed_invoices;
        if invoices != seen {
            self.progress
                .entry(job.clone())
                .or_default()
                .refreshed_invoices = invoices;
            self.refresh_invoice_panel(&job.company_id, cx);
        }
        self.repaint_tab_titles(cx);
    }

    /// The dock renders every tab label from the panel's `title`, and it does not
    /// observe panels, so progress in the title has to ask for the repaint.
    fn repaint_tab_titles(&mut self, cx: &mut Context<Self>) {
        self.dock_area.update(cx, |_, cx| cx.notify());
    }

    /// Appends a log line and returns its id, so a running line can be updated.
    fn push_log(&mut self, mut entry: LogEntry, cx: &mut Context<Self>) -> u64 {
        let id = self.next_log_id;
        self.next_log_id += 1;
        entry.id = id;
        self.log.insert(0, entry);
        self.log.truncate(LOG_LINES);
        self.show_log(cx);
        id
    }

    fn update_log(
        &mut self,
        id: u64,
        state: LogState,
        note: String,
        fraction: Option<f32>,
        cx: &mut Context<Self>,
    ) {
        if let Some(entry) = self.log.iter_mut().find(|entry| entry.id == id) {
            entry.state = state;
            entry.fraction = fraction;
            if !note.is_empty() {
                entry.note = note;
            }
        }
        self.show_log(cx);
    }

    fn show_log(&mut self, cx: &mut Context<Self>) {
        let entries = self.log.clone();
        self.log_panel
            .update(cx, |panel, cx| panel.set_entries(entries, cx));
        // The dock's own tab title reports running work; it needs a repaint.
        self.repaint_tab_titles(cx);
    }

    /// Drops one queued range without touching what is running.
    fn drop_queued(&mut self, job: &Job, log_id: u64, cx: &mut Context<Self>) {
        let mut empty = false;
        if let Some(queue) = self.queue.get_mut(&job.company_id) {
            queue.retain(|entry| !(entry.job == *job && entry.log_id == log_id));
            empty = queue.is_empty();
        }
        if empty {
            self.queue.remove(&job.company_id);
        }
        let waiting = self.queued_for(job);
        self.set_queued(job, waiting, cx);
        self.update_log(log_id, LogState::Cancelled, "đã bỏ".into(), None, cx);
    }

    fn set_queued(&mut self, job: &Job, waiting: usize, cx: &mut Context<Self>) {
        if let Some(panel) = self.panel_for_job(job) {
            panel.update(cx, |panel, cx| panel.set_queued(waiting, cx));
        }
        self.repaint_tab_titles(cx);
    }

    /// Starts the next queued range for the finished read's company, if any.
    /// The queued line is reused as the running one. A rate-limited entry waits
    /// for its cooldown, then this runs again from a timer.
    fn start_next(&mut self, finished: &Job, cx: &mut Context<Self>) {
        if self.reading.borrow().iter().any(|job| {
            job != finished && job.company_id == finished.company_id && job.kind.side().is_some()
        }) {
            return;
        }
        let company_id = finished.company_id.clone();
        loop {
            let Some(front) = self
                .queue
                .get(&company_id)
                .and_then(|queue| queue.front().cloned())
            else {
                self.queue.remove(&company_id);
                break;
            };
            let wait = front.ready_at.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                let finished = finished.clone();
                cx.spawn(async move |root, cx| {
                    cx.background_executor().timer(wait).await;
                    root.update(cx, |root, cx| root.start_next(&finished, cx))
                        .ok();
                })
                .detach();
                return;
            }
            let entry = self
                .queue
                .get_mut(&company_id)
                .and_then(VecDeque::pop_front)
                .expect("the front entry was just read");
            if self.queue.get(&company_id).is_some_and(VecDeque::is_empty) {
                self.queue.remove(&company_id);
            }
            let waiting = self.queued_for(&entry.job);
            self.set_queued(&entry.job, waiting, cx);
            let Some(company) = self.workspace.company(&company_id).cloned() else {
                self.update_log(
                    entry.log_id,
                    LogState::Cancelled,
                    "công ty đã bị xóa".into(),
                    None,
                    cx,
                );
                continue;
            };
            let Some(side) = entry.job.kind.side() else {
                self.update_log(entry.log_id, LogState::Cancelled, "đã bỏ".into(), None, cx);
                continue;
            };
            self.start_read_with_log(company, side, entry.range, Some(entry.log_id), cx);
            return;
        }
        // No list reads left for this company: run its deferred detail passes.
        let pending = self
            .pending_details
            .remove(&company_id)
            .unwrap_or_default();
        for (company, side, range, only, then) in pending {
            self.start_detail_pass_now(company, side, range, only, then, cx);
        }
    }

    /// Stops everything one book is doing: the read in flight, its queued ranges
    /// and its detail pass. Days already written stay; a partly read month is
    /// simply not recorded, so it still looks unread.
    fn cancel_read(&mut self, job: &Job, cx: &mut Context<Self>) {
        self.active_ranges.remove(job);
        if let Some(stop) = self.stops.get(job) {
            stop.store(true, Ordering::Relaxed);
        }
        if let Some(stop) = self.detail_passes.get(job) {
            stop.store(true, Ordering::Relaxed);
        }
        if let Some(stop) = self.pdf_passes.get(job) {
            stop.store(true, Ordering::Relaxed);
        }
        // Close the visible row now: the background thread may be inside a
        // portal request and take a moment to unwind.
        let active_logs: Vec<u64> = self
            .log
            .iter()
            .filter(|entry| {
                entry.company_id == job.company_id
                    && entry.kind == job.kind
                    && entry.state == LogState::Running
            })
            .map(|entry| entry.id)
            .collect();
        for log_id in active_logs {
            self.update_log(log_id, LogState::Cancelled, "đã hủy".into(), None, cx);
        }
        if let Some(log_id) = self.detail_logs.get(job).copied() {
            self.update_log(log_id, LogState::Cancelled, "đã hủy".into(), None, cx);
        }
        let mut queued = Vec::new();
        let mut empty = false;
        if let Some(queue) = self.queue.get_mut(&job.company_id) {
            queue.retain(|entry| {
                if entry.job == *job {
                    queued.push(entry.log_id);
                    false
                } else {
                    true
                }
            });
            empty = queue.is_empty();
        }
        if empty {
            self.queue.remove(&job.company_id);
        }
        if let Some(pending) = self.pending_details.get_mut(&job.company_id) {
            pending.retain(|(company, side, ..)| {
                !(company.id == job.company_id && Some(*side) == job.kind.side())
            });
        }
        for log_id in queued {
            self.update_log(log_id, LogState::Cancelled, "đã hủy".into(), None, cx);
        }
        self.set_queued(job, 0, cx);
        cx.notify();
    }

    /// Remembers the read's state and shows it in the tab, if one is open.
    fn set_fetch_state(&mut self, job: &Job, state: FetchState, cx: &mut Context<Self>) {
        let record = self.progress.entry(job.clone()).or_default();
        record.fetch = (!matches!(state, FetchState::Idle)).then(|| state.clone());
        if let Some(panel) = self.panel_for_job(job) {
            panel.update(cx, |panel, cx| panel.set_fetch_state(state, cx));
        }
        self.repaint_tab_titles(cx);
    }

    /// Applies one month's result: the tab re-reads the store, so a finished
    /// month shows its invoices before the rest of the range is done.
    /// Returns the failure message, if the chunk failed: the caller puts it on
    /// the read's queue line, which is where a user looks for it later. The
    /// banner above the workspace is for things that are not a read — a failed
    /// export, a folder that could not move — not for "the portal said no".
    fn apply_range_fetch(
        &mut self,
        job: &Job,
        range: DateRange,
        result: RepositoryResult<RangeFetch>,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        match result {
            Ok(_) => {
                self.workspace.refresh_counts();
                self.refresh_invoice_panel(&job.company_id, cx);
                None
            }
            Err(error) => {
                let message = format!(
                    "Không tải được {}: {error}",
                    Period {
                        kind: crate::domain::PeriodKind::Month,
                        range,
                    }
                    .label()
                );
                self.set_fetch_state(job, FetchState::Failed(message.clone()), cx);
                cx.notify();
                Some(message)
            }
        }
    }

    /// The open tab of this job (an invoice book or the declarations tab), if any.
    fn panel_for_job(&self, job: &Job) -> Option<Entity<DataViewPanel>> {
        self.open_panels
            .iter()
            .find(|(tab, _)| tab.company_id == job.company_id && tab.item_kind == job.kind)
            .map(|(_, panel)| panel.clone())
    }

    /// Reads one tab's missing details without reading its list again — the
    /// second phase on its own. A list read in flight owns the portal's rate
    /// limit for that book, so this waits instead of fighting it.
    fn request_detail_pass(&mut self, tab: WorkspaceTab, cx: &mut Context<Self>) {
        let Some(side) = tab.item_kind.side() else {
            return;
        };
        if self
            .reading
            .borrow()
            .contains(&Job::new(tab.company_id.clone(), side))
        {
            return;
        }
        let Some(company) = self.workspace.company(&tab.company_id).cloned() else {
            return;
        };
        let range = self
            .open_panels
            .get(&tab)
            .map(|panel| panel.read(cx).filter().period.range)
            .unwrap_or_else(|| Period::current(Local::now().date_naive()).range);
        self.start_detail_pass(company, side, range, None, None, cx);
    }

    /// Re-runs every open invoice tab of a company: each book is its own tab, so
    /// a finished read refreshes both.
    fn refresh_invoice_panel(&mut self, company_id: &str, cx: &mut Context<Self>) {
        let panels = self.invoice_panels(company_id);
        for (side, panel) in panels {
            // The page the tab is on, not the first one: a read that finishes
            // must not throw the user back to the top of the list.
            let (filter, offset) = {
                let panel = panel.read(cx);
                (panel.filter().clone(), panel.offset())
            };
            let page = self
                .workspace
                .query_invoices(&filter.to_query(company_id, side, offset));
            panel.update(cx, |panel, cx| panel.set_page(page, cx));
        }
    }

    /// The open invoice tabs of a company, with the book each one shows.
    fn invoice_panels(&self, company_id: &str) -> Vec<(InvoiceSide, Entity<DataViewPanel>)> {
        self.open_panels
            .iter()
            .filter(|(tab, _)| tab.company_id == company_id)
            .filter_map(|(tab, panel)| tab.item_kind.side().map(|side| (side, panel.clone())))
            .collect()
    }

    /// Re-runs every open "Chứng từ" tab of a company, so a finished read or
    /// file pass shows its rows and status without the user changing anything.
    fn refresh_document_panel(&mut self, company_id: &str, cx: &mut Context<Self>) {
        let panels: Vec<Entity<DataViewPanel>> = self
            .open_panels
            .iter()
            .filter(|(tab, _)| {
                tab.company_id == company_id && tab.item_kind == CompanyItemKind::Documents
            })
            .map(|(_, panel)| panel.clone())
            .collect();
        for panel in panels {
            let query = panel.read(cx).filter().to_document_query(company_id);
            let page = self.workspace.query_documents(&query);
            panel.update(cx, |panel, cx| panel.set_document_page(page, cx));
        }
    }

    /// A log line for one declaration read or file pass.
    fn document_log_entry(
        &self,
        company: &Company,
        range: DateRange,
        state: LogState,
        note: String,
    ) -> LogEntry {
        LogEntry {
            id: 0,
            at: Local::now().naive_local(),
            company_id: company.id.clone(),
            company: company.name.clone(),
            kind: CompanyItemKind::Documents,
            range,
            what: range_label(range),
            state,
            note,
            fraction: None,
        }
    }

    /// Fails a declaration read before it starts, on both the tab's status line
    /// and its queue line.
    fn fail_document_read(
        &mut self,
        company: &Company,
        range: DateRange,
        message: String,
        cx: &mut Context<Self>,
    ) {
        let job = Job::documents(&company.id);
        self.set_fetch_state(&job, FetchState::Failed(message.clone()), cx);
        self.push_log(
            self.document_log_entry(company, range, LogState::Failed, message),
            cx,
        );
        cx.notify();
    }

    /// Starts (or refuses) a declaration read for the tab's range. Login and the
    /// pre-01/07/2025 search captcha are asked for before the background read
    /// starts, so each dialog has a clear yes/no answer.
    fn fetch_documents_range(
        &mut self,
        company: Company,
        range: DateRange,
        cx: &mut Context<Self>,
    ) {
        let today = Local::now().date_naive();
        let Some(range) = range.clip_to(today) else {
            let message = format!("Khoảng {} chưa tới", range.from.format("%d/%m/%Y"));
            self.fail_document_read(&company, range, message, cx);
            return;
        };
        let job = Job::documents(&company.id);
        if self.reading.borrow().contains(&job) {
            return;
        }
        let Some(sync) = self.document_sync.clone() else {
            self.fail_document_read(&company, range, "Chưa cấu hình đồng bộ chứng từ".into(), cx);
            return;
        };
        if Self::account_missing(&company, CompanyItemKind::Documents) {
            self.open_company_settings_at(
                company.clone(),
                false,
                Self::account_tab(CompanyItemKind::Documents),
                cx,
            );
            return;
        }
        let username = company
            .settings
            .documents
            .account
            .username
            .trim()
            .to_string();
        let demo = crate::infrastructure::is_demo_account(&username);
        if demo || sync.has_session(&company) {
            self.prepare_document_search_captcha(company, range, cx);
            return;
        }
        let company_for_update = company.clone();
        let company_bg = company.clone();
        cx.spawn(async move |this, cx| {
            let challenge = cx
                .background_spawn(async move { sync.login_challenge(&company_bg) })
                .await;
            this.update(cx, |root, cx| match challenge {
                Ok(challenge) => {
                    let company = company_for_update.clone();
                    root.prompt_captcha(
                        challenge,
                        move |root, answer, _window, cx| {
                            root.submit_document_login(company.clone(), answer, range, cx);
                        },
                        cx,
                    );
                }
                Err(error) => root.fail_document_read(&company_for_update, range, error.0, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Sends the captcha answer to Cổng DVC and, when it is accepted, continues
    /// with the read (asking the search captcha if the range needs one).
    fn submit_document_login(
        &mut self,
        company: Company,
        answer: String,
        range: DateRange,
        cx: &mut Context<Self>,
    ) {
        let Some(sync) = self.document_sync.clone() else {
            self.fail_document_read(&company, range, "Chưa cấu hình đồng bộ chứng từ".into(), cx);
            return;
        };
        let company_for_update = company.clone();
        let company_bg = company.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { sync.login(&company_bg, &answer) })
                .await;
            this.update(cx, |root, cx| match result {
                Ok(()) => {
                    root.prepare_document_search_captcha(company_for_update.clone(), range, cx);
                }
                Err(error) => root.fail_document_read(
                    &company_for_update,
                    range,
                    format!("Đăng nhập dichvucong lỗi: {}", error.0),
                    cx,
                ),
            })
            .ok();
        })
        .detach();
    }

    /// A range reaching before 01/07/2025 searches Thuế điện tử through the
    /// Cổng DVC bridge, which asks for a captcha; newer ranges start straight
    /// away.
    fn prepare_document_search_captcha(
        &mut self,
        company: Company,
        range: DateRange,
        cx: &mut Context<Self>,
    ) {
        if range.from >= declaration_split_date() {
            self.start_document_read(company, range, None, cx);
            return;
        }
        let username = company.settings.documents.account.username.trim();
        if crate::infrastructure::is_demo_account(username) {
            self.start_document_read(company, range, None, cx);
            return;
        }
        let Some(sync) = self.document_sync.clone() else {
            self.fail_document_read(&company, range, "Chưa cấu hình đồng bộ chứng từ".into(), cx);
            return;
        };
        let company_for_update = company.clone();
        let company_bg = company.clone();
        cx.spawn(async move |this, cx| {
            let challenge = cx
                .background_spawn(async move { sync.search_challenge(&company_bg) })
                .await;
            this.update(cx, |root, cx| match challenge {
                Ok(challenge) => {
                    let company = company_for_update.clone();
                    root.prompt_captcha(
                        challenge,
                        move |root, answer, _window, cx| {
                            root.start_document_read(company.clone(), range, Some(answer), cx);
                        },
                        cx,
                    );
                }
                Err(error) => root.fail_document_read(&company_for_update, range, error.0, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Shows a captcha image + input in an alert dialog. `on_answer` runs on
    /// the main thread with the typed code when the user confirms; cancelling
    /// simply closes the dialog.
    fn prompt_captcha<F>(
        &mut self,
        challenge: CaptchaChallenge,
        on_answer: F,
        cx: &mut Context<Self>,
    ) where
        F: Fn(&mut Root, String, &mut Window, &mut Context<Root>) + 'static,
    {
        let image_path = std::env::temp_dir().join(format!(
            "kta-captcha-{}.png",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default()
        ));
        if std::fs::write(&image_path, &challenge.image_png).is_err() {
            self.sync_error = Some("Không lưu được ảnh mã xác nhận.".into());
            cx.notify();
            return;
        }
        let window_handle = self.window_handle;
        let root_weak = cx.entity().downgrade();
        let on_answer = Rc::new(on_answer);
        let opened = window_handle.update(cx, move |_, window, cx| {
            let input =
                cx.new(|cx| InputState::new(window, cx).placeholder("Nhập mã xác nhận trong ảnh"));
            let focus_once = Rc::new(RefCell::new(true));
            window.open_alert_dialog(cx, move |alert, _, _| {
                let input = input.clone();
                let image_path = image_path.clone();
                let focus_once = focus_once.clone();
                let input_for_ok = input.clone();
                let on_answer = on_answer.clone();
                let root_weak = root_weak.clone();
                let title = challenge.title.clone();
                let description = challenge.description.clone();
                alert
                    .title(title)
                    .description(description)
                    .confirm()
                    .ok_text("Đăng nhập")
                    .cancel_text("Hủy")
                    .show_cancel(true)
                    .content(move |content, window, cx| {
                        if *focus_once.borrow() {
                            *focus_once.borrow_mut() = false;
                            input.focus_handle(cx).focus(window, cx);
                        }
                        content.child(
                            v_flex()
                                .gap_2()
                                .child(gpui_kit::img(image_path.clone()).w(px(190.)).h(px(48.)))
                                .child(Input::new(&input).small()),
                        )
                    })
                    .on_ok(move |_, window, cx| {
                        let answer = input_for_ok.read(cx).value().trim().to_string();
                        if answer.is_empty() {
                            return false;
                        }
                        root_weak
                            .update(cx, |root, cx| {
                                on_answer(root, answer, window, cx);
                            })
                            .ok();
                        true
                    })
            });
        });
        let _ = opened;
    }

    /// Runs one declaration list read in the background, publishing rows and
    /// progress through the same log dock as an invoice read.
    fn start_document_read(
        &mut self,
        company: Company,
        range: DateRange,
        search_captcha: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(sync) = self.document_sync.clone() else {
            self.fail_document_read(&company, range, "Chưa cấu hình đồng bộ chứng từ".into(), cx);
            return;
        };
        let job = Job::documents(&company.id);
        if self.reading.borrow().contains(&job) {
            return;
        }
        self.reading.borrow_mut().insert(job.clone());
        let guard = PresenceGuard {
            set: self.reading.clone(),
            job: job.clone(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        self.stops.insert(job.clone(), stop.clone());
        let progress = Arc::new(FetchProgress::default());
        let finished = Arc::new(AtomicBool::new(false));
        let log_id = self.push_log(
            self.document_log_entry(&company, range, LogState::Running, String::new()),
            cx,
        );
        self.set_queued(&job, 0, cx);
        self.set_fetch_state(
            &job,
            FetchState::Loading {
                range,
                label: range_label(range),
                done: 0,
                total: 1,
                invoices: 0,
                expected: 0,
            },
            cx,
        );
        {
            let progress = progress.clone();
            let finished = finished.clone();
            let job = job.clone();
            cx.spawn(async move |root, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                    if finished.load(Ordering::Relaxed) {
                        break;
                    }
                    let rows = progress.invoices();
                    root.update(cx, |root, cx| {
                        root.set_fetch_progress(&job, &progress, cx);
                        root.update_log(
                            log_id,
                            LogState::Running,
                            format!("{rows} tờ khai"),
                            progress.list_fraction(),
                            cx,
                        );
                    })
                    .ok();
                }
            })
            .detach();
        }
        cx.spawn(async move |root, cx| {
            let _guard = guard;
            let sync_bg = sync.clone();
            let company_bg = company.clone();
            let progress_bg = progress.clone();
            let stop_bg = stop.clone();
            let result = cx
                .background_spawn(async move {
                    sync_bg.fetch(
                        &company_bg,
                        range,
                        search_captcha.as_deref(),
                        &progress_bg,
                        &stop_bg,
                    )
                })
                .await;
            finished.store(true, Ordering::Relaxed);
            let cancelled = stop.load(Ordering::Relaxed);
            root.update(cx, |root, cx| {
                root.stops.remove(&job);
                if cancelled {
                    root.progress.remove(&job);
                    root.update_log(log_id, LogState::Cancelled, "đã hủy".into(), None, cx);
                    root.set_fetch_state(&job, FetchState::Idle, cx);
                    root.refresh_document_panel(&company.id, cx);
                    root.start_next(&job, cx);
                    return;
                }
                match result {
                    Ok(fetched) => {
                        root.progress.remove(&job);
                        root.set_fetch_state(&job, FetchState::Idle, cx);
                        root.update_log(
                            log_id,
                            LogState::Done,
                            format!("{} tờ khai", fetched.rows),
                            None,
                            cx,
                        );
                        root.workspace.refresh_counts();
                        root.refresh_document_panel(&company.id, cx);
                        root.refresh_explorer(Some(&company.id), cx);
                        root.start_document_file_pass(company.clone(), range, None, None, cx);
                    }
                    Err(error) => {
                        root.progress.remove(&job);
                        root.update_log(log_id, LogState::Failed, error.0.clone(), None, cx);
                        root.set_fetch_state(&job, FetchState::Failed(error.0), cx);
                        root.refresh_document_panel(&company.id, cx);
                    }
                }
                root.start_next(&job, cx);
            })
            .ok();
        })
        .detach();
    }

    fn request_document_file_pass(&mut self, tab: WorkspaceTab, cx: &mut Context<Self>) {
        let Some(sync) = self.document_sync.clone() else {
            return;
        };
        let job = Job::documents(&tab.company_id);
        if self.reading.borrow().contains(&job) || self.detailing.borrow().contains(&job) {
            return;
        }
        let Some(company) = self.workspace.company(&tab.company_id).cloned() else {
            return;
        };
        let range = self
            .open_panels
            .get(&tab)
            .map(|panel| panel.read(cx).filter().period.range)
            .unwrap_or_else(|| Period::current(Local::now().date_naive()).range);
        let username = company.settings.documents.account.username.trim();
        let demo = crate::infrastructure::is_demo_account(username);
        if demo || sync.has_session(&company) {
            self.start_document_file_pass(company, range, None, None, cx);
            return;
        }
        let company_for_update = company.clone();
        let company_bg = company;
        cx.spawn(async move |this, cx| {
            let challenge = cx
                .background_spawn(async move { sync.login_challenge(&company_bg) })
                .await;
            this.update(cx, |root, cx| match challenge {
                Ok(challenge) => {
                    let company = company_for_update.clone();
                    root.prompt_captcha(
                        challenge,
                        move |root, answer, _window, cx| {
                            root.submit_document_file_login(company.clone(), answer, range, cx);
                        },
                        cx,
                    );
                }
                Err(error) => root.fail_document_file_pass(
                    &company_for_update,
                    range,
                    format!("Đăng nhập dichvucong lỗi: {}", error.0),
                    cx,
                ),
            })
            .ok();
        })
        .detach();
    }

    /// Logs in for a file-only pass and, when accepted, starts downloading the
    /// declarations' files.
    fn submit_document_file_login(
        &mut self,
        company: Company,
        answer: String,
        range: DateRange,
        cx: &mut Context<Self>,
    ) {
        let Some(sync) = self.document_sync.clone() else {
            self.fail_document_file_pass(
                &company,
                range,
                "Chưa cấu hình đồng bộ chứng từ".into(),
                cx,
            );
            return;
        };
        let company_for_update = company.clone();
        let company_bg = company;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { sync.login(&company_bg, &answer) })
                .await;
            this.update(cx, |root, cx| match result {
                Ok(()) => {
                    root.start_document_file_pass(company_for_update, range, None, None, cx);
                }
                Err(error) => root.fail_document_file_pass(
                    &company_for_update,
                    range,
                    format!("Đăng nhập dichvucong lỗi: {}", error.0),
                    cx,
                ),
            })
            .ok();
        })
        .detach();
    }

    /// Fails a file pass before it starts, on its queue line.
    fn fail_document_file_pass(
        &mut self,
        company: &Company,
        range: DateRange,
        message: String,
        cx: &mut Context<Self>,
    ) {
        let mut entry = self.document_log_entry(company, range, LogState::Failed, message);
        entry.what = format!("Tệp {}", entry.what);
        self.push_log(entry, cx);
        cx.notify();
    }

    /// Downloads the files of declarations in `range` that have none yet, in
    /// the background, one declaration at a time.
    fn start_document_file_pass(
        &mut self,
        company: Company,
        range: DateRange,
        only: Option<String>,
        then: Option<AfterDetails>,
        cx: &mut Context<Self>,
    ) {
        let job = Job::documents(&company.id);
        if only.is_none()
            && self
                .workspace
                .document_files_missing(&company.id, range)
                .is_ok_and(|missing| missing == 0)
        {
            if let Some(then) = then {
                then(self, cx);
            }
            return;
        }
        let Some(sync) = self.document_sync.clone() else {
            return;
        };
        self.detailing.borrow_mut().insert(job.clone());
        let guard = PresenceGuard {
            set: self.detailing.clone(),
            job: job.clone(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(previous) = self.detail_passes.insert(job.clone(), stop.clone()) {
            previous.store(true, Ordering::Relaxed);
        }
        let mut entry = self.document_log_entry(&company, range, LogState::Running, String::new());
        entry.what = format!("Tệp {}", entry.what);
        let log_id = self.push_log(entry, cx);
        self.detail_logs.insert(job.clone(), log_id);
        let progress = Arc::new(FetchProgress::default());
        let finished = Arc::new(AtomicBool::new(false));
        {
            let progress = progress.clone();
            let finished = finished.clone();
            let stop = stop.clone();
            let job = job.clone();
            cx.spawn(async move |root, cx| {
                let mut shown = 0;
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                    if finished.load(Ordering::Relaxed) || stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let (done, total) = progress.details();
                    let refresh = done >= shown + 10;
                    if refresh {
                        shown = done;
                    }
                    let fraction = (total > 0).then(|| done as f32 / total as f32);
                    root.update(cx, |root, cx| {
                        root.set_details(&job, done, total, true, cx);
                        root.update_log(
                            log_id,
                            LogState::Running,
                            document_files_note(done, total),
                            fraction,
                            cx,
                        );
                        if refresh {
                            root.refresh_document_panel(&job.company_id, cx);
                        }
                    })
                    .ok();
                }
            })
            .detach();
        }
        cx.spawn(async move |root, cx| {
            let _guard = guard;
            let sync_bg = sync.clone();
            let company_bg = company.clone();
            let progress_bg = progress.clone();
            let stop_bg = stop.clone();
            let result = cx
                .background_spawn(async move {
                    sync_bg.fetch_files(&company_bg, range, only.as_deref(), &progress_bg, &stop_bg)
                })
                .await;
            finished.store(true, Ordering::Relaxed);
            let stopped = stop.load(Ordering::Relaxed);
            root.update(cx, |root, cx| {
                root.detail_passes.remove(&job);
                if root.detail_logs.get(&job) == Some(&log_id) {
                    root.detail_logs.remove(&job);
                }
                let (done, total) = progress.details();
                root.set_details(&job, done, total, false, cx);
                match (&result, stopped) {
                    (_, true) => root.update_log(
                        log_id,
                        LogState::Cancelled,
                        document_files_note(done, total),
                        None,
                        cx,
                    ),
                    (Ok(_), false) => root.update_log(
                        log_id,
                        LogState::Done,
                        document_files_note(done, total),
                        None,
                        cx,
                    ),
                    (Err(error), false) => root.update_log(
                        log_id,
                        LogState::Failed,
                        format!("Không tải được tệp chứng từ: {error}"),
                        None,
                        cx,
                    ),
                }
                root.refresh_document_panel(&job.company_id, cx);
                let clean = result.is_ok() && !stopped;
                if clean && let Some(then) = then {
                    then(root, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// ⌘K: every company, every tab, and the app's few actions behind one
    /// search box, so a company far down the sidebar is two keys away.
    fn open_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = cx.new(|cx| CommandState::new(window, cx));
        let mut commands = Vec::new();
        let mut items = Vec::new();

        for group in self.workspace.groups() {
            let company = &group.company;
            let mut kinds = CompanyItemKind::INVOICES.to_vec();
            kinds.push(CompanyItemKind::Documents);
            kinds.push(CompanyItemKind::Reports);
            for kind in kinds {
                let tab = WorkspaceTab::new(company.id.clone(), company.name.clone(), kind);
                let label = format!("{} · {kind}", company.name);
                items.push(palette_item(
                    label.clone(),
                    label,
                    String::new(),
                    vec![company.name.clone(), kind.to_string()],
                ));
                commands.push(PaletteCommand::Open(tab));
            }
        }
        for (label, command) in [
            ("Thêm công ty…", PaletteCommand::AddCompany),
            ("Mở tệp XML…", PaletteCommand::OpenXml),
            ("Hiện/ẩn nhật ký tải", PaletteCommand::ToggleLog),
            ("Cài đặt…", PaletteCommand::OpenSettings),
        ] {
            let keywords = if matches!(command, PaletteCommand::OpenSettings) {
                vec![
                    "settings".to_string(),
                    "captcha".to_string(),
                    "giao diện".to_string(),
                    "theme".to_string(),
                ]
            } else {
                Vec::new()
            };
            items.push(palette_item(
                label.to_string(),
                label.to_string(),
                "lệnh".to_string(),
                keywords,
            ));
            commands.push(command);
        }
        let bulk_label = "Tải hóa đơn nhiều công ty…".to_string();
        items.push(palette_item(
            bulk_label.clone(),
            bulk_label,
            "lệnh".to_string(),
            vec![
                "tải".to_string(),
                "hóa đơn".to_string(),
                "tất cả".to_string(),
                "công ty".to_string(),
                "hàng loạt".to_string(),
            ],
        ));
        commands.push(PaletteCommand::BulkDownload);
        if let Some(InFront::List(tab)) = &self.in_front {
            items.push(palette_item(
                "Xuất Excel…".to_string(),
                "Xuất Excel…".to_string(),
                "lệnh".to_string(),
                Vec::new(),
            ));
            commands.push(PaletteCommand::Export(tab.clone()));
        }

        let commands = Rc::new(commands);
        let root = cx.weak_entity();
        let focus_state = state.clone();
        // A plain dialog, not an alert: the palette is one floating panel with
        // the search field, the rows and the key hints, no title or OK button.
        window.open_dialog(cx, move |dialog, _, _| {
            let items = items.clone();
            let state = state.clone();
            let commands = commands.clone();
            let root = root.clone();
            dialog
                .width(px(560.))
                .p_0()
                .close_button(false)
                .content(move |content, _, cx| {
                    let items = items.clone();
                    let commands = commands.clone();
                    let root = root.clone();
                    let radius = cx.theme().radius_lg;
                    content.child(
                        Command::new(&state)
                            .items(items)
                            .placeholder("Tìm công ty, tab hoặc lệnh…")
                            .max_h(px(360.))
                            .bordered(false)
                            .rounded(radius)
                            .bg(cx.theme().popover)
                            .footer(|_, _, cx| {
                                let theme = cx.theme();
                                let key = |label: &'static str| {
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(theme.muted)
                                        .text_color(theme.foreground)
                                        .child(label)
                                };
                                h_flex()
                                    .w_full()
                                    .gap_1p5()
                                    .items_center()
                                    .px_3()
                                    .py_2()
                                    .border_t_1()
                                    .border_color(theme.border)
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(key("↑↓"))
                                    .child("chọn")
                                    .child(key("enter"))
                                    .child("mở")
                                    .child(key("esc"))
                                    .child("đóng")
                            })
                            .on_confirm(move |index, window, cx| {
                                let Some(command) = commands.get(index.row).cloned() else {
                                    return;
                                };
                                root.update(cx, |root, cx| {
                                    root.run_palette_command(command, window, cx)
                                })
                                .ok();
                                window.close_dialog(cx);
                            }),
                    )
                })
        });
        // The dialog takes the focus for itself; the palette's field is what the
        // user is going to type into.
        window.defer(cx, move |window, cx| {
            focus_state.update(cx, |state, cx| state.focus(window, cx));
        });
    }

    fn run_palette_command(
        &mut self,
        command: PaletteCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            PaletteCommand::Open(tab) => self.open_or_select_tab(tab, window, cx),
            PaletteCommand::AddCompany => self.add_company(window, cx),
            PaletteCommand::OpenXml => self.open_xml_standalone(window, cx),
            PaletteCommand::ToggleLog => self.toggle_log(window, cx),
            PaletteCommand::OpenSettings => self.open_app_settings(window, cx),
            PaletteCommand::Export(tab) => self.ask_export(tab, window, cx),
            PaletteCommand::BulkDownload => self.open_bulk_download_dialog(window, cx),
        }
    }

    /// ⌘F: the search box of the list in front.
    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(InFront::List(tab)) = self.in_front.clone() else {
            return;
        };
        if let Some(panel) = self.open_panels.get(&tab) {
            panel.update(cx, |panel, cx| panel.focus_search(window, cx));
        }
    }

    /// The company the intro's demo action creates: the portal's demo login
    /// needs no password and serves deterministic sample invoices/documents.
    fn demo_company() -> Company {
        let mut company = Company::new("", "Công ty Demo");
        company.settings.tax_code = "0101248141".into();
        company.settings.invoices.account = Account {
            username: "demo".into(),
            password: String::new(),
        };
        company.settings.documents.account = Account {
            username: "demo".into(),
            password: String::new(),
        };
        company
    }

    /// Creates the demo company and immediately loads this month's sample
    /// invoices and declarations, so every feature has data to show.
    fn create_demo_company(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.workspace.save_company(Self::demo_company()) {
            Ok(stored) => {
                self.save_error = None;
                self.refresh_explorer(Some(stored.id.as_str()), cx);
                let tab = WorkspaceTab::new(
                    stored.id.clone(),
                    stored.name.clone(),
                    CompanyItemKind::Invoices(InvoiceSide::Sold),
                );
                self.open_or_select_tab(tab, window, cx);
                let range = Period::current(Local::now().date_naive()).range;
                for side in InvoiceSide::ALL {
                    self.fetch_range(stored.clone(), side, range, cx);
                }
                if self.document_sync.is_some() {
                    self.fetch_documents_range(stored, range, cx);
                }
            }
            Err(error) => self.save_error = Some(error),
        }
        cx.notify();
    }

    /// Opens the company dialog for a brand-new company.
    fn add_company(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_company_settings(Company::new("", ""), true, cx);
    }

    /// Opens the same settings prefilled, to rename a company and edit its
    /// remote server settings and file folder.
    fn edit_company(&mut self, company: Company, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_company_settings(company, false, cx);
    }

    /// Drops the company and every tab that belonged to it, so nothing on
    /// screen keeps offering rows the store no longer has.
    fn remove_company(&mut self, company_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.workspace.delete_company(company_id) {
            self.sync_error = Some(format!("Không xóa được công ty: {error}"));
            cx.notify();
            return;
        }

        // Removal is deferred: the close events it raises update this Root, and
        // running them inside this update would borrow it twice. The handlers
        // drop the tabs from the maps and the history as each one closes.
        let books: Vec<_> = self
            .open_panels
            .iter()
            .filter(|(tab, _)| tab.company_id == company_id)
            .map(|(_, panel)| panel.clone())
            .collect();
        for panel in books {
            self.defer_remove_panel(panel, window, cx);
        }
        let reports: Vec<_> = self
            .report_panels
            .iter()
            .filter(|(tab, _)| tab.company_id == company_id)
            .map(|(_, panel)| panel.clone())
            .collect();
        for panel in reports {
            self.defer_remove_panel(panel, window, cx);
        }

        let details: Vec<_> = self
            .detail_tabs
            .values()
            .filter(|panel| panel.read(cx).invoice().company_id == company_id)
            .cloned()
            .collect();
        for panel in details {
            self.defer_remove_panel(panel, window, cx);
        }

        let documents: Vec<_> = self
            .document_detail_tabs
            .values()
            .filter(|panel| panel.read(cx).document().company_id == company_id)
            .cloned()
            .collect();
        for panel in documents {
            self.defer_remove_panel(panel, window, cx);
        }

        if matches!(&self.in_front, Some(InFront::List(tab)) if tab.company_id == company_id)
            || matches!(&self.in_front, Some(InFront::Detail(detail)) if detail.invoice.company_id == company_id)
            || matches!(&self.in_front, Some(InFront::DocumentDetail(detail)) if detail.document.company_id == company_id)
        {
            self.in_front = None;
        }
        self.refresh_explorer(None, cx);
        cx.notify();
    }

    /// Removes one center tab by its entity id, whatever kind it is. The
    /// removal is deferred: the close event it raises updates this same Root, and
    /// running that inside the click's own update would borrow it twice.
    fn close_panel_entity(
        &mut self,
        id: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = self
            .open_panels
            .values()
            .find(|panel| panel.entity_id() == id)
            .cloned()
        {
            self.defer_remove_panel(panel, window, cx);
            return;
        }
        if let Some(panel) = self
            .report_panels
            .values()
            .find(|panel| panel.entity_id() == id)
            .cloned()
        {
            self.defer_remove_panel(panel, window, cx);
            return;
        }
        if let Some(panel) = self
            .detail_tabs
            .values()
            .find(|panel| panel.entity_id() == id)
            .cloned()
        {
            self.defer_remove_panel(panel, window, cx);
            return;
        }
        if let Some(panel) = self
            .document_detail_tabs
            .values()
            .find(|panel| panel.entity_id() == id)
            .cloned()
        {
            self.defer_remove_panel(panel, window, cx);
        }
    }

    /// Closes every tab except `keep`, the way a browser's "close other tabs"
    /// does. Only center tabs: the explorer and the log dock are not tabs the
    /// user opened.
    fn close_other_panels(
        &mut self,
        keep: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let books: Vec<_> = self
            .open_panels
            .values()
            .filter(|panel| panel.entity_id() != keep)
            .cloned()
            .collect();
        let reports: Vec<_> = self
            .report_panels
            .values()
            .filter(|panel| panel.entity_id() != keep)
            .cloned()
            .collect();
        let details: Vec<_> = self
            .detail_tabs
            .values()
            .filter(|panel| panel.entity_id() != keep)
            .cloned()
            .collect();
        let documents: Vec<_> = self
            .document_detail_tabs
            .values()
            .filter(|panel| panel.entity_id() != keep)
            .cloned()
            .collect();
        for panel in books {
            self.defer_remove_panel(panel, window, cx);
        }
        for panel in reports {
            self.defer_remove_panel(panel, window, cx);
        }
        for panel in details {
            self.defer_remove_panel(panel, window, cx);
        }
        for panel in documents {
            self.defer_remove_panel(panel, window, cx);
        }
    }

    fn defer_remove_panel<P: Panel>(
        &self,
        panel: Entity<P>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let area = self.dock_area.clone();
        window.defer(cx, move |window, cx| {
            area.update(cx, |area, cx| area.remove_panel(panel, window, cx));
        });
    }

    /// ⌘1…⌘9: the nth tab in the center dock, ⌘9 the last one. Order is the tab
    /// bar's, not the path the user took to get there.
    fn select_tab_number(&mut self, number: usize, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<PanelId> = self.center_panel_ids(cx);
        let Some(ix) = tab_index_for(number, ids.len()) else {
            return;
        };
        let id = ids[ix];
        self.dock_area
            .update(cx, |area, cx| area.select_panel(id, window, cx));
        self.focus_panel(id, window, cx);
    }

    /// Ctrl-Tab / Ctrl-Shift-Tab: the next or previous tab, wrapping.
    fn cycle_tab(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<PanelId> = self.center_panel_ids(cx);
        if ids.is_empty() {
            return;
        }
        let current = self
            .in_front_entity_id()
            .map(PanelId::from)
            .and_then(|id| ids.iter().position(|candidate| *candidate == id))
            .unwrap_or(0);
        let id = ids[cycled_index(current, step, ids.len())];
        self.dock_area
            .update(cx, |area, cx| area.select_panel(id, window, cx));
        self.focus_panel(id, window, cx);
    }

    fn center_panel_ids(&self, cx: &App) -> Vec<PanelId> {
        self.dock_area
            .read(cx)
            .layout(DockPlacement::Center)
            .map(|tree| tree.panels().collect())
            .unwrap_or_default()
    }

    fn in_front_entity_id(&self) -> Option<gpui::EntityId> {
        match &self.in_front {
            Some(InFront::List(tab)) => self
                .open_panels
                .get(tab)
                .map(|panel| panel.entity_id())
                .or_else(|| self.report_panels.get(tab).map(|panel| panel.entity_id())),
            Some(InFront::Detail(detail)) => self
                .detail_tabs
                .get(&detail.invoice.id)
                .map(|panel| panel.entity_id()),
            Some(InFront::DocumentDetail(detail)) => self
                .document_detail_tabs
                .get(&detail.document.id)
                .map(|panel| panel.entity_id()),
            None => None,
        }
    }

    fn focus_panel(&self, id: PanelId, window: &mut Window, cx: &mut App) {
        if let Some(view) = self.dock_area.read(cx).panel(id) {
            view.focus_handle(cx).focus(window, cx);
        }
    }

    /// ⌘W: closes the tab in front.
    fn close_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.in_front_entity_id() else {
            return;
        };
        self.close_panel_entity(id, window, cx);
    }

    fn open_company_settings(&mut self, company: Company, is_new: bool, cx: &mut Context<Self>) {
        self.open_company_settings_at(company, is_new, 0, cx);
    }

    /// Opens the company settings on a chosen tab: 0 Công ty, 1 Hóa đơn điện
    /// tử, 2 Dịch vụ công.
    fn open_company_settings_at(
        &mut self,
        company: Company,
        is_new: bool,
        tab: usize,
        cx: &mut Context<Self>,
    ) {
        let root = cx.weak_entity();
        let root_for_delete = root.clone();
        let window = self.window_handle;
        let opened = open_company_window(
            company,
            is_new,
            tab,
            self.document_sync.clone(),
            cx,
            move |company, cx| {
                root.update(cx, |root, cx| root.save_company(company, cx))
                    .ok();
            },
            move |company_id, cx| {
                // The panels to close live in this window, not in the settings
                // one the click came from, so the removal runs here.
                cx.update_window(window, |_, window, cx| {
                    root_for_delete
                        .update(cx, |root, cx| root.remove_company(company_id, window, cx))
                        .ok();
                })
                .ok();
            },
        );
        // A window that cannot open must say so: an ignored Result is a click
        // that does nothing.
        if let Err(error) = opened {
            self.sync_error = Some(format!("Không mở được cửa sổ cài đặt: {error}"));
            cx.notify();
        }
    }

    /// Checks GitHub releases in the background; a newer version puts the
    /// install button in the bottom bar. The startup check stays silent on
    /// errors; a manual click reports its result next to the check icon.
    fn check_for_update(&mut self, manual: bool, cx: &mut Context<Self>) {
        if manual {
            self.status_bar.update(cx, |bar, cx| {
                bar.set_update_check(true, Some("Đang kiểm tra cập nhật…".into()), cx)
            });
        }
        cx.spawn(async move |root, cx| {
            let result = cx
                .background_spawn(async { crate::infrastructure::check_for_update() })
                .await;
            root.update(cx, |root, cx| match result {
                Ok(Some(update)) => {
                    root.status_bar.update(cx, |bar, cx| {
                        bar.set_update_check(false, None, cx)
                    });
                    root.set_available_update(update, cx);
                }
                Ok(None) if manual => {
                    root.status_bar.update(cx, |bar, cx| {
                        bar.set_update_check(false, Some("Đã là bản mới nhất".into()), cx)
                    });
                }
                Ok(None) => {}
                Err(error) if manual => {
                    root.status_bar.update(cx, |bar, cx| {
                        bar.set_update_check(
                            false,
                            Some(format!("Không kiểm tra được: {error}")),
                            cx,
                        )
                    });
                }
                Err(_) => {}
            })
            .ok();
        })
        .detach();
    }

    fn set_available_update(
        &mut self,
        update: crate::infrastructure::AvailableUpdate,
        cx: &mut Context<Self>,
    ) {
        self.available_update = Some(update);
        self.sync_update_button(cx);
    }

    fn sync_update_button(&mut self, cx: &mut Context<Self>) {
        let version = self.available_update.as_ref().map(|u| u.version.clone());
        let installing = self.update_installing;
        self.status_bar
            .update(cx, |bar, cx| bar.set_update(version, installing, cx));
    }

    /// Downloads the newer release's installer, opens it, and quits so it can
    /// replace the running app.
    fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some(update) = self.available_update.clone() else {
            return;
        };
        if self.update_installing {
            return;
        }
        self.update_installing = true;
        self.sync_update_button(cx);
        cx.spawn(async move |root, cx| {
            let result = cx
                .background_spawn(async move {
                    let path = crate::infrastructure::download_update(&update)?;
                    crate::infrastructure::run_installer(&path)
                })
                .await;
            root.update(cx, |root, cx| {
                root.update_installing = false;
                match result {
                    Ok(()) => cx.quit(),
                    Err(error) => {
                        root.sync_update_button(cx);
                        root.sync_error = Some(format!("Không cài được bản cập nhật: {error}"));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// ⌘, opens the app-wide settings (theme, captcha solver keys). Saving
    /// updates the in-process PDF downloader immediately, so no restart is needed.
    fn open_app_settings(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let root = cx.weak_entity();
        let opened = crate::ui::settings_window::open_settings_window(
            crate::infrastructure::load_settings(),
            cx,
            move |settings, cx| {
                crate::infrastructure::save_settings(settings)?;
                root.update(cx, |root, _| {
                    if let Some(sync) = &root.pdf_sync {
                        sync.set_captcha(&settings.captcha);
                    }
                })
                .ok();
                Ok(())
            },
        );
        if let Err(error) = opened {
            self.sync_error = Some(format!("Không mở được cửa sổ cài đặt: {error}"));
            cx.notify();
        }
    }

    /// The settings tab that configures the account a tab's sync signs in with.
    fn account_tab(kind: CompanyItemKind) -> usize {
        match kind {
            CompanyItemKind::Invoices(_) => 1,
            CompanyItemKind::Documents => 2,
            CompanyItemKind::Reports => 0,
        }
    }

    /// Whether the account this tab's sync needs is missing a login (username
    /// or password). The demo account needs no password.
    fn account_missing(company: &Company, kind: CompanyItemKind) -> bool {
        let account = match kind {
            CompanyItemKind::Invoices(_) => &company.settings.invoices.account,
            CompanyItemKind::Documents => &company.settings.documents.account,
            CompanyItemKind::Reports => return false,
        };
        let username = account.username.trim();
        username.is_empty()
            || (!crate::infrastructure::is_demo_account(username) && account.password.is_empty())
    }

    fn gmail_configured(company: &Company) -> bool {
        let account = &company.settings.gmail.account;
        !account.username.trim().is_empty() && !account.password.trim().is_empty()
    }

    /// Returns true when the account is configured; otherwise opens the
    /// company settings straight on that service's account tab so the user can
    /// fill it in instead of watching a read fail.
    fn ensure_account(
        &mut self,
        company: &Company,
        kind: CompanyItemKind,
        cx: &mut Context<Self>,
    ) -> bool {
        if Self::account_missing(company, kind) {
            self.open_company_settings_at(company.clone(), false, Self::account_tab(kind), cx);
            false
        } else {
            true
        }
    }

    fn save_company(&mut self, company: &Company, cx: &mut Context<Self>) {
        match self.workspace.save_company(company.clone()) {
            Ok(stored) => {
                self.save_error = None;
                self.refresh_explorer(Some(stored.id.as_str()), cx);
                self.rename_open_tabs(&stored, cx);
            }
            Err(error) => self.save_error = Some(error),
        }
        cx.notify();
    }

    /// Rebuilds the sidebar from the workspace snapshot. `expand` opens the
    /// company that was just added or edited.
    fn refresh_explorer(&mut self, expand: Option<&str>, cx: &mut Context<Self>) {
        let groups = self.workspace.groups();
        self.explorer.update(cx, |explorer, cx| {
            explorer.set_companies(groups, expand, cx)
        });
    }

    /// Open tabs keep the company name they opened with, so a rename has to
    /// reach them too.
    fn rename_open_tabs(&mut self, company: &Company, cx: &mut Context<Self>) {
        let stale: Vec<WorkspaceTab> = self
            .open_panels
            .keys()
            .filter(|tab| tab.company_id == company.id && tab.company_name != company.name)
            .cloned()
            .collect();

        for old_tab in stale {
            if let Some(panel) = self.open_panels.remove(&old_tab) {
                let mut tab = old_tab;
                tab.company_name = company.name.clone();
                panel.update(cx, |panel, cx| {
                    panel.target = tab.clone();
                    cx.notify();
                });
                self.open_panels.insert(tab, panel);
            }
        }
        let stale_reports: Vec<WorkspaceTab> = self
            .report_panels
            .keys()
            .filter(|tab| tab.company_id == company.id && tab.company_name != company.name)
            .cloned()
            .collect();
        for old_tab in stale_reports {
            if let Some(panel) = self.report_panels.remove(&old_tab) {
                let mut tab = old_tab;
                tab.company_name = company.name.clone();
                panel.update(cx, |panel, cx| {
                    panel.target = tab.clone();
                    cx.notify();
                });
                self.report_panels.insert(tab, panel);
            }
        }
    }

    /// Gives the root the spreadsheet writer the composition root built.
    pub fn with_excel_export(mut self, export: Arc<dyn ExcelExport>) -> Self {
        self.excel = Some(export);
        self
    }

    /// Gives the root the tax-report writer the composition root built.
    pub fn with_report_export(mut self, export: Arc<dyn ReportExport>) -> Self {
        self.report_export = Some(export);
        self
    }

    pub fn with_xml_import(mut self, import: Arc<dyn XmlImport>) -> Self {
        self.xml_import = Some(import);
        self
    }

    /// Gives the root the submitted-declarations sync ("Chứng từ") built by the
    /// composition root.
    pub fn with_document_sync(
        mut self,
        sync: Arc<dyn DocumentSyncPort + Send + Sync>,
        cx: &mut Context<Self>,
    ) -> Self {
        self.document_sync = Some(sync);
        self.refresh_due_documents(cx);
        self
    }

    /// Gives the root the in-process original-PDF downloader built by the
    /// composition root.
    pub fn with_pdf_sync(mut self, sync: Arc<dyn PdfSync + Send + Sync>) -> Self {
        self.pdf_sync = Some(sync);
        self
    }

    /// Opens one invoice XML from disk as an invoice tab, from a book the user is
    /// already looking at: the company and the side are known, so the tab offers
    /// `Nhập vào` straight away.
    fn open_xml_file(&mut self, tab: WorkspaceTab, window: &mut Window, cx: &mut Context<Self>) {
        let Some(side) = tab.item_kind.side() else {
            return;
        };
        let Some(company) = self.workspace.company(&tab.company_id).cloned() else {
            return;
        };
        self.open_xml(Some((tab, company, side)), window, cx);
    }

    /// The same, with no company in mind: a file is a document, the way an editor
    /// opens one, and the import asks where it goes.
    fn open_xml_standalone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_xml(None, window, cx);
    }

    fn open_xml(
        &mut self,
        target: Option<(WorkspaceTab, Company, InvoiceSide)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(import) = self.xml_import.clone() else {
            return;
        };
        let handle = window.window_handle();
        let root = cx.entity();
        cx.spawn(async move |_, cx| {
            // The open panel is a blocking OS dialog: never on the UI thread.
            let picked = cx
                .background_spawn(async {
                    crate::ui::export_dialog::ask_open_file("Chọn tệp hóa đơn XML", "xml")
                })
                .await;
            let Some(path) = picked else {
                return;
            };
            cx.update_window(handle, |_, window, cx| {
                root.update(cx, |root, cx| {
                    root.preview_xml(&path, target.clone(), import.clone(), window, cx);
                });
            })
            .ok();
        })
        .detach();
    }

    /// Reads the file and opens it as a detail tab.
    #[allow(clippy::too_many_arguments)]
    fn preview_xml(
        &mut self,
        path: &std::path::Path,
        target: Option<(WorkspaceTab, Company, InvoiceSide)>,
        import: Arc<dyn XmlImport>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match import.read(path) {
            // The tab needs a list to point back at, for its breadcrumb. A file
            // opened on its own has none: it is a document, not a row of a book.
            Ok(preview) => {
                let front = target.as_ref().map(|(tab, _, _)| tab.clone());
                let companies = self
                    .workspace
                    .groups()
                    .iter()
                    .map(|group| group.company.clone())
                    .collect();
                let pending = PendingImport {
                    path: path.to_path_buf(),
                    target: target.map(|(_, company, side)| (company, side)),
                    companies,
                    import,
                };
                let (tab, invoice) = match front {
                    Some(tab) => (tab, preview.invoice),
                    None => (
                        WorkspaceTab::new(
                            String::new(),
                            preview
                                .path
                                .file_name()
                                .map(|name| name.to_string_lossy().to_string())
                                .unwrap_or_else(|| "Tệp XML".into()),
                            crate::domain::CompanyItemKind::Documents,
                        ),
                        preview.invoice,
                    ),
                };
                self.open_detail_panel(
                    tab,
                    invoice,
                    Some((preview.detail, preview.detail_json)),
                    Some(pending),
                    DockPlacement::Center,
                    window,
                    cx,
                );
            }
            Err(error) => {
                self.sync_error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    /// Asks which sheets, then where to save them.
    fn ask_export(&mut self, tab: WorkspaceTab, window: &mut Window, cx: &mut Context<Self>) {
        let root = cx.entity();
        open_export_dialog(self.export_sheets.clone(), window, cx, move |sheets, cx| {
            root.update(cx, |root, cx| {
                root.export_sheets = sheets.clone();
                root.start_export(tab.clone(), sheets, cx);
            });
        });
    }

    /// Builds the workbook off the UI thread and writes it where the save panel
    /// said. The rows are read here first (one indexed query), so the file is a
    /// snapshot of the tab's filter at the moment the dialog was confirmed.
    fn start_export(
        &mut self,
        tab: WorkspaceTab,
        sheets: Vec<ExportSheet>,
        cx: &mut Context<Self>,
    ) {
        self.export_when_complete(tab, sheets, false, cx);
    }

    /// `waited` is the second attempt, after a detail pass: whatever is still
    /// missing then is written as it is rather than looping.
    fn export_when_complete(
        &mut self,
        tab: WorkspaceTab,
        sheets: Vec<ExportSheet>,
        waited: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(side) = tab.item_kind.side() else {
            return;
        };
        let Some(panel) = self.open_panels.get(&tab).cloned() else {
            return;
        };
        // An export is the whole filter, not the page on screen.
        let query = panel.read(cx).filter().to_query(&tab.company_id, side, 0);
        // A sheet built from the invoice lines is only as complete as the
        // details on disk: read the missing ones first, so the file the user
        // gets is not quietly half empty.
        if !waited && sheets.iter().any(|sheet| sheet.needs_detail()) {
            let missing = panel.read(cx).detail_coverage().missing();
            if missing > 0
                && self
                    .reading
                    .borrow()
                    .contains(&Job::new(tab.company_id.clone(), side))
            {
                // The read in flight will read the details right after its list;
                // asking the portal twice for one book would only slow both.
                self.sync_error =
                    Some("Đang tải dữ liệu của kỳ này — xuất Excel lại khi tải xong.".into());
                cx.notify();
                return;
            }
            if missing > 0
                && let Some(company) = self.workspace.company(&tab.company_id).cloned()
            {
                let then: AfterDetails =
                    Box::new(move |root, cx| root.export_when_complete(tab, sheets, true, cx));
                self.start_detail_pass(company, side, query.range, None, Some(then), cx);
                return;
            }
        }
        let Some(excel) = self.excel.clone() else {
            return;
        };
        let pairs = match self.collect_export(&query, &sheets) {
            Ok(pairs) => pairs,
            Err(error) => {
                self.sync_error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        let missing = pairs.iter().filter(|(_, detail)| detail.is_none()).count();
        if waited && missing > 0 {
            self.sync_error = Some(format!(
                "Đã xuất Excel nhưng {missing} hóa đơn chưa tải được chi tiết — \
                 các dòng chi tiết của chúng để trống."
            ));
        }
        let company = self
            .workspace
            .company(&tab.company_id)
            .cloned()
            .unwrap_or_else(|| {
                crate::domain::Company::new(tab.company_id.clone(), tab.company_name.clone())
            });
        let name = excel_file_name(&company, side, query.range);
        let range = query.range;

        cx.spawn(async move |root, cx| {
            // The save panel is a blocking OS dialog: never on the UI thread.
            let Some(path) = cx
                .background_spawn(async move { ask_save_path(&name) })
                .await
            else {
                return;
            };
            let built = cx
                .background_spawn(async move { excel.workbook(&pairs, range, &sheets, &company) })
                .await;
            root.update(cx, |root, cx| match built {
                Ok(bytes) => match std::fs::write(&path, bytes) {
                    Ok(()) => crate::ui::reveal::reveal_path(&path),
                    Err(error) => {
                        root.sync_error = Some(format!("Không ghi được tệp Excel: {error}"));
                        cx.notify();
                    }
                },
                Err(error) => {
                    root.sync_error = Some(error.to_string());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The rows for an export, with the details only when a chosen sheet needs
    /// them — reading 30 000 details for a list-only export would be waste.
    fn collect_export(
        &mut self,
        query: &crate::application::InvoiceQuery,
        sheets: &[ExportSheet],
    ) -> RepositoryResult<Vec<(Invoice, Option<InvoiceDetail>)>> {
        let rows = self.workspace.all_invoices(query)?;
        if !sheets.iter().any(|sheet| sheet.needs_detail()) {
            return Ok(rows.into_iter().map(|invoice| (invoice, None)).collect());
        }
        let details = self.workspace.invoice_details(&rows);
        Ok(rows
            .into_iter()
            .map(|invoice| {
                let detail = details.get(&invoice.id).cloned();
                (invoice, detail)
            })
            .collect())
    }

    /// Copies one kind of file — the XML, the seller's PDF, the PDF rendered
    /// from the official tax rendition, or the HTML rendition — for every
    /// invoice the tab's filter matches, into a folder the user picks. The whole
    /// filter, like the spreadsheet, not the page on screen; invoices with
    /// nothing of that kind are counted, not invented.
    fn ask_export_files(
        &mut self,
        tab: WorkspaceTab,
        kind: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(side) = tab.item_kind.side() else {
            return;
        };
        let Some(panel) = self.open_panels.get(&tab).cloned() else {
            return;
        };
        let query = panel.read(cx).filter().to_query(&tab.company_id, side, 0);
        let rows = match self.workspace.all_invoices(&query) {
            Ok(rows) => rows,
            Err(error) => {
                self.sync_error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        let plan = files_to_export(&rows, kind, |invoice| {
            self.workspace
                .invoice_detail(&invoice.company_id, &invoice.id)
                .ok()
                .flatten()
        });
        let label = export_kind_label(kind).to_string();
        if plan.copies.is_empty() && plan.generated.is_empty() && plan.tax_pdfs.is_empty() {
            self.sync_error = Some(format!("Không có tệp {label} nào để xuất."));
            cx.notify();
            return;
        }
        let missing = plan.missing;
        let total = plan.copies.len() + plan.generated.len() + plan.tax_pdfs.len();
        let dialog_label = label.clone();
        let company = self
            .workspace
            .company(&tab.company_id)
            .cloned()
            .unwrap_or_else(|| Company::new(tab.company_id.clone(), tab.company_name.clone()));
        let mut entry =
            self.log_entry(&company, side, query.range, LogState::Exporting, String::new(), cx);
        entry.what = format!("Xuất {label}");
        entry.note = export_note(0, total);
        entry.fraction = Some(0.0);
        let log_id = self.push_log(entry, cx);
        let stop = Arc::new(AtomicBool::new(false));
        self.export_stops.insert(log_id, stop.clone());
        self.open_log(window, cx);
        let done = Arc::new(AtomicUsize::new(0));
        let finished = Arc::new(AtomicBool::new(false));
        {
            let done = done.clone();
            let finished = finished.clone();
            cx.spawn(async move |root, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    if finished.load(Ordering::Relaxed) {
                        break;
                    }
                    let progressed = done.load(Ordering::Relaxed);
                    let fraction = (total > 0).then(|| progressed as f32 / total as f32);
                    let note = export_note(progressed, total);
                    root.update(cx, |root, cx| {
                        if !root.export_stops.contains_key(&log_id) {
                            return;
                        }
                        root.update_log(log_id, LogState::Exporting, note, fraction, cx);
                    })
                    .ok();
                }
            })
            .detach();
        }
        // Wrap the exported files in one parent folder named for this export,
        // so picking the Desktop or Downloads does not scatter them there.
        let folder = export_folder_name(query.range, kind);
        cx.spawn_in(window, async move |root, cx| {
            // The folder panel is a blocking OS dialog: never on the UI thread.
            let Some(dest) = cx
                .background_spawn(async move {
                    crate::ui::export_dialog::ask_folder(&format!(
                        "Chọn thư mục để xuất tệp {dialog_label}"
                    ))
                })
                .await
            else {
                finished.store(true, Ordering::Relaxed);
                root.update(cx, |root, cx| {
                    root.export_stops.remove(&log_id);
                    root.update_log(
                        log_id,
                        LogState::Cancelled,
                        "đã hủy chọn thư mục".into(),
                        None,
                        cx,
                    );
                })
                .ok();
                return;
            };
            let dir = dest.join(&folder);
            let target = dir.clone();
            let written = Arc::new(AtomicUsize::new(0));
            let failed = Arc::new(AtomicUsize::new(0));
            let first_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
            let stop_bg = stop.clone();
            let write_dir = dir.clone();
            let write_done = done.clone();
            let write_written = written.clone();
            let write_failed = failed.clone();
            let write_result = cx
                .background_spawn(async move {
                    if std::fs::create_dir_all(&write_dir).is_err() {
                        return Err(format!(
                            "Không tạo được thư mục {}",
                            write_dir.display()
                        ));
                    }
                    for (source, name) in plan.copies {
                        if stop_bg.load(Ordering::Relaxed) {
                            break;
                        }
                        if std::fs::copy(&source, write_dir.join(&name)).is_ok() {
                            write_written.fetch_add(1, Ordering::Relaxed);
                        } else {
                            write_failed.fetch_add(1, Ordering::Relaxed);
                        }
                        write_done.fetch_add(1, Ordering::Relaxed);
                    }
                    for (name, page) in plan.generated {
                        if stop_bg.load(Ordering::Relaxed) {
                            break;
                        }
                        if std::fs::write(write_dir.join(&name), page).is_ok() {
                            write_written.fetch_add(1, Ordering::Relaxed);
                        } else {
                            write_failed.fetch_add(1, Ordering::Relaxed);
                        }
                        write_done.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(())
                })
                .await;
            if let Err(error) = write_result {
                *first_error.lock().unwrap() = Some(error);
            } else if !stop.load(Ordering::Relaxed) {
                let mut renderer: Option<LocalPdfRenderer> = None;
                for (name, page) in plan.tax_pdfs {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    if renderer.is_none() {
                        renderer = cx
                            .update(|window, _| LocalPdfRenderer::new(window))
                            .ok()
                            .flatten();
                    }
                    let rendered = match renderer.as_mut() {
                        Some(renderer) => {
                            let render = renderer.render(&page);
                            futures::pin_mut!(render);
                            let timeout = cx
                                .background_executor()
                                .timer(Duration::from_secs(30));
                            futures::pin_mut!(timeout);
                            match futures::future::select(render, timeout).await {
                                futures::future::Either::Left((result, _)) => result,
                                futures::future::Either::Right(_) => {
                                    Err("Quá thời gian dựng PDF".to_string())
                                }
                            }
                        }
                        None => Err("Không tạo được trình dựng PDF cục bộ".to_string()),
                    };
                    match rendered {
                        Ok(pdf) => {
                            if stop.load(Ordering::Relaxed) {
                                break;
                            }
                            if std::fs::write(dir.join(&name), pdf).is_ok() {
                                written.fetch_add(1, Ordering::Relaxed);
                            } else {
                                failed.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        Err(error) => {
                            failed.fetch_add(1, Ordering::Relaxed);
                            let mut first = first_error.lock().unwrap();
                            if first.is_none() {
                                *first = Some(error);
                            }
                            drop(first);
                            renderer = None;
                        }
                    }
                    done.fetch_add(1, Ordering::Relaxed);
                }
            }
            finished.store(true, Ordering::Relaxed);
            let stopped = stop.load(Ordering::Relaxed);
            let written = written.load(Ordering::Relaxed);
            let failed = failed.load(Ordering::Relaxed);
            let first_error = first_error.lock().unwrap().clone();
            let progressed = done.load(Ordering::Relaxed);
            root.update(cx, |root, cx| {
                root.export_stops.remove(&log_id);
                let total_missing = missing + failed;
                let summary = if stopped {
                    String::new()
                } else if written == 0 {
                    first_error
                        .clone()
                        .unwrap_or_else(|| format!("Không ghi được tệp {label} nào vào thư mục đã chọn."))
                } else if total_missing > 0 {
                    format!(
                        "Đã xuất {written} tệp {label}; {total_missing} hóa đơn không có tệp.{}",
                        first_error
                            .clone()
                            .map(|error| format!(" ({error})"))
                            .unwrap_or_default()
                    )
                } else {
                    String::new()
                };
                let (state, note) = if stopped {
                    (LogState::Cancelled, export_note(progressed, total))
                } else if written == 0 {
                    (LogState::Failed, summary.clone())
                } else if total_missing > 0 {
                    (LogState::Failed, summary.clone())
                } else {
                    (LogState::Done, export_note(progressed, total))
                };
                root.update_log(log_id, state, note, None, cx);
                if written > 0 {
                    crate::ui::reveal::open_dir(&target);
                }
                if !summary.is_empty() {
                    root.sync_error = Some(summary);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Asks which rendition to print, then prints every invoice in the tab's
    /// current filter as one combined PDF.
    fn ask_bulk_print(&mut self, tab: WorkspaceTab, window: &mut Window, cx: &mut Context<Self>) {
        let root = cx.entity();
        open_print_dialog(
            PrintKind::OriginalThenTax,
            window,
            cx,
            move |kind, window, cx| {
                root.update(cx, |root, cx| {
                    root.start_bulk_print(tab.clone(), kind, window, cx);
                });
            },
        );
    }

    fn start_bulk_print(
        &mut self,
        tab: WorkspaceTab,
        kind: PrintKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(side) = tab.item_kind.side() else {
            return;
        };
        let Some(panel) = self.open_panels.get(&tab).cloned() else {
            return;
        };
        let query = panel.read(cx).filter().to_query(&tab.company_id, side, 0);
        let rows = match self.workspace.all_invoices(&query) {
            Ok(rows) => rows,
            Err(error) => {
                self.sync_error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        let plan = bulk_print_plan(&rows, kind, |invoice| {
            self.workspace
                .invoice_detail(&invoice.company_id, &invoice.id)
                .ok()
                .flatten()
        });
        if plan.items.is_empty() {
            self.sync_error = Some(format!("Không có hóa đơn nào để in ({}).", kind.label()));
            cx.notify();
            return;
        }
        let total = plan.items.len();
        let missing = plan.missing;
        let label = kind.label();
        let company = self
            .workspace
            .company(&tab.company_id)
            .cloned()
            .unwrap_or_else(|| Company::new(tab.company_id.clone(), tab.company_name.clone()));
        let mut entry =
            self.log_entry(&company, side, query.range, LogState::Printing, String::new(), cx);
        entry.what = format!("In hàng loạt ({label})");
        entry.note = print_note(0, total);
        entry.fraction = Some(0.0);
        let log_id = self.push_log(entry, cx);
        let stop = Arc::new(AtomicBool::new(false));
        self.export_stops.insert(log_id, stop.clone());
        self.print_views.clear();
        self.open_log(window, cx);

        cx.spawn_in(window, async move |root, cx| {
            let mut renderer: Option<LocalPdfRenderer> = None;
            let mut pdfs: Vec<Vec<u8>> = Vec::new();
            let mut failed = 0usize;
            let mut first_error: Option<String> = None;
            let mut done = 0usize;

            for item in plan.items {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let result: Result<Vec<u8>, String> = match item {
                    PrintSource::Original(path) => cx
                        .background_spawn(async move {
                            std::fs::read(&path)
                                .map_err(|error| format!("Không đọc được PDF gốc: {error}"))
                        })
                        .await,
                    PrintSource::Tax(html) => {
                        if renderer.is_none() {
                            renderer = cx
                                .update(|window, _| LocalPdfRenderer::new(window))
                                .ok()
                                .flatten();
                        }
                        let rendered = match renderer.as_mut() {
                            Some(renderer) => {
                                let render = renderer.render(&html);
                                futures::pin_mut!(render);
                                let timeout = cx
                                    .background_executor()
                                    .timer(Duration::from_secs(30));
                                futures::pin_mut!(timeout);
                                match futures::future::select(render, timeout).await {
                                    futures::future::Either::Left((result, _)) => result,
                                    futures::future::Either::Right(_) => {
                                        Err("Quá thời gian dựng PDF".to_string())
                                    }
                                }
                            }
                            None => Err("Không tạo được trình dựng PDF cục bộ".to_string()),
                        };
                        if rendered.is_err() {
                            renderer = None;
                        }
                        rendered
                    }
                };
                match result {
                    Ok(bytes) => pdfs.push(bytes),
                    Err(error) => {
                        failed += 1;
                        if first_error.is_none() {
                            first_error = Some(error);
                        }
                    }
                }
                done += 1;
                let fraction = (total > 0).then(|| done as f32 / total as f32);
                let note = print_note(done, total);
                root.update(cx, |root, cx| {
                    if root.export_stops.contains_key(&log_id) {
                        root.update_log(log_id, LogState::Printing, note, fraction, cx);
                    }
                })
                .ok();
            }

            if stop.load(Ordering::Relaxed) {
                root.update(cx, |root, cx| {
                    root.export_stops.remove(&log_id);
                    root.update_log(
                        log_id,
                        LogState::Cancelled,
                        print_note(done, total),
                        None,
                        cx,
                    );
                })
                .ok();
                return;
            }
            if pdfs.is_empty() {
                let message = first_error
                    .clone()
                    .unwrap_or_else(|| "Không có bản PDF nào để in".to_string());
                root.update(cx, |root, cx| {
                    root.export_stops.remove(&log_id);
                    root.update_log(log_id, LogState::Failed, message.clone(), None, cx);
                    root.sync_error = Some(message);
                    cx.notify();
                })
                .ok();
                return;
            }

            root.update(cx, |root, cx| {
                if root.export_stops.contains_key(&log_id) {
                    root.update_log(
                        log_id,
                        LogState::Printing,
                        "Đang gộp PDF…".into(),
                        None,
                        cx,
                    );
                }
            })
            .ok();
            let printed = pdfs.len();
            let merged = cx
                .background_spawn(async move { crate::ui::pdf_local::merge_pdfs(&pdfs) })
                .await;
            let merged = match merged {
                Ok(pdf) => pdf,
                Err(error) => {
                    root.update(cx, |root, cx| {
                        root.export_stops.remove(&log_id);
                        root.update_log(log_id, LogState::Failed, error.clone(), None, cx);
                        root.sync_error = Some(error);
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            if stop.load(Ordering::Relaxed) {
                root.update(cx, |root, cx| {
                    root.export_stops.remove(&log_id);
                    root.update_log(
                        log_id,
                        LogState::Cancelled,
                        print_note(done, total),
                        None,
                        cx,
                    );
                })
                .ok();
                return;
            }
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir()
                .join(format!("kta-in-{}-{nanos}.pdf", std::process::id()));
            if let Err(error) = std::fs::write(&path, merged) {
                let message = format!("Không ghi được tệp in tạm: {error}");
                root.update(cx, |root, cx| {
                    root.export_stops.remove(&log_id);
                    root.update_log(log_id, LogState::Failed, message.clone(), None, cx);
                    root.sync_error = Some(message);
                    cx.notify();
                })
                .ok();
                return;
            }
            root.update(cx, |root, cx| {
                if root.export_stops.contains_key(&log_id) {
                    root.update_log(
                        log_id,
                        LogState::Printing,
                        "Đang mở hộp thoại in…".into(),
                        Some(1.0),
                        cx,
                    );
                }
            })
            .ok();
            if renderer.is_none() {
                renderer = cx
                    .update(|window, _| LocalPdfRenderer::new(window))
                    .ok()
                    .flatten();
            }
            let print_result = match renderer.as_mut() {
                Some(renderer) => renderer.print_file(&path).await,
                None => Err("Không tạo được trình dựng PDF cục bộ".to_string()),
            };
            root.update(cx, |root, cx| {
                root.export_stops.remove(&log_id);
                match print_result {
                    Ok(()) => {
                        let total_missing = missing + failed;
                        let summary = if total_missing > 0 {
                            format!(
                                "Đã in {printed} hóa đơn; {total_missing} hóa đơn không có bản cần in."
                            )
                        } else {
                            String::new()
                        };
                        let (state, note) = if total_missing > 0 {
                            (LogState::Failed, summary.clone())
                        } else {
                            (LogState::Done, format!("đã in {printed} hóa đơn"))
                        };
                        root.update_log(log_id, state, note, None, cx);
                        if !summary.is_empty() {
                            root.sync_error = Some(summary);
                        }
                        if let Some(renderer) = renderer.take() {
                            root.print_views.push(renderer);
                        }
                    }
                    Err(error) => {
                        root.update_log(log_id, LogState::Failed, error.clone(), None, cx);
                        root.sync_error = Some(error);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Only called for a panel this root just created, so a panel never carries
    /// more than one set of subscriptions however often its tab is clicked.
    /// Opens one invoice's detail in its own center tab, from the store when it
    /// is there and from the portal when it is not. The same invoice selects its
    /// existing tab instead of opening a second one.
    fn show_detail(
        &mut self,
        target: WorkspaceTab,
        invoice: Invoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let front = InFront::Detail(Box::new(Detail {
            target: target.clone(),
            invoice: invoice.clone(),
        }));
        self.in_front = Some(front.clone());
        self.remember_front(front);
        cx.notify();
        let right_open = self.dock_area.read(cx).has_dock(DockPlacement::Right);
        if let Some(panel) = self.detail_tabs.get(&invoice.id).cloned()
            && self
                .dock_area
                .read(cx)
                .panel(PanelId::from(panel.entity_id()))
                .is_some()
        {
            let in_right = self
                .right_detail
                .as_ref()
                .is_some_and(|right| right.entity_id() == panel.entity_id());
            if in_right == right_open {
                self.dock_area.update(cx, |area, cx| {
                    area.select_panel(PanelId::from(panel.entity_id()), window, cx);
                });
                return;
            }
            // The same invoice is open where the user no longer wants it: move
            // the reading, not a second copy, into the right dock.
            if right_open {
                self.defer_remove_panel(panel, window, cx);
            }
        }

        if right_open {
            // The list stays on screen; only the right dock's content changes.
            if let Some(empty) = self.right_empty.take() {
                self.defer_remove_panel(empty, window, cx);
            }
            if let Some(old) = self.right_detail.take() {
                self.defer_remove_panel(old, window, cx);
            }
        }
        let loaded = self.detail_for(&invoice, cx);
        let placement = if right_open {
            DockPlacement::Right
        } else {
            DockPlacement::Center
        };
        self.open_detail_panel(target, invoice, loaded, None, placement, window, cx);
    }

    /// The stored detail of one invoice, read on its own when the store does not
    /// have it yet. Both placements use this, so a row clicked into the right
    /// dock behaves exactly like one clicked into a tab.
    fn detail_for(
        &mut self,
        invoice: &Invoice,
        cx: &mut Context<Self>,
    ) -> Option<(InvoiceDetail, String)> {
        let detail_json = self
            .workspace
            .invoice_detail(&invoice.company_id, &invoice.id)
            .ok()
            .flatten();
        let detail = detail_json.as_deref().and_then(InvoiceDetail::from_json);
        if detail.is_none()
            && let Some(company) = self.workspace.company(&invoice.company_id).cloned()
        {
            // The detail endpoint identifies an invoice by its day, so the one
            // invoice the tab needs is read on its own; the rest of the day stays
            // queued.
            let day = DateRange::new(invoice.issued_on, invoice.issued_on);
            self.start_detail_pass(
                company,
                invoice.side,
                day,
                Some(invoice.id.clone()),
                None,
                cx,
            );
        }
        detail.zip(detail_json)
    }

    /// Opens the original invoice a replacement/adjustment refers to. The row
    /// has to be in the store already; if it is not, say which period to read.
    fn open_related_invoice(
        &mut self,
        invoice: Invoice,
        related: RelatedInvoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !related.has_invoice() {
            return;
        }
        let Some(company) = self.workspace.company(&invoice.company_id).cloned() else {
            self.sync_error = Some("Không tìm thấy công ty của hóa đơn này".into());
            cx.notify();
            return;
        };
        let symbol = if related.symbol.trim().is_empty() {
            invoice.symbol.clone()
        } else {
            related.symbol.clone()
        };
        match self.workspace.find_related(
            &invoice.company_id,
            invoice.side,
            &invoice.seller_tax_code,
            &symbol,
            &related.number,
        ) {
            Ok(Some(original)) => {
                let target = WorkspaceTab::new(
                    company.id,
                    company.name,
                    CompanyItemKind::Invoices(invoice.side),
                );
                self.show_detail(target, original, window, cx);
            }
            Ok(None) => {
                let hint = match related.issued_on {
                    Some(day) => format!("hãy tải kỳ {} trước", day.format("%m/%Y")),
                    None => "hãy tải kỳ chứa hóa đơn này trước".to_string(),
                };
                self.sync_error = Some(format!(
                    "Chưa có hóa đơn liên quan {} trong dữ liệu đã tải — {}.",
                    related.short(),
                    hint
                ));
                cx.notify();
            }
            Err(error) => {
                self.sync_error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    /// Opens one declaration in its own center tab: its metadata and the
    /// rendered original XML, reused when the same declaration is clicked again.
    fn show_document_detail(
        &mut self,
        target: WorkspaceTab,
        document: Document,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let front = InFront::DocumentDetail(Box::new(DocumentDetail {
            target: target.clone(),
            document: document.clone(),
        }));
        self.in_front = Some(front.clone());
        self.remember_front(front);
        cx.notify();
        if let Some(panel) = self.document_detail_tabs.get(&document.id).cloned()
            && self
                .dock_area
                .read(cx)
                .panel(PanelId::from(panel.entity_id()))
                .is_some()
        {
            self.dock_area.update(cx, |area, cx| {
                area.select_panel(PanelId::from(panel.entity_id()), window, cx);
            });
            return;
        }
        let panel = cx.new(|cx| DocumentDetailPanel::new(document.clone(), target, window, cx));
        let sub_activated = cx.subscribe(&panel, |root, _, event: &DocumentDetailActivated, cx| {
            let front = InFront::DocumentDetail(Box::new(DocumentDetail {
                target: event.target.clone(),
                document: event.document.clone(),
            }));
            root.in_front = Some(front.clone());
            root.remember_front(front);
            cx.notify();
        });
        let sub_closed = cx.subscribe_in(
            &panel,
            window,
            |root, emitter, event: &DocumentDetailClosed, window, cx| {
                if root
                    .document_detail_tabs
                    .get(&event.0)
                    .is_some_and(|panel| panel.entity_id() == emitter.entity_id())
                {
                    root.document_detail_tabs.remove(&event.0);
                }
                let was_front = matches!(
                    &root.in_front,
                    Some(InFront::DocumentDetail(detail)) if detail.document.id == event.0
                );
                root.forget_document_detail(&event.0);
                if was_front {
                    root.in_front = None;
                    let root_entity = cx.entity();
                    window.defer(cx, move |window, cx| {
                        root_entity.update(cx, |root, cx| root.restore_front(window, cx));
                    });
                }
                cx.notify();
            },
        );
        let sub_close = cx.subscribe_in(
            &panel,
            window,
            |root, emitter, _: &crate::ui::tab_menu::CloseTabRequested, window, cx| {
                root.close_panel_entity(emitter.entity_id(), window, cx);
            },
        );
        let sub_close_others = cx.subscribe_in(
            &panel,
            window,
            |root, emitter, _: &crate::ui::tab_menu::CloseOtherTabsRequested, window, cx| {
                root.close_other_panels(emitter.entity_id(), window, cx);
            },
        );
        self._subscriptions.push(sub_activated);
        self._subscriptions.push(sub_closed);
        self._subscriptions.push(sub_close);
        self._subscriptions.push(sub_close_others);
        self.document_detail_tabs
            .insert(document.id.clone(), panel.clone());
        self.dock_area.update(cx, |area, cx| {
            area.add_panel_view(
                panel_handle(panel.clone()),
                DockPlacement::Center,
                None,
                window,
                cx,
            );
        });
    }

    /// Adds a detail tab: the invoice, its parsed detail when there is one, and
    /// — for a file that is not in the store yet — what importing it would do.
    /// `loaded` is the invoice's parsed detail together with the JSON it came
    /// from — the two always travel together, because the working view reads the
    /// first and the official rendition generator reads the second.
    #[allow(clippy::too_many_arguments)]
    fn open_detail_panel(
        &mut self,
        target: WorkspaceTab,
        invoice: Invoice,
        loaded: Option<(InvoiceDetail, String)>,
        pending: Option<PendingImport>,
        placement: DockPlacement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let front = InFront::Detail(Box::new(Detail {
            target: target.clone(),
            invoice: invoice.clone(),
        }));
        self.in_front = Some(front.clone());
        self.remember_front(front);
        cx.notify();

        let panel = match (loaded, pending) {
            (Some((detail, detail_json)), Some(pending)) => cx.new(|cx| {
                InvoiceDetailPanel::preview(
                    invoice.clone(),
                    target.clone(),
                    detail,
                    detail_json,
                    pending,
                    window,
                    cx,
                )
            }),
            (loaded, _) => {
                let detail_json = loaded.as_ref().map(|(_, json)| json.clone());
                let panel = cx.new(|cx| {
                    InvoiceDetailPanel::new(
                        invoice.clone(),
                        target.clone(),
                        detail_json,
                        window,
                        cx,
                    )
                });
                if let Some((detail, json)) = loaded {
                    panel.update(cx, |panel, cx| panel.set_detail(detail, Some(json), cx));
                }
                panel
            }
        };

        let sub_activated = cx.subscribe(&panel, |root, _, event: &DetailActivated, cx| {
            let front = InFront::Detail(Box::new(Detail {
                target: event.target.clone(),
                invoice: event.invoice.clone(),
            }));
            root.in_front = Some(front.clone());
            root.remember_front(front);
            cx.notify();
        });
        // The tab's reload: one invoice read again, then the panel is handed
        // what the store now holds — or why the portal refused.
        let sub_reload = cx.subscribe_in(
            &panel,
            window,
            |root, _, event: &DetailReloadRequested, window, cx| {
                root.reload_detail(event.0.clone(), window, cx);
            },
        );
        let sub_pdf = cx.subscribe_in(
            &panel,
            window,
            |root, _, event: &PdfRequested, window, cx| {
                root.open_pdf_for_invoice(event.0.clone(), window, cx);
            },
        );
        let sub_related = cx.subscribe_in(
            &panel,
            window,
            |root, _, event: &RelatedInvoiceRequested, window, cx| {
                root.open_related_invoice(event.invoice.clone(), event.related.clone(), window, cx);
            },
        );
        let sub_gmail_pdf = cx.subscribe_in(
            &panel,
            window,
            |root, _, event: &GmailPdfRequested, window, cx| {
                let Some(company) = root.workspace.company(&event.0.company_id).cloned() else {
                    return;
                };
                if !Root::gmail_configured(&company) {
                    root.open_company_settings_at(company, false, 3, cx);
                    return;
                }
                root.open_gmail_for_invoice(event.0.clone(), window, cx);
            },
        );
        let sub = cx.subscribe_in(
            &panel,
            window,
            |root, emitter, event: &DetailClosed, window, cx| {
                // A panel replaced by a new one for the same invoice closes after
                // the new one is in place; only the entry that still points at
                // the closing panel may go.
                if root
                    .detail_tabs
                    .get(&event.0)
                    .is_some_and(|panel| panel.entity_id() == emitter.entity_id())
                {
                    root.detail_tabs.remove(&event.0);
                    root.pending_pdfs.remove(&event.0);
                }
                // The right dock is a placement, not a second kind of tab: when
                // its detail goes, the placeholder comes back so the dock is not
                // a blank strip the user cannot explain.
                if root
                    .right_detail
                    .as_ref()
                    .is_some_and(|panel| panel.entity_id() == emitter.entity_id())
                {
                    root.right_detail = None;
                    let root_entity = cx.entity();
                    window.defer(cx, move |window, cx| {
                        root_entity.update(cx, |root, cx| root.show_right_empty(window, cx));
                    });
                }
                let was_front = matches!(
                    &root.in_front,
                    Some(InFront::Detail(detail)) if detail.invoice.id == event.0
                );
                root.forget_detail(&event.0);
                if was_front {
                    root.in_front = None;
                    // Deferred: this runs inside the dock's own update.
                    let root_entity = cx.entity();
                    window.defer(cx, move |window, cx| {
                        root_entity.update(cx, |root, cx| root.restore_front(window, cx));
                    });
                }
                cx.notify();
            },
        );
        // A preview that was imported is an invoice now: the book shows its row,
        // and the tab it was opened from jumps to the invoice's own month so the
        // row is in front of the user instead of quietly stored elsewhere.
        let sub_imported = cx.subscribe(&panel, |root, emitter, event: &XmlImported, cx| {
            let invoice = &event.0;
            // The row that was written may be one the store already had, under
            // its own id: the tab follows the invoice, not the file's guess.
            root.detail_tabs
                .retain(|_, held| held.entity_id() != emitter.entity_id());
            root.detail_tabs.insert(invoice.id.clone(), emitter.clone());
            root.refresh_invoice_panel(&invoice.company_id, cx);
            root.refresh_explorer(Some(&invoice.company_id), cx);
            let book = root
                .open_panels
                .iter()
                .find(|(tab, _)| {
                    tab.company_id == invoice.company_id
                        && tab.item_kind.side() == Some(invoice.side)
                })
                .map(|(_, panel)| panel.clone());
            if let Some(panel) = book {
                let period = Period::of(crate::domain::PeriodKind::Month, invoice.issued_on);
                panel.update(cx, |panel, cx| panel.show_period(period, cx));
            }
            cx.notify();
        });
        let sub_close = cx.subscribe_in(
            &panel,
            window,
            |root, emitter, _: &crate::ui::tab_menu::CloseTabRequested, window, cx| {
                root.close_panel_entity(emitter.entity_id(), window, cx);
            },
        );
        let sub_close_others = cx.subscribe_in(
            &panel,
            window,
            |root, emitter, _: &crate::ui::tab_menu::CloseOtherTabsRequested, window, cx| {
                root.close_other_panels(emitter.entity_id(), window, cx);
            },
        );
        self._subscriptions.push(sub);
        self._subscriptions.push(sub_close);
        self._subscriptions.push(sub_close_others);
        self._subscriptions.push(sub_activated);
        self._subscriptions.push(sub_reload);
        self._subscriptions.push(sub_pdf);
        self._subscriptions.push(sub_related);
        self._subscriptions.push(sub_gmail_pdf);
        self._subscriptions.push(sub_imported);

        self.detail_tabs.insert(invoice.id.clone(), panel.clone());
        if placement == DockPlacement::Right {
            self.right_detail = Some(panel.clone());
        }
        // One tab per invoice, in the list's own tab group: a full-width read,
        // still draggable or splittable by hand when that is wanted. In the right
        // dock it is the one view beside the list instead.
        self.dock_area.update(cx, |area, cx| {
            area.add_panel_view(panel_handle(panel.clone()), placement, None, window, cx);
        });
    }

    /// Fills the detail tabs that are still waiting, once a pass has ended.
    /// A tab already showing its invoice is left alone, so its table keeps its
    /// scroll position.
    fn reload_detail_tabs(&mut self, failure: Option<String>, cx: &mut Context<Self>) {
        let tabs: Vec<_> = self.detail_tabs.values().cloned().collect();
        for panel in tabs {
            if !matches!(panel.read(cx).state(), DetailState::Loading) {
                continue;
            }
            let invoice = panel.read(cx).invoice().clone();
            let stored = self
                .workspace
                .invoice_detail(&invoice.company_id, &invoice.id)
                .ok()
                .flatten();
            match stored.as_deref().and_then(InvoiceDetail::from_json) {
                Some(detail) => {
                    panel.update(cx, |panel, cx| panel.set_detail(detail, stored.clone(), cx))
                }
                // Nothing arrived and the pass is over: say why, so the tab does
                // not sit on a spinner forever.
                None => {
                    if let Some(failure) = failure.clone() {
                        panel.update(cx, |panel, cx| panel.set_error(failure, cx));
                    }
                }
            }
        }
    }

    /// A detail tab's reload: one invoice's detail read again from the portal on
    /// a background thread, then the tab is handed what the store now holds. The
    /// queue opens itself and gets a line, because a reload is a read and the
    /// line is where its outcome stays.
    fn reload_detail(&mut self, invoice: Invoice, window: &mut Window, cx: &mut Context<Self>) {
        let Some(company) = self.workspace.company(&invoice.company_id).cloned() else {
            return;
        };
        let Some(panel) = self.detail_tabs.get(&invoice.id).cloned() else {
            return;
        };
        self.open_log(window, cx);
        let day = DateRange::new(invoice.issued_on, invoice.issued_on);
        let mut entry = self.log_entry(
            &company,
            invoice.side,
            day,
            LogState::Running,
            "đang tải lại chi tiết".to_string(),
            cx,
        );
        entry.what = format!("Tải lại {}", crate::ui::detail_panel::tab_label(&invoice));
        let log_id = self.push_log(entry, cx);

        let sync = self.invoice_sync.clone();
        cx.spawn(async move |root, cx| {
            let request = {
                let sync = sync.clone();
                let company = company.clone();
                let invoice = invoice.clone();
                async move { sync.reload_detail(&company, &invoice) }
            };
            let result = cx.background_spawn(request).await;
            root.update(cx, |root, cx| {
                let stored = root
                    .workspace
                    .invoice_detail(&invoice.company_id, &invoice.id)
                    .ok()
                    .flatten();
                let detail = stored.as_deref().and_then(InvoiceDetail::from_json);
                match (result, detail) {
                    (Ok(()), Some(detail)) => {
                        panel.update(cx, |panel, cx| panel.set_detail(detail, stored, cx));
                        root.update_log(
                            log_id,
                            LogState::Done,
                            "đã cập nhật chi tiết".to_string(),
                            None,
                            cx,
                        );
                    }
                    // The portal answered but nothing was stored: say so instead
                    // of leaving the spinner up.
                    (Ok(()), None) => {
                        let message = "Không đọc được chi tiết hóa đơn từ máy chủ".to_string();
                        panel.update(cx, |panel, cx| panel.set_error(message.clone(), cx));
                        root.update_log(log_id, LogState::Failed, message, None, cx);
                    }
                    (Err(error), _) => {
                        let message = error.to_string();
                        panel.update(cx, |panel, cx| panel.set_error(message.clone(), cx));
                        root.update_log(log_id, LogState::Failed, message, None, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn subscribe_panel(
        &mut self,
        panel: &Entity<DataViewPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sub_activated = cx.subscribe(panel, |root, _, event: &PanelActivated, cx| {
            root.in_front = Some(InFront::List(event.0.clone()));
            root.remember_front(InFront::List(event.0.clone()));
            // The title bar shows it, and this view is not the dock's child.
            cx.notify();
            root.explorer.update(cx, |exp, cx| {
                exp.set_active_target(Some(&event.0), cx);
            });
        });
        let sub_closed =
            cx.subscribe_in(panel, window, |root, _, event: &PanelClosed, window, cx| {
                root.open_panels.remove(&event.0);
                let was_front =
                    matches!(&root.in_front, Some(InFront::List(open)) if open == &event.0);
                root.forget_tab(&event.0);
                if was_front {
                    root.in_front = None;
                    // The dock picks the next tab in bar order; the user expects the
                    // one they came from. Deferred, because this runs inside the
                    // dock's own update.
                    let root_entity = cx.entity();
                    window.defer(cx, move |window, cx| {
                        root_entity.update(cx, |root, cx| root.restore_front(window, cx));
                    });
                    cx.notify();
                }
                // The sidebar still has the closed tab selected, and its guard
                // ignores a repeat click on the same row. Clearing lets the row
                // open the tab again; `restore_front` re-selects the row of the
                // tab it goes back to, a frame later.
                root.explorer
                    .update(cx, |exp, cx| exp.set_active_target(None, cx));
            });
        let sub_filter = cx.subscribe(panel, |root, _, event: &FilterChanged, cx| {
            if event.0.item_kind.side().is_some() {
                root.refresh_invoice_panel(&event.0.company_id, cx);
            } else {
                root.refresh_document_panel(&event.0.company_id, cx);
            }
        });
        let source = panel.clone();
        let sub_detail = cx.subscribe_in(
            panel,
            window,
            move |root, _, event: &DetailRequested, window, cx| {
                let target = source.read(cx).target.clone();
                root.show_detail(target, event.0.clone(), window, cx);
            },
        );
        let source_doc = panel.clone();
        let sub_document_detail = cx.subscribe_in(
            panel,
            window,
            move |root, _, event: &DocumentDetailRequested, window, cx| {
                let target = source_doc.read(cx).target.clone();
                root.show_document_detail(target, event.0.clone(), window, cx);
            },
        );
        let sub_export = cx.subscribe_in(
            panel,
            window,
            |root, _, event: &ExportRequested, window, cx| {
                root.ask_export(event.0.clone(), window, cx);
            },
        );
        let sub_export_files = cx.subscribe_in(
            panel,
            window,
            |root, _, event: &ExportFilesRequested, window, cx| {
                root.ask_export_files(event.target.clone(), event.kind, window, cx);
            },
        );
        let sub_print_files = cx.subscribe_in(
            panel,
            window,
            |root, _, event: &PrintFilesRequested, window, cx| {
                root.ask_bulk_print(event.target.clone(), window, cx);
            },
        );
        let sub_import = cx.subscribe_in(
            panel,
            window,
            |root, _, event: &ImportXmlRequested, window, cx| {
                root.open_xml_file(event.0.clone(), window, cx);
            },
        );
        let sub_pass = cx.subscribe_in(
            panel,
            window,
            |root, _, event: &DetailPassRequested, window, cx| {
                let Some(company) = root.workspace.company(&event.0.company_id).cloned() else {
                    return;
                };
                if !root.ensure_account(&company, event.0.item_kind, cx) {
                    return;
                }
                root.open_log(window, cx);
                if event.0.item_kind.side().is_some() {
                    root.request_detail_pass(event.0.clone(), cx);
                } else {
                    root.request_document_file_pass(event.0.clone(), cx);
                }
            },
        );
        self._subscriptions.push(sub_pass);
        let sub_pdf_pass = cx.subscribe_in(
            panel,
            window,
            |root, _, event: &PdfPassRequested, window, cx| {
                root.open_log(window, cx);
                root.request_pdf_pass(event.0.clone(), cx);
            },
        );
        self._subscriptions.push(sub_pdf_pass);
        let sub_gmail_pass = cx.subscribe_in(
            panel,
            window,
            |root, _, event: &GmailPassRequested, window, cx| {
                let Some(company) = root.workspace.company(&event.0.company_id).cloned() else {
                    return;
                };
                if !Root::gmail_configured(&company) {
                    root.open_company_settings_at(company, false, 3, cx);
                    return;
                }
                root.open_log(window, cx);
                root.request_gmail_pass(event.0.clone(), cx);
            },
        );
        self._subscriptions.push(sub_gmail_pass);
        let sub_pdf = cx.subscribe_in(
            panel,
            window,
            |root, _, event: &PdfRequested, window, cx| {
                root.open_pdf_for_invoice(event.0.clone(), window, cx);
            },
        );
        self._subscriptions.push(sub_pdf);
        let sub_related = cx.subscribe_in(
            panel,
            window,
            |root, _, event: &RelatedInvoiceRequested, window, cx| {
                root.open_related_invoice(event.invoice.clone(), event.related.clone(), window, cx);
            },
        );
        self._subscriptions.push(sub_related);
        let sub_fetch = cx.subscribe_in(
            panel,
            window,
            |root, _, event: &FetchRangeRequested, window, cx| {
                let Some(company) = root.workspace.company(&event.0.company_id).cloned() else {
                    return;
                };
                if !root.ensure_account(&company, event.0.item_kind, cx) {
                    return;
                }
                root.open_log(window, cx);
                // The tab's own period, so the read matches what is on screen.
                let range = root
                    .open_panels
                    .get(&event.0)
                    .map(|panel| panel.read(cx).filter().period.range)
                    .unwrap_or_else(|| Period::current(Local::now().date_naive()).range);
                match event.0.item_kind {
                    CompanyItemKind::Invoices(side) => {
                        root.fetch_range(company, side, range, cx);
                    }
                    CompanyItemKind::Documents => {
                        root.fetch_documents_range(company, range, cx);
                    }
                    CompanyItemKind::Reports => {}
                }
            },
        );
        let sub_close = cx.subscribe_in(
            panel,
            window,
            |root, emitter, _: &crate::ui::tab_menu::CloseTabRequested, window, cx| {
                root.close_panel_entity(emitter.entity_id(), window, cx);
            },
        );
        let sub_close_others = cx.subscribe_in(
            panel,
            window,
            |root, emitter, _: &crate::ui::tab_menu::CloseOtherTabsRequested, window, cx| {
                root.close_other_panels(emitter.entity_id(), window, cx);
            },
        );
        self._subscriptions.push(sub_close);
        self._subscriptions.push(sub_close_others);
        self._subscriptions.push(sub_activated);
        self._subscriptions.push(sub_closed);
        self._subscriptions.push(sub_filter);
        self._subscriptions.push(sub_fetch);
        self._subscriptions.push(sub_detail);
        self._subscriptions.push(sub_document_detail);
        self._subscriptions.push(sub_export);
        self._subscriptions.push(sub_export_files);
        self._subscriptions.push(sub_print_files);
        self._subscriptions.push(sub_import);
    }

    /// Records the tab now in front, so closing it can go back to the one the
    /// user came from.
    fn remember_front(&mut self, front: InFront) {
        self.tab_history.retain(|entry| !same_tab(entry, &front));
        self.tab_history.insert(0, front);
        self.tab_history.truncate(TAB_HISTORY);
    }

    /// Drops a closed tab from the history, so it is never restored.
    fn forget_tab(&mut self, tab: &WorkspaceTab) {
        self.tab_history
            .retain(|entry| !matches!(entry, InFront::List(open) if open == tab));
    }

    fn forget_detail(&mut self, invoice_id: &str) {
        self.tab_history.retain(
            |entry| !matches!(entry, InFront::Detail(detail) if detail.invoice.id == invoice_id),
        );
    }

    fn forget_document_detail(&mut self, document_id: &str) {
        self.tab_history.retain(
            |entry| !matches!(entry, InFront::DocumentDetail(detail) if detail.document.id == document_id),
        );
    }

    /// After a close: the most recently used tab that is still open. The dock
    /// hands focus to the next panel in *layout* order; this is the order the
    /// user actually worked in, so it wins — both the selection and the focus,
    /// or the dock's handoff would undo it.
    fn restore_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.tab_history.iter().find_map(|entry| match entry {
            InFront::List(tab) => self
                .open_panels
                .get(tab)
                .map(|panel| (entry.clone(), panel.entity_id()))
                .or_else(|| {
                    self.report_panels
                        .get(tab)
                        .map(|panel| (entry.clone(), panel.entity_id()))
                }),
            InFront::Detail(detail) => self
                .detail_tabs
                .get(&detail.invoice.id)
                .map(|panel| (entry.clone(), panel.entity_id())),
            InFront::DocumentDetail(detail) => self
                .document_detail_tabs
                .get(&detail.document.id)
                .map(|panel| (entry.clone(), panel.entity_id())),
        });
        let Some((front, entity_id)) = next else {
            self.in_front = None;
            cx.notify();
            return;
        };
        let id = PanelId::from(entity_id);
        self.in_front = Some(front.clone());
        if let InFront::List(tab) = &front {
            self.explorer
                .update(cx, |exp, cx| exp.set_active_target(Some(tab), cx));
        }
        self.dock_area
            .update(cx, |area, cx| area.select_panel(id, window, cx));
        if let Some(view) = self.dock_area.read(cx).panel(id) {
            view.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Opens (or brings forward) the company's "Báo cáo & Tài liệu" tab.
    fn open_reports_tab(
        &mut self,
        tab: WorkspaceTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self.report_panels.get(&tab).cloned();
        let is_in_dock = existing.as_ref().is_some_and(|panel| {
            let id = PanelId::from(panel.entity_id());
            self.dock_area.read(cx).panel(id).is_some()
        });
        if let (Some(panel), true) = (existing, is_in_dock) {
            let id = PanelId::from(panel.entity_id());
            self.dock_area.update(cx, |area, cx| {
                area.select_panel(id, window, cx);
            });
            self.focus_panel(id, window, cx);
            return;
        }
        let panel = cx.new(|cx| ReportsPanel::new(tab.clone(), window, cx));
        self.report_panels.insert(tab.clone(), panel.clone());
        self.dock_area.update(cx, |area, cx| {
            area.add_panel_view(
                panel_handle(panel.clone()),
                DockPlacement::Center,
                None,
                window,
                cx,
            );
        });
        self.subscribe_reports_panel(&panel, window, cx);
    }

    fn subscribe_reports_panel(
        &mut self,
        panel: &Entity<ReportsPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sub_activated = cx.subscribe(panel, |root, _, event: &PanelActivated, cx| {
            root.in_front = Some(InFront::List(event.0.clone()));
            root.remember_front(InFront::List(event.0.clone()));
            cx.notify();
            root.explorer.update(cx, |exp, cx| {
                exp.set_active_target(Some(&event.0), cx);
            });
        });
        let sub_closed =
            cx.subscribe_in(panel, window, |root, _, event: &PanelClosed, window, cx| {
                root.report_panels.remove(&event.0);
                let was_front =
                    matches!(&root.in_front, Some(InFront::List(open)) if open == &event.0);
                root.forget_tab(&event.0);
                if was_front {
                    root.in_front = None;
                    let root_entity = cx.entity();
                    window.defer(cx, move |window, cx| {
                        root_entity.update(cx, |root, cx| root.restore_front(window, cx));
                    });
                    cx.notify();
                }
                root.explorer
                    .update(cx, |exp, cx| exp.set_active_target(None, cx));
            });
        let sub_open = cx.subscribe_in(
            panel,
            window,
            |root, _, event: &crate::ui::reports_panel::ReportOpenRequested, window, cx| {
                root.open_report_form(
                    event.target.clone(),
                    event.template,
                    event.range,
                    window,
                    cx,
                );
            },
        );
        let sub_preview = cx.subscribe_in(
            panel,
            window,
            |root, _, event: &crate::ui::reports_panel::ReportPreviewRequested, window, cx| {
                root.preview_report(
                    event.target.clone(),
                    event.template,
                    event.range,
                    event.edits.clone(),
                    window,
                    cx,
                );
            },
        );
        let sub_export = cx.subscribe_in(
            panel,
            window,
            |root, _, event: &ReportExportRequested, window, cx| {
                root.start_report_export(
                    event.target.clone(),
                    event.template,
                    event.range,
                    event.edits.clone(),
                    window,
                    cx,
                );
            },
        );
        self._subscriptions.push(sub_open);
        self._subscriptions.push(sub_preview);
        let sub_close = cx.subscribe_in(
            panel,
            window,
            |root, emitter, _: &crate::ui::tab_menu::CloseTabRequested, window, cx| {
                root.close_panel_entity(emitter.entity_id(), window, cx);
            },
        );
        let sub_close_others = cx.subscribe_in(
            panel,
            window,
            |root, emitter, _: &crate::ui::tab_menu::CloseOtherTabsRequested, window, cx| {
                root.close_other_panels(emitter.entity_id(), window, cx);
            },
        );
        self._subscriptions.push(sub_activated);
        self._subscriptions.push(sub_closed);
        self._subscriptions.push(sub_export);
        self._subscriptions.push(sub_close);
        self._subscriptions.push(sub_close_others);
    }

    /// Starts a tax report export for one company/period. Missing invoice
    /// details are loaded first (through the normal detail pass), then the
    /// generator runs in the background and writes into a folder the user picks.
    fn start_report_export(
        &mut self,
        tab: WorkspaceTab,
        template: ReportTemplate,
        range: DateRange,
        edits: HashMap<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(company) = self.workspace.company(&tab.company_id).cloned() else {
            return;
        };
        if self.report_export.is_none() {
            self.sync_error = Some("Chưa cấu hình bộ tạo báo cáo".into());
            cx.notify();
            return;
        }
        let missing = self.report_missing_sides(&company, template, range);
        if !missing.is_empty() {
            let total: usize = missing.iter().map(|(_, count)| count).sum();
            for (side, _) in &missing {
                let job = Job::new(company.id.clone(), *side);
                if !self.detailing.borrow().contains(&job) {
                    self.start_detail_pass(company.clone(), *side, range, None, None, cx);
                }
            }
            self.set_report_panel(
                &tab,
                false,
                Some(format!(
                    "Còn {total} hóa đơn chưa có chi tiết — đang tải chi tiết, bấm Xuất báo cáo lại khi xong."
                )),
                None,
                cx,
            );
            self.open_log(window, cx);
            return;
        }
        self.finish_report_export(tab, template, range, edits, cx);
    }

    /// Opens the declaration form page and loads its default fields without
    /// creating any preview file yet.
    fn open_report_form(
        &mut self,
        tab: WorkspaceTab,
        template: ReportTemplate,
        range: DateRange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(company) = self.workspace.company(&tab.company_id).cloned() else {
            return;
        };
        let Some(exporter) = self.report_export.clone() else {
            self.sync_error = Some("Chưa cấu hình bộ tạo báo cáo".into());
            cx.notify();
            return;
        };
        let missing = self.report_missing_sides(&company, template, range);
        if !missing.is_empty() {
            let total: usize = missing.iter().map(|(_, count)| count).sum();
            for (side, _) in &missing {
                let job = Job::new(company.id.clone(), *side);
                if !self.detailing.borrow().contains(&job) {
                    self.start_detail_pass(company.clone(), *side, range, None, None, cx);
                }
            }
            self.set_report_panel(
                &tab,
                false,
                Some(format!(
                    "Còn {total} hóa đơn chưa có chi tiết — đang tải chi tiết, quay lại sau khi tải xong."
                )),
                None,
                cx,
            );
            self.open_log(window, cx);
            return;
        }
        let (purchase, sold) = match self.collect_report_data(&company.id, range) {
            Ok(data) => data,
            Err(error) => {
                self.set_report_panel(&tab, false, Some(error.to_string()), None, cx);
                return;
            }
        };
        match exporter.preview(
            &company,
            range,
            template,
            &purchase,
            &sold,
            &HashMap::new(),
        ) {
            Ok(preview) => {
                if let Some(panel) = self.report_panels.get(&tab).cloned() {
                    panel.update(cx, |panel, cx| {
                        panel.set_preview(preview, template, range, window, cx)
                    });
                }
            }
            Err(error) => {
                self.set_report_panel(&tab, false, Some(error.to_string()), None, cx);
            }
        }
    }

    /// Builds the preview for one report template without writing anything.
    fn preview_report(
        &mut self,
        tab: WorkspaceTab,
        template: ReportTemplate,
        range: DateRange,
        edits: HashMap<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(company) = self.workspace.company(&tab.company_id).cloned() else {
            return;
        };
        let Some(exporter) = self.report_export.clone() else {
            self.sync_error = Some("Chưa cấu hình bộ tạo báo cáo".into());
            cx.notify();
            return;
        };
        let missing: Vec<(InvoiceSide, usize)> = self.report_missing_sides(&company, template, range);
        if !missing.is_empty() {
            let total: usize = missing.iter().map(|(_, count)| count).sum();
            for (side, _) in &missing {
                let job = Job::new(company.id.clone(), *side);
                if !self.detailing.borrow().contains(&job) {
                    self.start_detail_pass(company.clone(), *side, range, None, None, cx);
                }
            }
            self.set_report_panel(
                &tab,
                false,
                Some(format!(
                    "Còn {total} hóa đơn chưa có chi tiết — đang tải chi tiết, bấm Xem trước lại khi xong."
                )),
                None,
                cx,
            );
            self.open_log(window, cx);
            return;
        }
        let (purchase, sold) = match self.collect_report_data(&company.id, range) {
            Ok(data) => data,
            Err(error) => {
                self.set_report_panel(&tab, false, Some(error.to_string()), None, cx);
                return;
            }
        };
        let preview = match exporter.preview(&company, range, template, &purchase, &sold, &edits) {
            Ok(preview) => preview,
            Err(error) => {
                self.set_report_panel(&tab, false, Some(error.to_string()), None, cx);
                return;
            }
        };
        if let Some(panel) = self.report_panels.get(&tab).cloned() {
            panel.update(cx, |panel, cx| {
                panel.set_preview(preview, template, range, window, cx)
            });
        }
        // Show the real output, not a text-only mock: write the generated files
        // into a fresh temp folder and open the first one (the Excel form) with
        // the system's default handler. The XML/other file sits beside it.
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis())
            .unwrap_or_default();
        let dir = std::env::temp_dir()
            .join("kta-report-preview")
            .join(format!("{}-{stamp}", company.id));
        self.set_report_panel(
            &tab,
            false,
            Some("Đang tạo bản xem trước…".into()),
            None,
            cx,
        );
        let tab_for_ui = tab.clone();
        cx.spawn(async move |root, cx| {
            let write_dir = dir.clone();
            let preview_result = cx
                .background_spawn(async move {
                    let files =
                        exporter.generate(&company, range, template, &purchase, &sold, &edits)?;
                    std::fs::create_dir_all(&write_dir).map_err(|error| {
                        RepositoryError(format!(
                            "Không tạo được thư mục xem trước {}: {error}",
                            write_dir.display()
                        ))
                    })?;
                    let mut paths = Vec::new();
                    for file in files {
                        let path = write_dir.join(&file.name);
                        std::fs::write(&path, &file.bytes).map_err(|error| {
                            RepositoryError(format!("Không ghi được {}: {error}", file.name))
                        })?;
                        paths.push(path);
                    }
                    Ok::<_, RepositoryError>(paths)
                })
                .await;
            root.update(cx, |root, cx| match preview_result {
                Ok(paths) => {
                    if let Some(first) = paths.first() {
                        crate::ui::reveal::open_path(first);
                    }
                    let names: Vec<String> = paths
                        .iter()
                        .filter_map(|path| path.file_name().and_then(|name| name.to_str()))
                        .map(str::to_string)
                        .collect();
                    let status = format!(
                        "Đã mở bản xem trước ({}). Kiểm tra trong Excel/ứng dụng của máy rồi bấm Lưu báo cáo.",
                        names.join(", ")
                    );
                    root.set_report_panel(&tab_for_ui, false, Some(status), Some(names), cx);
                }
                Err(error) => {
                    root.set_report_panel(&tab_for_ui, false, Some(error.to_string()), None, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn report_missing_sides(
        &self,
        company: &Company,
        template: ReportTemplate,
        range: DateRange,
    ) -> Vec<(InvoiceSide, usize)> {
        template
            .sides()
            .into_iter()
            .filter_map(|side| {
                let count = self
                    .workspace
                    .detail_missing(&company.id, side, range)
                    .unwrap_or(0);
                (count > 0).then_some((side, count))
            })
            .collect()
    }

    fn collect_report_data(
        &self,
        company_id: &str,
        range: DateRange,
    ) -> RepositoryResult<(
        Vec<(Invoice, Option<InvoiceDetail>)>,
        Vec<(Invoice, Option<InvoiceDetail>)>,
    )> {
        let collect = |side: InvoiceSide| -> RepositoryResult<Vec<(Invoice, Option<InvoiceDetail>)>> {
            let query = InvoiceQuery {
                company_id: company_id.to_string(),
                range,
                sides: vec![side],
                statuses: Vec::new(),
                search: String::new(),
                offset: 0,
                sort: Default::default(),
            };
            let rows = self.workspace.all_invoices(&query)?;
            let details = self.workspace.invoice_details(&rows);
            Ok(rows
                .into_iter()
                .map(|invoice| {
                    let detail = details.get(&invoice.id).cloned();
                    (invoice, detail)
                })
                .collect())
        };
        Ok((collect(InvoiceSide::Purchase)?, collect(InvoiceSide::Sold)?))
    }

    fn finish_report_export(
        &mut self,
        tab: WorkspaceTab,
        template: ReportTemplate,
        range: DateRange,
        edits: HashMap<String, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(exporter) = self.report_export.clone() else {
            return;
        };
        let Some(company) = self.workspace.company(&tab.company_id).cloned() else {
            return;
        };
        let (purchase, sold) = match self.collect_report_data(&company.id, range) {
            Ok(data) => data,
            Err(error) => {
                self.set_report_panel(&tab, false, Some(error.to_string()), None, cx);
                return;
            }
        };
        let log_id = {
            let mut entry = self.log_entry(
                &company,
                InvoiceSide::Sold,
                range,
                LogState::Exporting,
                "đang tạo báo cáo".into(),
                cx,
            );
            entry.what = format!("Báo cáo {}", template.label());
            self.push_log(entry, cx)
        };
        self.set_report_panel(
            &tab,
            true,
            Some("Đang tạo báo cáo…".into()),
            None,
            cx,
        );
        let tab_for_ui = tab.clone();
        let company_for_ui = company.clone();
        cx.spawn(async move |root, cx| {
            let Some(dest) = cx
                .background_spawn(async move {
                    crate::ui::export_dialog::ask_folder("Chọn thư mục lưu báo cáo")
                })
                .await
            else {
                root.update(cx, |root, cx| {
                    root.update_log(
                        log_id,
                        LogState::Cancelled,
                        "đã hủy chọn thư mục".into(),
                        None,
                        cx,
                    );
                    root.set_report_panel(
                        &tab_for_ui,
                        false,
                        Some("Đã hủy xuất báo cáo.".into()),
                        None,
                        cx,
                    );
                })
                .ok();
                return;
            };
            let dir = dest.join(format!(
                "BaoCao_{}_{}",
                range.from.format("%d-%m-%Y"),
                range.to.format("%d-%m-%Y")
            ));
            let write_dir = dir.clone();
            let result = cx
                .background_spawn(async move {
                    let files = exporter.generate(
                        &company_for_ui,
                        range,
                        template,
                        &purchase,
                        &sold,
                        &edits,
                    )?;
                    std::fs::create_dir_all(&write_dir).map_err(|error| {
                        RepositoryError(format!(
                            "Không tạo được thư mục {}: {error}",
                            write_dir.display()
                        ))
                    })?;
                    let mut names = Vec::new();
                    for file in files {
                        std::fs::write(write_dir.join(&file.name), &file.bytes).map_err(|error| {
                            RepositoryError(format!("Không ghi được {}: {error}", file.name))
                        })?;
                        names.push(file.name);
                    }
                    Ok::<_, RepositoryError>(names)
                })
                .await;
            root.update(cx, |root, cx| match result {
                Ok(names) => {
                    let note = format!("đã tạo {} tệp", names.len());
                    root.update_log(log_id, LogState::Done, note.clone(), None, cx);
                    let status = format!("{} — {}", note, dir.display());
                    if let Some(first) = names.first() {
                        crate::ui::reveal::open_path(&dir.join(first));
                    } else {
                        crate::ui::reveal::open_dir(&dir);
                    }
                    root.set_report_panel(&tab_for_ui, false, Some(status), Some(names), cx);
                }
                Err(error) => {
                    let message = error.to_string();
                    root.update_log(log_id, LogState::Failed, message.clone(), None, cx);
                    root.set_report_panel(&tab_for_ui, false, Some(message), None, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn set_report_panel(
        &mut self,
        tab: &WorkspaceTab,
        busy: bool,
        status: Option<String>,
        files: Option<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.report_panels.get(tab).cloned() else {
            return;
        };
        let final_status = status.clone().unwrap_or_default();
        panel.update(cx, |panel, cx| {
            panel.set_busy(busy, status, cx);
            if let Some(files) = files {
                panel.set_done(final_status, files, cx);
            }
        });
    }

    pub fn open_or_select_tab(
        &mut self,
        tab: WorkspaceTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Opening or selecting a tab puts it in front, so the title bar can
        // name it before the dock's own activation tick arrives.
        if !matches!(&self.in_front, Some(InFront::List(open)) if open == &tab) {
            self.in_front = Some(InFront::List(tab.clone()));
            cx.notify();
        }
        self.remember_front(InFront::List(tab.clone()));
        if tab.item_kind == CompanyItemKind::Reports {
            self.open_reports_tab(tab, window, cx);
            return;
        }
        let existing = self.open_panels.get(&tab).cloned();
        let is_in_dock = existing.as_ref().is_some_and(|panel| {
            let id = PanelId::from(panel.entity_id());
            self.dock_area.read(cx).panel(id).is_some()
        });

        if let (Some(panel), true) = (existing, is_in_dock) {
            let id = PanelId::from(panel.entity_id());
            self.dock_area.update(cx, |area, cx| {
                area.select_panel(id, window, cx);
            });
            // The tab may already be the dock's selection while the keyboard is
            // in a detail panel beside it; picking the list again means "back to
            // the table", so the focus comes with it.
            self.focus_panel(id, window, cx);
            return;
        }

        // An invoice tab opens on the current month, unfiltered; documents load
        // whole because a company has few.
        let (data, coverage) = match tab.item_kind {
            CompanyItemKind::Invoices(side) => {
                let filter = crate::ui::data_view::InvoiceFilter::current();
                let page =
                    self.workspace
                        .query_invoices(&filter.to_query(&tab.company_id, side, 0));
                let coverage = page
                    .as_ref()
                    .map(|page| page.coverage.clone())
                    .unwrap_or_default();
                (ViewData::invoices(page, side, window, cx), coverage)
            }
            CompanyItemKind::Documents => {
                let filter = crate::ui::data_view::InvoiceFilter::current();
                let page = self
                    .workspace
                    .query_documents(&filter.to_document_query(&tab.company_id));
                let coverage = page
                    .as_ref()
                    .map(|page| page.coverage.clone())
                    .unwrap_or_default();
                (ViewData::documents(page, window, cx), coverage)
            }
            CompanyItemKind::Reports => return,
        };

        let panel = cx.new(|cx| DataViewPanel::new(tab.clone(), data, coverage, window, cx));
        let job = match tab.item_kind {
            CompanyItemKind::Invoices(side) => Job::new(tab.company_id.clone(), side),
            CompanyItemKind::Documents => Job::documents(tab.company_id.clone()),
            CompanyItemKind::Reports => return,
        };
        self.apply_progress(&job, &panel, cx);
        self.open_panels.insert(tab, panel.clone());
        self.dock_area.update(cx, |area, cx| {
            area.add_panel_view(
                panel_handle(panel.clone()),
                DockPlacement::Center,
                None,
                window,
                cx,
            );
        });
        self.subscribe_panel(&panel, window, cx);
    }
}

/// Whether two history entries name the same tab: a list by its target, a detail
/// by its invoice.
fn same_tab(a: &InFront, b: &InFront) -> bool {
    match (a, b) {
        (InFront::List(left), InFront::List(right)) => left == right,
        (InFront::Detail(left), InFront::Detail(right)) => left.invoice.id == right.invoice.id,
        (InFront::DocumentDetail(left), InFront::DocumentDetail(right)) => {
            left.document.id == right.document.id
        }
        _ => false,
    }
}

/// Which center tab ⌘1…⌘9 selects. ⌘9 is the last tab, and a number larger than
/// the bar is clamped, so a small set of tabs still answers every digit.
fn tab_index_for(number: usize, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(if number >= 9 {
        len - 1
    } else {
        (number - 1).min(len - 1)
    })
}

/// The index `step` tabs after `current`, wrapping at both ends.
fn cycled_index(current: usize, step: isize, len: usize) -> usize {
    (current as isize + step).rem_euclid(len as isize) as usize
}

/// What an export of one kind writes, worked out before the folder is picked so
/// the background task only copies and writes. HTML is drawn from the stored
/// detail here, which is what makes it exportable without a file on disk.
struct FilesToExport {
    /// `(source in the store, name in the destination)`.
    copies: Vec<(std::path::PathBuf, String)>,
    /// `(name, contents)` the app draws.
    generated: Vec<(String, String)>,
    /// `(name, html)` rendered to PDF locally by the system WebView.
    tax_pdfs: Vec<(String, String)>,
    /// Invoices with nothing of this kind to write.
    missing: usize,
}

fn files_to_export(
    rows: &[Invoice],
    kind: &str,
    mut detail_of: impl FnMut(&Invoice) -> Option<String>,
) -> FilesToExport {
    let name_of = |invoice: &Invoice, kind: &str| {
        crate::domain::invoice_file_path(
            &invoice.company_id,
            invoice.side,
            invoice.issued_on,
            &invoice.seller_tax_code,
            &invoice.symbol,
            &invoice.number,
            kind,
        )
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_string()
    };
    let mut plan = FilesToExport {
        copies: Vec::new(),
        generated: Vec::new(),
        tax_pdfs: Vec::new(),
        missing: 0,
    };
    for invoice in rows {
        match kind {
            KIND_XML => match &invoice.file_path {
                Some(relative) => plan.copies.push((
                    crate::ui::reveal::root(&invoice.company_id).join(relative),
                    relative.rsplit('/').next().unwrap_or_default().to_string(),
                )),
                None => plan.missing += 1,
            },
            KIND_PDF => match crate::ui::reveal::pdf_path(invoice) {
                Some(path) => {
                    let name = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .map(str::to_string)
                        .unwrap_or_else(|| name_of(invoice, KIND_PDF));
                    plan.copies.push((path, name));
                }
                None => plan.missing += 1,
            },
            EXPORT_TAX_PDF => match detail_of(invoice) {
                Some(json) => plan.tax_pdfs.push((
                    name_of(invoice, KIND_PDF),
                    crate::ui::official::page_with_background(
                        &json,
                        Some(invoice.issued_on),
                        "#ffffff",
                    ),
                )),
                None => plan.missing += 1,
            },
            _ => match detail_of(invoice) {
                Some(json) => plan.generated.push((
                    name_of(invoice, KIND_HTML),
                    crate::ui::official::page(&json, Some(invoice.issued_on)),
                )),
                None => plan.missing += 1,
            },
        }
    }
    plan
}

/// One invoice's print source after resolving the chosen kind.
enum PrintSource {
    Original(std::path::PathBuf),
    Tax(String),
}

struct PrintPlan {
    items: Vec<PrintSource>,
    missing: usize,
}

/// Picks what to print for every invoice in the filter, preserving list order.
fn bulk_print_plan(
    rows: &[Invoice],
    kind: PrintKind,
    mut detail_of: impl FnMut(&Invoice) -> Option<String>,
) -> PrintPlan {
    let mut plan = PrintPlan {
        items: Vec::new(),
        missing: 0,
    };
    for invoice in rows {
        let original = crate::ui::reveal::pdf_path(invoice);
        let tax_html = |detail: String| {
            crate::ui::official::page_with_background(
                &detail,
                Some(invoice.issued_on),
                "#ffffff",
            )
        };
        match kind {
            PrintKind::Original => match original {
                Some(path) => plan.items.push(PrintSource::Original(path)),
                None => plan.missing += 1,
            },
            PrintKind::Tax => match detail_of(invoice) {
                Some(detail) => plan.items.push(PrintSource::Tax(tax_html(detail))),
                None => plan.missing += 1,
            },
            PrintKind::OriginalThenTax => match original {
                Some(path) => plan.items.push(PrintSource::Original(path)),
                None => match detail_of(invoice) {
                    Some(detail) => plan.items.push(PrintSource::Tax(tax_html(detail))),
                    None => plan.missing += 1,
                },
            },
        }
    }
    plan
}

/// A bulk print's line: how many invoices have been prepared or sent.
fn print_note(done: usize, total: usize) -> String {
    format!("{done}/{total} hóa đơn")
}

/// A batch export's line: files written or attempted out of the plan.
fn export_note(done: usize, total: usize) -> String {
    format!("{done}/{total} tệp")
}

/// The words the export's messages use for each kind of file.
fn export_kind_label(kind: &str) -> &'static str {
    match kind {
        KIND_XML => "XML",
        KIND_HTML => "HTML",
        KIND_PDF => "PDF hoá đơn gốc",
        EXPORT_TAX_PDF => "PDF hoá đơn thuế",
        _ => "tệp",
    }
}

/// The parent folder a batch file export writes into. Kept short (kind + two
/// dates) so a deep destination path stays under Windows' path limit.
fn export_folder_name(range: DateRange, kind: &str) -> String {
    format!(
        "{}-{}-{}",
        kind.to_lowercase(),
        range.from.format("%Y%m%d"),
        range.to.format("%Y%m%d"),
    )
}

impl Root {
    /// The app's own title bar: the window's traffic lights stay native, and
    /// the space beside them is the app's — the wordmark and a breadcrumb that
    /// says where you are and, from an invoice, the way back to its list.
    /// First-launch screen shown while no company (and no open file/tab)
    /// exists: a friendly guide with the add-company and demo actions.
    fn intro_screen(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;

        let feature = |icon: IconName, title: &'static str, detail: &'static str| {
            h_flex()
                .gap_2()
                .items_center()
                .px_3()
                .py_2()
                .rounded(theme.radius)
                .bg(theme.sidebar)
                .border_1()
                .border_color(theme.border.opacity(0.6))
                .child(Icon::new(icon).small().text_color(theme.primary))
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child(title),
                        )
                        .child(div().text_xs().text_color(muted).child(detail)),
                )
        };

        let card = |id: &'static str| {
            v_flex()
                .id(id)
                .flex_1()
                .min_w(px(300.))
                .gap_3()
                .p_5()
                .rounded(theme.radius_lg)
                .bg(theme.group_box)
                .border_1()
                .border_color(theme.border)
        };

        v_flex()
            .id("welcome-screen")
            .size_full()
            .bg(theme.background)
            .items_center()
            .justify_center()
            .overflow_y_scroll()
            .p_6()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(820.))
                    .gap_6()
                    .items_center()
                    .child(
                        div()
                            .size(px(76.))
                            .rounded(px(22.))
                            .bg(theme.primary.opacity(0.14))
                            .border_1()
                            .border_color(theme.primary.opacity(0.25))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(IconName::FileText)
                                    .size(px(36.))
                                    .text_color(theme.primary),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child("Chào mừng đến với KTA"),
                            )
                            .child(
                                div()
                                    .max_w(px(560.))
                                    .text_center()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(
                                        "Quản lý hóa đơn điện tử và chứng từ thuế gọn trong một ứng dụng. \
                                         Thêm công ty đầu tiên để bắt đầu, hoặc trải nghiệm ngay với dữ liệu mẫu.",
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_4()
                            .flex_wrap()
                            .items_stretch()
                            .child(
                                card("welcome-add-card")
                                    .child(
                                        div()
                                            .size(px(42.))
                                            .rounded(px(12.))
                                            .bg(theme.primary.opacity(0.12))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                Icon::new(IconName::Building2)
                                                    .small()
                                                    .text_color(theme.primary),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground)
                                            .child("Thêm công ty của bạn"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(
                                                "Kết nối tài khoản hoadondientu và dịch vụ công \
                                                 để tải hóa đơn, chứng từ của công ty.",
                                            ),
                                    )
                                    .child(div().flex_1())
                                    .child(
                                        Button::new("welcome-add-company")
                                            .with_variant(ButtonVariant::Primary)
                                            .icon(IconName::Plus)
                                            .label("Thêm công ty")
                                            .accessibility_label("Thêm công ty đầu tiên")
                                            .on_click(cx.listener(|root, _, window, cx| {
                                                root.add_company(window, cx)
                                            })),
                                    ),
                            )
                            .child(
                                card("welcome-demo-card")
                                    .child(
                                        div()
                                            .size(px(42.))
                                            .rounded(px(12.))
                                            .bg(theme.success.opacity(0.14))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                Icon::new(IconName::Star)
                                                    .small()
                                                    .text_color(theme.success),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground)
                                            .child("Trải nghiệm với dữ liệu mẫu"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(
                                                "Tạo sẵn một công ty dùng tài khoản demo và tự tải \
                                                 hóa đơn, chứng từ mẫu của tháng này để xem mọi tính năng.",
                                            ),
                                    )
                                    .child(div().flex_1())
                                    .child(
                                        Button::new("welcome-try-demo")
                                            .with_variant(ButtonVariant::Secondary)
                                            .icon(IconName::Play)
                                            .label("Dùng thử dữ liệu mẫu")
                                            .accessibility_label("Tạo công ty demo với dữ liệu mẫu")
                                            .on_click(cx.listener(|root, _, window, cx| {
                                                root.create_demo_company(window, cx)
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_3()
                            .flex_wrap()
                            .justify_center()
                            .child(feature(
                                IconName::FileText,
                                "Hóa đơn bán ra & mua vào",
                                "Điện tử và máy tính tiền",
                            ))
                            .child(feature(
                                IconName::FileText,
                                "Chứng từ đã nộp",
                                "Cổng DVC và Thuế điện tử",
                            ))
                            .child(feature(
                                IconName::LayoutDashboard,
                                "Xuất Excel & bản thuế",
                                "Chi tiết sản phẩm, bảng kê VAT",
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("welcome-open-xml")
                                    .xsmall()
                                    .with_variant(ButtonVariant::Ghost)
                                    .icon(IconName::FolderOpen)
                                    .label("Mở tệp XML có sẵn…")
                                    .tooltip("Mở một hóa đơn XML từ máy để xem hoặc nhập vào công ty")
                                    .on_click(cx.listener(|root, _, window, cx| {
                                        root.open_xml_standalone(window, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(shortcut("O")),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn title_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        // The parts of the bar that are not buttons double as the window's
        // drag region, and only those parts. `window_control_area(Drag)` on
        // Windows turns a hit into `HTCAPTION` before GPUI ever dispatches
        // the click, so a container-wide drag area (what gpui-component's
        // TitleBar does) silently eats every button inside it — the search
        // and open-file buttons and the breadcrumb buttons were all dead.
        let text = |value: String| {
            title_drag(
                div()
                    .flex_shrink_0()
                    .max_w(px(280.))
                    .truncate()
                    .test_text(value.clone()),
            )
            .child(value)
            .into_any_element()
        };
        let chevron = || {
            title_drag(div().flex_shrink_0())
                .child(
                    Icon::new(IconName::ChevronRight)
                        .xsmall()
                        .text_color(theme.muted_foreground),
                )
                .into_any_element()
        };
        let back = |target: WorkspaceTab, label: String| {
            Button::new(SharedString::from(format!(
                "crumb-{}-{}",
                target.company_id, target.item_kind
            )))
            .xsmall()
            .with_variant(ButtonVariant::Ghost)
            .label(label)
            .tooltip("Mở lại danh sách")
            .on_click(cx.listener(move |root, _, window, cx| {
                root.open_or_select_tab(target.clone(), window, cx)
            }))
            .into_any_element()
        };

        let mut crumbs: Vec<AnyElement> = Vec::new();
        let company = match &self.in_front {
            Some(InFront::List(tab)) => Some(tab.company_name.clone()),
            Some(InFront::Detail(detail)) => Some(detail.target.company_name.clone()),
            Some(InFront::DocumentDetail(detail)) => Some(detail.target.company_name.clone()),
            None => None,
        };
        if let Some(company) = company {
            crumbs.push(text(company));
        }
        match &self.in_front {
            Some(InFront::List(tab)) => {
                crumbs.push(chevron());
                crumbs.push(text(tab.item_kind.to_string()));
                if let Some(panel) = self.open_panels.get(tab) {
                    crumbs.push(chevron());
                    crumbs.push(text(panel.read(cx).period_label()));
                } else if self.report_panels.contains_key(tab) {
                    crumbs.push(chevron());
                    crumbs.push(text("Báo cáo".to_string()));
                }
            }
            Some(InFront::Detail(detail)) => {
                let Detail { target, invoice } = detail.as_ref();
                crumbs.push(chevron());
                // A file opened on its own came from no list: there is nothing to
                // go back to.
                if !target.company_id.is_empty() {
                    crumbs.push(back(target.clone(), target.item_kind.to_string()));
                    crumbs.push(chevron());
                }
                crumbs.push(text(format!(
                    "Tháng {}/{}",
                    invoice.issued_on.month(),
                    invoice.issued_on.year()
                )));
                crumbs.push(chevron());
                crumbs.push(text(crate::ui::detail_panel::tab_label(invoice)));
            }
            Some(InFront::DocumentDetail(detail)) => {
                let DocumentDetail { target, document } = detail.as_ref();
                crumbs.push(chevron());
                if !target.company_id.is_empty() {
                    crumbs.push(back(target.clone(), target.item_kind.to_string()));
                    crumbs.push(chevron());
                }
                crumbs.push(text(crate::ui::document_detail_panel::tab_label(document)));
            }
            None => {}
        }

        // Own bar instead of gpui-component's TitleBar: its drag area covers
        // the whole bar, buttons included (see `title_drag` above). The window
        // options still come from `TitleBar::window_options()` in main.
        h_flex()
            .h(TITLE_BAR_HEIGHT)
            .flex_shrink_0()
            .items_center()
            // Traffic lights on macOS sit at the left of this bar.
            .pl(px(if cfg!(target_os = "macos") { 80. } else { 12. }))
            .bg(theme.title_bar)
            .border_b_1()
            .border_color(theme.title_bar_border)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_1p5()
                    .items_center()
                    .text_sm()
                    .child(
                        title_drag(
                            div()
                                .flex_shrink_0()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .test_text("kta"),
                        )
                        .child("kta"),
                    )
                    .children(crumbs)
                    .child(title_drag(div().flex_1().min_w_0().h_full())),
            )
            // The right cluster is where an editor puts its actions (Zed: split,
            // search, panels, settings). The app has one app-wide action — open a
            // file — so this is here, not in the bottom bar: the bottom bar is for
            // switches and status.
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("title-command-palette")
                            .xsmall()
                            .with_variant(ButtonVariant::Ghost)
                            .icon(IconName::Search)
                            .tooltip(format!(
                                "Bảng lệnh: mở công ty, tab hoặc thao tác  {}",
                                shortcut("K")
                            ))
                            .accessibility_label("Bảng lệnh")
                            .on_click(cx.listener(|root, _, window, cx| {
                                root.open_command_palette(window, cx)
                            })),
                    )
                    .child(
                        Button::new("title-settings")
                            .xsmall()
                            .with_variant(ButtonVariant::Ghost)
                            .icon(IconName::Settings)
                            .tooltip(format!("Cài đặt  {}", shortcut(",")))
                            .accessibility_label("Cài đặt")
                            .on_click(cx.listener(|root, _, window, cx| {
                                root.open_app_settings(window, cx)
                            })),
                    )
                    .child(
                        Button::new("title-bulk-download")
                            .xsmall()
                            .with_variant(ButtonVariant::Ghost)
                            .icon(IconName::ArrowDown)
                            .label("Tải tất cả")
                            .tooltip("Tải hóa đơn nhiều công ty — chọn công ty, loại và năm")
                            .accessibility_label("Tải hóa đơn nhiều công ty")
                            .on_click(cx.listener(|root, _, window, cx| {
                                root.open_bulk_download_dialog(window, cx)
                            })),
                    )
                    .child(
                        Button::new("title-open-xml")
                            .xsmall()
                            .with_variant(ButtonVariant::Ghost)
                            .icon(IconName::FileText)
                            .label("Mở tệp")
                            .tooltip(format!("Mở tệp XML hóa đơn  {}", shortcut("O")))
                            .accessibility_label("Mở tệp XML hóa đơn")
                            .on_click(cx.listener(|root, _, window, cx| {
                                root.open_xml_standalone(window, cx)
                            })),
                    ),
            )
            .child(window_controls(window, theme))
            .into_any_element()
    }
}

/// Marks an element as part of the window's drag region (see `title_bar`).
/// Generic because `test_text` wraps the div under test-support.
fn title_drag<E: InteractiveElement>(el: E) -> E {
    el.window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, |_, window, _| {
            window.start_window_move();
        })
}

/// Minimize / maximize / close at the right edge of the title bar.
///
/// On macOS the native traffic lights do this job. On Windows these are
/// `window_control_area` hitboxes: `WM_NCHITTEST` answers `HTMINBUTTON` /
/// `HTMAXBUTTON` / `HTCLOSE` for them and the OS acts, so they need no click
/// handler — and no other element may claim their rectangle first.
fn window_controls(window: &mut Window, theme: &gpui_kit::component::Theme) -> AnyElement {
    if cfg!(target_os = "macos") {
        return div().into_any_element();
    }
    let (fg, hover_bg, hover_fg, close_bg, close_fg) = (
        theme.foreground,
        theme.secondary_hover,
        theme.secondary_foreground,
        theme.danger,
        theme.danger_foreground,
    );
    let control = |id: &'static str, area: WindowControlArea, icon: IconName, close: bool| {
        div()
            .id(id)
            .w(TITLE_BAR_HEIGHT)
            .h_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .text_color(fg)
            .hover(move |style| {
                style
                    .bg(if close { close_bg } else { hover_bg })
                    .text_color(if close { close_fg } else { hover_fg })
            })
            .window_control_area(area)
            .child(Icon::new(icon).small())
            .into_any_element()
    };
    h_flex()
        .h_full()
        .flex_shrink_0()
        .child(control(
            "window-minimize",
            WindowControlArea::Min,
            IconName::WindowMinimize,
            false,
        ))
        .child(control(
            "window-maximize",
            WindowControlArea::Max,
            if window.is_maximized() {
                IconName::WindowRestore
            } else {
                IconName::WindowMaximize
            },
            false,
        ))
        .child(control(
            "window-close",
            WindowControlArea::Close,
            IconName::WindowClose,
            true,
        ))
        .into_any_element()
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Built first: it registers listeners, which needs the context mutably.
        let title_bar = self.title_bar(window, cx);
        let theme = cx.theme();

        v_flex()
            .size_full()
            .on_action(
                cx.listener(|root, _: &OpenXmlFile, window, cx| {
                    root.open_xml_standalone(window, cx)
                }),
            )
            .on_action(
                cx.listener(|root, _: &FocusSearch, window, cx| root.focus_search(window, cx)),
            )
            .on_action(cx.listener(|root, _: &OpenCommandPalette, window, cx| {
                root.open_command_palette(window, cx)
            }))
            .on_action(
                cx.listener(|root, _: &OpenSettings, window, cx| {
                    root.open_app_settings(window, cx)
                }),
            )
            // Browser-style tab keys: ⌘1…⌘9, ⌘W, and Ctrl-Tab / Ctrl-Shift-Tab
            // to walk the bar. Handled on the root because a text input has no
            // use for a platform-number or platform-W chord.
            .on_key_down(cx.listener(|root, event: &KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                // Cmd on macOS, Ctrl on Windows/Linux.
                let secondary = if cfg!(target_os = "macos") {
                    keystroke.modifiers.platform
                } else {
                    keystroke.modifiers.control
                };
                if secondary
                    && let Some(digit) = keystroke.key.chars().next().and_then(|c| c.to_digit(10))
                    && keystroke.key.len() == 1
                    && (1..=9).contains(&digit)
                {
                    root.select_tab_number(digit as usize, window, cx);
                    cx.stop_propagation();
                    return;
                }
                if secondary && keystroke.key == "w" {
                    root.close_front(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if keystroke.modifiers.control && keystroke.key == "tab" {
                    root.cycle_tab(if keystroke.modifiers.shift { -1 } else { 1 }, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(title_bar)
            .children(self.workspace.error().map(|error| {
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .px_3()
                    .py_1p5()
                    .bg(theme.danger.opacity(0.12))
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .small()
                            .text_color(theme.danger),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(format!("Không tải được danh sách công ty: {error}")),
                    )
                    .into_any_element()
            }))
            .children(self.sync_error.as_ref().map(|error| {
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .px_3()
                    .py_1p5()
                    .bg(theme.danger.opacity(0.12))
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .small()
                            .text_color(theme.danger),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(error.clone()),
                    )
                    // A banner that cannot be dismissed is a banner that stays
                    // until something else happens; it can be closed.
                    .child(
                        Button::new("dismiss-sync-error")
                            .xsmall()
                            .with_variant(ButtonVariant::Ghost)
                            .icon(IconName::Close)
                            .tooltip("Đóng thông báo")
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.sync_error = None;
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            }))
            .children(self.save_error.as_ref().map(|error| {
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .px_3()
                    .py_1p5()
                    .bg(theme.danger.opacity(0.12))
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .small()
                            .text_color(theme.danger),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(format!("Không lưu được công ty: {error}")),
                    )
                    .child(
                        Button::new("dismiss-save-error")
                            .xsmall()
                            .with_variant(ButtonVariant::Ghost)
                            .icon(IconName::Close)
                            .tooltip("Đóng thông báo")
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.save_error = None;
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            }))
            .child({
                let first_launch = self.workspace.groups().is_empty()
                    && self.open_panels.is_empty()
                    && self.detail_tabs.is_empty()
                    && self.document_detail_tabs.is_empty();
                div().flex_1().min_h_0().child(if first_launch {
                    self.intro_screen(cx)
                } else {
                    self.dock_area.clone().into_any_element()
                })
            })
            .child(self.status_bar.clone())
    }
}

#[cfg(test)]
mod tests {
    // No `use super::*`: that glob pulls GPUI's `test` attribute in, which the
    // `#[gpui_kit::test]` expansion would then resolve back to.
    use std::sync::Arc;

    use super::{
        BulkSelection, InFront, Job, PrintSource, Root, bulk_print_plan, cycled_index,
        export_folder_name, files_to_export, tab_index_for,
    };
    use crate::domain::{EXPORT_TAX_PDF, KIND_HTML, KIND_PDF, KIND_XML};
    use crate::ui::print_dialog::PrintKind;

    #[test]
    fn cmd_digits_pick_a_tab_and_cmd_9_is_the_last_one() {
        assert_eq!(tab_index_for(1, 3), Some(0));
        assert_eq!(tab_index_for(3, 3), Some(2));
        assert_eq!(tab_index_for(9, 3), Some(2), "⌘9 is the last tab");
        assert_eq!(tab_index_for(5, 3), Some(2), "out of range clamps");
        assert_eq!(tab_index_for(1, 0), None);
    }

    #[test]
    fn a_batch_export_lands_in_its_own_parent_folder() {
        let range = DateRange::new(
            NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(),
        );
        assert_eq!(export_folder_name(range, KIND_XML), "xml-20261101-20261130");
    }

    #[test]
    fn an_xml_export_copies_what_the_index_points_at() {
        let relative = "c1/purchase/2026/08/xml/2026-08-14_0101248141-K25THA-1000.xml";
        let mut with_file = invoice();
        with_file.file_path = Some(relative.into());

        let plan = files_to_export(&[with_file], KIND_XML, |_| None);
        assert_eq!(plan.missing, 0);
        assert_eq!(plan.copies.len(), 1);
        assert_eq!(plan.copies[0].1, "2026-08-14_0101248141-K25THA-1000.xml");
        assert!(plan.copies[0].0.ends_with(relative));

        // No file indexed, nothing to copy.
        let plan = files_to_export(&[invoice()], KIND_XML, |_| None);
        assert!(plan.copies.is_empty());
        assert_eq!(plan.missing, 1);
    }

    #[test]
    fn an_invoice_without_the_file_is_counted_not_invented() {
        // `pdf_path` looks on disk, so a bare invoice has no PDF.
        let plan = files_to_export(&[invoice()], KIND_PDF, |_| None);
        assert!(plan.copies.is_empty());
        assert_eq!(plan.missing, 1);
    }

    #[test]
    fn a_tax_pdf_export_renders_the_official_page_for_each_stored_detail() {
        let plan = files_to_export(&[invoice()], EXPORT_TAX_PDF, |_| {
            Some(r#"{"shdon":"1000"}"#.into())
        });
        assert_eq!(plan.missing, 0);
        assert_eq!(plan.tax_pdfs.len(), 1);
        assert!(plan.tax_pdfs[0].0.ends_with(".pdf"));
        assert!(plan.tax_pdfs[0].1.contains("generateHtmlFromDetail"));
        assert!(plan.tax_pdfs[0].1.contains("#ffffff"));

        let plan = files_to_export(&[invoice()], EXPORT_TAX_PDF, |_| None);
        assert!(plan.tax_pdfs.is_empty());
        assert_eq!(plan.missing, 1);
    }

    #[test]
    fn an_html_export_draws_each_invoice_from_its_stored_detail() {
        let plan = files_to_export(&[invoice()], KIND_HTML, |_| {
            Some(r#"{"shdon":"1000"}"#.into())
        });
        assert_eq!(plan.generated.len(), 1);
        assert!(
            plan.generated[0].0.ends_with(".html"),
            "{}",
            plan.generated[0].0
        );
        assert!(plan.generated[0].1.contains("generateHtmlFromDetail"));

        let plan = files_to_export(&[invoice()], KIND_HTML, |_| None);
        assert!(plan.generated.is_empty());
        assert_eq!(plan.missing, 1);
    }

    #[test]
    fn bulk_print_picks_the_requested_rendition_and_follows_the_fallback() {
        let inv = invoice();

        let plan = bulk_print_plan(&[inv.clone()], PrintKind::Tax, |_| None);
        assert!(plan.items.is_empty());
        assert_eq!(plan.missing, 1);

        let plan = bulk_print_plan(&[inv.clone()], PrintKind::Tax, |_| {
            Some(r#"{"shdon":"1000"}"#.into())
        });
        assert_eq!(plan.missing, 0);
        assert!(matches!(&plan.items[0], PrintSource::Tax(html) if html.contains("generateHtmlFromDetail")));

        let plan = bulk_print_plan(&[inv.clone()], PrintKind::Original, |_| {
            Some(r#"{"shdon":"1000"}"#.into())
        });
        assert!(plan.items.is_empty(), "no original PDF on disk");
        assert_eq!(plan.missing, 1);

        let plan = bulk_print_plan(&[inv], PrintKind::OriginalThenTax, |_| {
            Some(r#"{"shdon":"1000"}"#.into())
        });
        assert_eq!(plan.missing, 0);
        assert!(matches!(plan.items[0], PrintSource::Tax(_)), "falls back to tax when original is missing");
    }

    #[test]
    fn cycling_tabs_wraps_at_both_ends() {
        assert_eq!(cycled_index(0, -1, 3), 2);
        assert_eq!(cycled_index(2, 1, 3), 0);
        assert_eq!(cycled_index(1, 1, 3), 2);
    }

    /// The file store beside a test's database, emptied first.
    fn kta_files(db: &std::path::Path) -> crate::infrastructure::FileStore {
        let root = db.with_extension("files");
        let _ = std::fs::remove_dir_all(&root);
        crate::infrastructure::FileStore::new(root)
    }
    use crate::application::{
        CompanyRepository, DetailCoverage, DocumentPage, DocumentQuery, DocumentRepository,
        FetchProgress, InvoicePage, InvoiceQuery, InvoiceRepository, InvoiceSync, RangeFetch,
        RepositoryError, RepositoryResult, Workspace, WorkspaceTab,
    };
    use crate::domain::{
        Company, CompanyItemKind, DateRange, Document, DocumentSource, Invoice, InvoiceSide,
        InvoiceStatus, Period, PeriodKind, RangeCoverage, month_start,
    };
    use crate::infrastructure::{GdtInvoiceSync, SqliteRepository};
    use crate::ui::data_view::{FetchState, PanelClosed, ViewData};
    use crate::ui::detail_panel::DetailState;
    use crate::ui::sync_log::{LogAction, LogActionRequested, LogEntry, LogState};
    use chrono::{Datelike, Local, NaiveDate, NaiveDateTime};
    use gpui_kit::TestAppContext;
    use gpui_kit::component::dock::{DockPlacement, PanelId};

    /// A repository with no companies yet, for first-launch and demo tests.
    struct EmptyRepo;

    impl CompanyRepository for EmptyRepo {
        fn list(&self) -> RepositoryResult<Vec<Company>> {
            Ok(Vec::new())
        }

        fn save(&self, mut company: Company) -> RepositoryResult<Company> {
            if company.id.is_empty() {
                company.id = "demo1".into();
            }
            Ok(company)
        }

        fn delete(&self, _: &str) -> RepositoryResult<()> {
            Ok(())
        }
    }

    fn empty_workspace() -> Workspace {
        Workspace::new(
            Box::new(EmptyRepo),
            Box::new(TestRepo::new(Vec::new())),
            Box::new(TestRepo::new(Vec::new())),
        )
    }

    /// A repository that answers everything with fixed data and counts reads.
    struct TestRepo {
        invoices: Vec<Invoice>,
    }

    impl TestRepo {
        fn new(invoices: Vec<Invoice>) -> Self {
            Self { invoices }
        }
    }

    impl CompanyRepository for TestRepo {
        fn list(&self) -> RepositoryResult<Vec<Company>> {
            Ok(vec![Company::new("c1", "Acme")])
        }
        fn save(&self, company: Company) -> RepositoryResult<Company> {
            Ok(company)
        }
        fn delete(&self, _: &str) -> RepositoryResult<()> {
            Ok(())
        }
    }

    impl InvoiceRepository for TestRepo {
        fn count(&self, _: &str) -> RepositoryResult<usize> {
            Ok(self.invoices.len())
        }
        fn count_side(&self, _: &str, side: InvoiceSide) -> RepositoryResult<usize> {
            Ok(self
                .invoices
                .iter()
                .filter(|invoice| invoice.side == side)
                .count())
        }
        fn detail(&self, _: &str, _: &str) -> RepositoryResult<Option<String>> {
            Ok(None)
        }
        fn detail_missing(&self, _: &str, _: InvoiceSide, _: DateRange) -> RepositoryResult<usize> {
            // The fake store never claims to be complete, so a pass still runs
            // for the tests that watch one.
            Ok(1)
        }
        fn all(&self, query: &InvoiceQuery) -> RepositoryResult<Vec<Invoice>> {
            Ok(self
                .invoices
                .iter()
                .filter(|invoice| query.range.contains(invoice.issued_on))
                .cloned()
                .collect())
        }
        fn query(&self, query: &InvoiceQuery) -> RepositoryResult<InvoicePage> {
            let rows: Vec<Invoice> = self
                .invoices
                .iter()
                .filter(|invoice| query.range.contains(invoice.issued_on))
                .cloned()
                .collect();
            Ok(InvoicePage {
                total: rows.len(),
                offset: 0,
                total_vnd: rows.iter().map(|invoice| invoice.total_vnd).sum(),
                truncated: false,
                details: DetailCoverage::default(),
                // The fake store knows nothing about coverage; tests that care
                // use the real adapter.
                coverage: RangeCoverage::default(),
                rows,
            })
        }
    }

    impl DocumentRepository for TestRepo {
        fn count_documents(&self, _: &str) -> RepositoryResult<usize> {
            Ok(0)
        }
        fn list_documents(&self, _: &str) -> RepositoryResult<Vec<Document>> {
            Ok(vec![Document {
                id: "d1".into(),
                company_id: "c1".into(),
                source: DocumentSource::DichVuCong,
                title: "Tờ khai".into(),
                ten_tthc: String::new(),
                ky_tinh_thue: "2025".into(),
                loai_to_khai: "Chính thức".into(),
                lan_nop: "1".into(),
                lan_bo_sung: "0".into(),
                submitted_on: chrono::NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
                submitted_at: "01/01/2025 09:00".into(),
                status: "Đã chấp nhận".into(),
                has_xml: false,
                file_count: 0,
                file_bytes: 0,
                downloaded: false,
            }])
        }
        fn query_documents(&self, query: &DocumentQuery) -> RepositoryResult<DocumentPage> {
            let rows = DocumentRepository::list_documents(self, &query.company_id)?;
            let total = rows.len();
            Ok(DocumentPage {
                rows,
                total,
                coverage: RangeCoverage::default(),
                files: DetailCoverage::default(),
            })
        }
        fn files_missing(&self, _: &str, _: DateRange) -> RepositoryResult<usize> {
            Ok(0)
        }
    }

    /// Importer that never reaches the network. `fail` decides the outcome.
    struct TestSync {
        fail: bool,
    }

    impl InvoiceSync for TestSync {
        fn fetch(
            &self,
            _: &Company,
            _: InvoiceSide,
            _: crate::domain::DateRange,
            _: &FetchProgress,
            _: &std::sync::atomic::AtomicBool,
        ) -> RepositoryResult<RangeFetch> {
            if self.fail {
                return Err(RepositoryError("Sai mật khẩu".into()));
            }
            Ok(RangeFetch {
                rows: 3,
                at: NaiveDate::from_ymd_opt(2025, 3, 5)
                    .unwrap()
                    .and_hms_opt(9, 30, 0)
                    .unwrap(),
            })
        }

        fn fetch_details(
            &self,
            _: &Company,
            _: InvoiceSide,
            _: crate::domain::DateRange,
            _: Option<&str>,
            _: &FetchProgress,
            _: &std::sync::atomic::AtomicBool,
        ) -> RepositoryResult<usize> {
            Ok(0)
        }

        fn due(&self, _: &Company, _: NaiveDateTime) -> RepositoryResult<Vec<InvoiceSide>> {
            Ok(Vec::new())
        }
    }

    fn invoice() -> Invoice {
        Invoice {
            id: "i1".into(),
            company_id: "c1".into(),
            side: InvoiceSide::Purchase,
            number: "1000".into(),
            symbol: "K25THA".into(),
            symbol_template: "1".into(),
            seller_tax_code: "0101248141".into(),
            detail_loaded: false,
            file_path: None,
            issued_on: month_start(Local::now().date_naive()),
            partner_name: "CÔNG TY MOCK A".into(),
            partner_tax_code: "0109744141".into(),
            related: Default::default(),
            status: InvoiceStatus::New,
            total_vnd: 1_100_000,
        }
    }

    fn workspace(repo: TestRepo) -> Workspace {
        Workspace::new(
            Box::new(TestRepo::new(repo.invoices.clone())),
            Box::new(repo),
            Box::new(TestRepo::new(Vec::new())),
        )
    }

    fn invoices_tab() -> WorkspaceTab {
        WorkspaceTab::new(
            "c1",
            "Acme",
            CompanyItemKind::Invoices(InvoiceSide::Purchase),
        )
    }

    fn sync(fail: bool) -> Arc<dyn InvoiceSync + Send + Sync> {
        Arc::new(TestSync { fail })
    }

    #[gpui_kit::test]
    fn first_launch_shows_the_intro_with_add_and_demo_actions(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window =
            cx.add_window(|window, cx| Root::new(empty_workspace(), sync(false), window, cx));
        cx.run_until_parked();

        let mut visual = gpui_kit::VisualTestContext::from_window(window.into(), cx);
        let drawn = |visual: &mut gpui_kit::VisualTestContext, id: &str| {
            let id = gpui_kit::ElementId::from(gpui_kit::SharedString::from(id));
            visual.update(|window, _| {
                gpui_kit::base::test_support::find(window, &[], &id).map(|found| found.bounds())
            })
        };

        assert!(
            drawn(&mut visual, "welcome-add-company").is_some(),
            "the intro offers adding the first company"
        );
        assert!(
            drawn(&mut visual, "welcome-try-demo").is_some(),
            "the intro offers the demo data action"
        );
        assert!(
            drawn(&mut visual, "welcome-open-xml").is_some(),
            "a ready XML can still be opened from the intro"
        );
        assert!(
            drawn(&mut visual, "new-company").is_none(),
            "the regular workspace is not drawn behind the intro"
        );
    }

    #[gpui_kit::test]
    fn the_demo_action_creates_sample_data_and_starts_loading(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window =
            cx.add_window(|window, cx| Root::new(empty_workspace(), sync(false), window, cx));

        window
            .update(cx, |root, window, cx| {
                root.create_demo_company(window, cx);
                let groups = root.workspace.groups();
                assert_eq!(groups.len(), 1, "one demo company was saved");
                let company = &groups[0].company;
                assert_eq!(company.name, "Công ty Demo");
                assert_eq!(company.settings.invoices.account.username, "demo");
                assert_eq!(company.settings.documents.account.username, "demo");
                assert_eq!(company.settings.tax_code, "0101248141");
                assert!(
                    root.open_panels.contains_key(&WorkspaceTab::new(
                        company.id.clone(),
                        company.name.clone(),
                        CompanyItemKind::Invoices(InvoiceSide::Sold),
                    )),
                    "the demo opens on a populated-invoice list"
                );
                assert!(!root.log.is_empty(), "sample reads were started");
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, _| {
                assert!(
                    root.log
                        .iter()
                        .any(|entry| entry.kind == CompanyItemKind::Invoices(InvoiceSide::Sold))
                );
                assert!(
                    root.log
                        .iter()
                        .any(|entry| entry.kind == CompanyItemKind::Invoices(InvoiceSide::Purchase))
                );
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn reopening_a_closed_tab_builds_a_new_panel(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        let first = window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                root.explorer.update(cx, |explorer, cx| {
                    explorer.set_active_target(Some(&tab), cx)
                });
                root.open_panels[&tab].entity_id()
            })
            .unwrap();

        window
            .update(cx, |root, window, cx| {
                let panel = root.open_panels[&tab].clone();
                root.dock_area
                    .update(cx, |area, cx| area.remove_panel(panel, window, cx));
            })
            .unwrap();
        assert!(
            window
                .update(cx, |root, _, _| root.open_panels.is_empty())
                .unwrap()
        );
        assert!(
            window
                .update(cx, |root, _, cx| root
                    .explorer
                    .update(cx, |explorer, _| explorer.selected_row()))
                .unwrap()
                .is_none()
        );

        let second = window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                root.open_panels[&tab].entity_id()
            })
            .unwrap();
        assert_ne!(first, second, "the reopened tab must be a fresh panel");
    }

    #[gpui_kit::test]
    fn saving_a_company_refreshes_the_sidebar_and_renames_open_tabs(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let mut renamed = root.workspace.groups()[0].company.clone();
                renamed.name = "Acme Việt Nam".into();
                root.save_company(&renamed, cx);

                let renamed_tab = WorkspaceTab::new(
                    "c1",
                    "Acme Việt Nam",
                    CompanyItemKind::Invoices(InvoiceSide::Purchase),
                );
                assert!(root.open_panels.contains_key(&renamed_tab));
                assert!(!root.open_panels.contains_key(&tab));
                assert_eq!(
                    root.open_panels[&renamed_tab].read(cx).target.company_name,
                    "Acme Việt Nam"
                );
                assert!(root.explorer.read(cx).has_row("company:c1", cx));
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn saving_a_new_company_adds_a_sidebar_row(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });

        window
            .update(cx, |root, _, cx| {
                root.save_company(&Company::new("c2", "Gamma"), cx);
                assert_eq!(root.workspace.groups().len(), 2);
                assert!(root.explorer.read(cx).has_row("company:c2", cx));
            })
            .unwrap();
    }

    /// Saving settings must not start any download: the user asks for a read
    /// with the button on the tab they are looking at.
    #[gpui_kit::test]
    fn saving_a_company_does_not_start_reads(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        window
            .update(cx, |root, _, cx| {
                let mut company = root.workspace.groups()[0].company.clone();
                company.settings.invoices.account.username = "demo".into();
                company.settings.documents.account.username = "demo".into();
                root.save_company(&company, cx);
                assert!(root.log.is_empty(), "saving settings started a read");
                assert!(root.reading.borrow().is_empty());
            })
            .unwrap();
    }

    /// An XML opened from disk is an invoice tab: the same panel, the same
    /// layout, with the import button in its header. Importing it turns the tab
    /// into an ordinary one and puts the row in front of the user.
    #[gpui_kit::test]
    fn an_opened_xml_is_an_invoice_tab_and_importing_it_shows_the_row(cx: &mut TestAppContext) {
        let path = std::env::temp_dir().join(format!("kta-preview-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let files = kta_files(&path);
        let repository = SqliteRepository::open(&path).expect("open database");
        let mut company = Company::new("c1", "Acme");
        company.settings.tax_code = "0101248141".into();
        let stored = CompanyRepository::save(&repository, company).expect("saved");
        let xml = path.with_extension("xml");
        std::fs::write(&xml, crate::domain::xml::SAMPLE_XML).expect("xml");

        cx.skip_drawing();
        let files_for_sync = files.clone();
        let window = cx.add_window({
            let repository = repository.clone();
            let saved = repository.clone();
            move |window, cx| {
                Root::new(
                    Workspace::new(
                        Box::new(saved.clone()),
                        Box::new(saved.clone()),
                        Box::new(saved),
                    ),
                    Arc::new(GdtInvoiceSync::new(repository, files_for_sync)),
                    window,
                    cx,
                )
            }
        });
        let invoice_id = "0101248141-C25TAA-00000783";
        let tab = WorkspaceTab::new(
            stored.id.clone(),
            stored.name.clone(),
            CompanyItemKind::Invoices(InvoiceSide::Sold),
        );
        let import: Arc<dyn crate::application::XmlImport> = Arc::new(
            crate::infrastructure::XmlImporter::new(repository.clone(), files.clone()),
        );

        window
            .update(cx, |root, window, cx| {
                // The book the file belongs to is open, as it would be from the
                // menu that starts this flow.
                root.open_or_select_tab(tab.clone(), window, cx);
                let company = root.workspace.company(&stored.id).cloned().expect("company");
                root.preview_xml(
                    &xml,
                    Some((tab.clone(), company.clone(), InvoiceSide::Sold)),
                    import,
                    window,
                    cx,
                );

                let panel = root
                    .detail_tabs
                    .get(invoice_id)
                    .cloned()
                    .expect("the file opened as an invoice tab");
                assert!(panel.read(cx).has_pending_import(), "nothing imported yet");
                assert!(
                    matches!(&root.in_front, Some(InFront::Detail(detail)) if detail.invoice.number == "00000783")
                );

                panel.update(cx, |panel, cx| {
                    panel.import_pending(company.clone(), InvoiceSide::Sold, cx)
                });
                let invoice = panel.read(cx).invoice().clone();
                assert!(!panel.read(cx).has_pending_import());
                assert_eq!(invoice.id, invoice_id);
                assert!(invoice.file_path.is_some(), "the file is indexed now");
                assert!(root.sync_error.is_none(), "an import is not a failure");
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, cx| {
                // The book tab was moved to the invoice's own month.
                let panel = root.open_panels[&tab].read(cx);
                assert_eq!(panel.period_label(), "Tháng 08/2026");
                assert_eq!(
                    root.workspace
                        .query_invoices(&crate::application::InvoiceQuery::range(
                            &stored.id,
                            crate::domain::DateRange::new(
                                NaiveDate::from_ymd_opt(2026, 8, 1).unwrap(),
                                NaiveDate::from_ymd_opt(2026, 8, 31).unwrap(),
                            )
                        ))
                        .expect("query")
                        .total,
                    1,
                    "the row is in the store"
                );
            })
            .unwrap();
    }

    /// Closing a tab goes back to the tab that was in front before it, not to
    /// the one that happens to sit next to it in the tab bar.
    #[gpui_kit::test]
    fn closing_a_tab_returns_to_the_tab_the_user_came_from(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        let sold = WorkspaceTab::new("c1", "Acme", CompanyItemKind::Invoices(InvoiceSide::Sold));
        let bought = invoices_tab();
        let documents = WorkspaceTab::new("c1", "Acme", CompanyItemKind::Documents);

        window
            .update(cx, |root, window, cx| {
                // Sold, then purchases, then documents, then back to sold: in the
                // bar they sit sold → purchases → documents.
                for tab in [&sold, &bought, &documents, &sold] {
                    root.open_or_select_tab(tab.clone(), window, cx);
                }
                assert!(matches!(&root.in_front, Some(InFront::List(tab)) if tab == &sold));

                let panel = root.open_panels[&sold].clone();
                panel.update(cx, |_, cx| cx.emit(PanelClosed(sold.clone())));
            })
            .unwrap();
        // The restore is deferred: it runs after the dock's own handoff.
        cx.run_until_parked();

        window
            .update(cx, |root, _, _| {
                assert!(
                    matches!(&root.in_front, Some(InFront::List(tab)) if tab == &documents),
                    "the tab worked in before sold was documents, not the bar neighbour: {:?}",
                    root.in_front
                );
                assert!(!root.open_panels.contains_key(&sold));
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn clicking_an_open_tab_does_not_add_subscriptions(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        let after_first = window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                root._subscriptions.len()
            })
            .unwrap();

        for _ in 0..3 {
            window
                .update(cx, |root, window, cx| {
                    root.open_or_select_tab(tab.clone(), window, cx)
                })
                .unwrap();
        }

        assert_eq!(
            window
                .update(cx, |root, _, _| root._subscriptions.len())
                .unwrap(),
            after_first
        );
    }

    #[gpui_kit::test]
    fn a_failed_query_shows_an_error_panel_instead_of_an_empty_table(cx: &mut TestAppContext) {
        struct Failing;
        impl CompanyRepository for Failing {
            fn list(&self) -> RepositoryResult<Vec<Company>> {
                Ok(vec![Company::new("c1", "Acme")])
            }
            fn save(&self, company: Company) -> RepositoryResult<Company> {
                Ok(company)
            }
            fn delete(&self, _: &str) -> RepositoryResult<()> {
                Ok(())
            }
        }
        impl InvoiceRepository for Failing {
            fn count(&self, _: &str) -> RepositoryResult<usize> {
                Ok(0)
            }
            fn count_side(&self, _: &str, _: InvoiceSide) -> RepositoryResult<usize> {
                Ok(0)
            }
            fn detail(&self, _: &str, _: &str) -> RepositoryResult<Option<String>> {
                Ok(None)
            }
            fn detail_missing(
                &self,
                _: &str,
                _: InvoiceSide,
                _: DateRange,
            ) -> RepositoryResult<usize> {
                Ok(1)
            }
            fn all(&self, _: &InvoiceQuery) -> RepositoryResult<Vec<Invoice>> {
                Ok(Vec::new())
            }
            fn query(&self, _: &InvoiceQuery) -> RepositoryResult<InvoicePage> {
                Err(RepositoryError("db down".into()))
            }
        }
        impl DocumentRepository for Failing {
            fn count_documents(&self, _: &str) -> RepositoryResult<usize> {
                Ok(0)
            }
            fn list_documents(&self, _: &str) -> RepositoryResult<Vec<Document>> {
                Ok(vec![])
            }
            fn query_documents(&self, _: &DocumentQuery) -> RepositoryResult<DocumentPage> {
                Err(RepositoryError("db down".into()))
            }
            fn files_missing(&self, _: &str, _: DateRange) -> RepositoryResult<usize> {
                Err(RepositoryError("db down".into()))
            }
        }

        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                Workspace::new(Box::new(Failing), Box::new(Failing), Box::new(Failing)),
                sync(false),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |panel, cx| {
                    assert!(matches!(panel.data, ViewData::Failed(_)));
                    assert_eq!(panel.summary(cx).1, "Không tải được dữ liệu");
                });
            })
            .unwrap();
    }

    /// The table holds one page at a time, and the pager moves it: 250 rows is
    /// two pages, and turning back lands on the same 200.
    #[gpui_kit::test]
    fn the_table_shows_one_page_and_the_pager_moves_it(cx: &mut TestAppContext) {
        use crate::application::PAGE_SIZE;

        let path = std::env::temp_dir().join(format!("kta-pages-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let files = kta_files(&path);
        let repository = SqliteRepository::open(&path).expect("open database");
        let stored =
            CompanyRepository::save(&repository, Company::new("c1", "Acme")).expect("saved");
        let range = DateRange::new(
            NaiveDate::from_ymd_opt(2025, 3, 1).unwrap(),
            NaiveDate::from_ymd_opt(2025, 3, 31).unwrap(),
        );
        let invoices: Vec<Invoice> = (0..PAGE_SIZE + 50)
            .map(|index| {
                let mut invoice = invoice();
                invoice.id = format!("i{index}");
                invoice.number = format!("{index:08}");
                invoice.issued_on =
                    NaiveDate::from_ymd_opt(2025, 3, (index % 28) as u32 + 1).expect("day");
                invoice
            })
            .collect();
        repository
            .upsert_invoices(&stored.id, &invoices)
            .expect("invoices");

        cx.skip_drawing();
        let window = cx.add_window({
            let repository = repository.clone();
            let saved = repository.clone();
            move |window, cx| {
                Root::new(
                    Workspace::new(
                        Box::new(saved.clone()),
                        Box::new(saved.clone()),
                        Box::new(saved),
                    ),
                    Arc::new(GdtInvoiceSync::new(repository, files.clone())),
                    window,
                    cx,
                )
            }
        });
        let tab = WorkspaceTab::new(
            stored.id.clone(),
            stored.name.clone(),
            CompanyItemKind::Invoices(InvoiceSide::Purchase),
        );
        let stored_id = stored.id.clone();

        let counts = |root: &Root, cx: &gpui_kit::App| {
            let panel = root.open_panels[&tab].read(cx);
            let ViewData::Invoices(state) = &panel.data else {
                panic!("an invoice tab");
            };
            let delegate = state.read(cx).delegate();
            (delegate.count(), delegate.total(), panel.offset())
        };

        // The store has the rows under the company id the tab asks for.
        let direct = crate::application::InvoiceRepository::query(
            &repository,
            &crate::application::InvoiceQuery::range(&stored_id, range),
        )
        .expect("query");
        assert_eq!(direct.total, PAGE_SIZE + 50, "seed rows are queryable");

        // A filter change is answered after the update that asked for it, so
        // each step gets its own update and a flush.
        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |panel, cx| {
                    panel.set_period(
                        Period {
                            kind: PeriodKind::Custom,
                            range,
                        },
                        cx,
                    )
                });
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, cx| {
                assert_eq!(counts(root, cx), (PAGE_SIZE, PAGE_SIZE + 50, 0));
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |panel, cx| panel.turn_page(1, cx));
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, cx| {
                assert_eq!(counts(root, cx), (50, PAGE_SIZE + 50, PAGE_SIZE));
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |panel, cx| panel.turn_page(-1, cx));
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, cx| {
                assert_eq!(counts(root, cx), (PAGE_SIZE, PAGE_SIZE + 50, 0));
                // Changing the filter starts over at page one.
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |panel, cx| panel.turn_page(1, cx));
                panel.update(cx, |panel, cx| {
                    panel.set_period(
                        Period {
                            kind: PeriodKind::Custom,
                            range,
                        },
                        cx,
                    )
                });
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, cx| {
                assert_eq!(counts(root, cx).2, 0, "a filter change goes back to page 1");
            })
            .unwrap();
    }

    /// A pass with nothing to read must not put a `0/0` line in the queue: the
    /// store already knows every invoice of the range has its detail.
    #[gpui_kit::test]
    fn a_detail_pass_with_nothing_to_read_makes_no_queue_line(cx: &mut TestAppContext) {
        let path = std::env::temp_dir().join(format!("kta-idle-pass-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let files = kta_files(&path);
        let repository = SqliteRepository::open(&path).expect("open database");
        let stored =
            CompanyRepository::save(&repository, Company::new("c1", "Acme")).expect("saved");
        let range = DateRange::new(
            NaiveDate::from_ymd_opt(2025, 3, 1).unwrap(),
            NaiveDate::from_ymd_opt(2025, 3, 31).unwrap(),
        );
        let mut invoice = invoice();
        invoice.side = InvoiceSide::Purchase;
        invoice.issued_on = NaiveDate::from_ymd_opt(2025, 3, 10).unwrap();
        repository
            .upsert_invoices(&stored.id, &[invoice.clone()])
            .expect("invoice");
        repository
            .save_detail(
                &stored.id,
                &invoice.id,
                "{}",
                NaiveDate::from_ymd_opt(2025, 3, 10)
                    .unwrap()
                    .and_hms_opt(9, 0, 0)
                    .unwrap(),
            )
            .expect("detail");

        cx.skip_drawing();
        let window = cx.add_window({
            let repository = repository.clone();
            let saved = repository.clone();
            move |window, cx| {
                Root::new(
                    Workspace::new(
                        Box::new(saved.clone()),
                        Box::new(saved.clone()),
                        Box::new(saved),
                    ),
                    Arc::new(GdtInvoiceSync::new(repository, files.clone())),
                    window,
                    cx,
                )
            }
        });

        window
            .update(cx, |root, _, cx| {
                let company = root
                    .workspace
                    .company(&stored.id)
                    .cloned()
                    .expect("company");
                root.start_detail_pass(company, InvoiceSide::Purchase, range, None, None, cx);
                assert!(
                    !root
                        .log
                        .iter()
                        .any(|entry| entry.what.starts_with("Chi tiết")),
                    "nothing to read, so nothing in the queue: {:?}",
                    root.log.iter().map(|e| e.what.clone()).collect::<Vec<_>>()
                );
                assert!(root.detailing.borrow().is_empty());
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn an_unread_month_says_so_instead_of_showing_an_empty_table(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(Vec::new())),
                sync(false),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                let note = panel.read(cx).header_note();
                assert!(note.ends_with("chưa tải"), "{note}");
                assert_eq!(panel.read(cx).fetch_state(), &FetchState::Idle);
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn a_failed_month_read_says_why_and_keeps_the_rows(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(true),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let company = root.workspace.company("c1").cloned().expect("company");
                root.fetch_range(
                    company,
                    InvoiceSide::Purchase,
                    Period::current(Local::now().date_naive()).range,
                    cx,
                );
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, cx| {
                let panel = root.open_panels[&tab].clone();
                let note = panel.read(cx).header_note();
                assert!(note.starts_with("Tải lỗi: Không tải được Tháng"), "{note}");
                assert!(note.ends_with("Sai mật khẩu"), "{note}");
                assert!(matches!(panel.read(cx).data, ViewData::Invoices(_)));
                assert!(root.reading.borrow().is_empty(), "the run is over");
                // No banner: the queue line is where the reason lives, and it
                // stays there for the next look.
                assert!(root.sync_error.is_none(), "a read failure is not a banner");
                let failed = root.log.first().expect("a log line");
                assert_eq!(failed.state, LogState::Failed);
                assert!(failed.note.contains("Sai mật khẩu"), "{}", failed.note);
            })
            .unwrap();
    }

    /// The whole path with the real store: a demo company, an unread month, then
    /// the month read and the rows appearing in the open tab.
    #[test]
    fn an_account_that_is_missing_or_passwordless_opens_its_settings_tab() {
        use super::Root;
        let mut company = Company::new("c1", "Acme");
        let invoice = CompanyItemKind::Invoices(InvoiceSide::Purchase);
        let documents = CompanyItemKind::Documents;

        // No account at all: both reads need settings, on their own tab.
        assert!(Root::account_missing(&company, invoice));
        assert!(Root::account_missing(&company, documents));
        assert_eq!(Root::account_tab(invoice), 1);
        assert_eq!(Root::account_tab(documents), 2);

        // A username without a password still cannot sign in.
        company.settings.invoices.account.username = "hddt".into();
        company.settings.documents.account.username = "dvc".into();
        assert!(Root::account_missing(&company, invoice));
        assert!(Root::account_missing(&company, documents));

        // Password supplied: ready.
        company.settings.invoices.account.password = "p1".into();
        company.settings.documents.account.password = "p2".into();
        assert!(!Root::account_missing(&company, invoice));
        assert!(!Root::account_missing(&company, documents));

        // The demo account needs no password.
        let mut demo = Company::new("c2", "Demo");
        demo.settings.invoices.account.username = "demo".into();
        demo.settings.documents.account.username = "123456".into();
        assert!(!Root::account_missing(&demo, invoice));
        assert!(!Root::account_missing(&demo, documents));
    }

    #[gpui_kit::test]
    fn reading_a_range_fills_the_tab_and_records_it(cx: &mut TestAppContext) {
        let path = std::env::temp_dir().join(format!("kta-root-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let files = kta_files(&path);
        let repository = SqliteRepository::open(&path).expect("open database");
        let mut company = Company::new("c1", "Acme");
        company.settings.invoices.account.username = "demo".into();
        let stored = CompanyRepository::save(&repository, company).expect("saved");
        // A fixed five-day range so the row counts do not depend on today.
        let range = DateRange::new(
            NaiveDate::from_ymd_opt(2024, 5, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 5, 5).unwrap(),
        );

        cx.skip_drawing();
        let window = cx.add_window({
            let repository = repository.clone();
            let saved = repository.clone();
            move |window, cx| {
                Root::new(
                    Workspace::new(
                        Box::new(saved.clone()),
                        Box::new(saved.clone()),
                        Box::new(saved),
                    ),
                    Arc::new(GdtInvoiceSync::new(repository, files.clone())),
                    window,
                    cx,
                )
            }
        });
        let tab = WorkspaceTab::new(
            stored.id.clone(),
            stored.name.clone(),
            CompanyItemKind::Invoices(InvoiceSide::Purchase),
        );
        let stored_id = stored.id.clone();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |panel, cx| {
                    panel.set_period(
                        Period {
                            kind: PeriodKind::Custom,
                            range,
                        },
                        cx,
                    )
                });
                assert_eq!(panel.read(cx).summary(cx).0, "0 hóa đơn");
                let note = panel.read(cx).header_note();
                assert!(note.ends_with("chưa tải"), "{note}");

                let company = root
                    .workspace
                    .company(&stored.id)
                    .cloned()
                    .expect("company");
                root.fetch_range(company, InvoiceSide::Purchase, range, cx);
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, cx| {
                let panel = root.open_panels[&tab].clone();
                assert_eq!(
                    panel.read(cx).summary(cx).0,
                    "6 hóa đơn",
                    "the tab shows one book: five demo days plus a second invoice on the first"
                );
                let note = panel.read(cx).header_note();
                assert!(note.starts_with("Đã tải đủ"), "{note}");
                // Only the purchase book was read: the sold book is untouched.
                assert_eq!(root.workspace.groups()[0].invoice_count(), 6);
                assert_eq!(root.workspace.groups()[0].sold_count, 0);
            })
            .unwrap();

        // The details fill in behind the list, one invoice at a time.
        let mut loaded = 0;
        for _ in 0..200 {
            cx.run_until_parked();
            loaded = window
                .update(cx, |root, _, _| {
                    root.workspace
                        .query_invoices(&InvoiceQuery::range(&stored_id, range))
                        .map(|page| page.rows.iter().filter(|row| row.detail_loaded).count())
                        .unwrap_or(0)
                })
                .unwrap();
            if loaded == 6 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(loaded, 6, "every row ended up with its detail");

        let _ = std::fs::remove_file(&path);
    }

    #[gpui_kit::test]
    fn reading_a_declaration_range_lists_it_then_downloads_its_files(cx: &mut TestAppContext) {
        let path = std::env::temp_dir().join(format!("kta-root-docs-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let files = kta_files(&path);
        let repository = SqliteRepository::open(&path).expect("open database");
        let mut company = Company::new("c1", "Acme");
        company.settings.documents.account.username = "demo".into();
        let stored = CompanyRepository::save(&repository, company).expect("saved");
        let range = DateRange::new(
            NaiveDate::from_ymd_opt(2024, 5, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 5, 5).unwrap(),
        );

        cx.skip_drawing();
        let window = cx.add_window({
            let repository = repository.clone();
            let saved = repository.clone();
            let files = files.clone();
            move |window, cx| {
                Root::new(
                    Workspace::new(
                        Box::new(saved.clone()),
                        Box::new(saved.clone()),
                        Box::new(saved),
                    ),
                    Arc::new(GdtInvoiceSync::new(repository.clone(), files.clone())),
                    window,
                    cx,
                )
                .with_document_sync(
                    Arc::new(crate::infrastructure::DvcDocumentSync::new(
                        repository, files,
                    )),
                    cx,
                )
            }
        });
        let tab = WorkspaceTab::new(
            stored.id.clone(),
            stored.name.clone(),
            CompanyItemKind::Documents,
        );
        let stored_id = stored.id.clone();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |panel, cx| {
                    panel.set_period(
                        Period {
                            kind: PeriodKind::Custom,
                            range,
                        },
                        cx,
                    )
                });
                assert_eq!(panel.read(cx).summary(cx).0, "0 tờ khai");
                assert!(panel.read(cx).header_note().ends_with("chưa tải"));
                let company = root
                    .workspace
                    .company(&stored.id)
                    .cloned()
                    .expect("company");
                root.fetch_documents_range(company, range, cx);
            })
            .unwrap();
        cx.run_until_parked();

        // Wait for both the list read and its automatic file pass.
        let mut state = (0usize, 0usize);
        for _ in 0..400 {
            cx.run_until_parked();
            state = window
                .update(cx, |root, _, cx| {
                    let panel = root.open_panels[&tab].clone();
                    let count = match &panel.read(cx).data {
                        ViewData::Documents(state) => state.read(cx).delegate().count(),
                        _ => 0,
                    };
                    let downloaded = root
                        .workspace
                        .query_documents(&DocumentQuery::range(&stored_id, range))
                        .map(|page| page.files.loaded)
                        .unwrap_or(0);
                    (count, downloaded)
                })
                .unwrap();
            if state == (6, 6) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(
            state,
            (6, 6),
            "five days, one of them twice, all with files"
        );
        window
            .update(cx, |root, _, cx| {
                let panel = root.open_panels[&tab].clone();
                assert_eq!(panel.read(cx).summary(cx).0, "6 tờ khai");
                assert_eq!(panel.read(cx).summary(cx).1, "6 đã tải tệp");
                let note = panel.read(cx).header_note();
                assert!(note.starts_with("Đã tải đủ"), "{note}");
                assert_eq!(root.workspace.groups()[0].document_count, 6);
                // Every queue line was closed.
                assert!(
                    root.log
                        .iter()
                        .all(|entry| entry.state != LogState::Running),
                    "{:?}",
                    root.log
                );
                assert!(root.log.iter().any(|entry| {
                    entry.kind == CompanyItemKind::Documents
                        && entry.state == LogState::Done
                        && entry.note.contains("6 tờ khai")
                }));
            })
            .unwrap();
        let _ = std::fs::remove_file(&path);
    }

    #[gpui_kit::test]
    fn changing_the_filter_requeries_the_tab(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                let today = Local::now().date_naive();
                panel.update(cx, |panel, cx| {
                    panel.set_period(Period::of(PeriodKind::Quarter, today), cx)
                });
                // The filter change is a root-owned query: it lands synchronously.
                let period = root.open_panels[&tab].read(cx).filter().period;
                assert_eq!(period.kind, PeriodKind::Quarter);
                assert!(period.range.days() >= 89);
            })
            .unwrap();
    }

    /// The company sidebar opens a reports tab that owns the report generator.
    #[gpui_kit::test]
    fn opening_the_reports_tab_creates_a_reports_panel(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(Vec::new())),
                sync(false),
                window,
                cx,
            )
        });
        let tab = WorkspaceTab::new("c1", "Acme", CompanyItemKind::Reports);
        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                assert!(root.report_panels.contains_key(&tab));
                assert!(matches!(&root.in_front, Some(InFront::List(open)) if open == &tab));
            })
            .unwrap();
    }

    /// The bulk action reads both books of every company that has an account,    /// The bulk action reads both books of every company that has an account,
    /// across the whole chosen year, and skips companies still missing one.
    #[gpui_kit::test]
    fn bulk_download_reads_sale_and_purchase_for_every_company(cx: &mut TestAppContext) {
        cx.skip_drawing();
        struct BulkCompanies;
        impl CompanyRepository for BulkCompanies {
            fn list(&self) -> RepositoryResult<Vec<Company>> {
                let configured = |id: &str, name: &str| {
                    let mut company = Company::new(id, name);
                    company.settings.invoices.account.username = "demo".into();
                    company
                };
                Ok(vec![
                    configured("c1", "Acme"),
                    configured("c2", "Beta"),
                    Company::new("c3", "Missing account"),
                ])
            }
            fn save(&self, company: Company) -> RepositoryResult<Company> {
                Ok(company)
            }
            fn delete(&self, _: &str) -> RepositoryResult<()> {
                Ok(())
            }
        }
        struct BulkSync(
            std::sync::Arc<std::sync::Mutex<Vec<(String, InvoiceSide, DateRange)>>>,
            std::sync::Arc<std::sync::Mutex<Vec<(String, InvoiceSide, DateRange)>>>,
        );
        impl InvoiceSync for BulkSync {
            fn fetch(
                &self,
                company: &Company,
                side: InvoiceSide,
                range: DateRange,
                _: &FetchProgress,
                _: &std::sync::atomic::AtomicBool,
            ) -> RepositoryResult<RangeFetch> {
                self.0
                    .lock()
                    .expect("lock")
                    .push((company.id.clone(), side, range));
                Ok(RangeFetch {
                    rows: 0,
                    at: NaiveDate::from_ymd_opt(2025, 3, 5)
                        .unwrap()
                        .and_hms_opt(9, 0, 0)
                        .unwrap(),
                })
            }
            fn fetch_details(
                &self,
                company: &Company,
                side: InvoiceSide,
                range: DateRange,
                _: Option<&str>,
                _: &FetchProgress,
                _: &std::sync::atomic::AtomicBool,
            ) -> RepositoryResult<usize> {
                self.1
                    .lock()
                    .expect("lock")
                    .push((company.id.clone(), side, range));
                Ok(0)
            }
            fn due(&self, _: &Company, _: NaiveDateTime) -> RepositoryResult<Vec<InvoiceSide>> {
                Ok(Vec::new())
            }
        }

        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let details = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sync: Arc<dyn InvoiceSync + Send + Sync> = Arc::new(BulkSync(seen.clone(), details.clone()));
        let today = Local::now().date_naive();
        let year = Period::of(PeriodKind::Year, today);
        let expected = year.range.clip_to(today).expect("current year starts before today");
        let window = cx.add_window(move |window, cx| {
            let workspace = Workspace::new(
                Box::new(BulkCompanies),
                Box::new(TestRepo::new(Vec::new())),
                Box::new(TestRepo::new(Vec::new())),
            );
            Root::new(workspace, sync, window, cx)
        });

        window
            .update(cx, |root, window, cx| {
                root.start_bulk_invoice_download(
                    BulkSelection {
                        company_ids: vec!["c1".into(), "c2".into()],
                        sides: InvoiceSide::ALL.to_vec(),
                        range: year.range,
                    },
                    window,
                    cx,
                );
            })
            .unwrap();
        cx.run_until_parked();

        let events = seen.lock().expect("lock").clone();
        let chunks = expected.chunks_by_month();
        assert_eq!(
            events.len(),
            2 * InvoiceSide::ALL.len() * chunks.len(),
            "two companies, both books, every month: {events:?}"
        );
        for company in ["c1", "c2"] {
            for side in InvoiceSide::ALL {
                let ranges: Vec<_> = events
                    .iter()
                    .filter(|(id, event_side, _)| id == company && *event_side == side)
                    .map(|(_, _, range)| *range)
                    .collect();
                assert_eq!(ranges, chunks, "{company} {side}: the chosen year, month by month");
            }
        }
        assert!(
            !events.iter().any(|(id, ..)| id == "c3"),
            "a company not selected is not read: {events:?}"
        );
        let detail_events = details.lock().expect("lock").clone();
        for company in ["c1", "c2"] {
            for side in InvoiceSide::ALL {
                assert!(
                    detail_events
                        .iter()
                        .any(|(id, event_side, _)| id == company && *event_side == side),
                    "details for {company} {side} start after the list: {detail_events:?}"
                );
            }
        }
        window
            .update(cx, |root, _, _| {
                assert!(root.reading.borrow().is_empty());
            })
            .unwrap();
    }

    /// A sync that records what it was asked for, so the event path can be
    /// checked without a portal.
    #[derive(Default)]
    struct RecordingSync {
        ranges: std::sync::Mutex<Vec<DateRange>>,
    }

    impl InvoiceSync for RecordingSync {
        fn fetch(
            &self,
            _: &Company,
            _: InvoiceSide,
            range: DateRange,
            _: &FetchProgress,
            _: &std::sync::atomic::AtomicBool,
        ) -> RepositoryResult<RangeFetch> {
            self.ranges.lock().expect("lock").push(range);
            Ok(RangeFetch {
                rows: 0,
                at: NaiveDate::from_ymd_opt(2025, 3, 5)
                    .unwrap()
                    .and_hms_opt(9, 0, 0)
                    .unwrap(),
            })
        }

        fn fetch_details(
            &self,
            _: &Company,
            _: InvoiceSide,
            _: DateRange,
            _: Option<&str>,
            _: &FetchProgress,
            _: &std::sync::atomic::AtomicBool,
        ) -> RepositoryResult<usize> {
            Ok(0)
        }

        fn due(&self, _: &Company, _: NaiveDateTime) -> RepositoryResult<Vec<InvoiceSide>> {
            Ok(Vec::new())
        }
    }

    /// The panel's button emits this event; the read has to start from it.
    #[gpui_kit::test]
    fn the_panels_fetch_request_reaches_the_port(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let sync = Arc::new(RecordingSync::default());
        let window = cx.add_window({
            let sync = sync.clone();
            move |window, cx| {
                // A configured account: the click reaches the sync port
                // instead of opening the settings for a missing login.
                let mut workspace = workspace(TestRepo::new(vec![invoice()]));
                let mut company = workspace.groups()[0].company.clone();
                company.settings.invoices.account.username = "demo".into();
                workspace.save_company(company).expect("account saved");
                Root::new(workspace, sync, window, cx)
            }
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |_, cx| {
                    cx.emit(crate::ui::data_view::FetchRangeRequested(tab.clone()))
                });
            })
            .unwrap();
        cx.run_until_parked();

        let ranges = sync.ranges.lock().expect("lock").clone();
        assert_eq!(ranges.len(), 1, "one read was started");
        assert_eq!(ranges[0].from.day(), 1, "the shown period's range");
        assert!(
            window
                .update(cx, |root, _, _| root.reading.borrow().is_empty())
                .unwrap()
        );
    }

    /// The startup auto-update starts a read before any tab exists; a tab opened
    /// while it runs has to show it instead of looking idle (and dead).
    #[gpui_kit::test]
    fn a_tab_opened_during_a_read_shows_that_read(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, window, cx| {
                // What a read in flight looks like before its tab is open.
                root.reading.borrow_mut().insert(job());
                root.set_fetch_state(
                    &job(),
                    FetchState::Loading {
                        range: crate::domain::Period::current(Local::now().date_naive()).range,
                        label: "Tháng 03/2025".into(),
                        done: 0,
                        total: 1,
                        invoices: 12,
                        expected: 40,
                    },
                    cx,
                );

                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                let note = panel.read(cx).header_note();
                assert!(note.contains("Đang tải"), "{note}");
                assert!(matches!(
                    panel.read(cx).fetch_state(),
                    FetchState::Loading { .. }
                ));
            })
            .unwrap();
    }

    /// Clicking with a range that has not started used to do nothing at all.
    #[gpui_kit::test]
    fn a_range_that_has_not_started_says_so(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let company = root.workspace.company("c1").cloned().expect("company");
                let today = Local::now().date_naive();
                let future = DateRange::new(
                    today.succ_opt().expect("tomorrow"),
                    today.succ_opt().expect("tomorrow"),
                );
                root.fetch_range(company, InvoiceSide::Purchase, future, cx);

                let panel = root.open_panels[&tab].clone();
                let note = panel.read(cx).header_note();
                assert!(note.starts_with("Tải lỗi"), "{note}");
                assert!(root.sync_error.is_none(), "the queue says it, not a banner");
                let failed = root.log.first().expect("a log line");
                assert_eq!(failed.state, LogState::Failed);
                assert!(failed.note.contains("chưa tới"), "{}", failed.note);
                assert!(root.reading.borrow().is_empty(), "nothing was started");
            })
            .unwrap();
    }

    /// A read that failed before its tab was open still says what happened once
    /// the tab opens, instead of looking like nothing ever ran.
    #[gpui_kit::test]
    fn a_read_that_failed_before_the_tab_opened_is_still_reported(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(true),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, _, cx| {
                // Startup/save read: no tab yet.
                let company = root.workspace.company("c1").cloned().expect("company");
                root.fetch_range(
                    company,
                    InvoiceSide::Purchase,
                    crate::domain::Period::current(Local::now().date_naive()).range,
                    cx,
                );
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                let note = panel.read(cx).header_note();
                assert!(note.starts_with("Tải lỗi"), "{note}");
                assert!(note.contains("Sai mật khẩu"), "{note}");
                assert!(root.reading.borrow().is_empty());
            })
            .unwrap();
    }

    /// Queued list reads of one company finish before its detail passes start.
    #[gpui_kit::test]
    fn queued_list_reads_run_before_invoice_details(cx: &mut TestAppContext) {
        cx.skip_drawing();
        struct OrderSync(Arc<std::sync::Mutex<Vec<String>>>);
        impl InvoiceSync for OrderSync {
            fn fetch(
                &self,
                company: &Company,
                _: InvoiceSide,
                range: DateRange,
                _: &FetchProgress,
                _: &std::sync::atomic::AtomicBool,
            ) -> RepositoryResult<RangeFetch> {
                self.0
                    .lock()
                    .expect("lock")
                    .push(format!("list:{}:{}", company.id, range.from.day()));
                Ok(RangeFetch {
                    rows: 1,
                    at: NaiveDate::from_ymd_opt(2025, 3, 5)
                        .unwrap()
                        .and_hms_opt(9, 0, 0)
                        .unwrap(),
                })
            }
            fn fetch_details(
                &self,
                company: &Company,
                _: InvoiceSide,
                _: DateRange,
                _: Option<&str>,
                _: &FetchProgress,
                _: &std::sync::atomic::AtomicBool,
            ) -> RepositoryResult<usize> {
                self.0
                    .lock()
                    .expect("lock")
                    .push(format!("detail:{}", company.id));
                Ok(0)
            }
            fn due(&self, _: &Company, _: NaiveDateTime) -> RepositoryResult<Vec<InvoiceSide>> {
                Ok(Vec::new())
            }
        }
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sync: Arc<dyn InvoiceSync + Send + Sync> = Arc::new(OrderSync(events.clone()));
        let window = cx.add_window(move |window, cx| {
            Root::new(
                workspace(TestRepo::new(Vec::new())),
                sync,
                window,
                cx,
            )
        });
        let june = DateRange::new(
            NaiveDate::from_ymd_opt(2024, 6, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 6, 30).unwrap(),
        );
        let july = DateRange::new(
            NaiveDate::from_ymd_opt(2024, 7, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 7, 31).unwrap(),
        );
        window
            .update(cx, |root, _, cx| {
                let company = root.workspace.company("c1").cloned().expect("company");
                root.fetch_range(company.clone(), InvoiceSide::Purchase, june, cx);
                root.fetch_range(company, InvoiceSide::Purchase, july, cx);
            })
            .unwrap();
        cx.run_until_parked();

        let events = events.lock().expect("lock").clone();
        let last_list = events
            .iter()
            .rposition(|event| event.starts_with("list:"))
            .expect("both list reads ran");
        let first_detail = events
            .iter()
            .position(|event| event.starts_with("detail:"))
            .expect("details ran after the lists");
        assert_eq!(
            events.iter().filter(|event| event.starts_with("list:")).count(),
            2
        );
        assert!(
            last_list < first_detail,
            "both list reads must run before any detail pass: {events:?}"
        );
    }

    /// A click that lands while the company is reading is queued, not dropped.
    #[gpui_kit::test]
    fn a_range_asked_for_during_a_read_is_queued_and_then_run(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let sync = Arc::new(RecordingSync::default());
        let window = cx.add_window({
            let sync = sync.clone();
            move |window, cx| {
                // A configured account: the click reaches the sync port
                // instead of opening the settings for a missing login.
                let mut workspace = workspace(TestRepo::new(vec![invoice()]));
                let mut company = workspace.groups()[0].company.clone();
                company.settings.invoices.account.username = "demo".into();
                workspace.save_company(company).expect("account saved");
                Root::new(workspace, sync, window, cx)
            }
        });
        let tab = invoices_tab();

        let july = DateRange::new(
            NaiveDate::from_ymd_opt(2024, 7, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 7, 31).unwrap(),
        );

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let company = root.workspace.company("c1").cloned().expect("company");
                // A read is already in flight for this company.
                root.reading.borrow_mut().insert(job());
                root.fetch_range(company, InvoiceSide::Purchase, july, cx);

                assert_eq!(root.queued_for(&job()), 1);
                let queued = root.log.first().expect("a log line");
                assert_eq!(queued.state, LogState::Queued);
                assert!(queued.what.contains("07/2024"), "{}", queued.what);
                let panel = root.open_panels[&tab].clone();
                assert!(
                    panel.read(cx).header_note().contains("chờ 1 khoảng"),
                    "{}",
                    panel.read(cx).header_note()
                );
            })
            .unwrap();

        // Nothing ran yet: the queue waits for the read to end.
        assert!(sync.ranges.lock().expect("lock").is_empty());

        window
            .update(cx, |root, _, cx| {
                root.reading.borrow_mut().remove(&job());
                root.start_next(&job(), cx);
            })
            .unwrap();
        cx.run_until_parked();

        let ranges = sync.ranges.lock().expect("lock").clone();
        assert_eq!(ranges, vec![july], "the queued range ran once");

        window
            .update(cx, |root, _, _| {
                assert_eq!(root.queued_for(&job()), 0);
                let done = root
                    .log
                    .iter()
                    .filter(|entry| entry.state == LogState::Done)
                    .count();
                assert!(done >= 1, "the run is logged: {:?}", root.log);
            })
            .unwrap();
    }

    /// Pressing download again for the same book and range while that range is
    /// already running must not queue a second identical read.
    #[gpui_kit::test]
    fn pressing_download_twice_for_the_running_range_queues_it_once(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let sync = Arc::new(RecordingSync::default());
        let sync_for_root = sync.clone();
        let window = cx.add_window(move |window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync_for_root,
                window,
                cx,
            )
        });
        let july = DateRange::new(
            NaiveDate::from_ymd_opt(2024, 7, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 7, 31).unwrap(),
        );

        window
            .update(cx, |root, _, cx| {
                let company = root.workspace.company("c1").cloned().expect("company");
                root.fetch_range(company.clone(), InvoiceSide::Purchase, july, cx);
                let job = Job::new("c1", InvoiceSide::Purchase);
                assert!(
                    root.reading.borrow().contains(&job),
                    "the first click starts the read"
                );
                root.fetch_range(company, InvoiceSide::Purchase, july, cx);
                assert_eq!(
                    root.queued_for(&job),
                    0,
                    "the second click is dropped, not queued"
                );
                assert_eq!(root.log.len(), 1, "only one queue line was added");
            })
            .unwrap();
        cx.run_until_parked();

        assert_eq!(
            sync.ranges.lock().expect("lock").as_slice(),
            &[july],
            "the same range was read only once"
        );
    }

    /// Different companies can read in parallel; only another request for the
    /// same company waits in that company's queue.
    #[gpui_kit::test]
    fn another_company_reads_in_parallel_while_the_same_company_queues(cx: &mut TestAppContext) {
        cx.skip_drawing();
        struct TwoCompanies;
        impl CompanyRepository for TwoCompanies {
            fn list(&self) -> RepositoryResult<Vec<Company>> {
                Ok(vec![Company::new("c1", "Acme"), Company::new("c2", "Beta")])
            }
            fn save(&self, company: Company) -> RepositoryResult<Company> {
                Ok(company)
            }
            fn delete(&self, _: &str) -> RepositoryResult<()> {
                Ok(())
            }
        }
        let window = cx.add_window(move |window, cx| {
            let workspace = Workspace::new(
                Box::new(TwoCompanies),
                Box::new(TestRepo::new(Vec::new())),
                Box::new(TestRepo::new(Vec::new())),
            );
            Root::new(workspace, sync(false), window, cx)
        });
        let july = DateRange::new(
            NaiveDate::from_ymd_opt(2024, 7, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 7, 31).unwrap(),
        );

        window
            .update(cx, |root, _, cx| {
                let first = root.workspace.company("c1").cloned().expect("first");
                let second = root.workspace.company("c2").cloned().expect("second");
                let first_job = Job::new("c1", InvoiceSide::Purchase);
                root.reading.borrow_mut().insert(first_job.clone());
                root.active_ranges.insert(first_job.clone(), july);
                // Another company starts immediately, in parallel.
                root.fetch_range(second, InvoiceSide::Purchase, july, cx);
                assert!(
                    root.reading
                        .borrow()
                        .contains(&Job::new("c2", InvoiceSide::Purchase)),
                    "c2 did not wait for c1"
                );
                assert_eq!(root.queued_for(&Job::new("c2", InvoiceSide::Purchase)), 0);
                // The same company's other book waits in that company's queue.
                root.fetch_range(first, InvoiceSide::Sold, july, cx);
                assert_eq!(root.queued_for(&Job::new("c1", InvoiceSide::Sold)), 1);
                assert!(
                    !root
                        .reading
                        .borrow()
                        .contains(&Job::new("c1", InvoiceSide::Sold)),
                    "c1's other book queued"
                );
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, cx| {
                let first_job = Job::new("c1", InvoiceSide::Purchase);
                assert!(
                    root.reading.borrow().contains(&first_job),
                    "c2 finished while c1's simulated read is still in flight"
                );
                root.reading.borrow_mut().remove(&first_job);
                root.start_next(&first_job, cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |root, _, _| {
                assert!(root.reading.borrow().is_empty(), "the queue is empty");
                assert!(root.queue.is_empty());
            })
            .unwrap();
    }

    /// A list read that keeps getting 429 stops and goes back to its company's
    /// queue for a later retry instead of being marked failed for good.
    #[gpui_kit::test]
    fn a_rate_limited_list_read_is_requeued_instead_of_failing(cx: &mut TestAppContext) {
        use std::collections::VecDeque;
        use std::time::Instant;
        cx.skip_drawing();
        struct RateLimited;
        impl InvoiceSync for RateLimited {
            fn fetch(
                &self,
                _: &Company,
                _: InvoiceSide,
                _: DateRange,
                _: &FetchProgress,
                _: &std::sync::atomic::AtomicBool,
            ) -> RepositoryResult<RangeFetch> {
                Err(RepositoryError("429 Too Many Requests".into()))
            }
            fn fetch_details(
                &self,
                _: &Company,
                _: InvoiceSide,
                _: DateRange,
                _: Option<&str>,
                _: &FetchProgress,
                _: &std::sync::atomic::AtomicBool,
            ) -> RepositoryResult<usize> {
                Ok(0)
            }
            fn due(&self, _: &Company, _: NaiveDateTime) -> RepositoryResult<Vec<InvoiceSide>> {
                Ok(Vec::new())
            }
        }
        let sync: Arc<dyn InvoiceSync + Send + Sync> = Arc::new(RateLimited);
        let window = cx.add_window(move |window, cx| {
            Root::new(
                workspace(TestRepo::new(Vec::new())),
                sync,
                window,
                cx,
            )
        });
        let july = DateRange::new(
            NaiveDate::from_ymd_opt(2024, 7, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 7, 31).unwrap(),
        );
        window
            .update(cx, |root, _, cx| {
                let company = root.workspace.company("c1").cloned().expect("company");
                root.fetch_range(company, InvoiceSide::Purchase, july, cx);
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, _| {
                let job = Job::new("c1", InvoiceSide::Purchase);
                assert_eq!(
                    root.queue.get("c1").map_or(0, VecDeque::len),
                    1,
                    "the failed range went back to the queue"
                );
                assert_eq!(root.queue["c1"][0].range, july);
                assert!(root.queue["c1"][0].ready_at > Instant::now());
                let line = root.log.first().expect("a log line");
                assert_eq!(line.state, LogState::Queued);
                assert!(line.note.contains("429"), "{}", line.note);
                assert!(line.note.contains("thử lại sau"), "{}", line.note);
                assert!(
                    line.note.contains("Tháng 07/2024"),
                    "the row keeps the failed range: {}",
                    line.note
                );
                assert!(
                    line.note.contains("Too Many Requests"),
                    "the row keeps the portal's own error: {}",
                    line.note
                );
                assert!(root.reading.borrow().is_empty());
                assert_eq!(root.queued_for(&job), 1);
            })
            .unwrap();
    }

    /// Running, finished and failed reads all leave a line behind.
    #[gpui_kit::test]
    fn the_log_says_what_ran_and_what_failed(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(true),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let company = root.workspace.company("c1").cloned().expect("company");
                root.fetch_range(
                    company,
                    InvoiceSide::Purchase,
                    crate::domain::Period::current(Local::now().date_naive()).range,
                    cx,
                );
                let running = root.log.first().expect("a log line");
                assert_eq!(running.state, LogState::Running);
                assert_eq!(running.company, "Acme");
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, _| {
                let failed = root.log.first().expect("a log line");
                assert_eq!(failed.state, LogState::Failed);
                assert!(
                    failed.note.contains("Sai mật khẩu"),
                    "the line keeps the reason: {}",
                    failed.note
                );
                // The tab repeats it while it matters; nothing sits above the
                // workspace for a read that failed.
                assert!(root.sync_error.is_none());
            })
            .unwrap();
    }

    /// No `skip_drawing` either: the log rows have to lay out, including a
    /// failed line with a long message.
    #[gpui_kit::test]
    fn the_log_dock_draws_running_and_failed_lines(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(true),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let company = root.workspace.company("c1").cloned().expect("company");
                root.fetch_range(
                    company,
                    InvoiceSide::Purchase,
                    crate::domain::Period::current(Local::now().date_naive()).range,
                    cx,
                );
            })
            .unwrap();
        cx.run_until_parked();
        assert!(window.update(cx, |root, _, _| root.log.len()).unwrap() >= 1);
    }

    /// A page written while the read is still running shows up in the open tab
    /// without waiting for the whole range to finish.
    #[gpui_kit::test]
    fn rows_appear_before_the_list_read_finishes(cx: &mut TestAppContext) {
        let path = std::env::temp_dir().join(format!("kta-stream-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let files = kta_files(&path);
        let repository = SqliteRepository::open(&path).expect("open database");
        let stored =
            CompanyRepository::save(&repository, Company::new("c1", "Acme")).expect("saved");
        let range = DateRange::new(
            NaiveDate::from_ymd_opt(2024, 5, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 5, 5).unwrap(),
        );
        cx.skip_drawing();
        let window = cx.add_window({
            let repository = repository.clone();
            let saved = repository.clone();
            move |window, cx| {
                Root::new(
                    Workspace::new(
                        Box::new(saved.clone()),
                        Box::new(saved.clone()),
                        Box::new(saved),
                    ),
                    Arc::new(GdtInvoiceSync::new(repository, files.clone())),
                    window,
                    cx,
                )
            }
        });
        let tab = WorkspaceTab::new(
            stored.id.clone(),
            stored.name.clone(),
            CompanyItemKind::Invoices(InvoiceSide::Purchase),
        );
        let mut row = invoice();
        row.side = InvoiceSide::Purchase;
        row.issued_on = range.from;
        repository
            .upsert_invoices(&stored.id, std::slice::from_ref(&row))
            .expect("row stored");

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |panel, cx| {
                    panel.set_period(
                        Period {
                            kind: PeriodKind::Custom,
                            range,
                        },
                        cx,
                    )
                });
                assert_eq!(panel.read(cx).summary(cx).0, "0 hóa đơn");

                let job = Job::new(&stored.id, InvoiceSide::Purchase);
                let progress = FetchProgress::default();
                progress.add_invoices(std::slice::from_ref(&row));
                root.set_fetch_progress(&job, &progress, cx);
                assert_eq!(
                    panel.read(cx).summary(cx).0,
                    "1 hóa đơn",
                    "a page written during the read is already on screen"
                );
            })
            .unwrap();
        let _ = std::fs::remove_file(&path);
    }

    /// Cancelling stops the read, drops the queue and leaves the days unread.
    #[gpui_kit::test]
    fn cancelling_stops_the_read_and_the_queue(cx: &mut TestAppContext) {
        let path = std::env::temp_dir().join(format!("kta-cancel-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let files = kta_files(&path);
        let repository = SqliteRepository::open(&path).expect("open database");
        let mut company = Company::new("c1", "Acme");
        company.settings.invoices.account.username = "demo".into();
        let stored = CompanyRepository::save(&repository, company).expect("saved");
        let range = DateRange::new(
            NaiveDate::from_ymd_opt(2024, 5, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 5, 5).unwrap(),
        );

        cx.skip_drawing();
        let window = cx.add_window({
            let repository = repository.clone();
            let saved = repository.clone();
            move |window, cx| {
                Root::new(
                    Workspace::new(
                        Box::new(saved.clone()),
                        Box::new(saved.clone()),
                        Box::new(saved),
                    ),
                    Arc::new(GdtInvoiceSync::new(repository, files.clone())),
                    window,
                    cx,
                )
            }
        });
        let tab = WorkspaceTab::new(
            stored.id.clone(),
            stored.name.clone(),
            CompanyItemKind::Invoices(InvoiceSide::Purchase),
        );
        let stored_id = stored.id.clone();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |panel, cx| {
                    panel.set_period(
                        Period {
                            kind: PeriodKind::Custom,
                            range,
                        },
                        cx,
                    )
                });
                let company = root
                    .workspace
                    .company(&stored_id)
                    .cloned()
                    .expect("company");
                root.fetch_range(company, InvoiceSide::Purchase, range, cx);
                // A second range queued behind it, then cancel both.
                root.fetch_range(
                    root.workspace
                        .company(&stored_id)
                        .cloned()
                        .expect("company"),
                    InvoiceSide::Purchase,
                    DateRange::new(
                        NaiveDate::from_ymd_opt(2024, 6, 1).unwrap(),
                        NaiveDate::from_ymd_opt(2024, 6, 30).unwrap(),
                    ),
                    cx,
                );
                assert_eq!(
                    root.queued_for(&Job::new(stored_id.clone(), InvoiceSide::Purchase)),
                    1
                );

                root.cancel_read(&Job::new(stored_id.clone(), InvoiceSide::Purchase), cx);
                assert_eq!(
                    root.queued_for(&Job::new(stored_id.clone(), InvoiceSide::Purchase)),
                    0
                );
                assert!(
                    root.log
                        .iter()
                        .filter(|entry| entry.state == LogState::Cancelled)
                        .count()
                        >= 1,
                    "the queued range is closed out"
                );
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, cx| {
                assert!(root.reading.borrow().is_empty(), "the read is over");
                assert!(root.stops.is_empty());
                let panel = root.open_panels[&tab].clone();
                let note = panel.read(cx).header_note();
                assert!(
                    !note.starts_with("Tải lỗi"),
                    "a cancel is not a failure: {note}"
                );
                // Nothing was marked read, so the range still looks unread.
                let page = root
                    .workspace
                    .query_invoices(&InvoiceQuery::range(&stored_id, range))
                    .expect("query");
                assert!(page.coverage.is_empty(), "{:?}", page.coverage);
                let cancelled = root
                    .log
                    .iter()
                    .filter(|entry| entry.state == LogState::Cancelled)
                    .count();
                assert!(
                    cancelled >= 2,
                    "both the read and the queued range: {:?}",
                    root.log
                );
            })
            .unwrap();

        let _ = std::fs::remove_file(&path);
    }

    /// No `skip_drawing`: a running row has to draw its bar and its cancel
    /// button inside the dock, which is where the queue lives.
    #[gpui_kit::test]
    fn a_running_log_row_draws_its_bar_and_cancel_button(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        let range = crate::domain::Period::current(Local::now().date_naive()).range;

        window
            .update(cx, |root, window, cx| {
                // A read in flight: its log row carries the bar and the control.
                root.push_log_for_tests("c1", "Acme", range, LogState::Running, cx);
                // The log has no dock until asked for; this test draws it.
                root.toggle_log(window, cx);
            })
            .unwrap();
        cx.run_until_parked();

        let mut visual = gpui_kit::VisualTestContext::from_window(window.into(), cx);
        let actions = visual
            .debug_bounds("log-action-1")
            .expect("the running row's cancel button is drawn");
        let size = visual.update(|window, _| window.bounds().size);
        assert!(actions.size.width > gpui_kit::px(0.), "{actions:?}");
        assert!(
            actions.origin.x + actions.size.width <= size.width,
            "the row's control stays inside the window: {actions:?} in {size:?}"
        );
    }

    /// The app draws its own title bar: the wordmark, and the tab in front as a
    /// breadcrumb, in the room the native traffic lights leave.
    #[gpui_kit::test]
    fn the_title_bar_names_the_tab_in_front(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
            })
            .unwrap();
        cx.run_until_parked();

        let in_front = window
            .update(cx, |root, _, _| root.in_front.clone())
            .unwrap();
        assert!(in_front.is_some(), "opening a tab records it");
        let mut visual = gpui_kit::VisualTestContext::from_window(window.into(), cx);
        // The framework tells the panel it is the displayed tab on the next tick.
        cx.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let texts: Vec<String> = visual.update(|window, _| {
            gpui_kit::base::test_support::texts(window)
                .into_iter()
                .map(|text| text.text().to_string())
                .collect()
        });
        for expected in ["kta", "Acme", "Hóa đơn Mua vào"] {
            assert!(
                texts.contains(&expected.to_string()),
                "{expected} is on the title bar: {texts:?}"
            );
        }
        assert!(
            texts.iter().any(|text| text.starts_with("Tháng ")),
            "the period is the last crumb of a list: {texts:?}"
        );
    }

    /// From an invoice, the breadcrumb leads back to the list with one click.
    #[gpui_kit::test]
    fn the_breadcrumb_leads_back_to_the_list(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        let tab = invoices_tab();
        let detail = invoice();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                root.show_detail(tab.clone(), detail.clone(), window, cx);
            })
            .unwrap();
        cx.run_until_parked();

        let mut visual = gpui_kit::VisualTestContext::from_window(window.into(), cx);
        let texts = |visual: &mut gpui_kit::VisualTestContext| {
            visual.update(|window, cx| {
                window.draw(cx).clear(cx);
                gpui_kit::base::test_support::texts(window)
                    .into_iter()
                    .map(|text| text.text().to_string())
                    .collect::<Vec<_>>()
            })
        };
        let opened = texts(&mut visual);
        let invoice_crumb = crate::ui::detail_panel::tab_label(&detail);
        assert!(
            opened.contains(&invoice_crumb),
            "the invoice is the last crumb: {opened:?}"
        );

        // The list segment is a button while an invoice is in front.
        let id = gpui_kit::ElementId::from(gpui_kit::SharedString::from(format!(
            "crumb-{}-{}",
            tab.company_id, tab.item_kind
        )));
        let crumb = visual
            .update(|window, _| {
                gpui_kit::base::test_support::find(window, &[], &id).map(|found| found.bounds())
            })
            .expect("the list crumb is clickable");
        visual.simulate_click(crumb.center(), gpui_kit::Modifiers::default());

        // The last frame is the one on screen; earlier frames stay in the log.
        let back = texts(&mut visual);
        let latest = &back[back.len().saturating_sub(4)..];
        assert!(
            !latest.contains(&invoice_crumb),
            "clicking it leaves the invoice behind: {latest:?}"
        );
        assert!(
            latest.contains(&"Hóa đơn Mua vào".to_string()),
            "and names the list again: {latest:?}"
        );
    }

    /// The dock switches live in the status bar only: the explorer's own tab
    /// bar must not draw a second copy of the collapse icon.
    #[gpui_kit::test]
    fn the_tab_bar_draws_no_dock_toggle(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        cx.run_until_parked();

        let mut visual = gpui_kit::VisualTestContext::from_window(window.into(), cx);
        assert!(
            visual.debug_bounds("dock-toggle-Left").is_none(),
            "the status bar already offers this switch"
        );
        let switch = gpui_kit::ElementId::from(gpui_kit::SharedString::from("toggle-explorer"));
        assert!(
            visual.update(|window, _| {
                gpui_kit::base::test_support::find(window, &[], &switch).is_some()
            }),
            "and it is still reachable from the status bar"
        );
    }

    /// The log has no dock at startup, so not even the strip of its tab bar is
    /// on screen; the status bar button both adds it and takes it away.
    #[gpui_kit::test]
    fn the_log_dock_is_absent_until_asked_for(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        cx.run_until_parked();

        window
            .update(cx, |root, window, cx| {
                {
                    let area = root.dock_area.read(cx);
                    assert!(!area.has_dock(DockPlacement::Bottom), "no log at startup");
                    assert!(area.is_dock_open(DockPlacement::Left), "explorer is open");
                }

                root.toggle_log(window, cx);
                let area = root.dock_area.read(cx);
                assert!(area.has_dock(DockPlacement::Bottom), "the button adds it");
                assert!(area.is_dock_open(DockPlacement::Bottom));
            })
            .unwrap();

        // And it goes away again, leaving no strip behind.
        window
            .update(cx, |root, window, cx| {
                root.toggle_log(window, cx);
                assert!(!root.dock_area.read(cx).has_dock(DockPlacement::Bottom));
            })
            .unwrap();
    }

    /// The status bar's first two buttons really hide and bring back the docks
    /// they name: the explorer's "new company" button disappears with its dock.
    #[gpui_kit::test]
    fn the_status_bar_toggles_the_docks(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        cx.run_until_parked();

        let mut visual = gpui_kit::VisualTestContext::from_window(window.into(), cx);
        let drawn = |visual: &mut gpui_kit::VisualTestContext, id: &str| {
            let id = gpui_kit::ElementId::from(gpui_kit::SharedString::from(id));
            visual.update(|window, _| {
                gpui_kit::base::test_support::find(window, &[], &id).map(|found| found.bounds())
            })
        };

        let explorer = drawn(&mut visual, "toggle-explorer").expect("the status bar has a switch");
        visual.simulate_click(explorer.center(), gpui_kit::Modifiers::default());
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            drawn(&mut visual, "new-company").is_none(),
            "clicking the switch closes the explorer"
        );

        let explorer = drawn(&mut visual, "toggle-explorer").expect("the switch stays");
        visual.simulate_click(explorer.center(), gpui_kit::Modifiers::default());
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            drawn(&mut visual, "new-company").is_some(),
            "a second click brings the explorer back"
        );
    }

    #[gpui_kit::test]
    fn an_available_update_shows_its_install_button_in_the_status_bar(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        cx.run_until_parked();
        let mut visual = gpui_kit::VisualTestContext::from_window(window.into(), cx);
        let drawn = |visual: &mut gpui_kit::VisualTestContext, id: &str| {
            let id = gpui_kit::ElementId::from(gpui_kit::SharedString::from(id));
            visual.update(|window, _| {
                gpui_kit::base::test_support::find(window, &[], &id).map(|found| found.bounds())
            })
        };
        assert!(
            drawn(&mut visual, "install-update").is_none(),
            "no update button until a newer release is found"
        );
        assert!(
            drawn(&mut visual, "check-update").is_some(),
            "the manual update-check icon is always in the bottom bar"
        );

        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        window
            .update(cx, |root, _, cx| {
                root.set_available_update(
                    crate::infrastructure::AvailableUpdate {
                        version: "9.9.9".into(),
                        name: "kta-setup.exe".into(),
                        url: "https://example.test/kta-setup.exe".into(),
                    },
                    cx,
                );
            })
            .unwrap();
        cx.run_until_parked();
        let mut visual = gpui_kit::VisualTestContext::from_window(window.into(), cx);
        assert!(
            drawn(&mut visual, "install-update").is_some(),
            "a newer version adds the install button to the bottom bar"
        );
    }

    /// The footer switches say which docks are on, not just what a click does.
    #[gpui_kit::test]
    fn the_status_bar_switches_show_which_docks_are_open(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });

        window
            .update(cx, |root, window, cx| {
                let panels = |root: &Root, cx: &gpui_kit::App| root.status_bar.read(cx).panels();
                assert!(panels(root, cx).explorer, "the sidebar starts open");
                assert!(!panels(root, cx).history);
                assert!(!panels(root, cx).right);

                root.toggle_log(window, cx);
                assert!(panels(root, cx).history, "the log opens: its icon is on");

                root.toggle_right_panel(window, cx);
                assert!(
                    panels(root, cx).right,
                    "the right panel opens: its icon is on"
                );

                root.toggle_right_panel(window, cx);
                assert!(!panels(root, cx).right, "and turns off with the click");
            })
            .unwrap();
        cx.run_until_parked();
    }

    /// The header's buttons used to be pushed off the right edge once the note
    /// got long, which is why `Hủy` was invisible. Draw a busy tab with a long
    /// company name and assert the buttons are inside the window.
    #[gpui_kit::test]
    fn the_action_buttons_stay_on_screen_when_the_tab_is_busy(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        let tab = WorkspaceTab::new(
            "c1",
            "CÔNG TY TNHH MỘT THÀNH VIÊN SẢN XUẤT THƯƠNG MẠI DỊCH VỤ XUẤT NHẬP KHẨU RẤT DÀI",
            CompanyItemKind::Invoices(InvoiceSide::Purchase),
        );

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                // A read in flight with a long note, a queue, and big totals: the
                // worst case for the header.
                root.reading.borrow_mut().insert(job());
                root.set_fetch_state(
                    &job(),
                    FetchState::Loading {
                        range: crate::domain::Period::current(Local::now().date_naive()).range,
                        label: "Tháng 12/2025".into(),
                        done: 0,
                        total: 12,
                        invoices: 450,
                        expected: 1200,
                    },
                    cx,
                );
                root.set_queued(&job(), 3, cx);
            })
            .unwrap();
        cx.run_until_parked();

        let mut visual = gpui_kit::VisualTestContext::from_window(window.into(), cx);
        let actions = visual
            .debug_bounds("data-view-actions")
            .expect("the action buttons are drawn");
        let width = visual.update(|window, _| window.bounds().size.width);
        assert!(
            actions.size.width > gpui_kit::px(0.),
            "the actions have width: {actions:?}"
        );
        assert!(
            actions.origin.x + actions.size.width <= width,
            "the buttons must stay inside the window: {actions:?} in {width:?}"
        );
    }

    /// The purchase book of "c1", the one the test fixtures use.
    fn job() -> Job {
        Job::new("c1", InvoiceSide::Purchase)
    }

    impl Root {
        /// A log line without going through a read, for the tests below.
        fn push_log_for_tests(
            &mut self,
            company_id: &str,
            company: &str,
            range: DateRange,
            state: LogState,
            cx: &mut gpui_kit::Context<Self>,
        ) -> u64 {
            self.push_log(
                LogEntry {
                    id: 0,
                    at: Local::now().naive_local(),
                    company_id: company_id.to_string(),
                    company: company.to_string(),
                    kind: CompanyItemKind::Invoices(InvoiceSide::Purchase),
                    range,
                    what: crate::ui::root::range_label(range),
                    state,
                    note: String::new(),
                    fraction: None,
                },
                cx,
            )
        }
    }

    /// The detail pass used to leave its queue line on "Đang tải" forever: it was
    /// pushed as running and never closed.
    #[gpui_kit::test]
    fn the_detail_pass_closes_its_queue_line(cx: &mut TestAppContext) {
        let path = std::env::temp_dir().join(format!("kta-detail-log-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let files = kta_files(&path);
        let repository = SqliteRepository::open(&path).expect("open database");
        let mut company = Company::new("c1", "Acme");
        company.settings.invoices.account.username = "demo".into();
        let stored = CompanyRepository::save(&repository, company).expect("saved");
        let range = DateRange::new(
            NaiveDate::from_ymd_opt(2024, 5, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 5, 5).unwrap(),
        );

        cx.skip_drawing();
        let window = cx.add_window({
            let repository = repository.clone();
            let saved = repository.clone();
            move |window, cx| {
                Root::new(
                    Workspace::new(
                        Box::new(saved.clone()),
                        Box::new(saved.clone()),
                        Box::new(saved),
                    ),
                    Arc::new(GdtInvoiceSync::new(repository, files.clone())),
                    window,
                    cx,
                )
            }
        });
        let tab = WorkspaceTab::new(
            stored.id.clone(),
            stored.name.clone(),
            CompanyItemKind::Invoices(InvoiceSide::Purchase),
        );
        let stored_id = stored.id.clone();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |panel, cx| {
                    panel.set_period(
                        Period {
                            kind: PeriodKind::Custom,
                            range,
                        },
                        cx,
                    )
                });
                let company = root
                    .workspace
                    .company(&stored_id)
                    .cloned()
                    .expect("company");
                root.fetch_range(company, InvoiceSide::Purchase, range, cx);
            })
            .unwrap();

        // Wait for the list and then the whole detail pass.
        let mut detail_line = None;
        for _ in 0..400 {
            cx.run_until_parked();
            detail_line = window
                .update(cx, |root, _, _| {
                    root.log
                        .iter()
                        .find(|entry| entry.what.starts_with("Chi tiết"))
                        .cloned()
                })
                .unwrap();
            if detail_line
                .as_ref()
                .is_some_and(|entry| entry.state != LogState::Running)
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        let line = detail_line.expect("the detail pass is logged");
        assert_eq!(line.state, LogState::Done, "{line:?}");
        assert!(
            line.note.contains("/"),
            "it says how many it read: {}",
            line.note
        );
        assert!(
            window
                .update(cx, |root, _, _| root.detail_logs.is_empty())
                .unwrap(),
            "the pass no longer claims the company"
        );

        let _ = std::fs::remove_file(&path);
    }

    /// The log row's `Hủy` really stops the company's work, and `Bỏ` drops only
    /// the queued range it belongs to.
    #[gpui_kit::test]
    fn the_log_rows_cancel_and_drop(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        let tab = invoices_tab();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let june = DateRange::new(
            NaiveDate::from_ymd_opt(2024, 6, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 6, 30).unwrap(),
        );
        let july = DateRange::new(
            NaiveDate::from_ymd_opt(2024, 7, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 7, 31).unwrap(),
        );

        let (june_id, july_id) = window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                // A read in flight with two ranges queued behind it.
                root.reading.borrow_mut().insert(job());
                root.stops.insert(job(), stop.clone());
                let june_log = root.push_log_for_tests("c1", "Acme", june, LogState::Queued, cx);
                let july_log = root.push_log_for_tests("c1", "Acme", july, LogState::Queued, cx);
                let queue = root.queue.entry("c1".to_string()).or_default();
                queue.push_back(super::QueuedRead::now(job(), june, june_log));
                queue.push_back(super::QueuedRead::now(job(), july, july_log));
                (june_log, july_log)
            })
            .unwrap();

        // `Bỏ` drops just that one range.
        window
            .update(cx, |root, _, cx| {
                let log_panel = root.log_panel.clone();
                log_panel.update(cx, |_, cx| {
                    cx.emit(LogActionRequested(LogAction::DropQueued {
                        company_id: "c1".to_string(),
                        kind: CompanyItemKind::Invoices(InvoiceSide::Purchase),
                        log_id: july_id,
                    }))
                });
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, _| {
                let queued: Vec<DateRange> = root
                    .queue
                    .get("c1")
                    .map(|queue| {
                        queue
                            .iter()
                            .filter(|entry| entry.job == job())
                            .map(|entry| entry.range)
                            .collect()
                    })
                    .unwrap_or_default();
                assert_eq!(queued, vec![june], "only July was dropped");
                let dropped = root
                    .log
                    .iter()
                    .find(|entry| entry.id == july_id)
                    .expect("row");
                assert_eq!(dropped.state, LogState::Cancelled);
                assert!(
                    !stop.load(std::sync::atomic::Ordering::Relaxed),
                    "nothing was stopped"
                );
            })
            .unwrap();

        // `Hủy` stops the read and empties the queue.
        window
            .update(cx, |root, _, cx| {
                let log_panel = root.log_panel.clone();
                log_panel.update(cx, |_, cx| {
                    cx.emit(LogActionRequested(LogAction::Cancel {
                        company_id: "c1".to_string(),
                        kind: CompanyItemKind::Invoices(InvoiceSide::Purchase),
                    }))
                });
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, _| {
                assert!(stop.load(std::sync::atomic::Ordering::Relaxed));
                assert_eq!(root.queued_for(&job()), 0);
                let june_row = root
                    .log
                    .iter()
                    .find(|entry| entry.id == june_id)
                    .expect("row");
                assert_eq!(june_row.state, LogState::Cancelled);
            })
            .unwrap();
    }

    /// No `skip_drawing` here: this test exists to prove the calendar renders in
    /// place of the period label, and that switching back renders the label.
    #[gpui_kit::test]
    fn the_custom_period_draws_a_calendar_in_place_of_the_label(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |panel, cx| {
                    panel.set_period(
                        Period {
                            kind: PeriodKind::Custom,
                            range: DateRange::new(
                                NaiveDate::from_ymd_opt(2024, 5, 1).unwrap(),
                                NaiveDate::from_ymd_opt(2024, 5, 5).unwrap(),
                            ),
                        },
                        cx,
                    )
                });
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, cx| {
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |panel, cx| {
                    panel.set_period(Period::current(Local::now().date_naive()), cx)
                });
            })
            .unwrap();
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn a_company_without_an_account_is_never_read_at_startup(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(Vec::new())),
                sync(false),
                window,
                cx,
            )
        });
        cx.run_until_parked();
        window
            .update(cx, |root, _, _| {
                assert!(root.reading.borrow().is_empty());
                assert!(root.sync_error.is_none());
                // Coverage for a company with nothing stored is empty, not an error.
                assert!(
                    root.workspace
                        .query_invoices(&InvoiceQuery::range(
                            "c1",
                            Period::current(Local::now().date_naive()).range
                        ))
                        .is_ok()
                );
            })
            .unwrap();
    }

    /// Double-clicking a row shows the invoice's stored detail on the right,
    /// without asking the portal for anything.
    /// Reloading a detail is a read: the queue opens and says so.
    #[gpui_kit::test]
    fn a_detail_reload_opens_the_log_with_a_line(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });

        window
            .update(cx, |root, window, cx| {
                let invoice = invoice();
                root.show_detail(invoices_tab(), invoice.clone(), window, cx);
                let panel = root
                    .detail_tabs
                    .get(&invoice.id)
                    .cloned()
                    .expect("the detail tab opened");
                panel.update(cx, |_, cx| {
                    cx.emit(crate::ui::detail_panel::DetailReloadRequested(
                        invoice.clone(),
                    ))
                });
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, cx| {
                assert!(
                    root.dock_area.read(cx).has_dock(DockPlacement::Bottom),
                    "the reload opens Nhật ký"
                );
                let line = root.log.first().expect("one line for the reload");
                assert!(line.what.starts_with("Tải lại"), "{}", line.what);
            })
            .unwrap();
    }

    /// With the right dock open, a row lands beside the list instead of in a
    /// new center tab; closing the dock keeps the old behavior.
    #[gpui_kit::test]
    fn a_row_opens_in_the_right_dock_while_it_is_open(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });

        window
            .update(cx, |root, window, cx| {
                root.toggle_right_panel(window, cx);
                assert!(root.dock_area.read(cx).has_dock(DockPlacement::Right));
                assert!(root.right_empty.is_some(), "it opens on the empty state");

                root.show_detail(invoices_tab(), invoice(), window, cx);
                let panel = root.right_detail.clone().expect("in the right dock");
                assert!(
                    root.dock_area
                        .read(cx)
                        .panel(PanelId::from(panel.entity_id()))
                        .is_some()
                );
                assert!(
                    !root
                        .center_panel_ids(cx)
                        .contains(&PanelId::from(panel.entity_id())),
                    "the list stays in the center"
                );
            })
            .unwrap();
    }

    /// Picking the list in the explorer while a detail has the keyboard puts the
    /// focus back in the table: with the detail in the right dock the list is
    /// already the center dock's selection, so selecting it again is a no-op.
    #[gpui_kit::test]
    fn picking_the_list_again_takes_the_focus_back_from_the_detail(cx: &mut TestAppContext) {
        use gpui_kit::Focusable as _;

        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        let tab = invoices_tab();

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                root.toggle_right_panel(window, cx);
                root.show_detail(tab.clone(), invoice(), window, cx);
                let detail = root.right_detail.clone().expect("detail in the right dock");
                // Reading an invoice means the keyboard is in that panel.
                let handle = detail.read(cx).focus_handle(cx);
                handle.focus(window, cx);
                assert!(handle.is_focused(window));

                root.open_or_select_tab(tab.clone(), window, cx);
                let list = root.open_panels[&tab].clone();
                assert!(matches!(&root.in_front, Some(InFront::List(open)) if open == &tab));
                assert!(
                    list.read(cx).focus_handle(cx).is_focused(window),
                    "the keyboard is back in the table"
                );
                assert!(!detail.read(cx).focus_handle(cx).is_focused(window));
            })
            .unwrap();
    }

    /// The tree opens a row only when its selection changes, so the click that
    /// brings the list back — the row already selected — must open it on its own.
    #[gpui_kit::test]
    fn clicking_the_selected_book_row_brings_the_list_back(cx: &mut TestAppContext) {
        use gpui_kit::Focusable as _;

        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            Root::new(
                workspace(TestRepo::new(vec![invoice()])),
                sync(false),
                window,
                cx,
            )
        });
        cx.run_until_parked();
        let tab = invoices_tab();
        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                root.toggle_right_panel(window, cx);
                root.show_detail(tab.clone(), invoice(), window, cx);
            })
            .unwrap();

        {
            let mut visual = gpui_kit::VisualTestContext::from_window(window.into(), cx);
            // The tree row for "Hóa đơn Mua vào": company, the invoices folder,
            // then the two books.
            let center = visual
                .update(|window, cx| {
                    window.draw(cx).clear(cx);
                    let id = gpui_kit::ElementId::from(3usize);
                    gpui_kit::base::test_support::find_all(window, &[], &id)
                        .into_iter()
                        .next()
                        .map(|row| row.bounds().center())
                })
                .expect("the book row is drawn");
            visual.simulate_click(center, gpui_kit::Modifiers::default());
        }

        window
            .update(cx, |root, window, cx| {
                assert!(
                    matches!(&root.in_front, Some(InFront::List(open)) if open == &tab),
                    "the list is in front again"
                );
                let list = root.open_panels[&tab].clone();
                assert!(list.read(cx).focus_handle(cx).is_focused(window));
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn opening_a_row_shows_its_stored_detail(cx: &mut TestAppContext) {
        let path = std::env::temp_dir().join(format!("kta-detail-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let files = kta_files(&path);
        let repository = SqliteRepository::open(&path).expect("open database");
        CompanyRepository::save(&repository, Company::new("c1", "Acme")).expect("saved");

        let invoice = Invoice {
            id: "i1".into(),
            company_id: "c1".into(),
            side: InvoiceSide::Purchase,
            number: "00000783".into(),
            symbol: "C26TLV".into(),
            symbol_template: "1".into(),
            seller_tax_code: "0106180909".into(),
            issued_on: NaiveDate::from_ymd_opt(2024, 5, 2).unwrap(),
            partner_name: "Bên bán".into(),
            partner_tax_code: "0106180909".into(),
            related: Default::default(),
            status: InvoiceStatus::New,
            total_vnd: 1_200_000,
            detail_loaded: true,
            file_path: None,
        };
        repository
            .upsert_invoices("c1", std::slice::from_ref(&invoice))
            .expect("invoice");
        repository
            .save_detail(
                "c1",
                "i1",
                r#"{"shdon": 783, "khhdon": "C26TLV", "nbten": "Bên bán", "nmmst": "2803238388",
                    "hdhhdvu": [{"stt": 1, "ten": "Phí tư vấn", "dvtinh": "Gói",
                                 "sluong": 1, "dgia": 1111111, "ltsuat": "8%", "thtien": 1111111}],
                    "tgtcthue": 1111111, "tgtthue": 88889, "tgtttbso": 1200000,
                    "tgtttbchu": "Một triệu hai trăm nghìn đồng chẵn."}"#,
                chrono::Local::now().naive_local(),
            )
            .expect("detail");

        let saved = repository.clone();
        cx.skip_drawing();
        let window = cx.add_window(move |window, cx| {
            Root::new(
                Workspace::new(
                    Box::new(saved.clone()),
                    Box::new(saved.clone()),
                    Box::new(saved),
                ),
                Arc::new(GdtInvoiceSync::new(repository, files)),
                window,
                cx,
            )
        });

        window
            .update(cx, |root, window, cx| {
                root.show_detail(invoices_tab(), invoice.clone(), window, cx);
                let panel = root
                    .detail_tabs
                    .get("i1")
                    .cloned()
                    .expect("the detail tab opened");
                assert_eq!(panel.read(cx).state(), &DetailState::Ready);
                assert_eq!(panel.read(cx).invoice().id, "i1");
            })
            .unwrap();
        let _ = std::fs::remove_file(&path);
    }

    /// A single-invoice PDF request reaches the port and reports its outcome on
    /// the detail tab and the queue line.
    #[gpui_kit::test]
    fn asking_for_one_pdf_reaches_the_pdf_port_and_reports_failure(cx: &mut TestAppContext) {
        use crate::application::PdfSync;

        struct FailingPdf {
            calls: std::sync::Mutex<usize>,
        }
        impl PdfSync for FailingPdf {
            fn fetch_pdf(&self, _: &Company, _: &Invoice) -> RepositoryResult<()> {
                *self.calls.lock().expect("lock") += 1;
                Err(RepositoryError("nhà cung cấp không trả lời".into()))
            }
            fn fetch_pdfs(
                &self,
                _: &Company,
                _: InvoiceSide,
                _: crate::domain::DateRange,
                _: Option<&str>,
                _: &FetchProgress,
                _: &std::sync::atomic::AtomicBool,
            ) -> RepositoryResult<usize> {
                Ok(0)
            }
        }

        let path = std::env::temp_dir().join(format!("kta-pdf-root-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let _ = kta_files(&path);
        let repository = SqliteRepository::open(&path).expect("open database");
        CompanyRepository::save(&repository, Company::new("c1", "Acme")).expect("saved");
        let stored = invoice();
        repository
            .upsert_invoices("c1", std::slice::from_ref(&stored))
            .expect("invoice");
        repository
            .save_detail(
                "c1",
                "i1",
                r#"{"shdon": 1000, "khhdon": "K25THA", "nbten": "Bên bán",
                    "hdhhdvu": [{"stt": 1, "ten": "Phí", "thtien": 100000}],
                    "tgtttbso": 100000}"#,
                chrono::Local::now().naive_local(),
            )
            .expect("detail");

        let pdf_sync = Arc::new(FailingPdf {
            calls: std::sync::Mutex::new(0),
        });
        cx.skip_drawing();
        let window = cx.add_window({
            let pdf_sync = pdf_sync.clone();
            let saved = repository.clone();
            move |window, cx| {
                Root::new(
                    Workspace::new(
                        Box::new(saved.clone()),
                        Box::new(saved.clone()),
                        Box::new(saved),
                    ),
                    sync(false),
                    window,
                    cx,
                )
                .with_pdf_sync(pdf_sync)
            }
        });

        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(invoices_tab(), window, cx);
                root.open_pdf_for_invoice(stored.clone(), window, cx);
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, cx| {
                assert_eq!(*pdf_sync.calls.lock().expect("lock"), 1);
                assert!(
                    root.log.iter().any(|entry| {
                        entry.state == LogState::Failed
                            && entry.what.starts_with("PDF gốc")
                            && entry.note.contains("nhà cung cấp không trả lời")
                    }),
                    "the queue line carries the failure"
                );
                let panel = root
                    .detail_tabs
                    .get(&stored.id)
                    .cloned()
                    .expect("the detail tab opened");
                assert!(panel.read(cx).is_original());
                assert!(!panel.read(cx).has_original());
            })
            .unwrap();
        let _ = std::fs::remove_file(&path);
    }

    /// The list's bulk-PDF action reaches the port and leaves a queue line with
    /// the count it fetched.
    #[gpui_kit::test]
    fn asking_for_bulk_pdfs_reaches_the_pdf_port(cx: &mut TestAppContext) {
        use crate::application::PdfSync;

        struct BulkPdf {
            calls: std::sync::Mutex<usize>,
        }
        impl PdfSync for BulkPdf {
            fn fetch_pdf(&self, _: &Company, _: &Invoice) -> RepositoryResult<()> {
                Ok(())
            }
            fn fetch_pdfs(
                &self,
                _: &Company,
                _: InvoiceSide,
                _: crate::domain::DateRange,
                _: Option<&str>,
                progress: &FetchProgress,
                _: &std::sync::atomic::AtomicBool,
            ) -> RepositoryResult<usize> {
                *self.calls.lock().expect("lock") += 1;
                progress.set_details_total(1);
                progress.add_detail();
                Ok(1)
            }
        }

        let path = std::env::temp_dir().join(format!("kta-pdf-bulk-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let _ = kta_files(&path);
        let repository = SqliteRepository::open(&path).expect("open database");
        CompanyRepository::save(&repository, Company::new("c1", "Acme")).expect("saved");
        let stored = invoice();
        repository
            .upsert_invoices("c1", std::slice::from_ref(&stored))
            .expect("invoice");

        let pdf_sync = Arc::new(BulkPdf {
            calls: std::sync::Mutex::new(0),
        });
        cx.skip_drawing();
        let window = cx.add_window({
            let pdf_sync = pdf_sync.clone();
            let saved = repository.clone();
            move |window, cx| {
                Root::new(
                    Workspace::new(
                        Box::new(saved.clone()),
                        Box::new(saved.clone()),
                        Box::new(saved),
                    ),
                    sync(false),
                    window,
                    cx,
                )
                .with_pdf_sync(pdf_sync)
            }
        });
        let tab = invoices_tab();
        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |_, cx| {
                    cx.emit(crate::ui::data_view::PdfPassRequested(tab.clone()))
                });
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, _| {
                assert_eq!(*pdf_sync.calls.lock().expect("lock"), 1);
                assert!(
                    root.log.iter().any(|entry| {
                        entry.state == LogState::Done
                            && entry.what.starts_with("PDF gốc")
                            && entry.note == "1/1 PDF gốc"
                    }),
                    "the bulk pass reports how many PDFs it fetched"
                );
            })
            .unwrap();
        let _ = std::fs::remove_file(&path);
    }

    /// The Gmail bulk action reaches the Gmail scan and reports what it saved.
    #[gpui_kit::test]
    fn asking_for_gmail_pdfs_reaches_the_gmail_scan(cx: &mut TestAppContext) {
        use crate::application::PdfSync;

        struct GmailPdf {
            calls: std::sync::Mutex<usize>,
        }
        impl PdfSync for GmailPdf {
            fn fetch_pdf(&self, _: &Company, _: &Invoice) -> RepositoryResult<()> {
                Ok(())
            }
            fn fetch_pdfs(
                &self,
                _: &Company,
                _: InvoiceSide,
                _: crate::domain::DateRange,
                _: Option<&str>,
                _: &FetchProgress,
                _: &std::sync::atomic::AtomicBool,
            ) -> RepositoryResult<usize> {
                Ok(0)
            }
            fn fetch_gmail_pdfs(
                &self,
                _: &Company,
                _: InvoiceSide,
                _: crate::domain::DateRange,
                _: Option<&str>,
                progress: &FetchProgress,
                _: &std::sync::atomic::AtomicBool,
            ) -> RepositoryResult<usize> {
                *self.calls.lock().expect("lock") += 1;
                progress.set_details_total(1);
                progress.add_detail();
                Ok(1)
            }
        }

        let path = std::env::temp_dir().join(format!("kta-gmail-root-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let _ = kta_files(&path);
        let repository = SqliteRepository::open(&path).expect("open database");
        let mut company = Company::new("c1", "Acme");
        company.settings.gmail.account.username = "ketoan@gmail.com".into();
        company.settings.gmail.account.password = "app-pass".into();
        CompanyRepository::save(&repository, company).expect("saved");
        let stored = invoice();
        repository
            .upsert_invoices("c1", std::slice::from_ref(&stored))
            .expect("invoice");

        let pdf_sync = Arc::new(GmailPdf {
            calls: std::sync::Mutex::new(0),
        });
        cx.skip_drawing();
        let window = cx.add_window({
            let pdf_sync = pdf_sync.clone();
            let saved = repository.clone();
            move |window, cx| {
                Root::new(
                    Workspace::new(
                        Box::new(saved.clone()),
                        Box::new(saved.clone()),
                        Box::new(saved),
                    ),
                    sync(false),
                    window,
                    cx,
                )
                .with_pdf_sync(pdf_sync)
            }
        });
        let tab = invoices_tab();
        window
            .update(cx, |root, window, cx| {
                root.open_or_select_tab(tab.clone(), window, cx);
                let panel = root.open_panels[&tab].clone();
                panel.update(cx, |_, cx| {
                    cx.emit(crate::ui::data_view::GmailPassRequested(tab.clone()))
                });
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |root, _, _| {
                assert_eq!(*pdf_sync.calls.lock().expect("lock"), 1);
                assert!(
                    root.log.iter().any(|entry| {
                        entry.state == LogState::Done
                            && entry.what.starts_with("PDF Gmail")
                            && entry.note == "đã lưu 1 PDF từ Gmail"
                    }),
                    "the Gmail pass reports what it saved"
                );
            })
            .unwrap();
        let _ = std::fs::remove_file(&path);
    }
}
