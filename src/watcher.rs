//! Workspace file watcher backed by `notify` to emit `workspace/didChangeWatchedFiles`
//! events for Rust and TOML manifests/sources (`Cargo.toml`, `Cargo.lock`, `*.rs`, `*.toml`).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// LSP `FileChangeType` constants.
pub const CHANGE_CREATED: u8 = 1;
pub const CHANGE_CHANGED: u8 = 2;
pub const CHANGE_DELETED: u8 = 3;

pub struct WorkspaceWatcher {
    _watcher: RecommendedWatcher,
    rx: Receiver<(PathBuf, u8)>,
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
                if is_watched_path(&path) {
                    let _ = tx.send((path, change_type));
                }
            }
        })
        .map_err(|e| format!("watcher init failed: {e}"))?;

        watcher
            .watch(root, RecursiveMode::Recursive)
            .map_err(|e| format!("watcher watch failed: {e}"))?;

        Ok(Self { _watcher: watcher, rx })
    }

    pub fn poll_changes(&self) -> Vec<(PathBuf, u8)> {
        let mut out = Vec::new();
        while let Ok(item) = self.rx.try_recv() {
            if !out.contains(&item) {
                out.push(item);
            }
        }
        out
    }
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
}
