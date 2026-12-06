use std::path::Path;
use std::thread;
use std::time::Duration;
use vsc_terminal::{TerminalSession, build_run_command};

#[test]
fn pty_session_runs_command_and_snapshots_output() {
    let cwd = std::env::temp_dir();
    let session = TerminalSession::spawn(&cwd, Some("/bin/sh"), 80, 24).unwrap();
    session.run_command("echo VSC_RUST_PTY_OK").unwrap();

    let mut found = false;
    for _ in 0..30 {
        thread::sleep(Duration::from_millis(30));
        let snap = session.snapshot(0xdde2e3ff, 0x12191bff);
        if snap.lines.iter().any(|l| l.contains("VSC_RUST_PTY_OK")) {
            found = true;
            break;
        }
    }
    assert!(found, "expected terminal snapshot to contain VSC_RUST_PTY_OK");
}

#[test]
fn build_run_command_detects_python_and_standalone_rust() {
    let tmp = std::env::temp_dir();
    let py = build_run_command(Path::new("/tmp/script.py"), &tmp).unwrap();
    assert!(py.starts_with("python3 "));
    let rs = build_run_command(Path::new("/tmp/standalone_test.rs"), &tmp).unwrap();
    assert!(rs.contains("rustc "));
}
