//! The bottom dock: what is queued, what is running, what finished and what
//! failed, for every company — with a progress bar and the two controls that
//! belong to a queue: stop a running read, drop a queued one.
//!
//! It exists because a read is slow and a user can ask for another range while
//! one is running: this is the one place that answers "what is the app doing?".

use chrono::NaiveDateTime;
use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::domain::{CompanyItemKind, DateRange};
use crate::ui::progress;

/// Where one read got to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogState {
    /// Waiting for the company's running read to finish.
    Queued,
    Running,
    /// A batch file export is writing its files.
    Exporting,
    /// A bulk print is preparing its PDF pages.
    Printing,
    Done,
    Failed,
    /// The user stopped it before it finished.
    Cancelled,
}

impl LogState {
    fn label(self) -> &'static str {
        match self {
            Self::Queued => "Đang chờ",
            Self::Running => "Đang tải",
            Self::Exporting => "Đang xuất",
            Self::Printing => "Đang in",
            Self::Done => "Xong",
            Self::Failed => "Lỗi",
            Self::Cancelled => "Đã hủy",
        }
    }

    fn active(self) -> bool {
        matches!(self, Self::Running | Self::Exporting | Self::Printing)
    }
}

/// What a row's control asks the workspace to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogAction {
    /// Stop this tab's read in flight (and what it has queued).
    Cancel {
        company_id: String,
        kind: CompanyItemKind,
    },
    /// Drop one range from the queue, by the log line that announced it.
    DropQueued {
        company_id: String,
        kind: CompanyItemKind,
        log_id: u64,
    },
    /// Stop a batch file export by its log line.
    CancelExport { log_id: u64 },
}

/// A row's control was clicked.
pub struct LogActionRequested(pub LogAction);

/// The panel's own close button: the dock takes the log away.
pub struct LogCloseRequested;

/// One line of the log: one read of one range, or one detail pass.
#[derive(Clone, Debug, PartialEq)]
pub struct LogEntry {
    /// Stable id, so a running entry can be found and updated in place.
    pub id: u64,
    /// Local time it was asked for.
    pub at: NaiveDateTime,
    pub company_id: String,
    pub company: String,
    /// Which tab this job reads: a tax account keeps two books, or the
    /// company's submitted declarations.
    pub kind: CompanyItemKind,
    /// What was asked for; also what the row's control drops.
    pub range: DateRange,
    /// Rendered form of `range`, e.g. `Tháng 12/2025`.
    pub what: String,
    pub state: LogState,
    /// Rows so far, or why it failed.
    pub note: String,
    /// How much of this read has arrived, while it runs.
    pub fraction: Option<f32>,
}

pub struct SyncLogPanel {
    focus_handle: FocusHandle,
    entries: Vec<LogEntry>,
}

impl SyncLogPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            entries: Vec::new(),
        }
    }

    /// Replaces the whole log; it is small (a few hundred rows at most).
    pub fn set_entries(&mut self, entries: Vec<LogEntry>, cx: &mut Context<Self>) {
        self.entries = entries;
        cx.notify();
    }

    fn running(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.state.active())
            .count()
    }

    /// One row: what, where it got to, a bar while it runs, and the control that
    /// belongs to that state.
    fn row(entry: &LogEntry, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let rate_limited = entry.note.contains("429");
        let (color, icon) = match entry.state {
            LogState::Queued if rate_limited => (theme.warning, IconName::TriangleAlert),
            LogState::Queued => (theme.muted_foreground, IconName::LoaderCircle),
            LogState::Running | LogState::Exporting | LogState::Printing => {
                (theme.primary, IconName::LoaderCircle)
            }
            LogState::Done => (theme.success, IconName::CircleCheck),
            LogState::Failed => (theme.danger, IconName::CircleX),
            LogState::Cancelled => (theme.muted_foreground, IconName::Ban),
        };
        let expand_note = entry.state == LogState::Failed || rate_limited;

        h_flex()
            .w_full()
            .gap_2()
            .px_2()
            .py_1()
            .text_xs()
            .border_b_1()
            .border_color(theme.border.opacity(0.5))
            .child(
                div()
                    .w(px(96.))
                    .text_color(theme.muted_foreground)
                    .child(entry.at.format("%H:%M:%S %d/%m").to_string()),
            )
            .child(
                div()
                    .w(px(150.))
                    .truncate()
                    .text_color(theme.foreground)
                    .child(entry.company.clone()),
            )
            // The book, because the two are separate jobs.
            .child(
                div()
                    .w(px(70.))
                    .truncate()
                    .text_color(theme.primary)
                    .child(entry.kind.short_label()),
            )
            .child(
                div()
                    .w(px(160.))
                    .truncate()
                    .text_color(theme.foreground)
                    .child(entry.what.clone()),
            )
            .child(
                h_flex()
                    .w(px(84.))
                    .gap_1()
                    .items_center()
                    .text_color(color)
                    .child(Icon::new(icon).xsmall())
                    .child(entry.state.label()),
            )
            // The bar lives here, with the queue: a slow read visibly moves.
            .child(
                div()
                    .w(px(90.))
                    .when(entry.state.active(), |cell| {
                        cell.child(progress::progress_bar(
                            entry.fraction,
                            progress::ROW_HEIGHT,
                            None,
                            cx,
                        ))
                    }),
            )
            // A failure's note is the only place its reason is written down, so
            // it wraps instead of truncating: the whole message, readable again
            // long after the banner would have gone.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(expand_note, |note| note.whitespace_normal())
                    .when(!expand_note, |note| note.truncate())
                    .text_color(if entry.state == LogState::Failed {
                        theme.danger
                    } else if rate_limited {
                        theme.warning
                    } else {
                        theme.muted_foreground
                    })
                    .child(entry.note.clone()),
            )
            .when(entry.state.active(), |row| {
                let company_id = entry.company_id.clone();
                let kind = entry.kind;
                let exporting = matches!(entry.state, LogState::Exporting | LogState::Printing);
                let log_id = entry.id;
                row.child(
                    div()
                        .debug_selector(move || format!("log-action-{}", entry.id))
                        .child(
                            Button::new(SharedString::from(format!("log-cancel-{}", entry.id)))
                                .xsmall()
                                .with_variant(ButtonVariant::Secondary)
                                .icon(IconName::Ban)
                                .label("Hủy")
                                .tooltip(if entry.state == LogState::Printing {
                                    "Dừng chuẩn bị in"
                                } else if exporting {
                                    "Dừng xuất tệp"
                                } else {
                                    "Dừng lần tải này và bỏ các khoảng đang chờ"
                                })
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(LogActionRequested(if exporting {
                                        LogAction::CancelExport { log_id }
                                    } else {
                                        LogAction::Cancel {
                                            company_id: company_id.clone(),
                                            kind,
                                        }
                                    }))
                                })),
                        ),
                )
            })
            .when(entry.state == LogState::Queued, |row| {
                let company_id = entry.company_id.clone();
                let kind = entry.kind;
                let log_id = entry.id;
                row.child(
                    Button::new(SharedString::from(format!("log-drop-{}", entry.id)))
                        .xsmall()
                        .with_variant(ButtonVariant::Ghost)
                        .label("Bỏ")
                        .tooltip("Bỏ khoảng này khỏi hàng chờ")
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(LogActionRequested(LogAction::DropQueued {
                                company_id: company_id.clone(),
                                kind,
                                log_id,
                            }))
                        })),
                )
            })
    }
}

