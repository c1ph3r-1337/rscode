use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::encoding::{PositionEncoding, byte_to_lsp_col, file_uri, uri_to_path};
#[cfg(test)]
use super::encoding::lsp_col_to_byte;
use super::rust_analyzer::{default_configuration_for_section, find_rust_analyzer, strip_snippet_placeholders};
use super::transport::{MAX_STDERR_LINES, ReadMessage, lock_unpoison, read_lsp_message_reuse, write_lsp_message};
#[cfg(test)]
use super::transport::MAX_LSP_MESSAGE_BYTES;
use super::types::{
    CodeActionItem, CompletionItem, Diagnostic, InlayHint, LocationItem, LspEvent, LspStatus,
    MOD_ASYNC, MOD_DEFAULT_LIBRARY, MOD_DEPRECATED, MOD_MUTABLE, MOD_STATIC, MOD_UNSAFE,
    SemanticSpan, TextEditItem,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ReqSlot {
    InlayHints,
    SemanticTokens,
    Hover,
    Completion,
    Definition,
    References,
    Formatting,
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
    References { request_gen: u64 },
    Formatting { request_gen: u64 },
    CodeAction { request_gen: u64 },
}

struct LspReaderCtx {
    tx: mpsc::Sender<LspEvent>,
    pending: Arc<Mutex<HashMap<i64, (PendingKind, String)>>>,
    stdin: Arc<Mutex<ChildStdin>>,
    init_flag: Arc<Mutex<bool>>,
    shutdown_done: Arc<Mutex<bool>>,
    alive: Arc<AtomicBool>,
    pending_after_init: Arc<Mutex<Vec<Value>>>,
    legend: Arc<Mutex<Vec<Arc<str>>>>,
    mod_legend: Arc<Mutex<Vec<String>>>,
    encoding: Arc<Mutex<PositionEncoding>>,
    progress_tokens: Arc<Mutex<HashSet<String>>>,
    fetch_failed: Arc<AtomicBool>,
    /// True once `cargo metadata` actually reports a non-zero exit in the current fetch cycle.
    fetch_cycle_error: Arc<AtomicBool>,
}

pub struct LspClient {
    stdin: Arc<Mutex<ChildStdin>>,
    child: Mutex<Child>,
    next_id: Arc<Mutex<i64>>,
    pending: Arc<Mutex<HashMap<i64, (PendingKind, String)>>>,
    in_flight_slot: Mutex<HashMap<(ReqSlot, String), (i64, u64)>>,
    req_gen: Mutex<u64>,
    #[allow(dead_code)]
    events_tx: mpsc::Sender<LspEvent>,
    pub events_rx: Mutex<mpsc::Receiver<LspEvent>>,
    version_map: Mutex<HashMap<String, i32>>,
    open_uris: Mutex<HashSet<String>>,
    pub root: PathBuf,
    initialized: Arc<Mutex<bool>>,
    shutdown_done: Arc<Mutex<bool>>,
    alive: Arc<AtomicBool>,
    pending_after_init: Arc<Mutex<Vec<Value>>>,
    encoding: Arc<Mutex<PositionEncoding>>,
    #[allow(dead_code)]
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
        let alive = Arc::new(AtomicBool::new(true));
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
            alive: alive.clone(),
            pending_after_init: pending_after_init.clone(),
            legend: token_legend,
            mod_legend: token_mod_legend,
            encoding: encoding.clone(),
            progress_tokens: Arc::new(Mutex::new(HashSet::new())),
            fetch_failed: Arc::new(AtomicBool::new(false)),
            fetch_cycle_error: Arc::new(AtomicBool::new(false)),
        };
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut hdr_buf = String::new();
            let mut body_buf = Vec::new();
            loop {
                match read_lsp_message_reuse(&mut reader, &mut hdr_buf, &mut body_buf) {
                    ReadMessage::Msg(msg) => handle_message(msg, &ctx),
                    ReadMessage::Skip => {
                        let _ = ctx.tx.send(LspEvent::Log("skipped unparseable LSP frame".into()));
                    }
                    ReadMessage::Eof => break,
                }
            }
            ctx.alive.store(false, Ordering::Release);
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
            alive,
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

    #[allow(dead_code)]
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

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire) && !*lock_unpoison(&self.shut_down)
    }

    pub fn latest_gen_for(&self, uri: &str, kind: &str) -> u64 {
        let slot = match kind {
            "inlay" => ReqSlot::InlayHints,
            "semantic" => ReqSlot::SemanticTokens,
            "hover" => ReqSlot::Hover,
            "completion" => ReqSlot::Completion,
            "definition" => ReqSlot::Definition,
            "references" => ReqSlot::References,
            "formatting" => ReqSlot::Formatting,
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
        if method != Some("initialize") {
            // Check `initialized` and enqueue under the same `pending_after_init` lock
            // so no `didOpen`/`didChange` can be lost between drain and flag flip.
            let mut queue = lock_unpoison(&self.pending_after_init);
            if !*lock_unpoison(&self.initialized) {
                queue.push(val.clone());
                return;
            }
        }
        if let Ok(mut w) = self.stdin.lock()
            && let Err(e) = write_lsp_message(&mut *w, val)
        {
            self.alive.store(false, Ordering::Release);
            if !*lock_unpoison(&self.shut_down) {
                let _ = self.events_tx.send(LspEvent::Status(LspStatus::Error(format!("write failed: {e}"))));
            }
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

    pub fn did_change_watched_files(&self, changes: &[(PathBuf, u8)]) {
        if !self.is_ready() || changes.is_empty() {
            return;
        }
        let payload: Vec<Value> = changes
            .iter()
            .map(|(p, ty)| json!({ "uri": file_uri(p), "type": ty }))
            .collect();
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "method": "workspace/didChangeWatchedFiles",
            "params": { "changes": payload }
        }));
    }

    pub fn request_references(&self, path: &Path, line: usize, col: usize) {
        if !self.is_ready() {
            return;
        }
        let uri = file_uri(path);
        let req_gen = self.next_slot_request(ReqSlot::References, &uri);
        let id = self.send_request(
            "textDocument/references",
            json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": col },
                "context": { "includeDeclaration": true }
            }),
            PendingKind::References { request_gen: req_gen },
            uri.clone(),
        );
        self.record_slot(ReqSlot::References, uri, id, req_gen);
    }

    pub fn request_formatting(&self, path: &Path) {
        if !self.is_ready() {
            return;
        }
        let uri = file_uri(path);
        let req_gen = self.next_slot_request(ReqSlot::Formatting, &uri);
        let id = self.send_request(
            "textDocument/formatting",
            json!({
                "textDocument": { "uri": uri },
                "options": { "tabSize": 4, "insertSpaces": true }
            }),
            PendingKind::Formatting { request_gen: req_gen },
            uri.clone(),
        );
        self.record_slot(ReqSlot::Formatting, uri, id, req_gen);
    }

    pub fn request_reload_workspace(&self) {
        if !self.is_ready() {
            return;
        }
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "method": "rust-analyzer/reloadWorkspace",
            "params": null
        }));
    }

    pub fn request_flycheck_run(&self) {
        if !self.is_ready() {
            return;
        }
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "method": "rust-analyzer/runFlycheck",
            "params": { "textDocument": null }
        }));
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

    #[allow(dead_code)]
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
                let token = msg["params"]["token"].as_str().unwrap_or("").to_owned();
                let val = &msg["params"]["value"];
                let is_fetching = token == "rustAnalyzer/Fetching";
                match val["kind"].as_str() {
                    Some("begin") => {
                        if !token.is_empty() {
                            lock_unpoison(&ctx.progress_tokens).insert(token);
                        }
                        if is_fetching {
                            ctx.fetch_cycle_error.store(false, Ordering::Release);
                        }
                        let title = val["title"].as_str().or_else(|| val["message"].as_str()).unwrap_or("Indexing…");
                        let _ = ctx.tx.send(LspEvent::Status(LspStatus::Indexing(title.chars().take(28).collect())));
                    }
                    Some("report") => {
                        if !token.is_empty() {
                            lock_unpoison(&ctx.progress_tokens).insert(token);
                        }
                        let msg_str = val["message"].as_str().or_else(|| val["title"].as_str()).unwrap_or("");
                        if is_fetching && msg_str.contains("cargo metadata: failed") {
                            ctx.fetch_cycle_error.store(true, Ordering::Release);
                            ctx.fetch_failed.store(true, Ordering::Release);
                            let _ = ctx.tx.send(LspEvent::Log(format!("workspace error: {msg_str}")));
                        }
                        if !msg_str.is_empty() {
                            let _ = ctx.tx.send(LspEvent::Status(LspStatus::Indexing(msg_str.chars().take(28).collect())));
                        }
                    }
                    Some("end") => {
                        if !token.is_empty() {
                            lock_unpoison(&ctx.progress_tokens).remove(&token);
                        }
                        if is_fetching && !ctx.fetch_cycle_error.load(Ordering::Acquire) {
                            ctx.fetch_failed.store(false, Ordering::Release);
                        }
                        let still_busy = !lock_unpoison(&ctx.progress_tokens).is_empty();
                        if !still_busy {
                            if ctx.fetch_failed.load(Ordering::Acquire) {
                                let _ = ctx.tx.send(LspEvent::Status(LspStatus::Error("cargo metadata failed".into())));
                            } else {
                                let _ = ctx.tx.send(LspEvent::Status(LspStatus::Ready));
                            }
                        }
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
                if (method == "workspace/inlayHint/refresh" || method == "workspace/semanticTokens/refresh")
                    && !ctx.fetch_failed.load(Ordering::Acquire)
                {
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
            if !ctx.fetch_failed.load(Ordering::Acquire) {
                let _ = ctx.tx.send(LspEvent::RefreshHints);
            }
        } else {
            let m = err.get("message").and_then(Value::as_str).unwrap_or("LSP error");
            let _ = ctx.tx.send(LspEvent::Log(format!("error {code}: {m}")));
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
            // Drain queued messages and flip `init_flag` atomically under `pending_after_init` lock.
            let queued = {
                let mut q = lock_unpoison(&ctx.pending_after_init);
                let drained = std::mem::take(&mut *q);
                *lock_unpoison(&ctx.init_flag) = true;
                drained
            };
            if let Ok(mut w) = ctx.stdin.lock() {
                let _ = write_lsp_message(&mut *w, &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
                for item in queued {
                    let _ = write_lsp_message(&mut *w, &item);
                }
            }
            let _ = ctx.tx.send(LspEvent::Status(LspStatus::Ready));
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
                for chunk in data.as_chunks::<5>().0 {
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
        PendingKind::References { request_gen } => {
            let items = result
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|loc| {
                            let u = loc.get("uri").or_else(|| loc.get("targetUri")).and_then(Value::as_str)?;
                            let r = loc.get("range").or_else(|| loc.get("targetSelectionRange"))?;
                            let path = uri_to_path(u)?;
                            let line = r["start"]["line"].as_u64().unwrap_or(0) as usize;
                            let col = r["start"]["character"].as_u64().unwrap_or(0) as usize;
                            Some(LocationItem { path, line, col })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let _ = ctx.tx.send(LspEvent::References { uri, request_gen, items });
        }
        PendingKind::Formatting { request_gen } => {
            let edits = result
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|ed| {
                            let r = ed.get("range")?;
                            let new_text = ed.get("newText").and_then(Value::as_str)?.to_owned();
                            Some(TextEditItem {
                                uri: uri.clone(),
                                line: r["start"]["line"].as_u64().unwrap_or(0) as usize,
                                col: r["start"]["character"].as_u64().unwrap_or(0) as usize,
                                end_line: r["end"]["line"].as_u64().unwrap_or(0) as usize,
                                end_col: r["end"]["character"].as_u64().unwrap_or(0) as usize,
                                new_text,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let _ = ctx.tx.send(LspEvent::Formatting { uri, request_gen, edits });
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


#[cfg(test)]
mod tests {
    use super::*;
    use super::super::transport::{read_lsp_message, write_lsp_message};

    #[test]
    fn lsp_message_round_trips_with_content_length_framing() {
        let input = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" });
        let mut wire = Vec::new();
        write_lsp_message(&mut wire, &input).unwrap();
        let parsed = read_lsp_message(&mut BufReader::new(wire.as_slice())).unwrap();
        assert_eq!(parsed, input);
    }

    #[test]
    fn skips_malformed_json_frame_without_closing_stream() {
        let bad = b"not-json";
        let good = br#"{"jsonrpc":"2.0","method":"ping"}"#;
        let mut wire = Vec::new();
        wire.extend_from_slice(format!("Content-Length: {}\r\n\r\n", bad.len()).as_bytes());
        wire.extend_from_slice(bad);
        wire.extend_from_slice(format!("Content-Length: {}\r\n\r\n", good.len()).as_bytes());
        wire.extend_from_slice(good);
        let mut reader = BufReader::new(wire.as_slice());
        let mut line = String::new();
        let mut body = Vec::new();
        assert!(matches!(read_lsp_message_reuse(&mut reader, &mut line, &mut body), ReadMessage::Skip));
        assert!(matches!(read_lsp_message_reuse(&mut reader, &mut line, &mut body), ReadMessage::Msg(_)));
        assert!(matches!(read_lsp_message_reuse(&mut reader, &mut line, &mut body), ReadMessage::Eof));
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

    #[cfg(unix)]
    #[test]
    fn progress_tokens_wait_for_all_and_surface_metadata_failure() {
        let (tx, rx) = mpsc::channel();
        let (dummy_in, _dummy_out) = std::process::Command::new("cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map(|mut c| (c.stdin.take().unwrap(), c))
            .unwrap();
        let ctx = LspReaderCtx {
            tx,
            pending: Arc::new(Mutex::new(HashMap::new())),
            stdin: Arc::new(Mutex::new(dummy_in)),
            init_flag: Arc::new(Mutex::new(true)),
            shutdown_done: Arc::new(Mutex::new(false)),
            alive: Arc::new(AtomicBool::new(true)),
            pending_after_init: Arc::new(Mutex::new(Vec::new())),
            legend: Arc::new(Mutex::new(Vec::new())),
            mod_legend: Arc::new(Mutex::new(Vec::new())),
            encoding: Arc::new(Mutex::new(PositionEncoding::Utf8)),
            progress_tokens: Arc::new(Mutex::new(HashSet::new())),
            fetch_failed: Arc::new(AtomicBool::new(false)),
            fetch_cycle_error: Arc::new(AtomicBool::new(false)),
        };
        let mut child = _dummy_out;

        // Two concurrent tokens: ending the first MUST NOT emit Ready while the second is active.
        handle_message(json!({"method": "$/progress", "params": {"token": "rustAnalyzer/Fetching", "value": {"kind": "begin", "title": "Fetching"}}}), &ctx);
        handle_message(json!({"method": "$/progress", "params": {"token": "rustAnalyzer/Roots Scanned", "value": {"kind": "begin", "title": "Roots Scanned"}}}), &ctx);
        handle_message(json!({"method": "$/progress", "params": {"token": "rustAnalyzer/Fetching", "value": {"kind": "end"}}}), &ctx);
        let events1: Vec<_> = rx.try_iter().collect();
        assert!(!events1.iter().any(|e| matches!(e, LspEvent::Status(LspStatus::Ready))));

        // Ending the second emits Ready now that all tokens are finished.
        handle_message(json!({"method": "$/progress", "params": {"token": "rustAnalyzer/Roots Scanned", "value": {"kind": "end"}}}), &ctx);
        let events2: Vec<_> = rx.try_iter().collect();
        assert!(events2.iter().any(|e| matches!(e, LspEvent::Status(LspStatus::Ready))));

        // A `cargo metadata: failed` cycle must surface Error (not Ready) and suppress refresh loops.
        handle_message(json!({"method": "$/progress", "params": {"token": "rustAnalyzer/Fetching", "value": {"kind": "begin", "title": "Fetching"}}}), &ctx);
        handle_message(json!({"method": "$/progress", "params": {"token": "rustAnalyzer/Fetching", "value": {"kind": "report", "message": "cargo metadata: failed exit status: 101"}}}), &ctx);
        handle_message(json!({"method": "$/progress", "params": {"token": "rustAnalyzer/Fetching", "value": {"kind": "end"}}}), &ctx);
        handle_message(json!({"id": 7, "method": "workspace/inlayHint/refresh", "params": null}), &ctx);
        let events3: Vec<_> = rx.try_iter().collect();
        assert!(events3.iter().any(|e| matches!(e, LspEvent::Status(LspStatus::Error(_)))));
        assert!(!events3.iter().any(|e| matches!(e, LspEvent::Status(LspStatus::Ready))));
        assert!(!events3.iter().any(|e| matches!(e, LspEvent::RefreshHints)));

        // A clean subsequent Fetching cycle recovers cleanly to Ready.
        handle_message(json!({"method": "$/progress", "params": {"token": "rustAnalyzer/Fetching", "value": {"kind": "begin", "title": "Fetching"}}}), &ctx);
        handle_message(json!({"method": "$/progress", "params": {"token": "rustAnalyzer/Fetching", "value": {"kind": "end"}}}), &ctx);
        let events4: Vec<_> = rx.try_iter().collect();
        assert!(events4.iter().any(|e| matches!(e, LspEvent::Status(LspStatus::Ready))));

        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn real_rust_analyzer_returns_inlay_hints_through_lsp_client() {
        let Some(_ra) = find_rust_analyzer() else {
            return;
        };
        let tmp = std::env::temp_dir().join(format!("rscode_ra_it_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        std::fs::write(
            tmp.join("Cargo.toml"),
            "[package]\nname = \"it_hints\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        let main_rs = tmp.join("src/main.rs");
        let code = "fn main() {\n    let x = 42;\n    let s = \"hi\";\n    println!(\"{x} {s}\");\n}\n";
        std::fs::write(&main_rs, code).unwrap();

        let client = LspClient::start(&tmp).expect("rust-analyzer should start");
        client.did_open(&main_rs, code);

        let deadline = Instant::now() + Duration::from_secs(15);
        let mut got_hints = Vec::new();
        let mut sent_req = false;
        while Instant::now() < deadline {
            for ev in client.poll_events() {
                match ev {
                    LspEvent::Status(LspStatus::Ready) | LspEvent::RefreshHints => {
                        sent_req = true;
                        client.request_inlay_hints(&main_rs, code);
                    }
                    LspEvent::InlayHints { items, .. } if !items.is_empty() => {
                        got_hints = items;
                    }
                    _ => {}
                }
            }
            if !got_hints.is_empty() {
                break;
            }
            if client.is_ready() && !sent_req {
                sent_req = true;
                client.request_inlay_hints(&main_rs, code);
            }
            std::thread::sleep(Duration::from_millis(40));
        }

        client.shutdown();
        let _ = std::fs::remove_dir_all(&tmp);
        assert!(
            got_hints.iter().any(|h| h.label.contains("i32")) && got_hints.iter().any(|h| h.label.contains("&str")),
            "expected i32 and &str inlay hints from rust-analyzer, got: {got_hints:?}"
        );
    }
}
