//! Taplo (`tamasfe.even-better-toml`) LSP backend discovery and TOML configuration.
//!
//! Prefers a native `taplo` binary on `PATH` (or `~/.cargo/bin/taplo`), and falls back
//! to running the locally installed `even-better-toml` extension's bundled `dist/server.js`
//! under `node --stdio` when available.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaploBackend {
    NativeBinary(PathBuf),
    NodeBundledServer { node: PathBuf, server_js: PathBuf },
}

impl TaploBackend {
    pub fn label(&self) -> &'static str {
        match self {
            Self::NativeBinary(_) => "taplo lsp stdio",
            Self::NodeBundledServer { .. } => "even-better-toml (node server.js)",
        }
    }

    pub fn command_and_args(&self) -> (PathBuf, Vec<String>) {
        match self {
            Self::NativeBinary(bin) => (bin.clone(), vec!["lsp".into(), "stdio".into()]),
            Self::NodeBundledServer { node, server_js } => (
                node.clone(),
                vec![server_js.to_string_lossy().into_owned(), "--stdio".into()],
            ),
        }
    }
}

pub fn find_taplo_backend() -> Option<TaploBackend> {
    if let Some(bin) = find_on_path("taplo").or_else(|| {
        std::env::var_os("HOME").map(PathBuf::from).map(|h| h.join(".cargo/bin/taplo")).filter(|p| p.is_file())
    }) {
        return Some(TaploBackend::NativeBinary(bin));
    }

    let node = find_on_path("node")?;
    let server_js = find_bundled_even_better_toml_server()?;
    Some(TaploBackend::NodeBundledServer { node, server_js })
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        let cand = dir.join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn find_bundled_even_better_toml_server() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let roots = [
        home.join(".vscode/extensions"),
        home.join(".vscode-oss/extensions"),
        home.join(".cursor/extensions"),
    ];
    let mut best: Option<(String, PathBuf)> = None;
    for root in &roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("tamasfe.even-better-toml-") {
                continue;
            }
            let server = entry.path().join("dist/server.js");
            if server.is_file() && best.as_ref().is_none_or(|(prev, _)| name > *prev) {
                best = Some((name, server));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Returns true when the given path is a TOML file (`*.toml`).
pub fn is_toml_path(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_and_args_formats_both_backends() {
        let native = TaploBackend::NativeBinary(PathBuf::from("/usr/bin/taplo"));
        let (cmd, args) = native.command_and_args();
        assert_eq!(cmd, PathBuf::from("/usr/bin/taplo"));
        assert_eq!(args, vec!["lsp", "stdio"]);

        let node = TaploBackend::NodeBundledServer {
            node: PathBuf::from("/usr/bin/node"),
            server_js: PathBuf::from("/ext/dist/server.js"),
        };
        let (ncmd, nargs) = node.command_and_args();
        assert_eq!(ncmd, PathBuf::from("/usr/bin/node"));
        assert_eq!(nargs, vec!["/ext/dist/server.js", "--stdio"]);
    }
}
