use serde_json::{Value, json};
use std::path::PathBuf;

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
