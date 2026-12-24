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
    "super", "crate", "dyn", "do", "try", "yield",
];

const RUST_PRIMITIVES: &[&str] = &[
    "i8", "i16", "i32", "i64", "i128", "isize",
    "u8", "u16", "u32", "u64", "u128", "usize",
    "f32", "f64", "bool", "char", "str",
];

/// Splits a double-quoted string (or a split semantic-token fragment of one, even without
/// surrounding quotes) into `TokenKind::String` and `TokenKind::FormatPlaceholder` spans
/// covering `{}` / `{var}` format placeholders and escape sequences (`\n`, `\t`, `\xNN`, `\u{...}`).
pub fn tokenize_string_fragment(s: &str) -> Vec<Span> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut seg_start = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let esc_end = if bytes[i + 1] == b'x' && i + 4 <= bytes.len() {
                i + 4
            } else if bytes[i + 1] == b'u' && i + 2 < bytes.len() && bytes[i + 2] == b'{' {
                s[i + 2..].find('}').map(|rel| i + 2 + rel + 1).unwrap_or(i + 2)
            } else {
                i + 2
            };
            if i > seg_start {
                out.push(Span { text: s[seg_start..i].to_owned(), kind: TokenKind::String });
            }
            out.push(Span { text: s[i..esc_end].to_owned(), kind: TokenKind::FormatPlaceholder });
            i = esc_end;
            seg_start = i;
            continue;
        }
        // Highlight Rust format placeholders (`{}`, `{guess}`, `{:?}`) in cyan inside double-quoted strings!
        if bytes[i] == b'{' {
            if let Some(rel_end) = s[i..].find('}') {
                let end = i + rel_end + 1;
                let inner = &s[i + 1..end - 1];
                if inner.is_empty() || inner.chars().all(|c| c.is_alphanumeric() || "_:?.<>".contains(c)) {
                    if i > seg_start {
                        out.push(Span { text: s[seg_start..i].to_owned(), kind: TokenKind::String });
                    }
                    out.push(Span { text: s[i..end].to_owned(), kind: TokenKind::FormatPlaceholder });
                    i = end;
                    seg_start = i;
                    continue;
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        i += ch.len_utf8();
    }
    if i > seg_start {
        out.push(Span { text: s[seg_start..i].to_owned(), kind: TokenKind::String });
    }
    out
}

/// Fast single-line syntax tokenizer tuned for Rust (and works nicely for C/JS/TS/Py/TOML).
pub fn tokenize_line(line: &str) -> Vec<Span> {
    tokenize_line_opts(line, true)
}

/// Configurable single-line tokenizer. When `enhanced` is `true` (built-in `Rust Syntax` extension
/// enabled), applies full Rust grammar rules: lifetimes (`'a`, `'static`), escaped char literals
/// (`'\n'`), byte/raw strings (`b"..."`, `r#"..."#`), `Self` as type, `ALL_CAPS` constants, and `#`.
pub fn tokenize_line_opts(line: &str, enhanced: bool) -> Vec<Span> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            out.push(Span { text: line[i..].to_owned(), kind: TokenKind::Comment });
            break;
        }
        // Enhanced: byte strings (`b"..."`, `br#"..."#`) and raw strings (`r"..."`, `r#"..."#`).
        if enhanced && (b == b'b' || b == b'r') {
            let mut j = i;
            let is_byte = bytes[j] == b'b';
            if is_byte {
                j += 1;
            }
            let is_raw = j < bytes.len() && bytes[j] == b'r';
            if is_raw {
                j += 1;
                let mut hashes = 0usize;
                while j < bytes.len() && bytes[j] == b'#' {
                    hashes += 1;
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'"' {
                    let start = i;
                    j += 1;
                    while j < bytes.len() {
                        if bytes[j] == b'"' {
                            let mut h = 0usize;
                            while h < hashes && j + 1 + h < bytes.len() && bytes[j + 1 + h] == b'#' {
                                h += 1;
                            }
                            if h == hashes {
                                j += 1 + hashes;
                                break;
                            }
                        }
                        j += 1;
                    }
                    out.extend(tokenize_string_fragment(&line[start..j]));
                    i = j;
                    continue;
                }
            } else if is_byte && j < bytes.len() && bytes[j] == b'"' {
                let start = i;
                j += 1;
                while j < bytes.len() {
                    if bytes[j] == b'\\' && j + 1 < bytes.len() {
                        j += 2;
                        continue;
                    }
                    let c = bytes[j];
                    j += 1;
                    if c == b'"' {
                        break;
                    }
                }
                out.extend(tokenize_string_fragment(&line[start..j]));
                i = j;
                continue;
            }
        }
        // Double-quoted strings and char literals (with escape support when `enhanced` is enabled).
        if b == b'"' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                let c = bytes[i];
                i += 1;
                if c == b'"' {
                    break;
                }
            }
            out.extend(tokenize_string_fragment(&line[start..i]));
            continue;
        }
        if b == b'\'' {
            if enhanced && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                let start = i;
                let mut j = i + 2;
                while j < bytes.len() && bytes[j] != b'\'' && j - start <= 12 {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'\'' {
                    out.push(Span { text: line[start..=j].to_owned(), kind: TokenKind::String });
                    i = j + 1;
                    continue;
                }
            }
            if i + 2 < bytes.len() && bytes[i + 2] == b'\'' {
                out.push(Span { text: line[i..i + 3].to_owned(), kind: TokenKind::String });
                i += 3;
                continue;
            }
            // Enhanced: lifetimes (`'a`, `'static`, `'_`).
            if enhanced && i + 1 < bytes.len() && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_') {
                let start = i;
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                out.push(Span { text: line[start..i].to_owned(), kind: TokenKind::Keyword });
                continue;
            }
        }
        if !enhanced {
            // Minimal fallback mode when the built-in `Rust Syntax` extension is disabled.
            let start = i;
            let ch = line[i..].chars().next().unwrap();
            i += ch.len_utf8();
            let kind = if ch == '{' || ch == '}' { TokenKind::Brace } else { TokenKind::Plain };
            out.push(Span { text: line[start..i].to_owned(), kind });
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
            let is_all_caps = word.len() >= 2
                && word.bytes().any(|c| c.is_ascii_uppercase())
                && word.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_');
            let kind = if word == "fn" {
                TokenKind::FnKeyword
            } else if word == "Self" {
                TokenKind::Type
            } else if RUST_KEYWORDS.contains(&word) {
                TokenKind::Keyword
            } else if RUST_PRIMITIVES.contains(&word) {
                TokenKind::Type
            } else if i < bytes.len() && bytes[i] == b'(' {
                TokenKind::Func
            } else if i + 1 < bytes.len() && bytes[i] == b':' && bytes[i + 1] == b':' {
                TokenKind::Type
            } else if is_all_caps {
                TokenKind::Number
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
        } else if "()[];:,.=<>+-*&|!?#".contains(ch) {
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

/// Lightweight fallback type-hint inference for unlinked `.rs` scratch files
/// (e.g. `src/new_fiel.rs` or files without a `Cargo.toml`) where `rust-analyzer` returns `[]`.
/// Never emits hints for bare assignments (no `let`) or lines that already have `: Type`.
pub fn infer_local_let_hints(lines: &[String]) -> Vec<crate::lsp::InlayHint> {
    let mut hints = Vec::new();
    for (line_idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            continue;
        }
        let Some(after_let) = trimmed.strip_prefix("let ") else { continue };
        let after_mut = after_let.strip_prefix("mut ").unwrap_or(after_let);
        let leading_ws = line.len() - trimmed.len();
        let after_mut_offset = leading_ws + (trimmed.len() - after_mut.len());
        let ident_len = after_mut
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        if ident_len == 0 {
            continue;
        }
        let ident = &after_mut[..ident_len];
        if ident == "_" {
            continue;
        }
        let rest = after_mut[ident_len..].trim_start();
        // Already explicitly annotated (`let x: i32 = ...;`) or not an initializer.
        if rest.starts_with(':') || !rest.starts_with('=') {
            continue;
        }
        let expr = rest[1..].trim().trim_end_matches(';').trim();
        let ty = infer_expr_type(expr);
        let Some(ty) = ty else { continue };
        let col = after_mut_offset + ident_len;
        let label = format!(": {ty}");
        hints.push(crate::lsp::InlayHint {
            line: line_idx,
            col,
            text_edit: Some((line_idx, col, label.clone())),
            label,
        });
    }
    hints
}

fn infer_expr_type(expr: &str) -> Option<&'static str> {
    if expr.is_empty() {
        return None;
    }
    if expr == "true" || expr == "false" {
        return Some("bool");
    }
    if expr.starts_with('"') && expr.ends_with('"') && expr.len() >= 2 {
        return Some("&str");
    }
    if expr.starts_with('\'') && expr.ends_with('\'') && expr.len() >= 3 {
        return Some("char");
    }
    if expr.starts_with("String::new(")
        || expr.starts_with("String::from(")
        || expr.ends_with(".to_string()")
        || expr.ends_with(".to_owned()")
    {
        return Some("String");
    }
    if expr.starts_with("vec![") || expr.starts_with("Vec::new(") {
        return Some("Vec<_>");
    }
    let clean = expr.replace('_', "");
    let num = clean.strip_prefix('-').unwrap_or(&clean);
    if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
        return Some("i32");
    }
    if let Some((a, b)) = num.split_once('.')
        && !a.is_empty()
        && !b.is_empty()
        && a.bytes().all(|c| c.is_ascii_digit())
        && b.bytes().all(|c| c.is_ascii_digit())
    {
        return Some("f64");
    }
    None
}

