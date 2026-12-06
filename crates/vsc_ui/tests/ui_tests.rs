use gpui::{AppContext, TestAppContext, VisualTestContext};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};
use vsc_core::SidebarSide;
use vsc_ui::workbench::{SidebarMode, WorkbenchOptions};
use vsc_ui::{
    DismissModal, FocusExplorer, OpenCommandPalette, OpenQuickOpen, ToggleExtensions,
    ToggleRightSidebar, ToggleTerminal, ToggleTheme, WorkbenchView, ZoomIn, ZoomOut,
    register_keybindings,
};

#[gpui::test]
fn workbench_actions_and_customizations_work(cx: &mut TestAppContext) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("vsc_ui_test_{nanos}"));
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("main.rs"), "fn main() { println!(\"hi\"); }\n").unwrap();

    let window = cx.update(|app| {
        gpui_tokio::init(app);
        register_keybindings(app);
        let root_c = root.clone();
        app.open_window(Default::default(), move |window, cx| {
            cx.new(|cx| {
                WorkbenchView::new_with_options(
                    WorkbenchOptions {
                        workspace_root: root_c,
                        headless_test: true,
                    },
                    window,
                    cx,
                )
            })
        })
        .unwrap()
    });

    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    let wb = window.root(&mut vcx).unwrap();

    // Verify user's default layout customizations
    wb.read_with(&vcx, |view, _| {
        assert_eq!(view.settings.sidebar_side, SidebarSide::Right);
        assert!(view.settings.sidebar_visible);
        assert!(!view.settings.activity_bar_visible);
        assert!(!view.settings.status_bar_visible);
        assert_eq!(view.theme.name, "Ocean Teal");
        assert_eq!(view.sidebar_mode, SidebarMode::Explorer);
    });

    let focus = wb.read_with(&vcx, |view, _| view.focus_handle.clone());

    // Ctrl+B toggles right sidebar off and back on
    vcx.update(|window, cx| focus.dispatch_action(&ToggleRightSidebar, window, cx));
    wb.read_with(&vcx, |view, _| assert!(!view.settings.sidebar_visible));

    vcx.update(|window, cx| focus.dispatch_action(&FocusExplorer, window, cx));
    wb.read_with(&vcx, |view, _| {
        assert!(view.settings.sidebar_visible);
        assert_eq!(view.sidebar_mode, SidebarMode::Explorer);
    });

    // Ctrl+Shift+X opens Extensions panel
    vcx.update(|window, cx| focus.dispatch_action(&ToggleExtensions, window, cx));
    wb.read_with(&vcx, |view, _| {
        assert!(view.settings.sidebar_visible);
        assert_eq!(view.sidebar_mode, SidebarMode::Extensions);
    });

    // Ctrl+Shift+P opens Command Palette, Escape dismisses & restores editor focus
    vcx.update(|window, cx| focus.dispatch_action(&OpenCommandPalette, window, cx));
    wb.read_with(&vcx, |view, cx| assert!(view.palette.read(cx).is_open));

    vcx.update(|window, cx| focus.dispatch_action(&DismissModal, window, cx));
    wb.read_with(&vcx, |view, cx| assert!(!view.palette.read(cx).is_open));

    // Ctrl+P opens Quick Open
    vcx.update(|window, cx| focus.dispatch_action(&OpenQuickOpen, window, cx));
    wb.read_with(&vcx, |view, cx| assert!(view.palette.read(cx).is_open));
    vcx.update(|window, cx| focus.dispatch_action(&DismissModal, window, cx));

    // Ctrl+` toggles terminal
    vcx.update(|window, cx| focus.dispatch_action(&ToggleTerminal, window, cx));
    wb.read_with(&vcx, |view, _| assert!(view.terminal_open));
    vcx.update(|window, cx| focus.dispatch_action(&ToggleTerminal, window, cx));
    wb.read_with(&vcx, |view, _| assert!(!view.terminal_open));

    // Theme switching + font zoom
    let initial_size = wb.read_with(&vcx, |view, _| view.settings.font_size);
    vcx.update(|window, cx| focus.dispatch_action(&ZoomIn, window, cx));
    wb.read_with(&vcx, |view, _| assert_eq!(view.settings.font_size, initial_size + 1.0));
    vcx.update(|window, cx| focus.dispatch_action(&ZoomOut, window, cx));
    wb.read_with(&vcx, |view, _| assert_eq!(view.settings.font_size, initial_size));

    vcx.update(|window, cx| focus.dispatch_action(&ToggleTheme, window, cx));
    wb.read_with(&vcx, |view, _| assert_eq!(view.theme.name, "Aura Spirit Dracula"));

    // Regression check: child EventEmitter theme switch from ExtensionsPanel / CommandPalette must not re-entrantly panic
    let extensions = wb.read_with(&vcx, |view, _| view.extensions.clone());
    extensions.update(&mut vcx, |_, cx| {
        cx.emit(vsc_ui::extensions_panel::SelectThemeEvent("Ocean Teal"));
    });
    wb.read_with(&vcx, |view, _| assert_eq!(view.theme.name, "Ocean Teal"));

    let palette = wb.read_with(&vcx, |view, _| view.palette.clone());
    palette.update(&mut vcx, |_, cx| {
        cx.emit(vsc_ui::command_palette::PaletteResult::RunCommand("theme.toggle"));
    });
    wb.read_with(&vcx, |view, _| assert_eq!(view.theme.name, "Aura Spirit Dracula"));

    // Verify BrowsePath directory listing & switching workspace folder via Palette
    let second_root = std::env::temp_dir().join(format!("vsc_ui_test_folder_{nanos}"));
    fs::create_dir_all(&second_root).unwrap();
    fs::write(second_root.join("lib.rs"), "pub fn ok() {}\n").unwrap();

    let (_, entries) = vsc_ui::command_palette::CommandPalette::browse_entries_for_query(
        &second_root,
        &format!("{}/", second_root.display()),
    );
    assert!(entries.iter().any(|e| e.label == "lib.rs"));

    palette.update(&mut vcx, |_, cx| {
        cx.emit(vsc_ui::command_palette::PaletteResult::OpenFolder(
            second_root.clone(),
        ));
    });
    wb.read_with(&vcx, |view, cx| {
        assert_eq!(view.workspace_root, second_root);
        assert!(
            view.explorer
                .read(cx)
                .model
                .visible_entries()
                .iter()
                .any(|e| e.name == "lib.rs")
        );
    });

    vcx.run_until_parked();
    fs::remove_dir_all(&root).ok();
    fs::remove_dir_all(&second_root).ok();
}
