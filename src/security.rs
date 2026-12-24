use std::path::Path;

/// Strict crate name validator (`SEC-002`): 1..=64 ASCII alphanumeric, `_`, or `-`; no leading `-`.
pub fn is_valid_crate_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Strict VS Code extension identifier validator (`SEC-002`, `SEC-004`):
/// `publisher.extension` using safe characters only, no leading `-`, no path traversal.
pub fn is_valid_extension_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 128 || id.starts_with('-') || id.contains("..") {
        return false;
    }
    let Some((pub_name, ext_name)) = id.split_once('.') else {
        return false;
    };
    if pub_name.is_empty() || ext_name.is_empty() || ext_name.contains('.') {
        return false;
    }
    let ok = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    ok(pub_name) && ok(ext_name)
}

/// Strict external URL validator (`SEC-001`): allows ONLY `https://` or `http://`,
/// rejecting `file://`, `javascript:`, flags starting with `-`, whitespace, and control chars.
pub fn is_safe_external_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') || trimmed.len() > 2048 {
        return false;
    }
    if trimmed.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    else {
        return false;
    };
    !rest.is_empty() && !rest.starts_with('/')
}

/// Guards recursive/permanent deletes (`SEC-005`) against deleting `/`, `$HOME`,
/// or the active workspace root directory.
pub fn is_safe_delete_path(path: &Path, workspace: Option<&Path>) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("Refusing to delete empty path".into());
    }
    let norm = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let target = norm(path);
    if target.parent().is_none() {
        return Err("Refusing to delete filesystem root".into());
    }
    if let Some(home_os) = std::env::var_os("HOME")
        && !home_os.is_empty()
    {
        let home = norm(Path::new(&home_os));
        if target == home {
            return Err("Refusing to delete home directory".into());
        }
    }
    if let Some(ws) = workspace
        && target == norm(ws)
    {
        return Err("Refusing to delete active workspace root".into());
    }
    Ok(())
}

/// Returns true if `path` is a symlink (so deletion must unlink it instead of recursing).
pub fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_crate_names_strictly() {
        assert!(is_valid_crate_name("serde"));
        assert!(is_valid_crate_name("tokio-util"));
        assert!(is_valid_crate_name("proc_macro2"));
        assert!(!is_valid_crate_name(""));
        assert!(!is_valid_crate_name("-output"));
        assert!(!is_valid_crate_name("serde/../../etc"));
        assert!(!is_valid_crate_name("serde?foo=bar"));
        assert!(!is_valid_crate_name(&"a".repeat(65)));
    }

    #[test]
    fn validates_extension_ids_strictly() {
        assert!(is_valid_extension_id("rust-lang.rust-analyzer"));
        assert!(is_valid_extension_id("tamasfe.even-better-toml"));
        assert!(!is_valid_extension_id("--uninstall-extension"));
        assert!(!is_valid_extension_id("nopublisher"));
        assert!(!is_valid_extension_id("a..b"));
        assert!(!is_valid_extension_id("pub.ext/evil"));
    }

    #[test]
    fn validates_external_urls_strictly() {
        assert!(is_safe_external_url("https://github.com/c1ph3r-1337/rscode"));
        assert!(is_safe_external_url("http://localhost:8080/docs"));
        assert!(!is_safe_external_url("file:///etc/passwd"));
        assert!(!is_safe_external_url("javascript:alert(1)"));
        assert!(!is_safe_external_url("-flag"));
        assert!(!is_safe_external_url("https://evil.com/\nfoo"));
        assert!(!is_safe_external_url("https://"));
    }

    #[test]
    fn guards_dangerous_delete_paths() {
        assert!(is_safe_delete_path(Path::new("/"), None).is_err());
        let ws = Path::new("/tmp/rscode-sec-test-ws");
        assert!(is_safe_delete_path(ws, Some(ws)).is_err());
        assert!(is_safe_delete_path(&ws.join("src/main.rs"), Some(ws)).is_ok());
        if let Some(home) = std::env::var_os("HOME") {
            assert!(is_safe_delete_path(Path::new(&home), None).is_err());
        }
    }
}
