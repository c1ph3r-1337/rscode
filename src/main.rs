mod config;
mod editor;
mod git;
mod lsp;
mod syntax;
mod theme;
mod workbench;

use std::path::PathBuf;

use gpui::{AppContext, Bounds, WindowBounds, WindowOptions, px, size};

fn main() {
    let arg = std::env::args().nth(1).map(PathBuf::from);
    gpui_platform::application().run(move |cx| {
        let bounds = Bounds::centered(None, size(px(1260.0), px(780.0)), cx);
        let initial = arg.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("rscode".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                let view = cx.new(|cx| workbench::Workbench::new(initial, cx));
                let fh = view.read(cx).focus_handle.clone();
                window.focus(&fh, cx);
                view
            },
        )
        .expect("failed to open window");
        cx.activate(true);
    });
}
