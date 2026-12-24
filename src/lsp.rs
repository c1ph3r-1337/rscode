use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const MAX_LSP_MESSAGE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_STDERR_LINES: usize = 500;

pub const MOD_MUTABLE: u32 = 1 << 0;
pub const MOD_UNSAFE: u32 = 1 << 1;
pub const MOD_DEPRECATED: u32 = 1 << 2;
pub const MOD_ASYNC: u32 = 1 << 3;
pub const MOD_STATIC: u32 = 1 << 4;
pub const MOD_DEFAULT_LIBRARY: u32 = 1 << 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PositionEncoding {
    Utf8,
    #[default]
    Utf16,
}

/// Converts a UTF-8 byte offset inside `line` into an LSP column in `enc`.
pub fn byte_to_lsp_col(line: &str, byte_col: usize, enc: PositionEncoding) -> usize {
    let clamped = clamp_char_boundary(line, byte_col);
    match enc {
        PositionEncoding::Utf8 => clamped,
        PositionEncoding::Utf16 => line[..clamped].encode_utf16().count(),
    }
}

/// Converts an LSP column in `enc` back into a valid UTF-8 byte offset inside `line`.
pub fn lsp_col_to_byte(line: &str, lsp_col: usize, enc: PositionEncoding) -> usize {
    match enc {
        PositionEncoding::Utf8 => clamp_char_boundary(line, lsp_col),
        PositionEncoding::Utf16 => {
            let mut u16_pos = 0usize;
            for (byte_idx, ch) in line.char_indices() {
                if u16_pos >= lsp_col {
                    return byte_idx;
                }
                u16_pos += ch.len_utf16();
            }
            line.len()
        }
    }
}

pub fn clamp_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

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
pub enum LspEvent {
    Status(LspStatus),
    Diagnostics { uri: String, items: Vec<Diagnostic> },
    InlayHints { uri: String, version: i32, request_gen: u64, items: Vec<InlayHint> },
    SemanticTokens { uri: String, version: i32, request_gen: u64, items: Vec<SemanticSpan> },
    RefreshHints,
    Hover { uri: String, request_gen: u64, text: String, line: usize, col: usize },
    Completions { uri: String, request_gen: u64, items: Vec<CompletionItem> },
    Definition { uri: String, request_gen: u64, path: PathBuf, line: usize, col: usize },
    CodeActions { uri: String, request_gen: u64, items: Vec<CodeActionItem> },
    Log(String),
}

pub fn find_rust_analyzer() -> Option<PathBuf> {
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join("rust-analyzer");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let toolchains = home.join(".rustup/toolchains");
    if let Ok(entries) = std::fs::read_dir(toolchains) {
        let mut candidates: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("bin/rust-analyzer"))
            .filter(|p| p.is_file())
            .collect();
        candidates.sort();
        if let Some(best) = candidates.pop() {
            return Some(best);
        }
    }
    None
}

pub fn strip_snippet_placeholders(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                let start = i + 2;
                if let Some(end_rel) = s[start..].find('}') {
                    let inner = &s[start..start + end_rel];
                    if let Some((_, default)) = inner.split_once(':') {
                        out.push_str(default);
                    }
                    i = start + end_rel + 1;
                    continue;
                }
            } else if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                i += 2;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                continue;
            }
        }
        let Some(ch) = s[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Cached `PathBuf -> file://` URI conversion to avoid repeated `canonicalize()` syscalls (`OPT-018`).
pub fn file_uri(path: &Path) -> String {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = lock_unpoison(cache).get(path).cloned() {
        return hit;
    }
    let uri = compute_file_uri(path);
    lock_unpoison(cache).insert(path.to_path_buf(), uri.clone());
    uri
}

fn compute_file_uri(path: &Path) -> String {
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = abs.to_string_lossy();
    let mut encoded = String::with_capacity(raw.len() + 16);
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~' | b':') {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    format!("file://{encoded}")
}

pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let raw = uri.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(raw.len());
    let raw_bytes = raw.as_bytes();
    let mut i = 0;
    while i < raw_bytes.len() {
        if raw_bytes[i] == b'%'
            && i + 2 < raw_bytes.len()
            && let Ok(hex) = std::str::from_utf8(&raw_bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            bytes.push(val);
            i += 3;
            continue;
        }
        bytes.push(raw_bytes[i]);
        i += 1;
    }
    String::from_utf8(bytes).ok().map(PathBuf::from)
}

