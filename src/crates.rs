use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CargoDep {
    pub line: usize,
    pub name: String,
    pub version: String,
    /// Byte offsets within `line` covering the version text inside quotes.
    pub val_start: usize,
    pub val_end: usize,
}

/// Parses `[dependencies]`, `[dev-dependencies]`, `[build-dependencies]`, `[workspace.dependencies]`,
/// and `[target.*.dependencies]` entries from a `Cargo.toml` file.
pub fn parse_cargo_deps(text: &str) -> Vec<CargoDep> {
    let mut deps = Vec::new();
    let mut in_deps = false;
    for (line_idx, raw) in text.lines().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let hdr = trimmed[1..trimmed.len() - 1].trim();
            in_deps = matches!(
                hdr,
                "dependencies" | "dev-dependencies" | "build-dependencies" | "workspace.dependencies"
            ) || (hdr.starts_with("target.") && hdr.ends_with(".dependencies"));
            continue;
        }
        if !in_deps {
            continue;
        }
        let Some((lhs, rhs)) = raw.split_once('=') else { continue };
        let name = lhs.trim().trim_matches('"').trim_matches('\'');
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            continue;
        }
        let rhs_trim = rhs.trim();
        let rhs_offset = raw.len() - rhs.len() + (rhs.len() - rhs.trim_start().len());
        if rhs_trim.starts_with('"') || rhs_trim.starts_with('\'') {
            let q = rhs_trim.as_bytes()[0] as char;
            if let Some(end_rel) = rhs_trim[1..].find(q) {
                let ver = &rhs_trim[1..1 + end_rel];
                let val_start = rhs_offset + 1;
                let val_end = val_start + end_rel;
                if !ver.is_empty() {
                    deps.push(CargoDep { line: line_idx, name: name.to_owned(), version: ver.to_owned(), val_start, val_end });
                }
            }
        } else if rhs_trim.starts_with('{') {
            // Skip path / git / workspace-inherited dependencies.
            if rhs_trim.contains("path ")
                || rhs_trim.contains("path=")
                || rhs_trim.contains("git ")
                || rhs_trim.contains("git=")
                || rhs_trim.contains("workspace")
            {
                continue;
            }
            if let Some(vkey_rel) = find_inline_version_span(rhs_trim) {
                let (s_rel, e_rel) = vkey_rel;
                let ver = &rhs_trim[s_rel..e_rel];
                if !ver.is_empty() {
                    deps.push(CargoDep {
                        line: line_idx,
                        name: name.to_owned(),
                        version: ver.to_owned(),
                        val_start: rhs_offset + s_rel,
                        val_end: rhs_offset + e_rel,
                    });
                }
            }
        }
    }
    deps
}

fn find_inline_version_span(inline: &str) -> Option<(usize, usize)> {
    let idx = inline.find("version")?;
    let after = &inline[idx + "version".len()..];
    let after_ws = after.trim_start();
    let eq_rest = after_ws.strip_prefix('=')?;
    let val_ws = eq_rest.trim_start();
    let q = val_ws.as_bytes().first().copied()?;
    if q != b'"' && q != b'\'' {
        return None;
    }
    let qch = q as char;
    let end_rel = val_ws[1..].find(qch)?;
    let start_abs = inline.len() - val_ws.len() + 1;
    Some((start_abs, start_abs + end_rel))
}

fn parse_semver_parts(raw: &str) -> (Vec<u64>, bool) {
    let s = raw
        .trim()
        .trim_start_matches(['^', '~', '=', '>', '<', ' ']);
    let base = s.split(['-', '+']).next().unwrap_or(s);
    let is_pre = s.contains('-');
    let parts: Vec<u64> = base
        .split('.')
        .filter(|p| !p.is_empty())
        .filter_map(|p| p.parse::<u64>().ok())
        .collect();
    (parts, is_pre)
}

/// Returns `true` when `latest` is a newer stable release than the declared `current` requirement.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let (cur, _) = parse_semver_parts(current);
    let (lat, lat_pre) = parse_semver_parts(latest);
    if cur.is_empty() || lat.is_empty() || lat_pre {
        return false;
    }
    // If the user pinned a shorter prefix like `"1.0"` or `"0.8"`, only flag when a higher
    // component within that precision exists (e.g. `"0.8"` -> `"0.9.0"` is newer; `"1.0"` -> `"1.0.215"` is compatible).
    let cmp_len = cur.len().min(lat.len()).max(2);
    for i in 0..cmp_len {
        let c = cur.get(i).copied().unwrap_or(0);
        let l = lat.get(i).copied().unwrap_or(0);
        if l > c {
            return true;
        }
        if l < c {
            return false;
        }
    }
    false
}

/// Fetches the latest stable version string for a crate from crates.io via `curl`.
pub fn fetch_latest_crate_version(crate_name: &str) -> Option<String> {
    let url = format!("https://crates.io/api/v1/crates/{crate_name}");
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "6",
            "-H",
            "User-Agent: rscode-custom (https://github.com/c1ph3r-1337/rscode)",
            &url,
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let krate = json.get("crate")?;
    krate
        .get("max_stable_version")
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| krate.get("max_version").and_then(serde_json::Value::as_str))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_simple_and_inline_cargo_deps_and_skips_local() {
        let toml = r#"
[package]
name = "demo"
version = "0.1.0"

[dependencies]
rand = "0.8.5"
serde = { version = "1.0.200", features = ["derive"] }
local_mod = { path = "../local_mod" }
git_dep = { git = "https://example.com/repo.git" }
ws_dep = { workspace = true }

[dev-dependencies]
anyhow = "1.0"
"#;
        let deps = parse_cargo_deps(toml);
        assert_eq!(deps.len(), 3);
        assert_eq!(deps[0].name, "rand");
        assert_eq!(deps[0].version, "0.8.5");
        assert_eq!(deps[1].name, "serde");
        assert_eq!(deps[1].version, "1.0.200");
        assert_eq!(deps[2].name, "anyhow");
        assert_eq!(deps[2].version, "1.0");
        // Verify byte offsets match the exact version substring in each line.
        let lines: Vec<&str> = toml.lines().collect();
        for d in &deps {
            assert_eq!(&lines[d.line][d.val_start..d.val_end], d.version);
        }
    }

    #[test]
    fn compares_semver_versions_correctly() {
        assert!(is_newer_version("0.8.5", "0.9.0"));
        assert!(is_newer_version("0.8", "0.9.0"));
        assert!(is_newer_version("^1.0.10", "1.0.20"));
        assert!(!is_newer_version("1.0", "1.0.215"));
        assert!(!is_newer_version("0.9.0", "0.8.5"));
        assert!(!is_newer_version("1.0.0", "2.0.0-alpha.1"));
    }
}
