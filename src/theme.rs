use std::collections::HashMap;

use gpui::{Rgba, rgba};

#[derive(Clone, Debug)]
pub struct ThemePalette {
    pub name: String,
    pub editor_bg: Rgba,
    pub sidebar_bg: Rgba,
    pub panel_bg: Rgba,
    pub elevated_bg: Rgba,
    pub input_bg: Rgba,
    pub border: Rgba,
    pub accent: Rgba,
    pub accent_dim: Rgba,
    pub fg: Rgba,
    pub fg_muted: Rgba,
    pub line_number: Rgba,
    pub list_hover: Rgba,
    pub list_active: Rgba,
    pub selection: Rgba,
    pub find_match: Rgba,
    pub find_active: Rgba,
    pub git_modified: Rgba,
    pub git_untracked: Rgba,
    pub git_added: Rgba,
    pub git_deleted: Rgba,
    pub diag_error: Rgba,
    pub diag_warn: Rgba,
    pub syn_keyword: Rgba,
    pub syn_func: Rgba,
    pub syn_string: Rgba,
    pub syn_comment: Rgba,
    pub syn_type: Rgba,
    pub syn_number: Rgba,
    pub syn_macro: Rgba,
    pub syn_punct: Rgba,
}

pub fn parse_hex(hex: &str) -> Option<Rgba> {
    let s = hex.trim().strip_prefix('#')?;
    let val = match s.len() {
        6 => (u32::from_str_radix(s, 16).ok()? << 8) | 0xff,
        8 => u32::from_str_radix(s, 16).ok()?,
        _ => return None,
    };
    Some(rgba(val))
}

