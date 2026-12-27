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
    fn priority(self) -> u8 {
        match self {
            Self::Untracked => 1,
            Self::Added => 2,
            Self::Deleted => 3,
            Self::Modified => 4,
        }
    }
}

fn insert_higher_priority(map: &mut HashMap<PathBuf, GitState>, path: PathBuf, state: GitState) {
    match map.get_mut(&path) {
        Some(existing) if state.priority() > existing.priority() => *existing = state,
        None => {
            map.insert(path, state);
        }
        _ => {}
    }
}

/// Discovers the enclosing git repo for `root`, or all nested git repos inside `root`
/// (up to `max_depth`, skipping `target` and `node_modules`).
pub fn discover_git_repos(root: &Path, max_depth: usize) -> Vec<PathBuf> {
    if let Ok(out) = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        && out.status.success()
    {
        let top = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        if top.is_dir() {
            return vec![top];
        }
    }
    let mut repos = Vec::new();
    collect_nested_repos(root, 0, max_depth, &mut repos);
    repos
}

fn collect_nested_repos(dir: &Path, depth: usize, max_depth: usize, out: &mut Vec<PathBuf>) {
    if depth > max_depth {
        return;
    }
    if dir.join(".git").exists() {
        out.push(dir.to_path_buf());
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let s = name.to_string_lossy();
        if matches!(s.as_ref(), "target" | "node_modules" | ".git") {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            collect_nested_repos(&path, depth + 1, max_depth, out);
        }
    }
}

/// Scans `git status --porcelain` across `repos` and propagates indicators up to `workspace_root`.
pub fn scan_status_repos(workspace_root: &Path, repos: &[PathBuf]) -> HashMap<PathBuf, GitState> {
    let mut map = HashMap::new();
    for repo in repos {
        let Ok(out) = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["status", "--porcelain"])
            .output()
        else {
            continue;
        };
        if !out.status.success() {
            continue;
        }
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
            let full = repo.join(rel);
            insert_higher_priority(&mut map, full.clone(), state);
            // Propagate status dot up to ancestor directories inside both `repo` and `workspace_root`.
            let mut dir = full.parent();
            while let Some(d) = dir {
                let within_repo = d.starts_with(repo);
                let within_ws = d.starts_with(workspace_root);
                if !within_repo && !within_ws {
                    break;
                }
                insert_higher_priority(&mut map, d.to_path_buf(), state);
                if d == repo && !within_ws {
                    break;
                }
                if d == workspace_root {
                    break;
                }
                dir = d.parent();
            }
        }
    }
    map
}

/// Convenience wrapper for single-shot status scans.
#[allow(dead_code)]
pub fn scan_status(root: &Path) -> HashMap<PathBuf, GitState> {
    let repos = discover_git_repos(root, 4);
    scan_status_repos(root, &repos)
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

    #[test]
    fn discovers_nested_git_repos_and_skips_target() {
        let root = std::env::temp_dir().join(format!("rscode_nested_git_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sub = root.join("chapter1/proj");
        std::fs::create_dir_all(sub.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("target/fake/.git")).unwrap();
        let repos = discover_git_repos(&root, 4);
        assert_eq!(repos, vec![sub]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn priority_prefers_modified_over_untracked() {
        let mut m = HashMap::new();
        let p = PathBuf::from("/ws/proj");
        insert_higher_priority(&mut m, p.clone(), GitState::Untracked);
        assert_eq!(m.get(&p), Some(&GitState::Untracked));
        insert_higher_priority(&mut m, p.clone(), GitState::Modified);
        assert_eq!(m.get(&p), Some(&GitState::Modified));
        insert_higher_priority(&mut m, p.clone(), GitState::Untracked);
        assert_eq!(m.get(&p), Some(&GitState::Modified));
    }
}
