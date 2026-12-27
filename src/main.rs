mod config;
mod crates;
mod editor;
mod git;
mod lsp;
mod platform;
mod security;
mod syntax;
mod terminal;
mod theme;
mod watcher;
mod workbench;

use std::borrow::Cow;
use std::path::PathBuf;

use gpui::{AppContext, AssetSource, Bounds, Result, SharedString, WindowBounds, WindowOptions, px, size};

struct EmbeddedAssets;

impl AssetSource for EmbeddedAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(match path {
            "logo-back.svg" => Some(Cow::Borrowed(include_bytes!("../assets/logo-back.svg"))),
            "logo-front.svg" => Some(Cow::Borrowed(include_bytes!("../assets/logo-front.svg"))),
            "logo-fold.svg" => Some(Cow::Borrowed(include_bytes!("../assets/logo-fold.svg"))),
            "play.svg" => Some(Cow::Borrowed(include_bytes!("../assets/play.svg"))),
            "close.svg" => Some(Cow::Borrowed(include_bytes!("../assets/close.svg"))),
            "more.svg" => Some(Cow::Borrowed(include_bytes!("../assets/more.svg"))),
            "new-file.svg" => Some(Cow::Borrowed(include_bytes!("../assets/new-file.svg"))),
            "new-folder.svg" => Some(Cow::Borrowed(include_bytes!("../assets/new-folder.svg"))),
            "refresh.svg" => Some(Cow::Borrowed(include_bytes!("../assets/refresh.svg"))),
            "collapse-all.svg" => Some(Cow::Borrowed(include_bytes!("../assets/collapse-all.svg"))),
            _ => None,
        })
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(vec![
            "logo-back.svg".into(),
            "logo-front.svg".into(),
            "logo-fold.svg".into(),
            "play.svg".into(),
            "close.svg".into(),
            "more.svg".into(),
            "new-file.svg".into(),
            "new-folder.svg".into(),
            "refresh.svg".into(),
            "collapse-all.svg".into(),
        ])
    }
}

fn main() {
    let arg = std::env::args().nth(1).map(PathBuf::from);
    gpui_platform::application().with_assets(EmbeddedAssets).run(move |cx| {
        let bounds = Bounds::centered(None, size(px(1260.0), px(780.0)), cx);
        let initial = arg.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                app_id: Some("rscode".into()),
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