pub fn default_configuration_for_section(section: &str) -> Value {
    match section {
        "rust-analyzer" => json!({
            "checkOnSave": true,
            "check": { "command": "check" },
            "cargo": { "buildScripts": { "enable": true } },
            "procMacro": { "enable": true },
            "inlayHints": {
                "bindingModeHints": { "enable": false },
                "chainingHints": { "enable": true },
                "closingBraceHints": { "enable": false },
                "closureReturnTypeHints": { "enable": "with_block" },
                "lifetimeElisionHints": { "enable": "skip_trivial" },
                "parameterHints": { "enable": true },
                "typeHints": { "enable": true }
            },
            "hover": {
                "actions": { "enable": true, "run": { "enable": true }, "debug": { "enable": true }, "implementations": { "enable": true } }
            },
            "completion": {
                "autoimport": { "enable": true },
                "postfix": { "enable": true }
            },
            "diagnostics": { "enable": true },
            "lens": { "enable": true, "run": { "enable": true }, "debug": { "enable": true } }
        }),
        "evenBetterToml" | "taplo" => json!({
            "semanticTokens": true,
            "schema": { "enabled": true, "links": true, "catalogs": ["https://www.schemastore.org/api/json/catalog.json"] },
            "completion": { "maxKeys": 50 },
            "formatter": {
                "alignEntries": false,
                "alignComments": true,
                "arrayTrailingComma": true,
                "arrayAutoExpand": true,
                "arrayAutoCollapse": true,
                "compactArrays": true,
                "compactInlineTables": false,
                "inlineTableExpand": true,
                "columnWidth": 80,
                "indentTables": false,
                "indentEntries": false,
                "indentString": "  ",
                "trailingNewline": true,
                "reorderKeys": false,
                "reorderArrays": false,
                "allowedBlankLines": 2,
                "crlf": false
            }
        }),
        _ => json!({}),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ReqSlot {
    InlayHints,
    SemanticTokens,
    Hover,
    Completion,
    Definition,
    CodeAction,
}

#[derive(Clone, Copy)]
enum PendingKind {
    Init,
    Shutdown,
    InlayHints { version: i32, request_gen: u64 },
    SemanticTokens { version: i32, request_gen: u64 },
    Hover { line: usize, col: usize, request_gen: u64 },
    Completion { request_gen: u64 },
    Definition { request_gen: u64 },
    CodeAction { request_gen: u64 },
}

struct LspReaderCtx {
    tx: mpsc::Sender<LspEvent>,
    pending: Arc<Mutex<HashMap<i64, (PendingKind, String)>>>,
    stdin: Arc<Mutex<ChildStdin>>,
    init_flag: Arc<Mutex<bool>>,
    shutdown_done: Arc<Mutex<bool>>,
    pending_after_init: Arc<Mutex<Vec<Value>>>,
    legend: Arc<Mutex<Vec<Arc<str>>>>,
    mod_legend: Arc<Mutex<Vec<String>>>,
    encoding: Arc<Mutex<PositionEncoding>>,
}

pub struct LspClient {
    stdin: Arc<Mutex<ChildStdin>>,
    child: Mutex<Child>,
    next_id: Arc<Mutex<i64>>,
    pending: Arc<Mutex<HashMap<i64, (PendingKind, String)>>>,
    in_flight_slot: Mutex<HashMap<(ReqSlot, String), (i64, u64)>>,
    req_gen: Mutex<u64>,
    events_tx: mpsc::Sender<LspEvent>,
    pub events_rx: Mutex<mpsc::Receiver<LspEvent>>,
    version_map: Mutex<HashMap<String, i32>>,
    open_uris: Mutex<HashSet<String>>,
    pub root: PathBuf,
    initialized: Arc<Mutex<bool>>,
    shutdown_done: Arc<Mutex<bool>>,
    pending_after_init: Arc<Mutex<Vec<Value>>>,
    encoding: Arc<Mutex<PositionEncoding>>,
    stderr_log: Arc<Mutex<VecDeque<String>>>,
    shut_down: Mutex<bool>,
}

impl LspClient {
    pub fn start(root: &Path) -> Result<Self, String> {
        let bin = find_rust_analyzer().ok_or_else(|| "not found in PATH".to_owned())?;
        Self::start_command(&bin, &[], root)
    }

    pub fn start_command(bin: &Path, args: &[&str], root: &Path) -> Result<Self, String> {
        let mut child = Command::new(bin)
            .args(args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("spawn failed: {e}"))?;

        let stdin = Arc::new(Mutex::new(child.stdin.take().ok_or("no stdin")?));
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let stderr = child.stderr.take();
        let (tx, rx) = mpsc::channel();
        let pending: Arc<Mutex<HashMap<i64, (PendingKind, String)>>> = Arc::new(Mutex::new(HashMap::new()));
        let initialized = Arc::new(Mutex::new(false));
        let shutdown_done = Arc::new(Mutex::new(false));
        let pending_after_init: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let token_legend: Arc<Mutex<Vec<Arc<str>>>> = Arc::new(Mutex::new(Vec::new()));
        let token_mod_legend: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let encoding = Arc::new(Mutex::new(PositionEncoding::Utf16));
        let stderr_log: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_STDERR_LINES)));
        let _ = tx.send(LspEvent::Status(LspStatus::Starting));

        if let Some(err_stream) = stderr {
            let log_ref = stderr_log.clone();
            let tx_err = tx.clone();
            std::thread::spawn(move || {
                let reader = BufReader::new(err_stream);
                for line in reader.lines().map_while(Result::ok) {
                    {
                        let mut buf = lock_unpoison(&log_ref);
                        if buf.len() >= MAX_STDERR_LINES {
                            buf.pop_front();
                        }
                        buf.push_back(line.clone());
                    }
                    let _ = tx_err.send(LspEvent::Log(line));
                }
            });
        }

        let ctx = LspReaderCtx {
            tx: tx.clone(),
            pending: pending.clone(),
            stdin: stdin.clone(),
            init_flag: initialized.clone(),
            shutdown_done: shutdown_done.clone(),
            pending_after_init: pending_after_init.clone(),
            legend: token_legend,
            mod_legend: token_mod_legend,
            encoding: encoding.clone(),
        };
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut hdr_buf = String::new();
            let mut body_buf = Vec::new();
            while let Some(msg) = read_lsp_message_reuse(&mut reader, &mut hdr_buf, &mut body_buf) {
                handle_message(msg, &ctx);
            }
            if !*lock_unpoison(&ctx.shutdown_done) {
                let _ = ctx.tx.send(LspEvent::Status(LspStatus::Error("exited".into())));
            }
        });

        let client = Self {
            stdin,
            child: Mutex::new(child),
            next_id: Arc::new(Mutex::new(1)),
            pending,
            in_flight_slot: Mutex::new(HashMap::new()),
            req_gen: Mutex::new(0),
            events_tx: tx,
            events_rx: Mutex::new(rx),
            version_map: Mutex::new(HashMap::new()),
            open_uris: Mutex::new(HashSet::new()),
            root: root.to_path_buf(),
            initialized,
            shutdown_done,
            pending_after_init,
            encoding,
            stderr_log,
            shut_down: Mutex::new(false),
        };
        client.send_initialize();
        Ok(client)
    }

    pub fn position_encoding(&self) -> PositionEncoding {
        *lock_unpoison(&self.encoding)
    }

    pub fn stderr_lines(&self) -> Vec<String> {
        lock_unpoison(&self.stderr_log).iter().cloned().collect()
    }

    pub fn poll_events(&self) -> Vec<LspEvent> {
        let mut out = Vec::new();
        if let Ok(rx) = self.events_rx.lock() {
            while let Ok(ev) = rx.try_recv() {
                out.push(ev);
            }
        }
        out
    }

    pub fn latest_gen_for(&self, uri: &str, kind: &str) -> u64 {
        let slot = match kind {
            "inlay" => ReqSlot::InlayHints,
            "semantic" => ReqSlot::SemanticTokens,
            "hover" => ReqSlot::Hover,
            "completion" => ReqSlot::Completion,
            "definition" => ReqSlot::Definition,
            "code_action" => ReqSlot::CodeAction,
            _ => return 0,
        };
        lock_unpoison(&self.in_flight_slot)
            .get(&(slot, uri.to_owned()))
            .map(|&(_, g)| g)
            .unwrap_or(0)
    }

    fn send_json(&self, val: &Value) {
        let method = val.get("method").and_then(Value::as_str);
        if method != Some("initialize") && !*lock_unpoison(&self.initialized) {
            lock_unpoison(&self.pending_after_init).push(val.clone());
            return;
        }
        if let Ok(mut w) = self.stdin.lock() {
            let _ = write_lsp_message(&mut *w, val);
        }
    }

    fn cancel_request(&self, id: i64) {
        let val = json!({ "jsonrpc": "2.0", "method": "$/cancelRequest", "params": { "id": id } });
        if let Ok(mut w) = self.stdin.lock() {
            let _ = write_lsp_message(&mut *w, &val);
        }
    }

    fn send_request(&self, method: &str, params: Value, kind: PendingKind, uri: String) -> i64 {
        let id = {
            let mut next = lock_unpoison(&self.next_id);
            let id = *next;
            *next += 1;
            id
        };
        lock_unpoison(&self.pending).insert(id, (kind, uri));
        self.send_json(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        id
    }

    fn next_slot_request(&self, slot: ReqSlot, uri: &str) -> u64 {
        let req_gen = {
            let mut g = lock_unpoison(&self.req_gen);
            *g += 1;
            *g
        };
        if let Some((old_id, _)) = lock_unpoison(&self.in_flight_slot).get(&(slot, uri.to_owned())).copied()
            && lock_unpoison(&self.pending).contains_key(&old_id)
        {
            self.cancel_request(old_id);
        }
        req_gen
    }

    fn record_slot(&self, slot: ReqSlot, uri: String, id: i64, req_gen: u64) {
        lock_unpoison(&self.in_flight_slot).insert((slot, uri), (id, req_gen));
    }

    fn send_initialize(&self) {
        let root_uri = file_uri(&self.root);
        let params = json!({
            "processId": std::process::id(),
            "rootUri": root_uri,
            "capabilities": {
                "general": {
                    "positionEncodings": ["utf-8", "utf-16"]
                },
                "textDocument": {
                    "publishDiagnostics": { "relatedInformation": true, "codeDescriptionSupport": true },
                    "inlayHint": { "dynamicRegistration": false },
                    "semanticTokens": {
                        "dynamicRegistration": false,
                        "requests": { "full": true },
                        "tokenTypes": ["namespace","type","class","enum","interface","struct","typeParameter","parameter","variable","property","enumMember","event","function","method","macro","keyword","modifier","comment","string","number","regexp","operator","formatSpecifier","punctuation"],
                        "tokenModifiers": ["declaration","definition","readonly","static","deprecated","abstract","async","modification","documentation","defaultLibrary","mutable","unsafe","consuming","reference"],
                        "formats": ["relative"]
                    },
                    "hover": { "contentFormat": ["markdown", "plaintext"] },
                    "completion": { "completionItem": { "snippetSupport": false } },
                    "codeAction": { "codeActionLiteralSupport": { "codeActionKind": { "valueSet": ["quickfix", "refactor", "source"] } } },
                    "definition": { "linkSupport": true }
                },
                "window": { "workDoneProgress": true },
                "workspace": {
                    "configuration": true,
                    "didChangeConfiguration": { "dynamicRegistration": false },
                    "inlayHint": { "refreshSupport": true },
                    "semanticTokens": { "refreshSupport": true }
                }
            },
            "initializationOptions": default_configuration_for_section("rust-analyzer")
        });
        self.send_request("initialize", params, PendingKind::Init, String::new());
    }

    pub fn is_ready(&self) -> bool {
        *lock_unpoison(&self.initialized)
    }

    pub fn did_open(&self, path: &Path, text: &str) {
        let uri = file_uri(path);
        let already_open = !lock_unpoison(&self.open_uris).insert(uri.clone());
        if already_open {
            return;
        }
        let lang = if path.extension().is_some_and(|e| e == "toml") { "toml" } else { "rust" };
        lock_unpoison(&self.version_map).insert(uri.clone(), 1);
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": lang,
                    "version": 1,
                    "text": text,
                }
            }
        }));
    }

    pub fn did_close(&self, path: &Path) {
        let uri = file_uri(path);
        if !lock_unpoison(&self.open_uris).remove(&uri) {
            return;
        }
        lock_unpoison(&self.version_map).remove(&uri);
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didClose",
            "params": { "textDocument": { "uri": uri } }
        }));
    }

    pub fn did_change(&self, path: &Path, text: &str) {
        let uri = file_uri(path);
        if !lock_unpoison(&self.open_uris).contains(&uri) {
            self.did_open(path, text);
            return;
        }
        let version = {
            let mut map = lock_unpoison(&self.version_map);
            let v = map.entry(uri.clone()).or_insert(0);
            *v += 1;
            *v
        };
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": uri, "version": version },
                "contentChanges": [{ "text": text }]
            }
        }));
    }

    pub fn did_save(&self, path: &Path, text: &str) {
        let uri = file_uri(path);
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didSave",
            "params": {
                "textDocument": { "uri": uri },
                "text": text
            }
        }));
    }

    pub fn current_doc_version(&self, path: &Path) -> i32 {
        let uri = file_uri(path);
        lock_unpoison(&self.version_map).get(&uri).copied().unwrap_or(1)
    }

    pub fn request_inlay_hints(&self, path: &Path, text: &str) {
        if !self.is_ready() {
            return;
        }
        let uri = file_uri(path);
        let version = lock_unpoison(&self.version_map).get(&uri).copied().unwrap_or(1);
        let lines: Vec<&str> = text.split('\n').collect();
        let end_line = lines.len().saturating_sub(1);
        let enc = self.position_encoding();
        let end_char = lines.last().map(|l| byte_to_lsp_col(l, l.len(), enc)).unwrap_or(0);
        let req_gen = self.next_slot_request(ReqSlot::InlayHints, &uri);
        let params = json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": end_line, "character": end_char }
            }
        });
        let id = self.send_request(
            "textDocument/inlayHint",
            params,
            PendingKind::InlayHints { version, request_gen: req_gen },
            uri.clone(),
        );
        self.record_slot(ReqSlot::InlayHints, uri, id, req_gen);
    }

    pub fn request_semantic_tokens(&self, path: &Path) {
        if !self.is_ready() {
            return;
        }
        let uri = file_uri(path);
        let version = lock_unpoison(&self.version_map).get(&uri).copied().unwrap_or(1);
        let req_gen = self.next_slot_request(ReqSlot::SemanticTokens, &uri);
        let id = self.send_request(
            "textDocument/semanticTokens/full",
            json!({ "textDocument": { "uri": uri } }),
            PendingKind::SemanticTokens { version, request_gen: req_gen },
            uri.clone(),
        );
        self.record_slot(ReqSlot::SemanticTokens, uri, id, req_gen);
    }

    pub fn request_hover(&self, path: &Path, line: usize, col: usize) {
        if !self.is_ready() {
            return;
        }
        let uri = file_uri(path);
        let req_gen = self.next_slot_request(ReqSlot::Hover, &uri);
        let id = self.send_request(
            "textDocument/hover",
            json!({ "textDocument": { "uri": uri }, "position": { "line": line, "character": col } }),
            PendingKind::Hover { line, col, request_gen: req_gen },
            uri.clone(),
        );
        self.record_slot(ReqSlot::Hover, uri, id, req_gen);
    }

    pub fn request_completion(&self, path: &Path, line: usize, col: usize) {
        if !self.is_ready() {
            return;
        }
        let uri = file_uri(path);
        let req_gen = self.next_slot_request(ReqSlot::Completion, &uri);
        let id = self.send_request(
            "textDocument/completion",
            json!({ "textDocument": { "uri": uri }, "position": { "line": line, "character": col } }),
            PendingKind::Completion { request_gen: req_gen },
            uri.clone(),
        );
        self.record_slot(ReqSlot::Completion, uri, id, req_gen);
    }

    pub fn request_definition(&self, path: &Path, line: usize, col: usize) {
        if !self.is_ready() {
            return;
        }
        let uri = file_uri(path);
        let req_gen = self.next_slot_request(ReqSlot::Definition, &uri);
        let id = self.send_request(
            "textDocument/definition",
            json!({ "textDocument": { "uri": uri }, "position": { "line": line, "character": col } }),
            PendingKind::Definition { request_gen: req_gen },
            uri.clone(),
        );
        self.record_slot(ReqSlot::Definition, uri, id, req_gen);
    }

    pub fn request_code_actions(&self, path: &Path, line: usize, col: usize) {
        if !self.is_ready() {
            return;
        }
        let uri = file_uri(path);
        let req_gen = self.next_slot_request(ReqSlot::CodeAction, &uri);
        let id = self.send_request(
            "textDocument/codeAction",
            json!({
                "textDocument": { "uri": uri },
                "range": { "start": { "line": line, "character": col }, "end": { "line": line, "character": col } },
                "context": { "diagnostics": [] }
            }),
            PendingKind::CodeAction { request_gen: req_gen },
            uri.clone(),
        );
        self.record_slot(ReqSlot::CodeAction, uri, id, req_gen);
    }

    pub fn notify_error(&self, msg: String) {
        let _ = self.events_tx.send(LspEvent::Status(LspStatus::Error(msg)));
    }

    /// Graceful LSP shutdown (`BUG-003`): `didClose` open docs -> `shutdown` (<=2s) -> `exit` -> `wait` -> `kill`.
    pub fn shutdown(&self) {
        {
            let mut flag = lock_unpoison(&self.shut_down);
            if *flag {
                return;
            }
            *flag = true;
        }
        if *lock_unpoison(&self.initialized) {
            let uris: Vec<String> = lock_unpoison(&self.open_uris).drain().collect();
            if let Ok(mut w) = self.stdin.lock() {
                for uri in uris {
                    let _ = write_lsp_message(
                        &mut *w,
                        &json!({ "jsonrpc": "2.0", "method": "textDocument/didClose", "params": { "textDocument": { "uri": uri } } }),
                    );
                }
            }
            let shutdown_id = {
                let mut next = lock_unpoison(&self.next_id);
                let id = *next;
                *next += 1;
                id
            };
            lock_unpoison(&self.pending).insert(shutdown_id, (PendingKind::Shutdown, String::new()));
            if let Ok(mut w) = self.stdin.lock() {
                let _ = write_lsp_message(
                    &mut *w,
                    &json!({ "jsonrpc": "2.0", "id": shutdown_id, "method": "shutdown", "params": null }),
                );
            }
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(2) {
                if *lock_unpoison(&self.shutdown_done) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            if let Ok(mut w) = self.stdin.lock() {
                let _ = write_lsp_message(&mut *w, &json!({ "jsonrpc": "2.0", "method": "exit" }));
            }
        }
        if let Ok(mut child) = self.child.lock() {
            let start = Instant::now();
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) if start.elapsed() < Duration::from_millis(800) => {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return;
                    }
                }
            }
        }
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn handle_message(msg: Value, ctx: &LspReaderCtx) {
    if let Some(method) = msg.get("method").and_then(Value::as_str) {
        match method {
            "textDocument/publishDiagnostics" => {
                let Some(params) = msg.get("params") else { return };
                let Some(uri) = params.get("uri").and_then(Value::as_str) else { return };
                let items = params
                    .get("diagnostics")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|d| {
                        let range = d.get("range")?;
                        let code = d.get("code").and_then(|c| {
                            c.as_str()
                                .map(str::to_owned)
                                .or_else(|| c.as_u64().map(|n| n.to_string()))
                        });
                        let related = d
                            .get("relatedInformation")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(|ri| ri.get("message").and_then(Value::as_str).map(str::to_owned))
                            .collect();
                        Some(Diagnostic {
                            line: range["start"]["line"].as_u64()? as usize,
                            col: range["start"]["character"].as_u64()? as usize,
                            end_line: range["end"]["line"].as_u64()? as usize,
                            end_col: range["end"]["character"].as_u64()? as usize,
                            severity: d["severity"].as_u64().unwrap_or(1) as u8,
                            code,
                            message: d["message"].as_str().unwrap_or("").to_owned(),
                            related,
                        })
                    })
                    .collect();
                let _ = ctx.tx.send(LspEvent::Diagnostics { uri: uri.to_owned(), items });
            }
            "$/progress" => {
                let val = &msg["params"]["value"];
                match val["kind"].as_str() {
                    Some("begin") | Some("report") => {
                        let title = val["title"].as_str().or_else(|| val["message"].as_str()).unwrap_or("Indexing…");
                        let _ = ctx.tx.send(LspEvent::Status(LspStatus::Indexing(title.chars().take(28).collect())));
                    }
                    Some("end") => {
                        let _ = ctx.tx.send(LspEvent::Status(LspStatus::Ready));
                    }
                    _ => {}
                }
            }
            "window/showMessage" => {
                if let Some(m) = msg["params"]["message"].as_str() {
                    let _ = ctx.tx.send(LspEvent::Log(m.to_owned()));
                }
            }
            "window/workDoneProgress/create"
            | "client/registerCapability"
            | "workspace/configuration"
            | "workspace/inlayHint/refresh"
            | "workspace/semanticTokens/refresh"
            | "workspace/diagnostic/refresh" => {
                if let Some(id) = msg.get("id") {
                    let reply = if method == "workspace/configuration" {
                        let items: Vec<Value> = msg["params"]["items"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|item| {
                                let section = item["section"].as_str().unwrap_or("");
                                default_configuration_for_section(section)
                            })
                            .collect();
                        json!({ "jsonrpc": "2.0", "id": id, "result": items })
                    } else {
                        json!({ "jsonrpc": "2.0", "id": id, "result": null })
                    };
                    if let Ok(mut w) = ctx.stdin.lock() {
                        let _ = write_lsp_message(&mut *w, &reply);
                    }
                }
                if method == "workspace/inlayHint/refresh" || method == "workspace/semanticTokens/refresh" {
                    let _ = ctx.tx.send(LspEvent::RefreshHints);
                }
            }
            _ => {}
        }
        return;
    }

    let Some(id) = msg.get("id").and_then(Value::as_i64) else { return };
    let Some((kind, uri)) = lock_unpoison(&ctx.pending).remove(&id) else { return };
    if matches!(kind, PendingKind::Shutdown) {
        *lock_unpoison(&ctx.shutdown_done) = true;
        return;
    }
    if let Some(err) = msg.get("error") {
        let code = err.get("code").and_then(Value::as_i64).unwrap_or(0);
        if code == -32801 && matches!(kind, PendingKind::InlayHints { .. } | PendingKind::SemanticTokens { .. }) {
            let _ = ctx.tx.send(LspEvent::RefreshHints);
        }
        return;
    }
    let result = msg.get("result").unwrap_or(&Value::Null);
    match kind {
        PendingKind::Init => {
            if let Some(enc_str) = result["capabilities"]["positionEncoding"].as_str() {
                *lock_unpoison(&ctx.encoding) = if enc_str.eq_ignore_ascii_case("utf-8") {
                    PositionEncoding::Utf8
                } else {
                    PositionEncoding::Utf16
                };
            }
            if let Some(types) = result["capabilities"]["semanticTokensProvider"]["legend"]["tokenTypes"].as_array() {
                *lock_unpoison(&ctx.legend) = types.iter().filter_map(Value::as_str).map(Arc::<str>::from).collect();
            }
            if let Some(mods) = result["capabilities"]["semanticTokensProvider"]["legend"]["tokenModifiers"].as_array() {
                *lock_unpoison(&ctx.mod_legend) = mods.iter().filter_map(Value::as_str).map(str::to_owned).collect();
            }
            if let Ok(mut w) = ctx.stdin.lock() {
                let _ = write_lsp_message(&mut *w, &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
                let queued = std::mem::take(&mut *lock_unpoison(&ctx.pending_after_init));
                for item in queued {
                    let _ = write_lsp_message(&mut *w, &item);
                }
            }
            *lock_unpoison(&ctx.init_flag) = true;
            let _ = ctx.tx.send(LspEvent::Status(LspStatus::Ready));
            let _ = ctx.tx.send(LspEvent::RefreshHints);
        }
        PendingKind::Shutdown => {}
        PendingKind::SemanticTokens { version, request_gen } => {
            let legend = lock_unpoison(&ctx.legend);
            let mod_legend = lock_unpoison(&ctx.mod_legend);
            let bit_for = |name: &str| mod_legend.iter().position(|m| m == name).map(|i| 1u64 << i);
            let mut_bit = bit_for("mutable");
            let unsafe_bit = bit_for("unsafe");
            let dep_bit = bit_for("deprecated");
            let async_bit = bit_for("async");
            let static_bit = bit_for("static");
            let stdlib_bit = bit_for("defaultLibrary");
            let mut items = Vec::new();
            if let Some(data) = result["data"].as_array() {
                let (mut line, mut col) = (0usize, 0usize);
                items.reserve(data.len() / 5);
                for chunk in data.chunks_exact(5) {
                    let dl = chunk[0].as_u64().unwrap_or(0) as usize;
                    let ds = chunk[1].as_u64().unwrap_or(0) as usize;
                    let len = chunk[2].as_u64().unwrap_or(0) as usize;
                    let ty = chunk[3].as_u64().unwrap_or(0) as usize;
                    let mods = chunk[4].as_u64().unwrap_or(0);
                    let mutable = mut_bit.is_some_and(|bit| (mods & bit) != 0);
                    let mut mask = 0u32;
                    if mutable {
                        mask |= MOD_MUTABLE;
                    }
                    if unsafe_bit.is_some_and(|bit| (mods & bit) != 0) {
                        mask |= MOD_UNSAFE;
                    }
                    if dep_bit.is_some_and(|bit| (mods & bit) != 0) {
                        mask |= MOD_DEPRECATED;
                    }
                    if async_bit.is_some_and(|bit| (mods & bit) != 0) {
                        mask |= MOD_ASYNC;
                    }
                    if static_bit.is_some_and(|bit| (mods & bit) != 0) {
                        mask |= MOD_STATIC;
                    }
                    if stdlib_bit.is_some_and(|bit| (mods & bit) != 0) {
                        mask |= MOD_DEFAULT_LIBRARY;
                    }
                    if dl > 0 {
                        line += dl;
                        col = ds;
                    } else {
                        col += ds;
                    }
                    if let Some(token_type) = legend.get(ty) {
                        items.push(SemanticSpan { line, start: col, end: col + len, token_type: token_type.clone(), mutable, modifiers: mask });
                    }
                }
            }
            let _ = ctx.tx.send(LspEvent::SemanticTokens { uri, version, request_gen, items });
        }
        PendingKind::InlayHints { version, request_gen } => {
            let items = result
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|h| {
                    let pos = h.get("position")?;
                    let mut label = match &h["label"] {
                        Value::String(s) => s.clone(),
                        Value::Array(parts) => parts.iter().filter_map(|p| p["value"].as_str()).collect::<String>(),
                        _ => return None,
                    };
                    if h["paddingLeft"].as_bool() == Some(true) && !label.starts_with(' ') {
                        label.insert(0, ' ');
                    }
                    if h["paddingRight"].as_bool() == Some(true) && !label.ends_with(' ') {
                        label.push(' ');
                    }
                    let text_edit = h
                        .get("textEdits")
                        .and_then(Value::as_array)
                        .and_then(|arr| arr.first())
                        .and_then(|te| {
                            let start = te.get("range")?.get("start")?;
                            let new_text = te.get("newText")?.as_str()?.to_owned();
                            Some((start["line"].as_u64()? as usize, start["character"].as_u64()? as usize, new_text))
                        });
                    Some(InlayHint {
                        line: pos["line"].as_u64()? as usize,
                        col: pos["character"].as_u64()? as usize,
                        label,
                        text_edit,
                    })
                })
                .collect();
            let _ = ctx.tx.send(LspEvent::InlayHints { uri, version, request_gen, items });
        }
        PendingKind::Hover { line, col, request_gen } => {
            let text = match &result["contents"] {
                Value::String(s) => s.clone(),
                Value::Object(o) => o.get("value").and_then(Value::as_str).unwrap_or("").to_owned(),
                Value::Array(arr) => arr
                    .iter()
                    .filter_map(|item| item.as_str().or_else(|| item.get("value").and_then(Value::as_str)))
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            };
            if !text.trim().is_empty() {
                let _ = ctx.tx.send(LspEvent::Hover { uri, request_gen, text: text.trim().to_owned(), line, col });
            }
        }
        PendingKind::Completion { request_gen } => {
            let arr = result.as_array().or_else(|| result.get("items").and_then(Value::as_array));
            let items = arr
                .into_iter()
                .flatten()
                .filter_map(|item| {
                    let label = item["label"].as_str()?.to_owned();
                    let raw_insert = item
                        .get("textEdit")
                        .and_then(|te| te.get("newText"))
                        .and_then(Value::as_str)
                        .or_else(|| item["insertText"].as_str())
                        .unwrap_or(&label);
                    let insert_text = strip_snippet_placeholders(raw_insert);
                    let filter_text = item["filterText"].as_str().unwrap_or(&label).to_owned();
                    let sort_text = item["sortText"].as_str().unwrap_or(&label).to_owned();
                    let kind = item["kind"].as_u64().unwrap_or(0);
                    let preselect = item["preselect"].as_bool().unwrap_or(false);
                    let detail = item["detail"].as_str().map(str::to_owned);
                    Some(CompletionItem { label, detail, insert_text, filter_text, sort_text, kind, preselect })
                })
                .collect();
            let _ = ctx.tx.send(LspEvent::Completions { uri, request_gen, items });
        }
        PendingKind::Definition { request_gen } => {
            let loc = result.as_array().and_then(|a| a.first()).unwrap_or(result);
            let target_uri = loc.get("uri").or_else(|| loc.get("targetUri")).and_then(Value::as_str);
            let range = loc.get("range").or_else(|| loc.get("targetSelectionRange"));
            if let (Some(u), Some(r)) = (target_uri, range)
                && let Some(path) = uri_to_path(u)
            {
                let line = r["start"]["line"].as_u64().unwrap_or(0) as usize;
                let col = r["start"]["character"].as_u64().unwrap_or(0) as usize;
                let _ = ctx.tx.send(LspEvent::Definition { uri, request_gen, path, line, col });
            }
        }
        PendingKind::CodeAction { request_gen } => {
            let items = parse_code_actions(result);
            let _ = ctx.tx.send(LspEvent::CodeActions { uri, request_gen, items });
        }
    }
}

