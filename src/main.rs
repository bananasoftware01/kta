use std::sync::Arc;

use gpui_kit::*;
use kta::application::{InvoiceSync, Workspace};
use kta::infrastructure::{GdtInvoiceSync, SqliteRepository};
use kta::ui::root::Root;

fn main() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);

        open_window(WindowOptions::default(), cx, |win, cx| {
            // Composition root: the local SQLite file is the only store, and the
            // invoice importer reads the tax portal straight from this process.
            let repository =
                SqliteRepository::in_data_dir().expect("không mở được cơ sở dữ liệu cục bộ");
            let invoice_sync: Arc<dyn InvoiceSync + Send + Sync> =
                Arc::new(GdtInvoiceSync::new(repository.clone()));
            let workspace = Workspace::new(
                Box::new(repository.clone()),
                Box::new(repository.clone()),
                Box::new(repository),
            );
            cx.new(|root_cx| Root::new(workspace, invoice_sync, win, root_cx))
        })
        .expect("Failed to open window");
    });
}
