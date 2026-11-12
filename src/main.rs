use gpui_kit::*;
use kta::application::LoadWorkspace;
use kta::infrastructure::DemoRepository;

mod ui;

fn main() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);

        open_window(WindowOptions::default(), cx, |win, cx| {
            // Composition root: choose adapters and invoke the application.
            let repository = DemoRepository;
            let workspace = LoadWorkspace::new(&repository).execute();
            cx.new(|root_cx| ui::root::Root::new(workspace, win, root_cx))
        })
        .expect("Failed to open window");
    });
}
