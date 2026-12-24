use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn is_rustup_proxy(path: &Path) -> bool {
    std::fs::canonicalize(path)
        .ok()
        .and_then(|p| {
            p.file_name()
                .map(|n| n == "rustup" || n.eq_ignore_ascii_case("rustup.exe"))
        })
        .unwrap_or(false)
}

pub fn find_rust_analyzer() -> Option<PathBuf> {
    let ra_bin = crate::platform::exe_name("rust-analyzer");
    let mut proxy_fallback: Option<PathBuf> = None;
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(&ra_bin);
            if p.is_file() {
                if !is_rustup_proxy(&p) {
                    return Some(p);
                }
                if proxy_fallback.is_none() {
                    proxy_fallback = Some(p);
                }
            }
        }
    }
    let home = crate::platform::home_dir();
    let rustup_home = std::env::var_os("RUSTUP_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".rustup"));
    let toolchains = rustup_home.join("toolchains");
    if let Ok(entries) = std::fs::read_dir(toolchains) {
        let mut candidates: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("bin").join(&ra_bin))
            .filter(|p| p.is_file() && !is_rustup_proxy(p))
            .collect();
        // Prefer `stable-*` toolchain first, then newest name lexicographically.
        candidates.sort_by(|a, b| {
            let a_stable = a.to_string_lossy().contains("stable-");
            let b_stable = b.to_string_lossy().contains("stable-");
            a_stable.cmp(&b_stable).then_with(|| a.cmp(b))
        });
        if let Some(best) = candidates.pop() {
            return Some(best);
        }
    }
    // Check bundled VS Code rust-analyzer extension server binary as fallback.
    let ext_dir = home.join(".vscode/extensions");
    if let Ok(entries) = std::fs::read_dir(ext_dir) {
        let mut ext_bins: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if !name.starts_with("rust-lang.rust-analyzer-") {
                    return None;
                }
                let bin = e.path().join("server").join(&ra_bin);
                bin.is_file().then_some((name, bin))
            })
            .collect();
        ext_bins.sort_by(|a, b| a.0.cmp(&b.0));
        if let Some((_, best)) = ext_bins.pop() {
            return Some(best);
        }
    }
    proxy_fallback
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_rust_analyzer_prefers_real_binary_over_rustup_proxy() {
        if let Some(bin) = find_rust_analyzer() {
            assert!(bin.is_file());
            let canon = std::fs::canonicalize(&bin).unwrap_or(bin);
            // When any real toolchain/standalone/extension binary exists, never pick the rustup shim.
            let is_proxy = canon.file_name().is_some_and(|n| n == "rustup" || n.eq_ignore_ascii_case("rustup.exe"));
            let ra_bin = crate::platform::exe_name("rust-analyzer");
            let has_toolchain = std::fs::read_dir(crate::platform::home_dir().join(".rustup/toolchains"))
                .ok()
                .is_some_and(|rd| rd.flatten().any(|e| e.path().join("bin").join(&ra_bin).is_file()));
            if has_toolchain {
                assert!(!is_proxy, "expected real rust-analyzer binary, got proxy {}", canon.display());
            }
        }
    }
}
