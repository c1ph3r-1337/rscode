//! TOML 1.0 single-line tokenizer modeled after `tamasfe.even-better-toml`'s
//! `toml.tmLanguage.json` grammar (tables, dotted/quoted keys, comments, basic &
//! literal strings, escapes, numbers, booleans, dates/times, inline tables/arrays).

use super::rust::{Span, TokenKind};

/// Tokenizes a single TOML line into syntax spans matching the editor's palette.
pub fn tokenize_toml_line(line: &str) -> Vec<Span> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;

    // Leading whitespace.
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i > 0 {
        out.push(Span { text: line[..i].to_owned(), kind: TokenKind::Plain });
    }
    if i >= bytes.len() {
        return out;
    }

    // Whole-line comment.
    if bytes[i] == b'#' {
        out.push(Span { text: line[i..].to_owned(), kind: TokenKind::Comment });
        return out;
    }

    // Table header `[section]` or array-of-tables `[[section]]`.
    if bytes[i] == b'[' {
        let double = i + 1 < bytes.len() && bytes[i + 1] == b'[';
        let open_end = i + if double { 2 } else { 1 };
        let close_pat = if double { "]]" } else { "]" };
        if let Some(rel_close) = line[open_end..].find(close_pat) {
            let close_start = open_end + rel_close;
            let close_end = close_start + close_pat.len();
            // Only treat as a table header if nothing non-whitespace/non-comment follows.
            let tail = line[close_end..].trim_start();
            if tail.is_empty() || tail.starts_with('#') {
                out.push(Span { text: line[i..open_end].to_owned(), kind: TokenKind::Brace });
                let inner = &line[open_end..close_start];
                tokenize_toml_key_path(inner, &mut out);
                out.push(Span { text: line[close_start..close_end].to_owned(), kind: TokenKind::Brace });
                tokenize_toml_tail(&line[close_end..], &mut out);
                return out;
            }
        }
    }

    // Check for `key = value` (respecting quoted keys with `=`).
    if let Some(eq_idx) = find_top_level_equals(line, i) {
        tokenize_toml_key_path(&line[i..eq_idx], &mut out);
        out.push(Span { text: "=".to_owned(), kind: TokenKind::Punct });
        tokenize_toml_value(&line[eq_idx + 1..], &mut out);
        return out;
    }

    // Continuation line (e.g. inside a multi-line array or inline table).
    tokenize_toml_value(&line[i..], &mut out);
    out
}

fn find_top_level_equals(line: &str, start: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if q == b'"' && b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'#' => return None,
            b'"' | b'\'' => quote = Some(b),
            b'=' => return Some(i),
            b'[' | b'{' => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

fn tokenize_toml_key_path(s: &str, out: &mut Vec<Span>) {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push(Span { text: s[start..i].to_owned(), kind: TokenKind::Plain });
        } else if b == b'.' {
            out.push(Span { text: ".".to_owned(), kind: TokenKind::Punct });
            i += 1;
        } else if b == b'"' || b == b'\'' {
            let end = scan_toml_string(s, i, b);
            out.push(Span { text: s[i..end].to_owned(), kind: TokenKind::Type });
            i = end;
        } else {
            let start = i;
            while i < bytes.len() && !matches!(bytes[i], b'.' | b'"' | b'\'') && !bytes[i].is_ascii_whitespace() {
                let ch = s[i..].chars().next().unwrap();
                i += ch.len_utf8();
            }
            out.push(Span { text: s[start..i].to_owned(), kind: TokenKind::Type });
        }
    }
}

fn tokenize_toml_tail(s: &str, out: &mut Vec<Span>) {
    if let Some(hash) = s.find('#') {
        if hash > 0 {
            out.push(Span { text: s[..hash].to_owned(), kind: TokenKind::Plain });
        }
        out.push(Span { text: s[hash..].to_owned(), kind: TokenKind::Comment });
    } else if !s.is_empty() {
        out.push(Span { text: s.to_owned(), kind: TokenKind::Plain });
    }
}

fn scan_toml_string(s: &str, start: usize, quote: u8) -> usize {
    let bytes = s.as_bytes();
    let is_triple = start + 2 < bytes.len() && bytes[start + 1] == quote && bytes[start + 2] == quote;
    let mut i = start + if is_triple { 3 } else { 1 };
    while i < bytes.len() {
        let b = bytes[i];
        if quote == b'"' && b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if is_triple {
            if b == quote && i + 2 < bytes.len() && bytes[i + 1] == quote && bytes[i + 2] == quote {
                return i + 3;
            }
        } else if b == quote {
            return i + 1;
        }
        let ch = s[i..].chars().next().unwrap();
        i += ch.len_utf8();
    }
    bytes.len()
}

