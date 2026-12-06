pub mod icons;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HighlightToken {
    Normal,
    Keyword,
    KeywordControl,
    KeywordModifier,
    KeywordFunction,
    KeywordImport,
    KeywordOperator,
    Operator,
    Function,
    Type,
    Namespace,
    Variable,
    VariableSpecial,
    Constant,
    Number,
    String,
    Comment,
    Punctuation,
    PunctuationBracket,
    PunctuationDelimiter,
    PunctuationSpecial,
    Attribute,
    Label,
    Tag,
    Property,
}

#[derive(Clone, Copy, Debug)]
pub struct SyntaxStyle {
    pub color: u32,
    pub italic: bool,
    pub bold: bool,
}

impl SyntaxStyle {
    pub const fn plain(color: u32) -> Self {
        Self {
            color,
            italic: false,
            bold: false,
        }
    }

    pub const fn italic(color: u32) -> Self {
        Self {
            color,
            italic: true,
            bold: false,
        }
    }

    pub const fn bold(color: u32) -> Self {
        Self {
            color,
            italic: false,
            bold: true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub name: &'static str,
    pub is_translucent: bool,
    pub editor_bg: u32,
    pub sidebar_bg: u32,
    pub panel_bg: u32,
    pub tab_bar_bg: u32,
    pub elevated_bg: u32,
    pub input_bg: u32,
    pub hover_bg: u32,
    pub selection_bg: u32,
    pub editor_selection_bg: u32,
    pub border_transparent: u32,
    pub widget_border: u32,
    pub fg: u32,
    pub muted_fg: u32,
    pub placeholder_fg: u32,
    pub accent: u32,
    pub active_tab_fg: u32,
    pub inactive_tab_fg: u32,
    pub cursor_color: u32,
    pub line_number: u32,
    pub active_line_number: u32,
    pub bracket_match_bg: u32,
    pub bracket_match_border: u32,
    pub find_match_bg: u32,
    pub error: u32,
    pub warning: u32,
    pub info: u32,
    pub hint: u32,
    pub git_added: u32,
    pub git_modified: u32,
    pub git_deleted: u32,
    pub git_ignored: u32,
    pub backdrop_dim: u32,
}

impl Theme {
    pub fn ocean_teal() -> Self {
        Self {
            name: "Ocean Teal",
            is_translucent: false,
            editor_bg: 0x131a1dff,
            sidebar_bg: 0x141e21ff,
            panel_bg: 0x12191bff,
            tab_bar_bg: 0x131a1dff,
            elevated_bg: 0x151f23eb,
            input_bg: 0x162125ff,
            hover_bg: 0x19282dff,
            selection_bg: 0x1f363dff,
            editor_selection_bg: 0x5bb9d638,
            border_transparent: 0x00000000,
            widget_border: 0x00000000,
            fg: 0xdde2e3ff,
            muted_fg: 0xb1bbbeff,
            placeholder_fg: 0x7db9ccaa,
            accent: 0x5bb9d6ff,
            active_tab_fg: 0x5bb9d6ff,
            inactive_tab_fg: 0x7db9ccff,
            cursor_color: 0x5bb9d6ff,
            line_number: 0x565b5cff,
            active_line_number: 0x5bb9d6ff,
            bracket_match_bg: 0x5bb9d625,
            bracket_match_border: 0x00000000,
            find_match_bg: 0x5bb9d655,
            error: 0xff6767ff,
            warning: 0xffca85ff,
            info: 0x5bb9d6ff,
            hint: 0x61ffcaff,
            git_added: 0x61ffcaff,
            git_modified: 0xffca85ff,
            git_deleted: 0xff6767ff,
            git_ignored: 0x565b5cff,
            backdrop_dim: 0x090d1068,
        }
    }

    pub fn aura_spirit_dracula() -> Self {
        Self {
            name: "Aura Spirit Dracula",
            is_translucent: true,
            editor_bg: 0x13151dcc,
            sidebar_bg: 0x13151dcc,
            panel_bg: 0x13151dcc,
            tab_bar_bg: 0x13151dcc,
            elevated_bg: 0x13151de0,
            input_bg: 0x181a24ee,
            hover_bg: 0x1f2130aa,
            selection_bg: 0x26243acc,
            editor_selection_bg: 0x3d375e7f,
            border_transparent: 0x00000000,
            widget_border: 0x00000000,
            fg: 0xedeceeff,
            muted_fg: 0xadacaeff,
            placeholder_fg: 0x80e2ffff,
            accent: 0xa277ffff,
            active_tab_fg: 0x61ffcaff,
            inactive_tab_fg: 0x6d6d6dff,
            cursor_color: 0xa277ffff,
            line_number: 0xa394f033,
            active_line_number: 0xa277ffff,
            bracket_match_bg: 0x3d375e55,
            bracket_match_border: 0x00000000,
            find_match_bg: 0x3d375e7f,
            error: 0xff6767ff,
            warning: 0xffca85ff,
            info: 0xa277ffff,
            hint: 0x61ffcaff,
            git_added: 0x61ffcaff,
            git_modified: 0xffca85ff,
            git_deleted: 0xff6767ff,
            git_ignored: 0x4d4d4dff,
            backdrop_dim: 0x08090e70,
        }
    }

    pub fn syntax_style(&self, token: HighlightToken) -> SyntaxStyle {
        match token {
            HighlightToken::Normal | HighlightToken::Variable | HighlightToken::Property => {
                SyntaxStyle::plain(self.fg)
            }
            HighlightToken::Keyword
            | HighlightToken::KeywordControl
            | HighlightToken::Attribute
            | HighlightToken::Label
            | HighlightToken::Tag => SyntaxStyle::plain(0xc46abfff),
            HighlightToken::KeywordModifier
            | HighlightToken::KeywordFunction
            | HighlightToken::KeywordImport => SyntaxStyle::italic(0xc9765dff),
            HighlightToken::KeywordOperator
            | HighlightToken::Operator
            | HighlightToken::PunctuationSpecial => SyntaxStyle::plain(0x8cd1eaff),
            HighlightToken::Function => SyntaxStyle::plain(0x7495ddff),
            HighlightToken::Type | HighlightToken::Namespace => SyntaxStyle::plain(0xecbf6cff),
            HighlightToken::VariableSpecial => SyntaxStyle::italic(0xc46abfff),
            HighlightToken::Constant | HighlightToken::Number | HighlightToken::String => {
                SyntaxStyle::plain(0xaac87dff)
            }
            HighlightToken::Comment => SyntaxStyle::italic(0x4e525fff),
            HighlightToken::Punctuation => SyntaxStyle::plain(self.fg),
            HighlightToken::PunctuationBracket | HighlightToken::PunctuationDelimiter => {
                SyntaxStyle::plain(0xbe65bbff)
            }
        }
    }
}

pub struct ThemeRegistry;

impl ThemeRegistry {
    pub fn all() -> Vec<Theme> {
        vec![Theme::ocean_teal(), Theme::aura_spirit_dracula()]
    }

    pub fn by_name(name: &str) -> Theme {
        Self::all()
            .into_iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
            .unwrap_or_else(Theme::ocean_teal)
    }
}