pub fn parse_code_actions(result: &Value) -> Vec<CodeActionItem> {
    let parse_edit = |target_uri: &str, ed: &Value| -> Option<TextEditItem> {
        let r = ed.get("range")?;
        Some(TextEditItem {
            uri: target_uri.to_owned(),
            line: r["start"]["line"].as_u64()? as usize,
            col: r["start"]["character"].as_u64()? as usize,
            end_line: r["end"]["line"].as_u64()? as usize,
            end_col: r["end"]["character"].as_u64()? as usize,
            new_text: ed["newText"].as_str().unwrap_or("").to_owned(),
        })
    };
    result
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|action| {
            let title = action["title"].as_str()?.to_owned();
            let mut edits = Vec::new();
            if let Some(edit) = action.get("edit") {
                if let Some(changes_map) = edit.get("changes").and_then(Value::as_object) {
                    for (doc_uri, arr) in changes_map {
                        if let Some(list) = arr.as_array() {
                            for ed in list {
                                if let Some(te) = parse_edit(doc_uri, ed) {
                                    edits.push(te);
                                }
                            }
                        }
                    }
                }
                if let Some(doc_changes) = edit.get("documentChanges").and_then(Value::as_array) {
                    for ch in doc_changes {
                        let doc_uri = ch["textDocument"]["uri"].as_str().unwrap_or("");
                        if let Some(arr) = ch.get("edits").and_then(Value::as_array) {
                            for ed in arr {
                                if let Some(te) = parse_edit(doc_uri, ed) {
                                    edits.push(te);
                                }
                            }
                        }
                    }
                }
            }
            let command = action
                .get("command")
                .and_then(|c| c.get("command").or_else(|| c.get("title")))
                .and_then(Value::as_str)
                .map(str::to_owned);
            Some(CodeActionItem { title, edits, command })
        })
        .collect()
}

