use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitFileState {
    Modified,
    Added,
    Untracked,
    Deleted,
}

#[derive(Clone, Debug, Default)]
pub struct GitRepoStatus {
    pub branch: Option<String>,
    pub files: HashMap<PathBuf, GitFileState>,
}

/// Pure-Rust repository status lookup powered by gitoxide (`gix`).
pub fn inspect_repo_status(workspace_root: &Path) -> GitRepoStatus {
    let Ok(repo) = gix::discover(workspace_root) else {
        return GitRepoStatus::default();
    };
    let workdir = repo
        .workdir()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| workspace_root.to_path_buf());

    let branch = repo
        .head_name()
        .ok()
        .flatten()
        .map(|r| r.shorten().to_string());

    let mut files = HashMap::new();
    if let Ok(platform) = repo.status(gix::progress::Discard)
        && let Ok(iter) = platform.into_iter(Vec::<gix::bstr::BString>::new())
    {
        for item in iter.flatten() {
            match item {
                gix::status::Item::IndexWorktree(iw) => match iw {
                    gix::status::index_worktree::Item::Modification { rela_path, .. } => {
                        let p = workdir.join(rela_path.to_string());
                        files.insert(p, GitFileState::Modified);
                    }
                    gix::status::index_worktree::Item::DirectoryContents { entry, .. } => {
                        if entry.status == gix::dir::entry::Status::Untracked {
                            let p = workdir.join(entry.rela_path.to_string());
                            files.insert(p, GitFileState::Untracked);
                        }
                    }
                    gix::status::index_worktree::Item::Rewrite {
                        copy: false,
                        dirwalk_entry,
                        ..
                    } => {
                        let p = workdir.join(dirwalk_entry.rela_path.to_string());
                        files.insert(p, GitFileState::Added);
                    }
                    _ => {}
                },
                gix::status::Item::TreeIndex(change) => {
                    let p = workdir.join(change.location().to_string());
                    match change {
                        gix::diff::index::Change::Addition { .. } => {
                            files.entry(p).or_insert(GitFileState::Added);
                        }
                        gix::diff::index::Change::Deletion { .. } => {
                            files.entry(p).or_insert(GitFileState::Deleted);
                        }
                        gix::diff::index::Change::Modification { .. } => {
                            files.entry(p).or_insert(GitFileState::Modified);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    GitRepoStatus { branch, files }
}
