use anyhow::{Context, Result};
use lsp_types::{
    ClientCapabilities, CodeActionContext, CodeActionOrCommand, CodeActionParams,
    CodeActionResponse, CompletionItem, CompletionParams, Diagnostic, DiagnosticSeverity,
    DidChangeTextDocumentParams, DidOpenTextDocumentParams, DidSaveTextDocumentParams,
    InitializeParams, InitializedParams, PartialResultParams, Position, Range, TextDocumentContentChangeEvent,
    TextDocumentIdentifier, TextDocumentItem, TextDocumentPositionParams, TextEdit, Uri,
    VersionedTextDocumentIdentifier, WorkDoneProgressParams, WorkspaceEdit,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::{mpsc, oneshot};

#[derive(Clone, Debug)]
pub struct DiagnosticItem {
    pub path: PathBuf,
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
    pub message: String,
    pub is_error: bool,
}

#[derive(Clone, Debug)]
pub struct LspServerSpec {
    pub id: &'static str,
    pub binary: &'static str,
    pub args: &'static [&'static str],
    pub language_id: &'static str,
}

pub fn known_servers() -> &'static [LspServerSpec] {
    &[
        LspServerSpec {
            id: "rust-analyzer",
            binary: "rust-analyzer",
            args: &[],
            language_id: "rust",
        },
        LspServerSpec {
            id: "pyright",
            binary: "pyright-langserver",
            args: &["--stdio"],
            language_id: "python",
        },
        LspServerSpec {
            id: "clangd",
            binary: "clangd",
            args: &[],
            language_id: "c",
        },
        LspServerSpec {
            id: "bash-language-server",
            binary: "bash-language-server",
            args: &["start"],
            language_id: "bash",
        },
    ]
}

pub fn server_available(binary: &str) -> bool {
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if dir.join(binary).is_file() {
                return true;
            }
        }
    }
    false
}

pub fn encode_rpc_message(payload: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(payload).expect("serializing JSON-RPC value");
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut out = Vec::with_capacity(header.len() + body.len());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(&body);
    out
}

