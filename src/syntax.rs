#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Plain,
    Keyword,
    FnKeyword,
    Func,
    String,
    FormatPlaceholder,
    Comment,
    Type,
    Number,
    Macro,
    Brace,
    Punct,
}

#[derive(Clone, Debug)]
pub struct Span {
    pub text: String,
    pub kind: TokenKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub header_line: usize,
    pub end_line: usize,
    pub label: String,
    pub header_text: String,
    pub depth: usize,
}

const RUST_KEYWORDS: &[&str] = &[
    "fn", "let", "mut", "const", "static", "pub", "use", "mod", "struct", "enum", "impl", "trait",
    "where", "if", "else", "match", "for", "while", "loop", "return", "break", "continue", "in",
    "as", "ref", "move", "async", "await", "unsafe", "extern", "type", "true", "false", "self",
    "Self", "super", "crate",
];

/// Fast single-line syntax tokenizer tuned for Rust (and works nicely for C/JS/TS/Py/TOML).
pub fn tokenize_line(line: &str) -> Vec<Span> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            out.push(Span { text: line[i..].to_owned(), kind: TokenKind::Comment });
            break;
        }
        if b == b'"' || b == b'\'' && (i + 2 < bytes.len() && bytes[i + 2] == b'\'') {
            let quote = b;
            let start = i;
            i += 1;
            let mut seg_start = start;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                // Highlight Rust format placeholders (`{}`, `{guess}`, `{:?}`) in cyan inside double-quoted strings!
                if quote == b'"' && bytes[i] == b'{' {
                    if let Some(rel_end) = line[i..].find('}') {
                        let end = i + rel_end + 1;
                        let inner = &line[i + 1..end - 1];
                        if inner.is_empty() || inner.chars().all(|c| c.is_alphanumeric() || "_:?.<>".contains(c)) {
                            if i > seg_start {
                                out.push(Span { text: line[seg_start..i].to_owned(), kind: TokenKind::String });
                            }
                            out.push(Span { text: line[i..end].to_owned(), kind: TokenKind::FormatPlaceholder });
                            i = end;
                            seg_start = i;
                            continue;
                        }
                    }
                }
                let c = bytes[i];
                i += 1;
                if c == quote {
                    break;
                }
            }
            if i > seg_start {
                out.push(Span { text: line[seg_start..i].to_owned(), kind: TokenKind::String });
            }
            continue;
        }
        if b.is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.') {
                i += 1;
            }
            out.push(Span { text: line[start..i].to_owned(), kind: TokenKind::Number });
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &line[start..i];
            if i < bytes.len() && bytes[i] == b'!' && word != "self" {
                i += 1;
                out.push(Span { text: line[start..i].to_owned(), kind: TokenKind::Macro });
                continue;
            }
            let kind = if word == "fn" {
                TokenKind::FnKeyword
            } else if RUST_KEYWORDS.contains(&word) {
                TokenKind::Keyword
            } else if i < bytes.len() && bytes[i] == b'(' {
                TokenKind::Func
            } else if word.starts_with(|c: char| c.is_ascii_uppercase()) {
                TokenKind::Type
            } else {
                TokenKind::Plain
            };
            out.push(Span { text: word.to_owned(), kind });
            continue;
        }
        let start = i;
        let ch = line[i..].chars().next().unwrap();
        i += ch.len_utf8();
        let kind = if ch == '{' || ch == '}' {
            TokenKind::Brace
        } else if "()[];:,.=<>+-*&|!?".contains(ch) {
            TokenKind::Punct
        } else {
            TokenKind::Plain
        };
        out.push(Span { text: line[start..i].to_owned(), kind });
    }
    out
}

