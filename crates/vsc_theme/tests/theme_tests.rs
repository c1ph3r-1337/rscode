use std::path::Path;
use vsc_theme::icons::{EmbeddedAssets, resolve_file_icon, resolve_folder_icon, ui_icon_path};
use vsc_theme::{Theme, ThemeRegistry};

#[test]
fn material_icons_resolve_and_are_embedded() {
    let rs = resolve_file_icon(Path::new("src/main.rs"));
    assert_eq!(rs, "material_icons/rust.svg");
    assert!(EmbeddedAssets::get(rs).is_some());

    let toml = resolve_file_icon(Path::new("Cargo.toml"));
    assert_eq!(toml, "material_icons/toml.svg");
    assert!(EmbeddedAssets::get(toml).is_some());

    let unknown = resolve_file_icon(Path::new("mystery.xyz123"));
    assert_eq!(unknown, "material_icons/file.svg");
    assert!(EmbeddedAssets::get(unknown).is_some());

    let src_closed = resolve_folder_icon("src", false);
    let src_open = resolve_folder_icon("src", true);
    assert!(EmbeddedAssets::get(src_closed).is_some());
    assert!(EmbeddedAssets::get(src_open).is_some());

    for ui_name in [
        "file_add",
        "folder_add",
        "rotate_cw",
        "list_collapse",
        "play_filled",
        "close",
        "sparkle",
        "terminal",
        "blocks",
    ] {
        assert!(
            EmbeddedAssets::get(&ui_icon_path(ui_name)).is_some(),
            "missing UI icon {ui_name}"
        );
    }
}

#[test]
fn themes_preserve_user_palettes() {
    let ocean = Theme::ocean_teal();
    assert_eq!(ocean.editor_bg, 0x131a1dff);
    assert_eq!(ocean.sidebar_bg, 0x141e21ff);
    assert_eq!(ocean.panel_bg, 0x12191bff);
    assert_eq!(ocean.accent, 0x5bb9d6ff);

    let aura = ThemeRegistry::by_name("Aura Spirit Dracula");
    assert!(aura.is_translucent);
    assert_eq!(aura.accent, 0xa277ffff);
    assert_eq!(aura.active_tab_fg, 0x61ffcaff);
}