pub fn try_parse_rpc_frame(buf: &mut Vec<u8>) -> Result<Option<Value>> {
    let Some(header_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let header_str = std::str::from_utf8(&buf[..header_end])?;
    let mut content_len: Option<usize> = None;
    for line in header_str.lines() {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("Content-Length")
        {
            content_len = Some(v.trim().parse::<usize>()?);
        }
    }
    let len = content_len.context("missing Content-Length header")?;
    let total = header_end + 4 + len;
    if buf.len() < total {
        return Ok(None);
    }
    let body = buf[header_end + 4..total].to_vec();
    buf.drain(..total);
    let val: Value = serde_json::from_slice(&body)?;
    Ok(Some(val))
}

#[derive(Serialize)]
struct RpcRequest<T> {
    jsonrpc: &'static str,
    id: i64,
    method: &'static str,
    params: T,
}

#[derive(Serialize)]
struct RpcNotification<T> {
    jsonrpc: &'static str,
    method: &'static str,
    params: T,
}

#[derive(Deserialize)]
struct PublishDiagnosticsPayload {
    uri: String,
    diagnostics: Vec<Diagnostic>,
}

pub struct LspClient {
    tx: mpsc::UnboundedSender<Vec<u8>>,
    next_id: AtomicI64,
    pending: Arc<Mutex<HashMap<i64, oneshot::Sender<Value>>>>,
    pub diagnostics: Arc<Mutex<HashMap<PathBuf, Vec<DiagnosticItem>>>>,
}

impl LspClient {
    pub async fn spawn(
        spec: &LspServerSpec,
        workspace_root: &Path,
        on_diagnostics: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Arc<Self>> {
        let mut child = Command::new(spec.binary)
            .args(spec.args)
            .current_dir(workspace_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("failed to spawn {}", spec.binary))?;

        let stdin: ChildStdin = child.stdin.take().context("missing lsp stdin")?;
        let stdout = child.stdout.take().context("missing lsp stdout")?;

        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let pending: Arc<Mutex<HashMap<i64, oneshot::Sender<Value>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let diagnostics: Arc<Mutex<HashMap<PathBuf, Vec<DiagnosticItem>>>> =
            Arc::new(Mutex::new(HashMap::new()));

        tokio::spawn(async move {
            let mut stdin = stdin;
            while let Some(frame) = rx.recv().await {
                if stdin.write_all(&frame).await.is_err() {
                    break;
                }
                let _ = stdin.flush().await;
            }
            let _ = child.kill().await;
        });

        let pending_reader = Arc::clone(&pending);
        let diags_reader = Arc::clone(&diagnostics);
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            let mut header_buf = String::new();
            loop {
                header_buf.clear();
                let mut content_len = None;
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line).await {
                        Ok(0) | Err(_) => return,
                        Ok(_) => {
                            if line == "\r\n" || line == "\n" {
                                break;
                            }
                            if let Some((k, v)) = line.split_once(':')
                                && k.trim().eq_ignore_ascii_case("Content-Length")
                            {
                                content_len = v.trim().parse::<usize>().ok();
                            }
                        }
                    }
                }
                let Some(len) = content_len else { continue };
                let mut body = vec![0u8; len];
                if reader.read_exact(&mut body).await.is_err() {
                    return;
                }
                let Ok(val) = serde_json::from_slice::<Value>(&body) else {
                    continue;
                };
                if let Some(id) = val.get("id").and_then(|v| v.as_i64()) {
                    if let Some(tx) = pending_reader.lock().remove(&id) {
                        let _ = tx.send(val.get("result").cloned().unwrap_or(Value::Null));
                    }
                } else if val.get("method").and_then(|m| m.as_str())
                    == Some("textDocument/publishDiagnostics")
                    && let Some(params) = val.get("params")
                    && let Ok(parsed) =
                        serde_json::from_value::<PublishDiagnosticsPayload>(params.clone())
                    && let Some(path) = uri_str_to_path(&parsed.uri)
                {
                    let items = parsed
                        .diagnostics
                        .into_iter()
                        .map(|d| DiagnosticItem {
                            path: path.clone(),
                            line: d.range.start.line,
                            col: d.range.start.character,
                            end_line: d.range.end.line,
                            end_col: d.range.end.character,
                            message: d.message,
                            is_error: d.severity == Some(DiagnosticSeverity::ERROR),
                        })
                        .collect();
                    diags_reader.lock().insert(path, items);
                    on_diagnostics();
                }
            }
        });

        let client = Arc::new(Self {
            tx,
            next_id: AtomicI64::new(1),
            pending,
            diagnostics,
        });

        let root_uri = path_to_uri(workspace_root)?;
        #[allow(deprecated)]
        let init_params = InitializeParams {
            process_id: Some(std::process::id()),
            root_uri: Some(root_uri),
            capabilities: ClientCapabilities::default(),
            ..Default::default()
        };
        let _ = client.request("initialize", init_params).await?;
        client.notify("initialized", InitializedParams {})?;
        Ok(client)
    }

    pub async fn request<P: Serialize>(&self, method: &'static str, params: P) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().insert(id, tx);
        let req = serde_json::to_value(RpcRequest {
            jsonrpc: "2.0",
            id,
            method,
            params,
        })?;
        self.tx.send(encode_rpc_message(&req))?;
        Ok(rx.await?)
    }

    pub fn notify<P: Serialize>(&self, method: &'static str, params: P) -> Result<()> {
        let notif = serde_json::to_value(RpcNotification {
            jsonrpc: "2.0",
            method,
            params,
        })?;
        self.tx.send(encode_rpc_message(&notif))?;
        Ok(())
    }

    pub fn did_open(&self, path: &Path, language_id: &str, text: &str) -> Result<()> {
        let uri = path_to_uri(path)?;
        self.notify(
            "textDocument/didOpen",
            DidOpenTextDocumentParams {
                text_document: TextDocumentItem {
                    uri,
                    language_id: language_id.to_string(),
                    version: 1,
                    text: text.to_string(),
                },
            },
        )
    }

    pub fn did_change(&self, path: &Path, version: i32, text: &str) -> Result<()> {
        let uri = path_to_uri(path)?;
        self.notify(
            "textDocument/didChange",
            DidChangeTextDocumentParams {
                text_document: VersionedTextDocumentIdentifier { uri, version },
                content_changes: vec![TextDocumentContentChangeEvent {
                    range: None,
                    range_length: None,
                    text: text.to_string(),
                }],
            },
        )
    }

    pub fn did_save(&self, path: &Path) -> Result<()> {
        let uri = path_to_uri(path)?;
        self.notify(
            "textDocument/didSave",
            DidSaveTextDocumentParams {
                text_document: TextDocumentIdentifier { uri },
                text: None,
            },
        )
    }

    pub async fn complete(&self, path: &Path, line: u32, character: u32) -> Result<Vec<CompletionItem>> {
        let uri = path_to_uri(path)?;
        let res = self
            .request(
                "textDocument/completion",
                CompletionParams {
                    text_document_position: TextDocumentPositionParams {
                        text_document: TextDocumentIdentifier { uri },
                        position: Position::new(line, character),
                    },
                    work_done_progress_params: WorkDoneProgressParams::default(),
                    partial_result_params: PartialResultParams::default(),
                    context: None,
                },
            )
            .await?;
        if let Some(arr) = res.as_array() {
            Ok(serde_json::from_value(Value::Array(arr.clone())).unwrap_or_default())
        } else if let Some(items) = res.get("items").and_then(|i| i.as_array()) {
            Ok(serde_json::from_value(Value::Array(items.clone())).unwrap_or_default())
        } else {
            Ok(Vec::new())
        }
    }

    pub async fn request_autofix(
        &self,
        path: &Path,
        line: u32,
        character: u32,
    ) -> Result<Option<WorkspaceEdit>> {
        let uri = path_to_uri(path)?;
        let res = self
            .request(
                "textDocument/codeAction",
                CodeActionParams {
                    text_document: TextDocumentIdentifier { uri },
                    range: Range::new(Position::new(line, character), Position::new(line, character)),
                    context: CodeActionContext::default(),
                    work_done_progress_params: WorkDoneProgressParams::default(),
                    partial_result_params: PartialResultParams::default(),
                },
            )
            .await?;
        let actions: CodeActionResponse = serde_json::from_value(res).unwrap_or_default();
        for item in actions {
            if let CodeActionOrCommand::CodeAction(ca) = item
                && ca.edit.is_some()
            {
                return Ok(ca.edit);
            }
        }
        Ok(None)
    }
}