pub fn write_lsp_message(writer: &mut impl Write, val: &Value) -> std::io::Result<()> {
    let body = serde_json::to_vec(val)?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

pub fn read_lsp_message(reader: &mut impl BufRead) -> Option<Value> {
    let mut line = String::new();
    let mut body = Vec::new();
    read_lsp_message_reuse(reader, &mut line, &mut body)
}

pub fn read_lsp_message_reuse(reader: &mut impl BufRead, line: &mut String, buf: &mut Vec<u8>) -> Option<Value> {
    let mut content_len: Option<usize> = None;
    loop {
        line.clear();
        let n = reader.read_line(line).ok()?;
        if n == 0 {
            return None;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some(len) = trimmed
            .strip_prefix("Content-Length:")
            .or_else(|| trimmed.strip_prefix("content-length:"))
        {
            content_len = len.trim().parse().ok();
        }
    }
    let len = content_len?;
    if len > MAX_LSP_MESSAGE_BYTES {
        return None;
    }
    buf.resize(len, 0);
    reader.read_exact(buf).ok()?;
    serde_json::from_slice(buf).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsp_message_round_trips_with_content_length_framing() {
        let input = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" });
        let mut wire = Vec::new();
        write_lsp_message(&mut wire, &input).unwrap();
        let parsed = read_lsp_message(&mut BufReader::new(wire.as_slice())).unwrap();
        assert_eq!(parsed, input);
    }

    #[test]
    fn rejects_oversized_content_length_header() {
        let wire = format!("Content-Length: {}\r\n\r\n{{}}", MAX_LSP_MESSAGE_BYTES + 1);
        assert!(read_lsp_message(&mut BufReader::new(wire.as_bytes())).is_none());
    }

    #[test]
    fn file_uri_round_trips_spaces_and_special_chars() {
        let p = Path::new("/tmp/my rust project/src/main.rs");
        let uri = file_uri(p);
        assert!(uri.contains("my%20rust%20project"), "got {uri}");
        assert_eq!(uri_to_path(&uri).as_deref(), Some(p));
    }

    #[test]
    fn converts_utf8_and_utf16_columns_with_emoji() {
        let line = "let 🦀 = \"héllo\";";
        let eq_byte = line.find('=').unwrap();
        assert_eq!(byte_to_lsp_col(line, eq_byte, PositionEncoding::Utf8), eq_byte);
        assert_eq!(byte_to_lsp_col(line, eq_byte, PositionEncoding::Utf16), 7);
        assert_eq!(lsp_col_to_byte(line, 7, PositionEncoding::Utf16), eq_byte);
        assert_eq!(lsp_col_to_byte(line, eq_byte, PositionEncoding::Utf8), eq_byte);
    }

    #[test]
    fn returns_real_workspace_configuration() {
        let ra = default_configuration_for_section("rust-analyzer");
        assert_eq!(ra["checkOnSave"], json!(true));
        assert_eq!(ra["inlayHints"]["typeHints"]["enable"], json!(true));
        let toml = default_configuration_for_section("evenBetterToml");
        assert_eq!(toml["semanticTokens"], json!(true));
        assert_eq!(toml["schema"]["enabled"], json!(true));
    }

    #[test]
    fn parses_all_code_action_formats() {
        let payload = json!([
            {
                "title": "Fix via changes",
                "edit": { "changes": { "file:///a.rs": [{ "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 3 } }, "newText": "let" }] } }
            },
            {
                "title": "Fix via documentChanges",
                "edit": { "documentChanges": [{ "textDocument": { "uri": "file:///b.rs" }, "edits": [{ "range": { "start": { "line": 2, "character": 4 }, "end": { "line": 2, "character": 5 } }, "newText": "x" }] }] }
            },
            {
                "title": "Run command",
                "command": { "title": "Apply", "command": "rust-analyzer.applySourceChange" }
            }
        ]);
        let acts = parse_code_actions(&payload);
        assert_eq!(acts.len(), 3);
        assert_eq!(acts[0].edits.len(), 1);
        assert_eq!(acts[0].edits[0].uri, "file:///a.rs");
        assert_eq!(acts[1].edits.len(), 1);
        assert_eq!(acts[1].edits[0].uri, "file:///b.rs");
        assert_eq!(acts[2].command.as_deref(), Some("rust-analyzer.applySourceChange"));
    }
}
