use anyhow::{Context, Result, bail};
use ignore::WalkBuilder;
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplorerEntry {
    pub path: PathBuf,
    pub rel_path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub depth: usize,
    pub expanded: bool,
}

/// Tree + flat virtualized list model for the right-docked File Explorer.
pub struct ExplorerModel {
    root: PathBuf,
    expanded_dirs: HashSet<PathBuf>,
    visible_entries: Vec<ExplorerEntry>,
    all_files: Vec<PathBuf>,
}

impl ExplorerModel {
    pub fn new(root: PathBuf) -> Self {
        let mut model = Self {
            root,
            expanded_dirs: HashSet::new(),
            visible_entries: Vec::new(),
            all_files: Vec::new(),
        };
        model.refresh();
        model
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn root_name(&self) -> String {
        self.root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("WORKSPACE")
            .to_uppercase()
    }

    pub fn visible_entries(&self) -> &[ExplorerEntry] {
        &self.visible_entries
    }

    pub fn all_files(&self) -> &[PathBuf] {
        &self.all_files
    }

    pub fn is_expanded(&self, path: &Path) -> bool {
        self.expanded_dirs.contains(path)
    }

    pub fn toggle_dir(&mut self, path: &Path) {
        if self.expanded_dirs.contains(path) {
            self.expanded_dirs.remove(path);
        } else {
            self.expanded_dirs.insert(path.to_path_buf());
        }
        self.rebuild_visible();
    }

    pub fn collapse_all(&mut self) {
        self.expanded_dirs.clear();
        self.rebuild_visible();
    }

    pub fn refresh(&mut self) {
        self.index_all_files();
        self.rebuild_visible();
    }

    fn index_all_files(&mut self) {
        self.all_files.clear();
        let walker = WalkBuilder::new(&self.root)
            .hidden(false)
            .git_ignore(true)
            .filter_entry(|entry| {
                let name = entry.file_name().to_string_lossy();
                name != ".git" && name != "target" && name != "node_modules"
            })
            .build();
        for entry in walker.flatten() {
            if entry.file_type().is_some_and(|ft| ft.is_file()) {
                self.all_files.push(entry.into_path());
            }
        }
        self.all_files.sort();
    }

    fn rebuild_visible(&mut self) {
        self.visible_entries.clear();
        let root = self.root.clone();
        self.collect_dir(&root, 0);
    }

    fn collect_dir(&mut self, dir: &Path, depth: usize) {
        let Ok(read_dir) = fs::read_dir(dir) else {
            return;
        };
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for item in read_dir.flatten() {
            let path = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            if name == ".git" {
                continue;
            }
            let is_dir = item.file_type().is_ok_and(|ft| ft.is_dir());
            if is_dir {
                dirs.push((name, path));
            } else {
                files.push((name, path));
            }
        }
        dirs.sort_by_key(|a| a.0.to_lowercase());
        files.sort_by_key(|a| a.0.to_lowercase());

        for (name, path) in dirs {
            let expanded = self.expanded_dirs.contains(&path);
            let rel_path = path.strip_prefix(&self.root).unwrap_or(&path).to_path_buf();
            self.visible_entries.push(ExplorerEntry {
                path: path.clone(),
                rel_path,
                name,
                is_dir: true,
                depth,
                expanded,
            });
            if expanded {
                self.collect_dir(&path, depth + 1);
            }
        }

        for (name, path) in files {
            let rel_path = path.strip_prefix(&self.root).unwrap_or(&path).to_path_buf();
            self.visible_entries.push(ExplorerEntry {
                path,
                rel_path,
                name,
                is_dir: false,
                depth,
                expanded: false,
            });
        }
    }

    fn validate_child_path(&self, parent_dir: &Path, name: &str) -> Result<PathBuf> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            bail!("name cannot be empty");
        }
        if trimmed.contains('\0') {
            bail!("name contains null byte");
        }
        let rel = Path::new(trimmed);
        for comp in rel.components() {
            match comp {
                Component::Normal(_) => {}
                _ => bail!("invalid relative path component in '{trimmed}'"),
            }
        }
        let target = parent_dir.join(rel);
        let canon_root = fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        let canon_parent = fs::canonicalize(parent_dir).unwrap_or_else(|_| parent_dir.to_path_buf());
        if !canon_parent.starts_with(&canon_root) {
            bail!("target parent escapes workspace root");
        }
        Ok(target)
    }

    pub fn create_file(&mut self, parent_dir: &Path, name: &str) -> Result<PathBuf> {
        let target = self.validate_child_path(parent_dir, name)?;
        if target.exists() {
            bail!("file already exists: {}", target.display());
        }
        if let Some(p) = target.parent() {
            fs::create_dir_all(p)?;
        }
        fs::write(&target, b"")
            .with_context(|| format!("failed to create file {}", target.display()))?;
        self.expanded_dirs.insert(parent_dir.to_path_buf());
        self.refresh();
        Ok(target)
    }

    pub fn create_dir(&mut self, parent_dir: &Path, name: &str) -> Result<PathBuf> {
        let target = self.validate_child_path(parent_dir, name)?;
        if target.exists() {
            bail!("folder already exists: {}", target.display());
        }
        fs::create_dir_all(&target)
            .with_context(|| format!("failed to create folder {}", target.display()))?;
        self.expanded_dirs.insert(parent_dir.to_path_buf());
        self.expanded_dirs.insert(target.clone());
        self.refresh();
        Ok(target)
    }

    pub fn rename_entry(&mut self, path: &Path, new_name: &str) -> Result<PathBuf> {
        let parent = path.parent().context("entry has no parent")?;
        let target = self.validate_child_path(parent, new_name)?;
        fs::rename(path, &target)?;
        if self.expanded_dirs.remove(path) {
            self.expanded_dirs.insert(target.clone());
        }
        self.refresh();
        Ok(target)
    }

    pub fn delete_entry(&mut self, path: &Path) -> Result<()> {
        let canon_root = fs::canonicalize(&self.root)?;
        let canon_target = fs::canonicalize(path)?;
        if !canon_target.starts_with(&canon_root) || canon_target == canon_root {
            bail!("refusing to delete outside workspace root");
        }
        if canon_target.is_dir() {
            fs::remove_dir_all(&canon_target)?;
        } else {
            fs::remove_file(&canon_target)?;
        }
        self.expanded_dirs.remove(path);
        self.refresh();
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct FuzzyMatchItem {
    pub path: PathBuf,
    pub rel_path: String,
    pub score: u32,
    pub matched_indices: Vec<u32>,
}

/// Fast pure-Rust fuzzy matcher for Ctrl+P Quick Open.
pub struct FuzzyFileIndex {
    matcher: Matcher,
}

impl Default for FuzzyFileIndex {
    fn default() -> Self {
        Self::new()
    }
}

impl FuzzyFileIndex {
    pub fn new() -> Self {
        Self {
            matcher: Matcher::new(Config::DEFAULT.match_paths()),
        }
    }

    pub fn search(
        &mut self,
        root: &Path,
        files: &[PathBuf],
        query: &str,
        limit: usize,
    ) -> Vec<FuzzyMatchItem> {
        if query.trim().is_empty() {
            return files
                .iter()
                .take(limit)
                .map(|p| {
                    let rel = p.strip_prefix(root).unwrap_or(p).to_string_lossy().into_owned();
                    FuzzyMatchItem {
                        path: p.clone(),
                        rel_path: rel,
                        score: 0,
                        matched_indices: Vec::new(),
                    }
                })
                .collect();
        }

        let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
        let mut buf = Vec::new();
        let mut results = Vec::new();
        for path in files {
            let rel = path.strip_prefix(root).unwrap_or(path).to_string_lossy().into_owned();
            let haystack = Utf32Str::new(&rel, &mut buf);
            let mut indices = Vec::new();
            if let Some(score) = pattern.indices(haystack, &mut self.matcher, &mut indices) {
                results.push(FuzzyMatchItem {
                    path: path.clone(),
                    rel_path: rel,
                    score,
                    matched_indices: indices,
                });
            }
        }
        results.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.rel_path.cmp(&b.rel_path)));
        results.truncate(limit);
        results
    }
}