pub fn path_to_uri(path: &Path) -> Result<Uri> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let s = format!("file://{}", abs.display());
    Uri::from_str(&s).map_err(|e| anyhow::anyhow!("invalid URI '{s}': {e}"))
}

pub fn uri_str_to_path(uri: &str) -> Option<PathBuf> {
    uri.strip_prefix("file://").map(PathBuf::from)
}

/// Convert LSP TextEdits (line/UTF-16 col) into byte-range edits on a document string.
pub fn apply_text_edits_to_str(source: &str, edits: &[TextEdit]) -> String {
    let mut line_starts = vec![0usize];
    for (idx, b) in source.bytes().enumerate() {
        if b == b'\n' {
            line_starts.push(idx + 1);
        }
    }
    let pos_to_byte = |pos: Position| -> usize {
        let line = (pos.line as usize).min(line_starts.len().saturating_sub(1));
        let start = line_starts[line];
        let end = line_starts
            .get(line + 1)
            .copied()
            .unwrap_or(source.len());
        let slice = &source[start..end];
        let mut utf16 = 0u32;
        for (i, ch) in slice.char_indices() {
            if utf16 >= pos.character {
                return start + i;
            }
            utf16 += ch.len_utf16() as u32;
        }
        end
    };

    let mut byte_edits: Vec<(usize, usize, &str)> = edits
        .iter()
        .map(|e| (pos_to_byte(e.range.start), pos_to_byte(e.range.end), e.new_text.as_str()))
        .collect();
    byte_edits.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut out = source.to_string();
    for (start, end, text) in byte_edits {
        let s = start.min(out.len());
        let e = end.max(s).min(out.len());
        out.replace_range(s..e, text);
    }
    out
}
