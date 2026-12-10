//! The Excel export dialog: which sheets, then where to save.
//!
//! The sheet options are the old app's `excelOptions`, in its words. Two of the
//! old six are listed but not offered — the purchase journal (BK mua vào TT80)
//! and the validity/risk check — because the store does not carry what they
//! need.

use std::path::PathBuf;

use gpui_kit::base::v_flex;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::application::ExportSheet;

/// The dialog body. A view, so its checkboxes redraw themselves.
pub struct ExportForm {
    sheets: Vec<ExportSheet>,
}

impl ExportForm {
    pub fn new(sheets: Vec<ExportSheet>) -> Self {
        Self {
            sheets: if sheets.is_empty() {
                ExportSheet::ALL.to_vec()
            } else {
                sheets
            },
        }
    }

    pub fn sheets(&self) -> Vec<ExportSheet> {
        self.sheets.clone()
    }
}

impl Render for ExportForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let rows: Vec<AnyElement> = ExportSheet::ALL
            .iter()
            .enumerate()
            .map(|(index, sheet)| {
                let sheet = *sheet;
                Checkbox::new(("export-sheet", index))
                    .label(sheet.label())
                    .checked(self.sheets.contains(&sheet))
                    .on_change(cx.listener(move |this, on, _, cx| {
                        // The last sheet cannot be removed: an empty selection
                        // would be an empty file.
                        if *on {
                            if !this.sheets.contains(&sheet) {
                                this.sheets.push(sheet);
                            }
                        } else if this.sheets.len() > 1 {
                            this.sheets.retain(|kept| *kept != sheet);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();

        v_flex()
            .w_full()
            .gap_2()
            .children(rows)
            .child(
                div()
                    .pt_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(
                        "Các sheet cần chi tiết hóa đơn sẽ trống với hóa đơn chưa tải chi tiết.",
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Chưa hỗ trợ: BK mua vào (TT80) và kiểm tra tính hợp lệ."),
            )
    }
}

/// Opens the export dialog; `on_export` receives the chosen sheets.
pub fn open_export_dialog(
    sheets: Vec<ExportSheet>,
    window: &mut Window,
    cx: &mut App,
    on_export: impl Fn(Vec<ExportSheet>, &mut App) + 'static,
) {
    let form = cx.new(|_| ExportForm::new(sheets));
    let on_export = std::rc::Rc::new(on_export);

    window.open_alert_dialog(cx, move |alert, _window, _cx| {
        let form_for_body = form.clone();
        let form_for_ok = form.clone();
        let on_export = on_export.clone();

        alert
            .title("Xuất Excel")
            .description("Chọn các sheet cần xuất, rồi chọn nơi lưu tệp.")
            .ok_text("Xuất…")
            .cancel_text("Hủy")
            .show_cancel(true)
            .width(px(460.))
            .content(move |content, _, _| content.child(form_for_body.clone()))
            .on_ok(move |_, _, cx| {
                on_export(form_for_ok.read(cx).sheets(), cx);
                true
            })
    });
}

/// Asks the OS where to save, with the native save panel, and returns the path.
///
/// Runs `osascript`, so it blocks until the user answers: call it from a
/// background task, never the UI thread. `None` means cancelled (or no panel
/// available), and nothing should be written.
///
/// shortcut: macOS only, like the rest of the file handling; a Linux build
/// would need a portal/GTK dialog here.
pub fn ask_save_path(default_name: &str) -> Option<PathBuf> {
    let name = default_name.replace(['"', '\\'], "");
    let script = format!(
        "POSIX path of (choose file name with prompt \"Lưu tệp Excel\" \
         default name \"{name}\" default location (path to downloads folder))"
    );
    run_osascript(&script)
}

/// Asks the OS for one file with the native panel, filtered to `kind` (`xml`).
/// Blocks like the others, so it belongs on a background task.
pub fn ask_open_file(prompt: &str, kind: &str) -> Option<PathBuf> {
    let prompt = prompt.replace(['"', '\\'], "");
    let kind = kind.replace(['"', '\\'], "");
    run_osascript(&format!(
        "POSIX path of (choose file with prompt \"{prompt}\" of type {{\"{kind}\"}})"
    ))
}

/// Asks the OS for a folder with the native panel. Blocks like `ask_save_path`,
/// so it belongs on a background task too.
pub fn ask_folder(prompt: &str) -> Option<PathBuf> {
    let prompt = prompt.replace(['"', '\\'], "");
    run_osascript(&format!(
        "POSIX path of (choose folder with prompt \"{prompt}\")"
    ))
}

fn run_osascript(script: &str) -> Option<PathBuf> {
    let output = std::process::Command::new("osascript")
        .arg("-e")
        .arg(script)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!path.is_empty()).then(|| PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::ExportForm;
    use crate::application::ExportSheet;
    use gpui_kit::{AppContext as _, Context, Entity, IntoElement, Render, TestAppContext, Window};

    struct Host(Entity<ExportForm>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }

    #[gpui_kit::test]
    fn the_dialog_starts_with_what_was_chosen_and_never_keeps_nothing(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|_, cx| Host(cx.new(|_| ExportForm::new(Vec::new()))));
        window
            .update(cx, |host, _, cx| {
                assert_eq!(host.0.read(cx).sheets().len(), 4, "all by default");
            })
            .unwrap();

        let one = cx
            .add_window(|_, cx| Host(cx.new(|_| ExportForm::new(vec![ExportSheet::InvoiceList]))));
        one.update(cx, |host, _, cx| {
            assert_eq!(host.0.read(cx).sheets(), vec![ExportSheet::InvoiceList]);
        })
        .unwrap();
    }
}
