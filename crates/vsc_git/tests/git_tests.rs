use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use vsc_git::{GitFileState, inspect_repo_status};

#[test]
fn gix_detects_untracked_and_modified_files() {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("vsc_git_test_{nanos}"));
    fs::create_dir_all(&dir).unwrap();

    Command::new("git").args(["init", "-q"]).current_dir(&dir).status().unwrap();
    Command::new("git").args(["config", "user.email", "test@example.com"]).current_dir(&dir).status().unwrap();
    Command::new("git").args(["config", "user.name", "Tester"]).current_dir(&dir).status().unwrap();

    let tracked = dir.join("tracked.rs");
    fs::write(&tracked, "fn a() {}\n").unwrap();
    Command::new("git").args(["add", "tracked.rs"]).current_dir(&dir).status().unwrap();
    Command::new("git").args(["commit", "-q", "-m", "init"]).current_dir(&dir).status().unwrap();

    fs::write(&tracked, "fn a() { let x = 1; }\n").unwrap();
    let untracked = dir.join("new_file.rs");
    fs::write(&untracked, "fn b() {}\n").unwrap();

    let status = inspect_repo_status(&dir);
    assert_eq!(status.files.get(&tracked), Some(&GitFileState::Modified));
    assert_eq!(status.files.get(&untracked), Some(&GitFileState::Untracked));

    fs::remove_dir_all(&dir).ok();
}