/// Extracts enclosing `{ ... }` scopes for Sticky Scroll and closing-brace labels (`} fn main`).
pub fn analyze_scopes(lines: &[String]) -> Vec<Scope> {
    let mut stack: Vec<(usize, String, String, usize)> = Vec::new();
    let mut scopes = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        let mut in_str = false;
        let mut esc = false;
        for ch in line.chars() {
            if esc {
                esc = false;
                continue;
            }
            if ch == '\\' && in_str {
                esc = true;
                continue;
            }
            if ch == '"' {
                in_str = !in_str;
                continue;
            }
            if in_str {
                continue;
            }
            if ch == '{' {
                let label = extract_scope_label(trimmed);
                let depth = stack.len();
                stack.push((idx, label, line.trim_end().to_owned(), depth));
            } else if ch == '}'
                && let Some((header_line, label, header_text, depth)) = stack.pop()
                && idx > header_line
                && !label.is_empty()
            {
                scopes.push(Scope { header_line, end_line: idx, label, header_text, depth });
            }
        }
    }
    scopes.sort_by_key(|s| (s.header_line, s.depth));
    scopes
}

fn extract_scope_label(trimmed: &str) -> String {
    let before_brace = trimmed.split('{').next().unwrap_or(trimmed).trim();
    if before_brace.is_empty() {
        return String::new();
    }
    for prefix in ["pub(crate) ", "pub(super) ", "pub ", "async ", "unsafe "] {
        if let Some(rest) = before_brace.strip_prefix(prefix) {
            return extract_scope_label(rest);
        }
    }
    for kw in ["fn ", "struct ", "enum ", "impl ", "trait ", "mod ", "match ", "for ", "while ", "if "] {
        if before_brace.starts_with(kw) {
            let name = before_brace.split('(').next().unwrap_or(before_brace).trim();
            return name.chars().take(36).collect();
        }
    }
    String::new()
}

/// Returns up to `max_lines` sticky scope headers enclosing `top_line`.
pub fn sticky_headers_for(scopes: &[Scope], top_line: usize, max_lines: usize) -> Vec<&Scope> {
    let mut active: Vec<&Scope> = scopes
        .iter()
        .filter(|s| s.header_line < top_line && s.end_line > top_line)
        .filter(|s| s.header_text.contains("fn ") || s.header_text.contains("impl ") || s.header_text.contains("struct ") || s.header_text.contains("enum ") || s.header_text.contains("mod "))
        .collect();
    active.sort_by_key(|s| s.depth);
    if active.len() > max_lines {
        active.drain(0..active.len() - max_lines);
    }
    active
}

/// Returns closing-brace inlay label (`fn main`) for `line_idx` if it ends a multi-line scope >= 4 lines tall.
pub fn closing_brace_label(scopes: &[Scope], line_idx: usize) -> Option<&str> {
    scopes
        .iter()
        .find(|s| s.end_line == line_idx && s.end_line.saturating_sub(s.header_line) >= 4)
        .map(|s| s.label.as_str())
}

/// Returns lines containing `fn main(` so CodeLens (`▶ Run | ⚙ Debug`) renders above them.
pub fn main_fn_lines(lines: &[String]) -> Vec<usize> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            let t = line.trim();
            t.starts_with("fn main(") || t.starts_with("fn main ") || t.starts_with("pub fn main(") || t.starts_with("async fn main(")
        })
        .map(|(idx, _)| idx)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sticky_scroll_and_closing_brace_labels_work() {
        let lines: Vec<String> = [
            "fn main() {",
            "    let x = 1;",
            "    let y = 2;",
            "    let z = 3;",
            "    println!(\"{}\", x + y + z);",
            "}",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let scopes = analyze_scopes(&lines);
        assert_eq!(scopes.len(), 1);
        let sticky = sticky_headers_for(&scopes, 3, 3);
        assert_eq!(sticky.len(), 1);
        assert_eq!(sticky[0].header_line, 0);
        assert_eq!(sticky[0].label, "fn main");
        assert_eq!(closing_brace_label(&scopes, 5), Some("fn main"));
        assert_eq!(main_fn_lines(&lines), vec![0]);
    }
}
