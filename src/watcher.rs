//! Workspace file watcher backed by `notify`.
//!
//! Emits separated, deduplicated batches so:
//! - LSPs only receive Rust/TOML file events (`lsp_changes`)
//! - Explorer refreshes on any file/folder create, remove, or rename (`tree_dirty`)
//! - Git status/diff refreshes on workspace edits and `.git/index` / `.git/HEAD` writes (`git_dirty`)
//! - Active unmodified open files can reload when changed externally (`changed_files`)

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// LSP `FileChangeType` constants.
pub const CHANGE_CREATED: u8 = 1;
pub const CHANGE_CHANGED: u8 = 2;
pub const CHANGE_DELETED: u8 = 3;

#[derive(Default, Debug)]
pub struct WatchBatch {
    pub lsp_changes: Vec<(PathBuf, u8)>,
    pub changed_files: Vec<PathBuf>,
    pub tree_dirty: bool,
    pub git_dirty: bool,
    pub git_repos_dirty: bool,
    pub cargo_cache_dirty: bool,
}

impl WatchBatch {
    pub fn is_empty(&self) -> bool {
        self.lsp_changes.is_empty()
            && self.changed_files.is_empty()
            && !self.tree_dirty
            && !self.git_dirty
            && !self.git_repos_dirty
            && !self.cargo_cache_dirty
    }
}

#[derive(Debug, PartialEq, Eq)]
enum WatchEvent {
    Fs { path: PathBuf, change_type: u8, is_lsp: bool, is_git_meta: bool, is_git_dir: bool },
}

pub struct WorkspaceWatcher {
    _watcher: RecommendedWatcher,
    rx: Receiver<WatchEvent>,
}

impl WorkspaceWatcher {
    pub fn start(root: &Path) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
            let Ok(ev) = res else {
                return;
            };
            let change_type = match ev.kind {
                EventKind::Create(_) => CHANGE_CREATED,
                EventKind::Modify(_) => CHANGE_CHANGED,
                EventKind::Remove(_) => CHANGE_DELETED,
                _ => return,
            };
            for path in ev.paths {
                if let Some(classified) = classify_path(&path, change_type) {
                    let _ = tx.send(classified);
                }
            }
        })
        .map_err(|e| format!("watcher init failed: {e}"))?;

        watcher
            .watch(root, RecursiveMode::Recursive)
            .map_err(|e| format!("watcher watch failed: {e}"))?;

        Ok(Self { _watcher: watcher, rx })
    }

    pub fn poll_batch(&self) -> WatchBatch {
        let mut batch = WatchBatch::default();
        let mut lsp_seen: HashSet<(PathBuf, u8)> = HashSet::new();
        let mut changed_seen: HashSet<PathBuf> = HashSet::new();
        while let Ok(WatchEvent::Fs { path, change_type, is_lsp, is_git_meta, is_git_dir }) = self.rx.try_recv() {
            if is_git_dir {
                batch.git_repos_dirty = true;
                batch.git_dirty = true;
                continue;
            }
            if is_git_meta {
                batch.git_dirty = true;
                continue;
            }
            if change_type == CHANGE_CREATED || change_type == CHANGE_DELETED {
                batch.tree_dirty = true;
                if path.file_name().is_some_and(|n| n == "Cargo.toml") {
                    batch.cargo_cache_dirty = true;
                }
            }
            batch.git_dirty = true;
            if is_lsp && lsp_seen.insert((path.clone(), change_type)) {
                batch.lsp_changes.push((path.clone(), change_type));
            }
            if (change_type == CHANGE_CHANGED || change_type == CHANGE_CREATED) && changed_seen.insert(path.clone()) {
                batch.changed_files.push(path);
            }
        }
        batch
    }
}

fn classify_path(path: &Path, change_type: u8) -> Option<WatchEvent> {
    let mut in_git = false;
    for comp in path.components() {
        let Some(name) = comp.as_os_str().to_str() else { continue };
        if name == "target" || name == "node_modules" {
            return None;
        }
        if name == ".git" {
            in_git = true;
        }
    }
    if in_git {
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if fname == ".git" && (change_type == CHANGE_CREATED || change_type == CHANGE_DELETED) {
            return Some(WatchEvent::Fs {
                path: path.to_path_buf(),
                change_type,
                is_lsp: false,
                is_git_meta: true,
                is_git_dir: true,
            });
        }
        // Only refresh git status on real index/HEAD updates, never object/log churn.
        if matches!(fname, "index" | "HEAD" | "MERGE_HEAD" | "COMMIT_EDITMSG") {
            return Some(WatchEvent::Fs {
                path: path.to_path_buf(),
                change_type,
                is_lsp: false,
                is_git_meta: true,
                is_git_dir: false,
            });
        }
        return None;
    }
    Some(WatchEvent::Fs {
        is_lsp: is_watched_path(path),
        path: path.to_path_buf(),
        change_type,
        is_git_meta: false,
        is_git_dir: false,
    })
}

pub fn is_watched_path(path: &Path) -> bool {
    if path.components().any(|c| matches!(c.as_os_str().to_str(), Some("target" | ".git" | "node_modules"))) {
        return false;
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str())
        && matches!(name, "Cargo.toml" | "Cargo.lock" | "taplo.toml" | ".taplo.toml")
    {
        return true;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("rs") || e.eq_ignore_ascii_case("toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watches_rust_and_toml_and_skips_target() {
        assert!(is_watched_path(Path::new("/proj/src/main.rs")));
        assert!(is_watched_path(Path::new("/proj/Cargo.toml")));
        assert!(is_watched_path(Path::new("/proj/Cargo.lock")));
        assert!(is_watched_path(Path::new("/proj/taplo.toml")));
        assert!(!is_watched_path(Path::new("/proj/target/debug/main.rs")));
        assert!(!is_watched_path(Path::new("/proj/.git/config")));
    }

    #[test]
    fn classifies_terminal_files_folders_and_git_meta() {
        let new_txt = classify_path(Path::new("/proj/notes.txt"), CHANGE_CREATED).unwrap();
        assert!(matches!(new_txt, WatchEvent::Fs { is_lsp: false, is_git_meta: false, .. }));

        let git_idx = classify_path(Path::new("/proj/.git/index"), CHANGE_CHANGED).unwrap();
        assert!(matches!(git_idx, WatchEvent::Fs { is_git_meta: true, is_lsp: false, .. }));

        let git_new = classify_path(Path::new("/proj/sub/.git"), CHANGE_CREATED).unwrap();
        assert!(matches!(git_new, WatchEvent::Fs { is_git_dir: true, .. }));

        assert!(classify_path(Path::new("/proj/.git/objects/ab/cd"), CHANGE_CREATED).is_none());
        assert!(classify_path(Path::new("/proj/target/debug/app"), CHANGE_CREATED).is_none());
        assert!(classify_path(Path::new("/proj/node_modules/x/y.js"), CHANGE_CREATED).is_none());
    }
}
