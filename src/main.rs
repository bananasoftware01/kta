use gpui_kit::*;
use kta::application::Workspace;
use kta::infrastructure::DemoRepository;
use kta::ui::root::Root;

fn main() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);

        open_window(WindowOptions::default(), cx, |win, cx| {
            // Composition root: choose adapters and invoke the application.
            // Only companies are read here; item lists load when a tab opens.
            let repository = DemoRepository;
            let workspace = Workspace::new(
                Box::new(repository),
                Box::new(repository),
                Box::new(repository),
            );
            cx.new(|root_cx| Root::new(workspace, win, root_cx))
        })
        .expect("Failed to open window");
    });
}