impl BasePanel for SyncLogPanel {
    fn panel_name(&self) -> &'static str {
        "SyncLogPanel"
    }

    fn closable(&self, _: &App) -> bool {
        false
    }

    fn zoomable(&self, _: &App) -> bool {
        false
    }
}

impl Panel for SyncLogPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let running = self.running();

        h_flex()
            .gap_1p5()
            .items_center()
            .child(
                Icon::new(IconName::HardDrive)
                    .small()
                    .text_color(theme.primary),
            )
            .child("Nhật ký tải")
            // Collapsed or not, this tab title is the one place that says a read
            // is still going, so the dock can be folded away and still be honest.
            .when(running > 0, |tab| {
                tab.child(
                    Icon::new(IconName::LoaderCircle)
                        .xsmall()
                        .text_color(theme.primary)
                        .with_animation(
                            "log-working",
                            Animation::new(std::time::Duration::from_millis(900)).repeat(),
                            |icon, delta| icon.rotate(percentage(delta)),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("{running} đang chạy")),
                )
            })
    }

    /// The dock has no close control of its own for this panel (closing the tab
    /// would leave an empty strip), so the HTTP log and X ride beside the title.
    fn title_suffix(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        Some(
            h_flex()
                .gap_1()
                .items_center()
                .child(
                    Button::new("log-http")
                        .xsmall()
                        .with_variant(ButtonVariant::Ghost)
                        .icon(IconName::FileText)
                        .label("http.log")
                        .tooltip("Mở nhật ký HTTP — gửi tệp này khi cần kiểm tra lỗi tải")
                        .on_click(cx.listener(|_, _, _, _| {
                            if let Some(path) = crate::infrastructure::http_log_path() {
                                crate::ui::reveal::open_path(&path);
                            }
                        })),
                )
                .child(
                    Button::new("log-close")
                        .xsmall()
                        .with_variant(ButtonVariant::Ghost)
                        .icon(IconName::Close)
                        .tooltip("Đóng nhật ký")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(LogCloseRequested))),
                ),
        )
    }

    /// `None` so the dock renders [`Self::title`], which is the only place the
    /// working spinner can live.
    fn tab_name(&self, _: &App) -> Option<SharedString> {
        None
    }

    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        None
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }
}

impl Render for SyncLogPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let entries = self.entries.clone();

        let body: AnyElement = if entries.is_empty() {
            h_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(
                    "Chưa có lần tải nào. Bấm \"Tải\" trong tab Hóa đơn hoặc Chứng từ để bắt đầu.",
                )
                .into_any_element()
        } else {
            let rows: Vec<AnyElement> = entries
                .iter()
                .map(|entry| Self::row(entry, cx).into_any_element())
                .collect();
            v_flex()
                .id("sync-log-rows")
                .size_full()
                .overflow_y_scroll()
                .children(rows)
                .into_any_element()
        };

        v_flex().size_full().bg(theme.background).child(body)
    }
}

impl Focusable for SyncLogPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for SyncLogPanel {}
impl EventEmitter<LogActionRequested> for SyncLogPanel {}
impl EventEmitter<LogCloseRequested> for SyncLogPanel {}

#[cfg(test)]
mod tests {
    use super::LogState;

    #[test]
    fn exports_are_active_and_labelled_apart_from_reads() {
        assert!(LogState::Exporting.active());
        assert!(LogState::Running.active());
        assert!(!LogState::Done.active());
        assert_eq!(LogState::Exporting.label(), "Đang xuất");
        assert!(LogState::Printing.active());
        assert_eq!(LogState::Printing.label(), "Đang in");
    }
}