impl ThemePalette {
    pub fn preset_names() -> &'static [&'static str] {
        &[
            "Default",
            "Material Ocean Green",
            "Material Theme Ocean",
            "Tokyo Night",
            "Catppuccin Mocha",
            "Nord",
            "Rose Pine",
            "Gruvbox Dark",
            "One Dark Pro",
        ]
    }

    pub fn from_name(name: &str, overrides: &HashMap<String, String>) -> Self {
        let mut t = match name {
            "Material Theme Ocean" => Self {
                name: name.into(),
                editor_bg: rgba(0x0f111aff),
                sidebar_bg: rgba(0x090b10ff),
                panel_bg: rgba(0x090b10ff),
                elevated_bg: rgba(0x131622ff),
                input_bg: rgba(0x1a1d2bff),
                border: rgba(0x23273aff),
                accent: rgba(0x84ffffff),
                accent_dim: rgba(0x84ffff30),
                fg: rgba(0xeeffffff),
                fg_muted: rgba(0x676e95ff),
                line_number: rgba(0x3b3f51ff),
                list_hover: rgba(0x1f2233ff),
                list_active: rgba(0x282d42ff),
                selection: rgba(0x717cb438),
                find_match: rgba(0x84ffff33),
                find_active: rgba(0x84ffff66),
                git_modified: rgba(0xffcb6bff),
                git_untracked: rgba(0xc3e88dff),
                git_added: rgba(0xc3e88dff),
                git_deleted: rgba(0xf07178ff),
                diag_error: rgba(0xff5370ff),
                diag_warn: rgba(0xffcb6bff),
                syn_keyword: rgba(0xc792eaff),
                syn_func: rgba(0x82aaffff),
                syn_string: rgba(0xc3e88dff),
                syn_comment: rgba(0x546e7aff),
                syn_type: rgba(0xffcb6bff),
                syn_number: rgba(0xf78c6cff),
                syn_macro: rgba(0x82aaffff),
                syn_punct: rgba(0x89ddffff),
            },
            "Tokyo Night" => Self {
                name: name.into(),
                editor_bg: rgba(0x1a1b26ff),
                sidebar_bg: rgba(0x16161eff),
                panel_bg: rgba(0x16161eff),
                elevated_bg: rgba(0x1f2335ff),
                input_bg: rgba(0x24283bff),
                border: rgba(0x2f3549ff),
                accent: rgba(0x7aa2f7ff),
                accent_dim: rgba(0x7aa2f730),
                fg: rgba(0xc0caf5ff),
                fg_muted: rgba(0x565f89ff),
                line_number: rgba(0x3b4261ff),
                list_hover: rgba(0x292e42ff),
                list_active: rgba(0x33467cff),
                selection: rgba(0x7aa2f738),
                find_match: rgba(0x7aa2f733),
                find_active: rgba(0x7aa2f766),
                git_modified: rgba(0xe0af68ff),
                git_untracked: rgba(0x9ece6aff),
                git_added: rgba(0x9ece6aff),
                git_deleted: rgba(0xf7768eff),
                diag_error: rgba(0xf7768eff),
                diag_warn: rgba(0xe0af68ff),
                syn_keyword: rgba(0xbb9af7ff),
                syn_func: rgba(0x7aa2f7ff),
                syn_string: rgba(0x9ece6aff),
                syn_comment: rgba(0x565f89ff),
                syn_type: rgba(0x2ac3deff),
                syn_number: rgba(0xff9e64ff),
                syn_macro: rgba(0x7dcfffff),
                syn_punct: rgba(0x89ddffff),
            },
            "Catppuccin Mocha" => Self {
                name: name.into(),
                editor_bg: rgba(0x1e1e2eff),
                sidebar_bg: rgba(0x181825ff),
                panel_bg: rgba(0x11111bff),
                elevated_bg: rgba(0x242437ff),
                input_bg: rgba(0x313244ff),
                border: rgba(0x45475aff),
                accent: rgba(0xcba6f7ff),
                accent_dim: rgba(0xcba6f730),
                fg: rgba(0xcdd6f4ff),
                fg_muted: rgba(0x7f849cff),
                line_number: rgba(0x585b70ff),
                list_hover: rgba(0x313244ff),
                list_active: rgba(0x45475aff),
                selection: rgba(0xcba6f738),
                find_match: rgba(0xf9e2af33),
                find_active: rgba(0xf9e2af66),
                git_modified: rgba(0xf9e2afff),
                git_untracked: rgba(0xa6e3a1ff),
                git_added: rgba(0xa6e3a1ff),
                git_deleted: rgba(0xf38ba8ff),
                diag_error: rgba(0xf38ba8ff),
                diag_warn: rgba(0xf9e2afff),
                syn_keyword: rgba(0xcba6f7ff),
                syn_func: rgba(0x89b4faff),
                syn_string: rgba(0xa6e3a1ff),
                syn_comment: rgba(0x6c7086ff),
                syn_type: rgba(0xf9e2afff),
                syn_number: rgba(0xfab387ff),
                syn_macro: rgba(0x94e2d5ff),
                syn_punct: rgba(0x9399b2ff),
            },
            "Nord" => Self {
                name: name.into(),
                editor_bg: rgba(0x2e3440ff),
                sidebar_bg: rgba(0x272c36ff),
                panel_bg: rgba(0x242933ff),
                elevated_bg: rgba(0x3b4252ff),
                input_bg: rgba(0x434c5eff),
                border: rgba(0x4c566aff),
                accent: rgba(0x88c0d0ff),
                accent_dim: rgba(0x88c0d030),
                fg: rgba(0xeceff4ff),
                fg_muted: rgba(0x8892a4ff),
                line_number: rgba(0x5c6577ff),
                list_hover: rgba(0x3b4252ff),
                list_active: rgba(0x434c5eff),
                selection: rgba(0x88c0d038),
                find_match: rgba(0x88c0d033),
                find_active: rgba(0x88c0d066),
                git_modified: rgba(0xebcb8bff),
                git_untracked: rgba(0xa3be8cff),
                git_added: rgba(0xa3be8cff),
                git_deleted: rgba(0xbf616aff),
                diag_error: rgba(0xbf616aff),
                diag_warn: rgba(0xebcb8bff),
                syn_keyword: rgba(0x81a1c1ff),
                syn_func: rgba(0x88c0d0ff),
                syn_string: rgba(0xa3be8cff),
                syn_comment: rgba(0x616e88ff),
                syn_type: rgba(0x8fbcbbff),
                syn_number: rgba(0xb48eadff),
                syn_macro: rgba(0xd08770ff),
                syn_punct: rgba(0xd8dee9ff),
            },
            "Rose Pine" => Self {
                name: name.into(),
                editor_bg: rgba(0x191724ff),
                sidebar_bg: rgba(0x1f1d2eff),
                panel_bg: rgba(0x16141fff),
                elevated_bg: rgba(0x26233aff),
                input_bg: rgba(0x26233aff),
                border: rgba(0x403d52ff),
                accent: rgba(0xebbcdaff),
                accent_dim: rgba(0xebbcda30),
                fg: rgba(0xe0def4ff),
                fg_muted: rgba(0x908caaff),
                line_number: rgba(0x6e6a86ff),
                list_hover: rgba(0x26233aff),
                list_active: rgba(0x312e47ff),
                selection: rgba(0xebbcda30),
                find_match: rgba(0xf6c17733),
                find_active: rgba(0xf6c17766),
                git_modified: rgba(0xf6c177ff),
                git_untracked: rgba(0x9ccfd8ff),
                git_added: rgba(0x9ccfd8ff),
                git_deleted: rgba(0xeb6f92ff),
                diag_error: rgba(0xeb6f92ff),
                diag_warn: rgba(0xf6c177ff),
                syn_keyword: rgba(0x31748fff),
                syn_func: rgba(0xebbcdaff),
                syn_string: rgba(0xf6c177ff),
                syn_comment: rgba(0x6e6a86ff),
                syn_type: rgba(0x9ccfd8ff),
                syn_number: rgba(0xc4a7e7ff),
                syn_macro: rgba(0xeb6f92ff),
                syn_punct: rgba(0x908caaff),
            },
            "Gruvbox Dark" => Self {
                name: name.into(),
                editor_bg: rgba(0x282828ff),
                sidebar_bg: rgba(0x1d2021ff),
                panel_bg: rgba(0x1d2021ff),
                elevated_bg: rgba(0x32302fff),
                input_bg: rgba(0x3c3836ff),
                border: rgba(0x504945ff),
                accent: rgba(0xfabd2fff),
                accent_dim: rgba(0xfabd2f30),
                fg: rgba(0xebdbb2ff),
                fg_muted: rgba(0xa89984ff),
                line_number: rgba(0x665c54ff),
                list_hover: rgba(0x3c3836ff),
                list_active: rgba(0x504945ff),
                selection: rgba(0xfabd2f35),
                find_match: rgba(0xfabd2f33),
                find_active: rgba(0xfabd2f66),
                git_modified: rgba(0xfabd2fff),
                git_untracked: rgba(0xb8bb26ff),
                git_added: rgba(0xb8bb26ff),
                git_deleted: rgba(0xfb4934ff),
                diag_error: rgba(0xfb4934ff),
                diag_warn: rgba(0xfabd2fff),
                syn_keyword: rgba(0xfb4934ff),
                syn_func: rgba(0xb8bb26ff),
                syn_string: rgba(0xb8bb26ff),
                syn_comment: rgba(0x928374ff),
                syn_type: rgba(0xfabd2fff),
                syn_number: rgba(0xd3869bff),
                syn_macro: rgba(0x8ec07cff),
                syn_punct: rgba(0xa89984ff),
            },
            "One Dark Pro" => Self {
                name: name.into(),
                editor_bg: rgba(0x282c34ff),
                sidebar_bg: rgba(0x21252bff),
                panel_bg: rgba(0x21252bff),
                elevated_bg: rgba(0x2c313aff),
                input_bg: rgba(0x1d1f23ff),
                border: rgba(0x3e4451ff),
                accent: rgba(0x61afefff),
                accent_dim: rgba(0x61afef30),
                fg: rgba(0xabb2bfff),
                fg_muted: rgba(0x5c6370ff),
                line_number: rgba(0x4b5263ff),
                list_hover: rgba(0x2c313aff),
                list_active: rgba(0x323842ff),
                selection: rgba(0x61afef38),
                find_match: rgba(0x61afef33),
                find_active: rgba(0x61afef66),
                git_modified: rgba(0xe5c07bff),
                git_untracked: rgba(0x98c379ff),
                git_added: rgba(0x98c379ff),
                git_deleted: rgba(0xe06c75ff),
                diag_error: rgba(0xe06c75ff),
                diag_warn: rgba(0xe5c07bff),
                syn_keyword: rgba(0xc678ddff),
                syn_func: rgba(0x61afefff),
                syn_string: rgba(0x98c379ff),
                syn_comment: rgba(0x5c6370ff),
                syn_type: rgba(0xe5c07bff),
                syn_number: rgba(0xd19a66ff),
                syn_macro: rgba(0x56b6c2ff),
                syn_punct: rgba(0xabb2bfff),
            },
            "Material Ocean Green" => Self {
                name: "Material Ocean Green".into(),
                editor_bg: rgba(0x181f17ff),
                sidebar_bg: rgba(0x1b2319ff),
                panel_bg: rgba(0x161c16ff),
                elevated_bg: rgba(0x1c251bff),
                input_bg: rgba(0x1d281cff),
                border: rgba(0x2b3e29ff),
                accent: rgba(0x99f08eff),
                accent_dim: rgba(0x99f08e33),
                fg: rgba(0xdde4dcff),
                fg_muted: rgba(0x889986ff),
                line_number: rgba(0x565d55ff),
                list_hover: rgba(0x233121ff),
                list_active: rgba(0x2e432bff),
                selection: rgba(0x99f08e38),
                find_match: rgba(0x99f08e33),
                find_active: rgba(0x99f08e55),
                git_modified: rgba(0xc6a961ff),
                git_untracked: rgba(0x7cc37fff),
                git_added: rgba(0x7cc37fff),
                git_deleted: rgba(0xc76d6dff),
                diag_error: rgba(0xff5370ff),
                diag_warn: rgba(0xffcb6bff),
                syn_keyword: rgba(0xc792eaff),
                syn_func: rgba(0x82aaffff),
                syn_string: rgba(0xc3e88dff),
                syn_comment: rgba(0x566456ff),
                syn_type: rgba(0xffcb6bff),
                syn_number: rgba(0xf78c6cff),
                syn_macro: rgba(0x82aaffff),
                syn_punct: rgba(0x89ddffff),
            },
            // Default: warm carbon charcoal with pure RSCode orange palette (zero blue).
            _ => Self {
                name: "Default".into(),
                editor_bg: rgba(0x141210ff),
                sidebar_bg: rgba(0x0f0d0bff),
                panel_bg: rgba(0x0f0d0bff),
                elevated_bg: rgba(0x1c1815ff),
                input_bg: rgba(0x241e1aff),
                border: rgba(0x332821ff),
                accent: rgba(0xf48430ff),
                accent_dim: rgba(0xf4843033),
                fg: rgba(0xece6e1ff),
                fg_muted: rgba(0x9c8c80ff),
                line_number: rgba(0x5e524aff),
                list_hover: rgba(0x261f1aff),
                list_active: rgba(0x362417ff),
                selection: rgba(0xf4843038),
                find_match: rgba(0xf4843033),
                find_active: rgba(0xf4843066),
                git_modified: rgba(0xe6b566ff),
                git_untracked: rgba(0xa9c97eff),
                git_added: rgba(0xa9c97eff),
                git_deleted: rgba(0xe06c65ff),
                diag_error: rgba(0xff5a5fff),
                diag_warn: rgba(0xffb454ff),
                syn_keyword: rgba(0xf48430ff),
                syn_func: rgba(0xffb470ff),
                syn_string: rgba(0xe6c79cff),
                syn_comment: rgba(0x706359ff),
                syn_type: rgba(0xffcf86ff),
                syn_number: rgba(0xf48430ff),
                syn_macro: rgba(0xff9f5aff),
                syn_punct: rgba(0xc4a48bff),
            },
        };
        // Keep the agreed Material Ocean Rust syntax colors consistent across every theme
        // so switching themes changes UI chrome/background/accent without scrambling code colors.
        t.syn_keyword = rgba(0xc792eaff);
        t.syn_func = rgba(0x82aaffff);
        t.syn_string = rgba(0xc3e88dff);
        t.syn_type = rgba(0xffcb6bff);
        t.syn_number = rgba(0xf78c6cff);
        t.syn_macro = rgba(0x82aaffff);
        t.syn_punct = rgba(0x89ddffff);

        // Apply VS Code colorCustomizations only for the default green theme so preset switching changes all colors cleanly.
        if t.name == "Material Ocean Green" && !overrides.is_empty() {
            let apply = |key: &str, slot: &mut Rgba| {
                if let Some(hex) = overrides.get(key)
                    && let Some(c) = parse_hex(hex)
                {
                    *slot = c;
                }
            };
            apply("editor.background", &mut t.editor_bg);
            apply("sideBar.background", &mut t.sidebar_bg);
            apply("panel.background", &mut t.panel_bg);
            apply("quickInput.background", &mut t.elevated_bg);
            apply("input.background", &mut t.input_bg);
            apply("input.border", &mut t.border);
            apply("editorCursor.foreground", &mut t.accent);
            apply("input.foreground", &mut t.fg);
            apply("editorLineNumber.foreground", &mut t.line_number);
            apply("list.hoverBackground", &mut t.list_hover);
            apply("list.activeSelectionBackground", &mut t.list_active);
            apply("editor.selectionBackground", &mut t.selection);
            apply("editor.findMatchBackground", &mut t.find_active);
            apply("editor.findMatchHighlightBackground", &mut t.find_match);
        }
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_presets_changes_all_core_colors() {
        let overrides = HashMap::new();
        let green = ThemePalette::from_name("Material Ocean Green", &overrides);
        let dark = ThemePalette::from_name("Default", &overrides);
        let tokyo = ThemePalette::from_name("Tokyo Night", &overrides);
        let nord = ThemePalette::from_name("Nord", &overrides);
        assert_eq!(dark.name, "Default");
        assert_ne!(dark.editor_bg, green.editor_bg);
        assert_ne!(green.editor_bg, tokyo.editor_bg);
        assert_ne!(green.accent, tokyo.accent);
        assert_ne!(tokyo.sidebar_bg, nord.sidebar_bg);
        assert_eq!(dark.syn_func, green.syn_func);
        assert_eq!(tokyo.syn_string, green.syn_string);
        assert_eq!(nord.syn_type, green.syn_type);
        assert_eq!(dark.syn_number, green.syn_number);
        assert_eq!(dark.syn_punct, green.syn_punct);
    }
}
