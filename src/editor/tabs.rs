//! Multi-tab open buffer management (`BufferManager`).

use std::path::{Path, PathBuf};

use super::buffer::BufferState;

#[derive(Default)]
pub struct BufferManager {
    pub tabs: Vec<BufferState>,
    pub active: Option<usize>,
}

impl BufferManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active_buf(&self) -> Option<&BufferState> {
        self.active.and_then(|i| self.tabs.get(i))
    }

    pub fn active_buf_mut(&mut self) -> Option<&mut BufferState> {
        self.active.and_then(|i| self.tabs.get_mut(i))
    }

    pub fn open_or_focus(&mut self, buf: BufferState) -> usize {
        if let Some(p) = &buf.path
            && let Some(idx) = self.tabs.iter().position(|t| t.path.as_ref() == Some(p))
        {
            self.active = Some(idx);
            return idx;
        }
        self.tabs.push(buf);
        let idx = self.tabs.len() - 1;
        self.active = Some(idx);
        idx
    }

    pub fn index_of(&self, path: &Path) -> Option<usize> {
        self.tabs.iter().position(|t| t.path.as_deref() == Some(path))
    }

    pub fn close_at(&mut self, idx: usize) -> Option<PathBuf> {
        if idx >= self.tabs.len() {
            return None;
        }
        let closed = self.tabs.remove(idx);
        self.active = if self.tabs.is_empty() {
            None
        } else {
            Some(match self.active {
                Some(a) if a > idx => a - 1,
                Some(a) if a >= self.tabs.len() => self.tabs.len() - 1,
                Some(a) => a,
                None => 0,
            })
        };
        closed.path
    }

    pub fn tab_summaries(&self) -> Vec<(usize, PathBuf, String, bool, bool)> {
        self.tabs
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let p = b.path.clone()?;
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                Some((i, p, name, b.dirty, self.active == Some(i)))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_deduplicates_switches_and_closes_tabs() {
        let mut mgr = BufferManager::new();
        let a = BufferState { path: Some(PathBuf::from("/tmp/a.rs")), ..BufferState::default() };
        let b = BufferState { path: Some(PathBuf::from("/tmp/b.rs")), ..BufferState::default() };
        assert_eq!(mgr.open_or_focus(a), 0);
        assert_eq!(mgr.open_or_focus(b), 1);
        assert_eq!(mgr.tabs.len(), 2);
        let a2 = BufferState { path: Some(PathBuf::from("/tmp/a.rs")), ..BufferState::default() };
        assert_eq!(mgr.open_or_focus(a2), 0);
        assert_eq!(mgr.tabs.len(), 2);
        assert_eq!(mgr.close_at(0), Some(PathBuf::from("/tmp/a.rs")));
        assert_eq!(mgr.active, Some(0));
        assert_eq!(mgr.active_buf().unwrap().path.as_deref(), Some(Path::new("/tmp/b.rs")));
    }
}