/// Returns full-line fallback token kinds mapped to `(char_start, char_end, TokenKind)` so
/// gaps and `unresolvedReference` spans from `rust-analyzer` keep full-line syntactic context
/// (macros like `println!`, namespaces like `io::`, calls like `foo()`, primitives like `i32`).
pub fn tokenize_line_char_spans(line: &str) -> Vec<(usize, usize, TokenKind)> {
    tokenize_line_char_spans_opts(line, true)
}

pub fn tokenize_line_char_spans_opts(line: &str, enhanced: bool) -> Vec<(usize, usize, TokenKind)> {
    let mut out = Vec::new();
    let mut cpos = 0usize;
    for tok in tokenize_line_opts(line, enhanced) {
        let len = tok.text.chars().count();
        out.push((cpos, cpos + len, tok.kind));
        cpos += len;
    }
    out
}

/// Resolves the fallback `TokenKind` for a char span `[start, end)` using full-line context.
pub fn fallback_kind_for_span(spans: &[(usize, usize, TokenKind)], start: usize, end: usize) -> TokenKind {
    spans
        .iter()
        .find(|&&(s, e, _)| s <= start && start < e || (start < e && s < end))
        .map(|&(_, _, k)| k)
        .unwrap_or(TokenKind::Plain)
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

    #[test]
    fn infer_local_let_hints_handles_declarations_and_skips_assignments() {
        let lines: Vec<String> = [
            "fn main() {",
            "    let random = \"string\";",
            "    let mut num = 5;",
            "    let pi = 3.14;",
            "    let ok = true;",
            "    let s = String::new();",
            "    let typed: u32 = 1;",
            "    random = \"other\";",
            "}",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let hints = infer_local_let_hints(&lines);
        let summary: Vec<(usize, usize, &str)> = hints.iter().map(|h| (h.line, h.col, h.label.as_str())).collect();
        assert_eq!(
            summary,
            vec![
                (1, 14, ": &str"),
                (2, 15, ": i32"),
                (3, 10, ": f64"),
                (4, 10, ": bool"),
                (5, 9, ": String"),
            ]
        );
    }

    #[test]
    fn tokenize_line_matches_rust_analyzer_types_namespaces_and_escapes() {
        let toks = tokenize_line("let random: i32 = 32;");
        assert!(toks.iter().any(|t| t.text == "i32" && t.kind == TokenKind::Type));
        let toks2 = tokenize_line("io::stdout().flush()");
        assert!(toks2.iter().any(|t| t.text == "io" && t.kind == TokenKind::Type));
        let toks3 = tokenize_line("println!(\"hi {x} \\n\");");
        assert!(toks3.iter().any(|t| t.text == "{x}" && t.kind == TokenKind::FormatPlaceholder));
        assert!(toks3.iter().any(|t| t.text == "\\n" && t.kind == TokenKind::FormatPlaceholder));
        // Split semantic-token fragment without leading quote (e.g. tail after `{}` formatSpecifier)
        let frag = tokenize_string_fragment("!!!! \\n\"");
        assert!(frag.iter().any(|t| t.text == "\\n" && t.kind == TokenKind::FormatPlaceholder));
        assert!(frag.iter().any(|t| t.text == "!!!! " && t.kind == TokenKind::String));
    }

    #[test]
    fn full_line_fallback_preserves_macro_namespace_call_and_primitive() {
        let macro_line = "    println!(\"hello\");";
        let ms = tokenize_line_char_spans(macro_line);
        assert_eq!(fallback_kind_for_span(&ms, 4, 11), TokenKind::Macro);
        let ns_line = "io::stdout().flush()";
        let ns = tokenize_line_char_spans(ns_line);
        assert_eq!(fallback_kind_for_span(&ns, 0, 2), TokenKind::Type);
        assert_eq!(fallback_kind_for_span(&ns, 4, 10), TokenKind::Func);
        assert_eq!(fallback_kind_for_span(&ns, 13, 18), TokenKind::Func);
        let prim_line = "let random: i32 = 32;";
        let ps = tokenize_line_char_spans(prim_line);
        assert_eq!(fallback_kind_for_span(&ps, 0, 3), TokenKind::Keyword);
        assert_eq!(fallback_kind_for_span(&ps, 12, 15), TokenKind::Type);
    }

    #[test]
    fn enhanced_rust_syntax_handles_lifetimes_chars_raw_strings_self_and_constants() {
        let toks = tokenize_line_opts("fn foo<'a>(x: &'static Self) -> char { let _c = '\\n'; let _s = r#\"hi\"#; MAX_VAL }", true);
        assert!(toks.iter().any(|t| t.text == "'a" && t.kind == TokenKind::Keyword));
        assert!(toks.iter().any(|t| t.text == "'static" && t.kind == TokenKind::Keyword));
        assert!(toks.iter().any(|t| t.text == "Self" && t.kind == TokenKind::Type));
        assert!(toks.iter().any(|t| t.text == "'\\n'" && t.kind == TokenKind::String));
        assert!(toks.iter().any(|t| t.text == "r#\"hi\"#" && t.kind == TokenKind::String));
        assert!(toks.iter().any(|t| t.text == "MAX_VAL" && t.kind == TokenKind::Number));
        // When built-in `Rust Syntax` extension is disabled, keywords fall back to plain text.
        let minimal = tokenize_line_opts("let x: i32 = 1;", false);
        assert!(minimal.iter().all(|t| matches!(t.kind, TokenKind::Plain | TokenKind::Brace)));
    }
}
