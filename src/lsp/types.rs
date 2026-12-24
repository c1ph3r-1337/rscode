use std::path::PathBuf;
use std::sync::Arc;

pub const MOD_MUTABLE: u32 = 1 << 0;
pub const MOD_UNSAFE: u32 = 1 << 1;
pub const MOD_DEPRECATED: u32 = 1 << 2;
pub const MOD_ASYNC: u32 = 1 << 3;
pub const MOD_STATIC: u32 = 1 << 4;
pub const MOD_DEFAULT_LIBRARY: u32 = 1 << 5;


#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LspStatus {
    Idle,
    Starting,
    Indexing(String),
    Ready,
    Error(String),
}

impl LspStatus {
    pub fn label(&self) -> String {
        match self {
            LspStatus::Idle => "RA: Idle".into(),
            LspStatus::Starting => "RA: Starting…".into(),
            LspStatus::Indexing(msg) => format!("RA: {msg}"),
            LspStatus::Ready => "rust-analyzer".into(),
            LspStatus::Error(err) => format!("RA: {err}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub severity: u8, // 1=error, 2=warn, 3=info, 4=hint
    pub code: Option<String>,
    pub message: String,
    pub related: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct InlayHint {
    pub line: usize,
    pub col: usize,
    pub label: String,
    pub text_edit: Option<(usize, usize, String)>,
}

#[derive(Clone, Debug)]
pub struct CompletionItem {
    pub label: String,
    pub detail: Option<String>,
    pub insert_text: String,
    pub filter_text: String,
    pub sort_text: String,
    pub kind: u64,
    pub preselect: bool,
}

#[derive(Clone, Debug)]
pub struct TextEditItem {
    pub uri: String,
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub new_text: String,
}

#[derive(Clone, Debug)]
pub struct CodeActionItem {
    pub title: String,
    pub edits: Vec<TextEditItem>,
    pub command: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticSpan {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub token_type: Arc<str>,
    pub mutable: bool,
    pub modifiers: u32,
}

impl SemanticSpan {
    pub fn has_mod(&self, bit: u32) -> bool {
        (self.modifiers & bit) != 0
    }
}

#[derive(Clone, Debug)]
pub struct LocationItem {
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
}

#[derive(Clone, Debug)]
pub enum LspEvent {
    Status(LspStatus),
    Diagnostics { uri: String, items: Vec<Diagnostic> },
    InlayHints { uri: String, version: i32, request_gen: u64, items: Vec<InlayHint> },
    SemanticTokens { uri: String, version: i32, request_gen: u64, items: Vec<SemanticSpan> },
    RefreshHints,
    Hover { uri: String, request_gen: u64, text: String, line: usize, col: usize },
    Completions { uri: String, request_gen: u64, items: Vec<CompletionItem> },
    Definition { uri: String, request_gen: u64, path: PathBuf, line: usize, col: usize },
    References { uri: String, request_gen: u64, items: Vec<LocationItem> },
    Formatting { uri: String, request_gen: u64, edits: Vec<TextEditItem> },
    CodeActions { uri: String, request_gen: u64, items: Vec<CodeActionItem> },
    Log(String),
}

