use gpui::{App, WindowBackgroundAppearance, WindowDecorations, WindowOptions, prelude::*};
use gpui_platform::application;
use std::path::PathBuf;
use vsc_ui::{VscAssetSource, WorkbenchView, register_keybindings};

fn main() {
    let workspace_root = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let app = application().with_assets(VscAssetSource);
    app.run(move |cx: &mut App| {
        gpui_tokio::init(cx);
        register_keybindings(cx);

        let root = workspace_root.clone();
        cx.open_window(
            WindowOptions {
                titlebar: None,
                app_id: Some("rscode".to_string()),
                window_decorations: Some(WindowDecorations::Server),
                window_background: WindowBackgroundAppearance::Blurred,
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| WorkbenchView::new(root, window, cx)),
        )
        .expect("failed to open rscode window");
    });
}
