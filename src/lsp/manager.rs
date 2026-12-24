#![allow(dead_code)]
//! Multi-server LSP coordinator routing files by language ID (`"rust"` -> `rust-analyzer`,
//! `"toml"` -> `taplo`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::client::LspClient;
use super::types::LspEvent;

#[derive(Default)]
pub struct LspManager {
    clients: HashMap<&'static str, LspClient>,
}

impl LspManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn client(&self, lang: &str) -> Option<&LspClient> {
        self.clients.get(lang)
    }

    pub fn client_for_path(&self, path: &Path) -> Option<&LspClient> {
        let lang = match path.extension().and_then(|e| e.to_str()) {
            Some("rs") => "rust",
            Some("toml") => "toml",
            _ => return None,
        };
        self.clients.get(lang)
    }

    pub fn insert(&mut self, lang: &'static str, client: LspClient) {
        if let Some(old) = self.clients.insert(lang, client) {
            old.shutdown();
        }
    }

    pub fn remove(&mut self, lang: &str) {
        if let Some(old) = self.clients.remove(lang) {
            old.shutdown();
        }
    }

    pub fn root_for(&self, lang: &str) -> Option<&PathBuf> {
        self.clients.get(lang).map(|c| &c.root)
    }

    pub fn drain_all(&self) -> Vec<(&'static str, LspEvent)> {
        let mut out = Vec::new();
        for (&lang, client) in &self.clients {
            for ev in client.poll_events() {
                out.push((lang, ev));
            }
        }
        out
    }

    pub fn shutdown_all(&mut self) {
        for (_, client) in self.clients.drain() {
            client.shutdown();
        }
    }
}
