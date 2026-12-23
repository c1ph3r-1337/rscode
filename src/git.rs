use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitState {
    Modified,
    Untracked,
    Added,
    Deleted,
}

impl GitState {
    pub fn label(self) -> &'static str {
        match self {
            GitState::Modified => "M",
            GitState::Untracked => "U",
            GitState::Added => "A",
            GitState::Deleted => "D",
        }
    }
}

/// Scans `git status --porcelain` relative to `root` without blocking UI.
pub fn scan_status(root: &Path) -> HashMap<PathBuf, GitState> {
    let mut map = HashMap::new();
    let Ok(out) = Command::new("git").arg("-C").arg(root).args(["status", "--porcelain"]).output() else {
        return map;
    };
    if !out.status.success() {
        return map;
    }
    let repo_root = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .unwrap_or_else(|| root.to_path_buf());
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if line.len() < 4 {
            continue;
        }
        let code = &line[..2];
        let rel = line[3..].trim().trim_matches('"');
        let rel = rel.rsplit(" -> ").next().unwrap_or(rel);
        let state = if code == "??" {
            GitState::Untracked
        } else if code.contains('D') {
            GitState::Deleted
        } else if code.contains('A') {
            GitState::Added
        } else {
            GitState::Modified
        };
        let full = repo_root.join(rel);
        map.insert(full.clone(), state);
        // Propagate status dot up to ancestor directories inside `root`.
        let mut dir = full.parent();
        while let Some(d) = dir {
            if !d.starts_with(&repo_root) {
                break;
            }
            map.entry(d.to_path_buf()).or_insert(state);
            if d == repo_root {
                break;
            }
            dir = d.parent();
        }
    }
    map
}

/// Returns recent git commits affecting `file` for the Timeline section.
pub fn file_timeline(file: &Path) -> Vec<(String, String)> {
    let Some(parent) = file.parent() else { return Vec::new() };
    let Ok(out) = Command::new("git")
        .arg("-C")
        .arg(parent)
        .args(["log", "-n", "6", "--pretty=format:%s\t%cr", "--", file.to_string_lossy().as_ref()])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let (msg, when) = line.split_once('\t')?;
            Some((msg.to_owned(), when.to_owned()))
        })
        .collect()
}