fn tokenize_toml_value(s: &str, out: &mut Vec<Span>) {
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut expect_inline_key = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'#' {
            out.push(Span { text: s[i..].to_owned(), kind: TokenKind::Comment });
            break;
        }
        if b.is_ascii_whitespace() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push(Span { text: s[start..i].to_owned(), kind: TokenKind::Plain });
            continue;
        }
        if b == b'"' || b == b'\'' {
            let end = scan_toml_string(s, i, b);
            if expect_inline_key {
                out.push(Span { text: s[i..end].to_owned(), kind: TokenKind::Type });
            } else {
                push_toml_string(&s[i..end], b == b'"', out);
            }
            i = end;
            continue;
        }
        match b {
            b'{' => {
                expect_inline_key = true;
                out.push(Span { text: "{".to_owned(), kind: TokenKind::Brace });
                i += 1;
                continue;
            }
            b'}' => {
                expect_inline_key = false;
                out.push(Span { text: "}".to_owned(), kind: TokenKind::Brace });
                i += 1;
                continue;
            }
            b'[' | b']' => {
                out.push(Span { text: (b as char).to_string(), kind: TokenKind::Brace });
                i += 1;
                continue;
            }
            b',' => {
                if s[i..].contains('=') && s[i..].contains('}') {
                    expect_inline_key = true;
                }
                out.push(Span { text: ",".to_owned(), kind: TokenKind::Punct });
                i += 1;
                continue;
            }
            b'=' => {
                expect_inline_key = false;
                out.push(Span { text: "=".to_owned(), kind: TokenKind::Punct });
                i += 1;
                continue;
            }
            _ => {}
        }

        // Bare atom: boolean, key inside inline table, date/time, number, or plain.
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b',' | b']' | b'}' | b'[' | b'{' | b'=' | b'#' | b'"' | b'\'') {
            let ch = s[i..].chars().next().unwrap();
            i += ch.len_utf8();
        }
        let word = &s[start..i];
        let kind = if expect_inline_key {
            TokenKind::Type
        } else if matches!(word, "true" | "false") {
            TokenKind::Keyword
        } else if is_toml_number_or_datetime(word) {
            TokenKind::Number
        } else {
            TokenKind::Plain
        };
        out.push(Span { text: word.to_owned(), kind });
    }
}

fn push_toml_string(tok: &str, basic: bool, out: &mut Vec<Span>) {
    if !basic {
        out.push(Span { text: tok.to_owned(), kind: TokenKind::String });
        return;
    }
    let bytes = tok.as_bytes();
    let mut i = 0;
    let mut seg = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let end = match bytes[i + 1] {
                b'u' => (i + 6).min(bytes.len()),
                b'U' => (i + 10).min(bytes.len()),
                _ => i + 2,
            };
            if i > seg {
                out.push(Span { text: tok[seg..i].to_owned(), kind: TokenKind::String });
            }
            out.push(Span { text: tok[i..end].to_owned(), kind: TokenKind::FormatPlaceholder });
            i = end;
            seg = i;
            continue;
        }
        let ch = tok[i..].chars().next().unwrap();
        i += ch.len_utf8();
    }
    if i > seg {
        out.push(Span { text: tok[seg..i].to_owned(), kind: TokenKind::String });
    }
}

fn is_toml_number_or_datetime(word: &str) -> bool {
    let w = word.strip_prefix(['+', '-']).unwrap_or(word);
    if matches!(w, "inf" | "nan") {
        return true;
    }
    if w.starts_with("0x") || w.starts_with("0o") || w.starts_with("0b") {
        return w.len() > 2;
    }
    w.as_bytes().first().is_some_and(|b| b.is_ascii_digit())
        && w.chars()
            .all(|c| c.is_ascii_hexdigit() || matches!(c, '_' | '.' | 'e' | 'E' | '+' | '-' | ':' | 'T' | 't' | 'Z' | 'z'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_table_headers_and_comments() {
        let spans = tokenize_toml_line("[dependencies] # deps");
        assert!(spans.iter().any(|s| s.text == "dependencies" && s.kind == TokenKind::Type));
        assert!(spans.iter().any(|s| s.kind == TokenKind::Comment && s.text.contains("deps")));

        let arr = tokenize_toml_line("[[bin]]");
        assert!(arr.iter().any(|s| s.text == "[[" && s.kind == TokenKind::Brace));
        assert!(arr.iter().any(|s| s.text == "bin" && s.kind == TokenKind::Type));
    }

    #[test]
    fn toml_keys_inline_tables_escapes_and_numbers() {
        let line = r#"serde = { version = "1.0\n", features = ["derive"], optional = true, port = 0x1f }"#;
        let spans = tokenize_toml_line(line);
        assert!(spans.iter().any(|s| s.text == "serde" && s.kind == TokenKind::Type));
        assert!(spans.iter().any(|s| s.text == "version" && s.kind == TokenKind::Type));
        assert!(spans.iter().any(|s| s.text == "\\n" && s.kind == TokenKind::FormatPlaceholder));
        assert!(spans.iter().any(|s| s.text == "true" && s.kind == TokenKind::Keyword));
        assert!(spans.iter().any(|s| s.text == "0x1f" && s.kind == TokenKind::Number));
    }

    #[test]
    fn toml_dates_and_dotted_keys() {
        let spans = tokenize_toml_line("a.b = 2026-12-24T12:00:00Z");
        assert!(spans.iter().any(|s| s.text == "a" && s.kind == TokenKind::Type));
        assert!(spans.iter().any(|s| s.text == "b" && s.kind == TokenKind::Type));
        assert!(spans.iter().any(|s| s.text == "2026-12-24T12:00:00Z" && s.kind == TokenKind::Number));
    }
}
