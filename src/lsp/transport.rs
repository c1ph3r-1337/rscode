use serde_json::Value;
use std::io::{BufRead, Write};
use std::sync::{Mutex, MutexGuard};

pub const MAX_LSP_MESSAGE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_STDERR_LINES: usize = 500;


pub(crate) fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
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

