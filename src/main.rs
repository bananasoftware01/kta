#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use gpui_kit::component::TitleBar;
use gpui_kit::*;
use kta::application::{InvoiceSync, Workspace};
use kta::infrastructure::{
    DvcDocumentSync, ExcelExporter, FileStore, GdtInvoiceSync, InvoicePdfSync, SqliteRepository,
    TaxReportExporter, XmlImporter,
};
use kta::ui::root::Root;
use kta::ui::theme;

fn main() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);
        theme::restore(cx);

        // More than one window now (the main one plus company/app settings),
        // and there is no dock/menu handler that could reopen one, so a
        // windowless process would be stuck: quit when the last window goes.
        // The same action as the title bar's `Mở tệp`, plus quit: there is no
        // native menu bar to provide ⌘Q, so the app has to own it.
        // `KeyBinding::new` parses statically and does not resolve `secondary-`;
        // spell the platform's primary modifier here.
        let (open, palette, search, settings, quit) = if cfg!(target_os = "macos") {
            ("cmd-o", "cmd-k", "cmd-f", "cmd-,", "cmd-q")
        } else {
            ("ctrl-o", "ctrl-k", "ctrl-f", "ctrl-,", "ctrl-q")
        };
        cx.bind_keys([
            KeyBinding::new(open, kta::ui::root::OpenXmlFile, None),
            KeyBinding::new(palette, kta::ui::root::OpenCommandPalette, None),
            KeyBinding::new(search, kta::ui::root::FocusSearch, None),
            KeyBinding::new(settings, kta::ui::root::OpenSettings, None),
            KeyBinding::new(quit, kta::ui::root::Quit, None),
        ]);
        cx.on_action(|_: &kta::ui::root::Quit, cx| cx.quit());

        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        // Open at the remembered size (or a comfortable default), clamped to
        // the usable area so the status bar cannot end up off screen.
        let bounds = kta::ui::window_size::initial_bounds(cx);
        // Transparent system title bar: the app draws its own (traffic lights
        // stay native, at the spot the bar reserves).
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // The title is not drawn (the app draws the bar), but the system
            // still needs it for the window menu and for VoiceOver.
            titlebar: Some(TitlebarOptions {
                title: Some("kta".into()),
                ..TitleBar::title_bar_options()
            }),
            ..TitleBar::window_options()
        };

        open_window(options, cx, |win, cx| {
            // Composition root: the local SQLite file is the only store, and the
            // invoice importer reads the tax portal straight from this process.
            let repository =
                SqliteRepository::in_data_dir().expect("không mở được cơ sở dữ liệu cục bộ");
            let files = FileStore::in_data_dir().expect("không mở được thư mục tệp");
            // A file deleted or moved outside the app is not silently offered:
            // its index row goes, and the next detail pass reads it again.
            let _ = repository.forget_missing_files(&files);
            let _ = repository.forget_missing_document_files(&files);
            let invoice_sync: Arc<dyn InvoiceSync + Send + Sync> =
                Arc::new(GdtInvoiceSync::new(repository.clone(), files.clone()));
            let document_sync = Arc::new(DvcDocumentSync::new(repository.clone(), files.clone()));
            let app_settings = kta::infrastructure::load_settings();
            let pdf_sync = Arc::new(
                InvoicePdfSync::from_settings(repository.clone(), files.clone(), &app_settings)
                    .expect("không tạo được bộ tải PDF gốc"),
            );
            let xml_import = Arc::new(XmlImporter::new(repository.clone(), files));
            let workspace = Workspace::new(
                Box::new(repository.clone()),
                Box::new(repository.clone()),
                Box::new(repository),
            );
            cx.new(|root_cx| {
                Root::new(workspace, invoice_sync, win, root_cx)
                    .with_excel_export(Arc::new(ExcelExporter))
                    .with_report_export(Arc::new(TaxReportExporter))
                    .with_xml_import(xml_import)
                    .with_document_sync(document_sync, root_cx)
                    .with_pdf_sync(pdf_sync)
            })
        })
        .expect("Failed to open window");
    });
}
