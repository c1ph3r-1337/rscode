pub mod command_palette;
pub mod editor_view;
pub mod explorer_panel;
pub mod extensions_panel;
pub mod tab_header;
pub mod terminal_panel;
pub mod workbench;

use anyhow::Result;
use gpui::{App, AssetSource, KeyBinding, Rgba, SharedString, actions, rgba};
use std::borrow::Cow;
use vsc_theme::icons::EmbeddedAssets;

pub use workbench::WorkbenchView;

pub struct VscAssetSource;

impl AssetSource for VscAssetSource {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(EmbeddedAssets::get(path).map(|f| f.data))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(EmbeddedAssets::iter()
            .filter(|p| p.starts_with(path))
            .map(SharedString::from)
            .collect())
    }
}

pub fn gpui_color(hex_rgba: u32) -> Rgba {
    rgba(hex_rgba)
}

actions!(
    vscode_rust,
    [
        ToggleRightSidebar,
        FocusExplorer,
        ToggleExtensions,
        OpenCommandPalette,
        OpenQuickOpen,
        OpenFileDialog,
        OpenFolderDialog,
        ToggleTerminal,
        SaveFile,
        CloseTab,
        ToggleFind,
        TriggerAutoFix,
        ZoomIn,
        ZoomOut,
        RunActiveFile,
        DismissModal,
        ToggleTheme,
        ToggleStatusBar,
        ToggleActivityBar,
        ToggleTabMode,
        QuitApp,
    ]
);

pub fn register_keybindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-b", ToggleRightSidebar, None),
        KeyBinding::new("ctrl-shift-e", FocusExplorer, None),
        KeyBinding::new("ctrl-shift-x", ToggleExtensions, None),
        KeyBinding::new("ctrl-shift-p", OpenCommandPalette, None),
        KeyBinding::new("ctrl-p", OpenQuickOpen, None),
        KeyBinding::new("ctrl-o", OpenFileDialog, None),
        KeyBinding::new("ctrl-shift-o", OpenFolderDialog, None),
        KeyBinding::new("ctrl-`", ToggleTerminal, None),
        KeyBinding::new("ctrl-j", ToggleTerminal, None),
        KeyBinding::new("ctrl-s", SaveFile, None),
        KeyBinding::new("ctrl-w", CloseTab, None),
        KeyBinding::new("ctrl-f", ToggleFind, None),
        KeyBinding::new("ctrl-.", TriggerAutoFix, None),
        KeyBinding::new("ctrl-=", ZoomIn, None),
        KeyBinding::new("ctrl--", ZoomOut, None),
        KeyBinding::new("f5", RunActiveFile, None),
        KeyBinding::new("escape", DismissModal, None),
        KeyBinding::new("ctrl-q", QuitApp, None),
    ]);
    editor_view::register_editor_keybindings(cx);
}
