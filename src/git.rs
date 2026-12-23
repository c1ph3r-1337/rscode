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

/// Parses unified `git diff -U0` output into 0-indexed line states for the editor overview ruler.
pub fn parse_diff_hunks(diff: &str) -> HashMap<usize, GitState> {
    let mut map = HashMap::new();
    for line in diff.lines() {
        if !line.starts_with("@@ ") {
            continue;
        }
        let Some(rest) = line.strip_prefix("@@ -") else { continue };
        let Some((old_part, after_old)) = rest.split_once(" +") else { continue };
        let Some((new_part, _)) = after_old.split_once(" @@") else { continue };
        let parse_range = |s: &str| -> Option<(usize, usize)> {
            if let Some((start, count)) = s.split_once(',') {
                Some((start.parse().ok()?, count.parse().ok()?))
            } else {
                Some((s.parse().ok()?, 1))
            }
        };
        let Some((_, old_count)) = parse_range(old_part) else { continue };
        let Some((new_start, new_count)) = parse_range(new_part) else { continue };
        if new_count == 0 {
            if old_count > 0 {
                map.entry(new_start.saturating_sub(1)).or_insert(GitState::Deleted);
            }
            continue;
        }
        let state = if old_count == 0 { GitState::Added } else { GitState::Modified };
        let start_idx = new_start.saturating_sub(1);
        for l in start_idx..start_idx + new_count {
            map.insert(l, state);
        }
    }
    map
}

/// Returns 0-indexed per-line git diff status (`Added`/`Modified`/`Deleted`) for `file`.
pub fn file_diff_lines(file: &Path) -> HashMap<usize, GitState> {
    let Some(parent) = file.parent() else { return HashMap::new() };
    let Ok(out) = Command::new("git")
        .arg("-C")
        .arg(parent)
        .args(["diff", "-U0", "--no-color", "--", file.to_string_lossy().as_ref()])
        .output()
    else {
        return HashMap::new();
    };
    if !out.status.success() {
        return HashMap::new();
    }
    parse_diff_hunks(&String::from_utf8_lossy(&out.stdout))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_added_modified_and_deleted_diff_hunks() {
        let diff = "\
@@ -5,0 +6,2 @@ fn main() {
+let a = 1;
+let b = 2;
@@ -10 +12 @@ fn main() {
-old();
+new();
@@ -15,2 +16,0 @@ fn main() {
-gone1();
-gone2();
";
        let m = parse_diff_hunks(diff);
        assert_eq!(m.get(&5), Some(&GitState::Added));
        assert_eq!(m.get(&6), Some(&GitState::Added));
        assert_eq!(m.get(&11), Some(&GitState::Modified));
        assert_eq!(m.get(&15), Some(&GitState::Deleted));
    }
}
