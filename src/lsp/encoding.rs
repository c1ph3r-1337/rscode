use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use super::transport::lock_unpoison;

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

