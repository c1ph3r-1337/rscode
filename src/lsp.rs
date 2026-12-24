use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};

use serde_json::{Value, json};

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
    pub message: String,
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
pub struct CodeActionItem {
    pub title: String,
    pub edits: Vec<(usize, usize, usize, usize, String)>, // line,col,end_line,end_col,new_text
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticSpan {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub token_type: String,
    pub mutable: bool,
}

#[derive(Clone, Debug)]
pub enum LspEvent {
    Status(LspStatus),
    Diagnostics { uri: String, items: Vec<Diagnostic> },
    InlayHints { uri: String, version: i32, items: Vec<InlayHint> },
    SemanticTokens { uri: String, version: i32, items: Vec<SemanticSpan> },
    RefreshHints,
    Hover { text: String, line: usize, col: usize },
    Completions { items: Vec<CompletionItem> },
    Definition { path: PathBuf, line: usize, col: usize },
    CodeActions { items: Vec<CodeActionItem> },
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
                // `${1:default}` -> `default`, `${0}` -> ``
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
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn file_uri(path: &Path) -> String {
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

#[derive(Clone, Copy)]
enum PendingKind {
    Init,
    InlayHints { version: i32 },
    SemanticTokens { version: i32 },
    Hover { line: usize, col: usize },
    Completion,
    Definition,
    CodeAction,
}

pub struct LspClient {
    stdin: Arc<Mutex<ChildStdin>>,
    child: Mutex<Child>,
    next_id: Arc<Mutex<i64>>,
    pending: Arc<Mutex<HashMap<i64, (PendingKind, String)>>>,
    events_tx: mpsc::Sender<LspEvent>,
    pub events_rx: Mutex<mpsc::Receiver<LspEvent>>,
    version_map: Mutex<HashMap<String, i32>>,
    pub root: PathBuf,
    initialized: Arc<Mutex<bool>>,
    pending_after_init: Arc<Mutex<Vec<Value>>>,
}

impl LspClient {
    pub fn start(root: &Path) -> Result<Self, String> {
        let bin = find_rust_analyzer().ok_or_else(|| "not found in PATH".to_owned())?;
        let mut child = Command::new(&bin)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn failed: {e}"))?;

        let stdin = Arc::new(Mutex::new(child.stdin.take().ok_or("no stdin")?));
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let (tx, rx) = mpsc::channel();
        let pending: Arc<Mutex<HashMap<i64, (PendingKind, String)>>> = Arc::new(Mutex::new(HashMap::new()));
        let initialized = Arc::new(Mutex::new(false));
        let pending_after_init: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let token_legend: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let token_mod_legend: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let _ = tx.send(LspEvent::Status(LspStatus::Starting));

        let tx_reader = tx.clone();
        let pending_reader = pending.clone();
        let stdin_reader = stdin.clone();
        let init_flag = initialized.clone();
        let queued_reader = pending_after_init.clone();
        let legend_reader = token_legend.clone();
        let mod_legend_reader = token_mod_legend.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            while let Some(msg) = read_lsp_message(&mut reader) {
                handle_message(msg, &tx_reader, &pending_reader, &stdin_reader, &init_flag, &queued_reader, &legend_reader, &mod_legend_reader);
            }
            let _ = tx_reader.send(LspEvent::Status(LspStatus::Error("exited".into())));
        });

        let client = Self {
            stdin,
            child: Mutex::new(child),
            next_id: Arc::new(Mutex::new(1)),
            pending,
            events_tx: tx,
            events_rx: Mutex::new(rx),
            version_map: Mutex::new(HashMap::new()),
            root: root.to_path_buf(),
            initialized,
            pending_after_init,
        };
        client.send_initialize();
        Ok(client)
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

    fn send_json(&self, val: &Value) {
        // Strictly uphold LSP lifecycle: NEVER send notifications like `didOpen` before `initialized`!
        let method = val.get("method").and_then(Value::as_str);
        if method != Some("initialize") && !*self.initialized.lock().unwrap() {
            self.pending_after_init.lock().unwrap().push(val.clone());
            return;
        }
        if let Ok(mut w) = self.stdin.lock() {
            let _ = write_lsp_message(&mut *w, val);
        }
    }

    fn send_request(&self, method: &str, params: Value, kind: PendingKind, uri: String) {
        let id = {
            let mut next = self.next_id.lock().unwrap();
            let id = *next;
            *next += 1;
            id
        };
        self.pending.lock().unwrap().insert(id, (kind, uri));
        self.send_json(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
    }

    fn send_initialize(&self) {
        let root_uri = file_uri(&self.root);
        let params = json!({
            "processId": std::process::id(),
            "rootUri": root_uri,
            "capabilities": {
                "textDocument": {
                    "publishDiagnostics": { "relatedInformation": true },
                    "inlayHint": { "dynamicRegistration": false },
                    "semanticTokens": {
                        "dynamicRegistration": false,
                        "requests": { "full": true },
                        "tokenTypes": ["namespace","type","class","enum","interface","struct","typeParameter","parameter","variable","property","enumMember","event","function","method","macro","keyword","modifier","comment","string","number","regexp","operator","formatSpecifier","punctuation"],
                        "tokenModifiers": ["declaration","definition","readonly","static","deprecated","abstract","async","modification","documentation","defaultLibrary"],
                        "formats": ["relative"]
                    },
                    "hover": { "contentFormat": ["markdown", "plaintext"] },
                    "completion": { "completionItem": { "snippetSupport": false } },
                    "codeAction": { "codeActionLiteralSupport": { "codeActionKind": { "valueSet": ["quickfix", "refactor"] } } },
                    "definition": { "linkSupport": false }
                },
                "window": { "workDoneProgress": true },
                "workspace": {
                    "configuration": true,
                    "inlayHint": { "refreshSupport": true },
                    "semanticTokens": { "refreshSupport": true }
                }
            },
            "initializationOptions": {
                "checkOnSave": true,
                "inlayHints": {
                    "typeHints": { "enable": true },
                    "parameterHints": { "enable": true },
                    "chainingHints": { "enable": true }
                },
                "cargo": { "buildScripts": { "enable": true } }
            }
        });
        self.send_request("initialize", params, PendingKind::Init, String::new());
    }

    pub fn is_ready(&self) -> bool {
        *self.initialized.lock().unwrap()
    }

    pub fn did_open(&self, path: &Path, text: &str) {
        let uri = file_uri(path);
        self.version_map.lock().unwrap().insert(uri.clone(), 1);
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "rust",
                    "version": 1,
                    "text": text,
                }
            }
        }));
    }

    pub fn did_change(&self, path: &Path, text: &str) {
        let uri = file_uri(path);
        let version = {
            let mut map = self.version_map.lock().unwrap();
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
        self.version_map.lock().unwrap().get(&uri).copied().unwrap_or(1)
    }

    pub fn request_inlay_hints(&self, path: &Path, text: &str) {
        if !self.is_ready() {
            return;
        }
        let uri = file_uri(path);
        let version = self.version_map.lock().unwrap().get(&uri).copied().unwrap_or(1);
        let lines: Vec<&str> = text.split('\n').collect();
        let end_line = lines.len().saturating_sub(1);
        let end_char = lines.last().map(|l| l.len()).unwrap_or(0);
        let params = json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": end_line, "character": end_char }
            }
        });
        self.send_request("textDocument/inlayHint", params, PendingKind::InlayHints { version }, uri);
    }

    pub fn request_semantic_tokens(&self, path: &Path) {
        if !self.is_ready() {
            return;
        }
        let uri = file_uri(path);
        let version = self.version_map.lock().unwrap().get(&uri).copied().unwrap_or(1);
        self.send_request(
            "textDocument/semanticTokens/full",
            json!({ "textDocument": { "uri": uri } }),
            PendingKind::SemanticTokens { version },
            uri,
        );
    }

    pub fn request_hover(&self, path: &Path, line: usize, col: usize) {
        if !self.is_ready() {
            return;
        }
        let uri = file_uri(path);
        self.send_request(
            "textDocument/hover",
            json!({ "textDocument": { "uri": uri }, "position": { "line": line, "character": col } }),
            PendingKind::Hover { line, col },
            uri,
        );
    }

    pub fn request_completion(&self, path: &Path, line: usize, col: usize) {
        if !self.is_ready() {
            return;
        }
        let uri = file_uri(path);
        self.send_request(
            "textDocument/completion",
            json!({ "textDocument": { "uri": uri }, "position": { "line": line, "character": col } }),
            PendingKind::Completion,
            uri,
        );
    }

    pub fn request_definition(&self, path: &Path, line: usize, col: usize) {
        if !self.is_ready() {
            return;
        }
        let uri = file_uri(path);
        self.send_request(
            "textDocument/definition",
            json!({ "textDocument": { "uri": uri }, "position": { "line": line, "character": col } }),
            PendingKind::Definition,
            uri,
        );
    }

    pub fn request_code_actions(&self, path: &Path, line: usize, col: usize) {
        if !self.is_ready() {
            return;
        }
        let uri = file_uri(path);
        self.send_request(
            "textDocument/codeAction",
            json!({
                "textDocument": { "uri": uri },
                "range": { "start": { "line": line, "character": col }, "end": { "line": line, "character": col } },
                "context": { "diagnostics": [] }
            }),
            PendingKind::CodeAction,
            uri,
        );
    }

    pub fn emit_error(&self, msg: String) {
        let _ = self.events_tx.send(LspEvent::Status(LspStatus::Error(msg)));
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn handle_message(
    msg: Value,
    tx: &mpsc::Sender<LspEvent>,
    pending: &Arc<Mutex<HashMap<i64, (PendingKind, String)>>>,
    stdin: &Arc<Mutex<ChildStdin>>,
    init_flag: &Arc<Mutex<bool>>,
    pending_after_init: &Arc<Mutex<Vec<Value>>>,
    legend: &Arc<Mutex<Vec<String>>>,
    mod_legend: &Arc<Mutex<Vec<String>>>,
) {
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
                        Some(Diagnostic {
                            line: range["start"]["line"].as_u64()? as usize,
                            col: range["start"]["character"].as_u64()? as usize,
                            end_line: range["end"]["line"].as_u64()? as usize,
                            end_col: range["end"]["character"].as_u64()? as usize,
                            severity: d["severity"].as_u64().unwrap_or(1) as u8,
                            message: d["message"].as_str().unwrap_or("").to_owned(),
                        })
                    })
                    .collect();
                let _ = tx.send(LspEvent::Diagnostics { uri: uri.to_owned(), items });
            }
            "$/progress" => {
                let val = &msg["params"]["value"];
                match val["kind"].as_str() {
                    Some("begin") | Some("report") => {
                        let title = val["title"].as_str().or_else(|| val["message"].as_str()).unwrap_or("Indexing…");
                        let _ = tx.send(LspEvent::Status(LspStatus::Indexing(title.chars().take(28).collect())));
                    }
                    Some("end") => {
                        let _ = tx.send(LspEvent::Status(LspStatus::Ready));
                    }
                    _ => {}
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
                        let count = msg["params"]["items"].as_array().map(Vec::len).unwrap_or(0);
                        let items: Vec<Value> = std::iter::repeat_n(json!({}), count).collect();
                        json!({ "jsonrpc": "2.0", "id": id, "result": items })
                    } else {
                        json!({ "jsonrpc": "2.0", "id": id, "result": null })
                    };
                    if let Ok(mut w) = stdin.lock() {
                        let _ = write_lsp_message(&mut *w, &reply);
                    }
                }
                if method == "workspace/inlayHint/refresh" || method == "workspace/semanticTokens/refresh" {
                    let _ = tx.send(LspEvent::RefreshHints);
                }
            }
            _ => {}
        }
        return;
    }

    let Some(id) = msg.get("id").and_then(Value::as_i64) else { return };
    let Some((kind, uri)) = pending.lock().unwrap().remove(&id) else { return };
    if let Some(err) = msg.get("error") {
        let code = err.get("code").and_then(Value::as_i64).unwrap_or(0);
        // `-32801` = content modified during indexing; ask workbench to retry cleanly.
        if code == -32801 && matches!(kind, PendingKind::InlayHints { .. } | PendingKind::SemanticTokens { .. }) {
            let _ = tx.send(LspEvent::RefreshHints);
        }
        return;
    }
    let result = msg.get("result").unwrap_or(&Value::Null);
    match kind {
        PendingKind::Init => {
            if let Some(types) = result["capabilities"]["semanticTokensProvider"]["legend"]["tokenTypes"].as_array() {
                *legend.lock().unwrap() = types.iter().filter_map(Value::as_str).map(str::to_owned).collect();
            }
            if let Some(mods) = result["capabilities"]["semanticTokensProvider"]["legend"]["tokenModifiers"].as_array() {
                *mod_legend.lock().unwrap() = mods.iter().filter_map(Value::as_str).map(str::to_owned).collect();
            }
            if let Ok(mut w) = stdin.lock() {
                // MUST send `initialized` BEFORE flushing any queued `didOpen` / `didChange`!
                let _ = write_lsp_message(&mut *w, &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
                let queued = std::mem::take(&mut *pending_after_init.lock().unwrap());
                for item in queued {
                    let _ = write_lsp_message(&mut *w, &item);
                }
            }
            *init_flag.lock().unwrap() = true;
            let _ = tx.send(LspEvent::Status(LspStatus::Ready));
            let _ = tx.send(LspEvent::RefreshHints);
        }
        PendingKind::SemanticTokens { version } => {
            let legend = legend.lock().unwrap();
            let mod_legend = mod_legend.lock().unwrap();
            let mut_bit = mod_legend.iter().position(|m| m == "mutable").map(|i| 1u64 << i);
            let mut items = Vec::new();
            if let Some(data) = result["data"].as_array() {
                let (mut line, mut col) = (0usize, 0usize);
                for chunk in data.chunks_exact(5) {
                    let dl = chunk[0].as_u64().unwrap_or(0) as usize;
                    let ds = chunk[1].as_u64().unwrap_or(0) as usize;
                    let len = chunk[2].as_u64().unwrap_or(0) as usize;
                    let ty = chunk[3].as_u64().unwrap_or(0) as usize;
                    let mods = chunk[4].as_u64().unwrap_or(0);
                    let mutable = mut_bit.is_some_and(|bit| (mods & bit) != 0);
                    if dl > 0 {
                        line += dl;
                        col = ds;
                    } else {
                        col += ds;
                    }
                    if let Some(token_type) = legend.get(ty) {
                        items.push(SemanticSpan { line, start: col, end: col + len, token_type: token_type.clone(), mutable });
                    }
                }
            }
            let _ = tx.send(LspEvent::SemanticTokens { uri, version, items });
        }
        PendingKind::InlayHints { version } => {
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
            let _ = tx.send(LspEvent::InlayHints { uri, version, items });
        }
        PendingKind::Hover { line, col } => {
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
                let _ = tx.send(LspEvent::Hover { text: text.trim().to_owned(), line, col });
            }
        }
        PendingKind::Completion => {
            let arr = result.as_array().or_else(|| result.get("items").and_then(Value::as_array));
            let items = arr
                .into_iter()
                .flatten()
                .take(200)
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
            let _ = tx.send(LspEvent::Completions { items });
        }
        PendingKind::Definition => {
            let loc = result.as_array().and_then(|a| a.first()).unwrap_or(result);
            let target_uri = loc.get("uri").or_else(|| loc.get("targetUri")).and_then(Value::as_str);
            let range = loc.get("range").or_else(|| loc.get("targetSelectionRange"));
            if let (Some(u), Some(r)) = (target_uri, range)
                && let Some(path) = uri_to_path(u)
            {
                let line = r["start"]["line"].as_u64().unwrap_or(0) as usize;
                let col = r["start"]["character"].as_u64().unwrap_or(0) as usize;
                let _ = tx.send(LspEvent::Definition { path, line, col });
            }
        }
        PendingKind::CodeAction => {
            let items = result
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|action| {
                    let title = action["title"].as_str()?.to_owned();
                    let mut edits = Vec::new();
                    if let Some(changes) = action.get("edit").and_then(|e| e.get("documentChanges")).and_then(Value::as_array) {
                        for ch in changes {
                            if let Some(arr) = ch.get("edits").and_then(Value::as_array) {
                                for ed in arr {
                                    let r = &ed["range"];
                                    edits.push((
                                        r["start"]["line"].as_u64().unwrap_or(0) as usize,
                                        r["start"]["character"].as_u64().unwrap_or(0) as usize,
                                        r["end"]["line"].as_u64().unwrap_or(0) as usize,
                                        r["end"]["character"].as_u64().unwrap_or(0) as usize,
                                        ed["newText"].as_str().unwrap_or("").to_owned(),
                                    ));
                                }
                            }
                        }
                    }
                    Some(CodeActionItem { title, edits })
                })
                .collect();
            let _ = tx.send(LspEvent::CodeActions { items });
        }
    }
}

pub fn write_lsp_message(writer: &mut impl Write, val: &Value) -> std::io::Result<()> {
    let body = serde_json::to_vec(val)?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

pub fn read_lsp_message(reader: &mut impl BufRead) -> Option<Value> {
    let mut content_len: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).ok()?;
        if n == 0 {
            return None;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some(len) = trimmed.strip_prefix("Content-Length:").or_else(|| trimmed.strip_prefix("content-length:")) {
            content_len = len.trim().parse().ok();
        }
    }
    let len = content_len?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).ok()?;
    serde_json::from_slice(&buf).ok()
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
    fn file_uri_round_trips_spaces_and_special_chars() {
        let p = Path::new("/tmp/my rust project/src/main.rs");
        let uri = file_uri(p);
        assert!(uri.contains("my%20rust%20project"), "got {uri}");
        assert_eq!(uri_to_path(&uri).as_deref(), Some(p));
    }
}
