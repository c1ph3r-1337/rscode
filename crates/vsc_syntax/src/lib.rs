use std::ops::Range;
use std::path::Path;
use tree_sitter::{Language, Parser, Query, QueryCursor, StreamingIterator, Tree};
use vsc_theme::HighlightToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LanguageId {
    Rust,
    Python,
    Json,
    Bash,
    C,
    Css,
    Html,
    PlainText,
}

impl LanguageId {
    pub fn from_path(path: &Path) -> Self {
        match path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("rs") => Self::Rust,
            Some("py" | "pyw") => Self::Python,
            Some("json" | "jsonc") => Self::Json,
            Some("sh" | "bash" | "zsh") => Self::Bash,
            Some("c" | "h") => Self::C,
            Some("css") => Self::Css,
            Some("html" | "htm") => Self::Html,
            _ => Self::PlainText,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Python => "Python",
            Self::Json => "JSON",
            Self::Bash => "Shell Script",
            Self::C => "C",
            Self::Css => "CSS",
            Self::Html => "HTML",
            Self::PlainText => "Plain Text",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightSpan {
    pub range: Range<usize>,
    pub token: HighlightToken,
}

pub trait SyntaxEngine: Send + Sync {
    fn parse(&mut self, text: &str);
    fn highlight_range(&self, text: &str, byte_range: Range<usize>) -> Vec<HighlightSpan>;
    fn language(&self) -> LanguageId;
}

pub struct TreeSitterEngine {
    language_id: LanguageId,
    parser: Parser,
    query: Option<Query>,
    tree: Option<Tree>,
}

impl TreeSitterEngine {
    pub fn new(language_id: LanguageId) -> Self {
        let mut parser = Parser::new();
        let query = Self::setup_language(&mut parser, language_id);
        Self {
            language_id,
            parser,
            query,
            tree: None,
        }
    }

    fn setup_language(parser: &mut Parser, id: LanguageId) -> Option<Query> {
        let (lang, query_src): (Language, &str) = match id {
            LanguageId::Rust => (
                tree_sitter_rust::LANGUAGE.into(),
                include_str!("../queries/rust_highlights.scm"),
            ),
            LanguageId::Python => (
                tree_sitter_python::LANGUAGE.into(),
                tree_sitter_python::HIGHLIGHTS_QUERY,
            ),
            LanguageId::Json => (
                tree_sitter_json::LANGUAGE.into(),
                tree_sitter_json::HIGHLIGHTS_QUERY,
            ),
            LanguageId::Bash => (
                tree_sitter_bash::LANGUAGE.into(),
                tree_sitter_bash::HIGHLIGHT_QUERY,
            ),
            LanguageId::C => (
                tree_sitter_c::LANGUAGE.into(),
                tree_sitter_c::HIGHLIGHT_QUERY,
            ),
            LanguageId::Css => (
                tree_sitter_css::LANGUAGE.into(),
                tree_sitter_css::HIGHLIGHTS_QUERY,
            ),
            LanguageId::Html => (
                tree_sitter_html::LANGUAGE.into(),
                tree_sitter_html::HIGHLIGHTS_QUERY,
            ),
            LanguageId::PlainText => return None,
        };
        parser.set_language(&lang).ok()?;
        Query::new(&lang, query_src).ok()
    }
}

impl SyntaxEngine for TreeSitterEngine {
    fn parse(&mut self, text: &str) {
        if self.language_id == LanguageId::PlainText {
            self.tree = None;
            return;
        }
        self.tree = self.parser.parse(text, None);
    }

    fn highlight_range(&self, text: &str, byte_range: Range<usize>) -> Vec<HighlightSpan> {
        let (Some(tree), Some(query)) = (&self.tree, &self.query) else {
            return Vec::new();
        };
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(byte_range.clone());
        let capture_names = query.capture_names();
        let mut raw_spans: Vec<HighlightSpan> = Vec::new();

        let mut captures = cursor.captures(query, tree.root_node(), text.as_bytes());
        while let Some((mat, capture_idx)) = captures.next() {
            let cap = &mat.captures[*capture_idx];
            let node_range = cap.node.byte_range();
            let start = node_range.start.max(byte_range.start);
            let end = node_range.end.min(byte_range.end);
            if start >= end {
                continue;
            }
            let name = capture_names[cap.index as usize];
            if let Some(token) = map_capture_name(name) {
                raw_spans.push(HighlightSpan {
                    range: start..end,
                    token,
                });
            }
        }

        // Later specific patterns override earlier generic ones at identical ranges;
        // sort by start then length so renderer can resolve flat non-overlapping runs.
        raw_spans.sort_by(|a, b| a.range.start.cmp(&b.range.start).then(a.range.len().cmp(&b.range.len())));
        raw_spans
    }

    fn language(&self) -> LanguageId {
        self.language_id
    }
}

fn map_capture_name(name: &str) -> Option<HighlightToken> {
    Some(match name {
        "keyword.function" => HighlightToken::KeywordFunction,
        "keyword.import" => HighlightToken::KeywordImport,
        "keyword.modifier" => HighlightToken::KeywordModifier,
        "keyword.operator" => HighlightToken::KeywordOperator,
        "keyword.control"
        | "keyword.control.conditional"
        | "keyword.control.return"
        | "keyword.control.repeat"
        | "keyword.special" => HighlightToken::KeywordControl,
        s if s.starts_with("keyword") => HighlightToken::Keyword,
        "operator" => HighlightToken::Operator,
        s if s.starts_with("function") || s == "constructor" => HighlightToken::Function,
        "namespace" | "module" => HighlightToken::Namespace,
        s if s.starts_with("type") || s == "class" => HighlightToken::Type,
        "variable.special" | "variable.builtin" => HighlightToken::VariableSpecial,
        s if s.starts_with("variable") => HighlightToken::Variable,
        "constant" | "constant.builtin" | "boolean" => HighlightToken::Constant,
        s if s.starts_with("number") => HighlightToken::Number,
        s if s.starts_with("string") => HighlightToken::String,
        s if s.starts_with("comment") => HighlightToken::Comment,
        "punctuation.special" => HighlightToken::PunctuationSpecial,
        "punctuation.bracket" => HighlightToken::PunctuationBracket,
        "punctuation.delimiter" => HighlightToken::PunctuationDelimiter,
        s if s.starts_with("punctuation") => HighlightToken::Punctuation,
        s if s.starts_with("attribute") => HighlightToken::Attribute,
        "label" => HighlightToken::Label,
        s if s.starts_with("tag") => HighlightToken::Tag,
        "property" => HighlightToken::Property,
        _ => return None,
    })
}
