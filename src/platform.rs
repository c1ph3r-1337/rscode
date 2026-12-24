//! Lightweight cross-platform OS helpers (zero extra crate dependencies).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Returns the user's home directory across Linux, macOS, and Windows.
pub fn home_dir() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"))
    }
}

/// Returns the OS-appropriate config base directory.
pub fn config_base_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home_dir().join("Library").join("Application Support")
    }
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join("AppData").join("Roaming"))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join(".config"))
    }
}

/// Returns the OS-appropriate cache base directory.
pub fn cache_base_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home_dir().join("Library").join("Caches")
    }
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join("AppData").join("Local"))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        std::env::var_os("XDG_CACHE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join(".cache"))
    }
}

/// Appends `.exe` on Windows and leaves binary stems unchanged on Unix.
pub fn exe_name(stem: &str) -> String {
    #[cfg(windows)]
    {
        if stem.to_ascii_lowercase().ends_with(".exe") {
            stem.to_owned()
        } else {
            format!("{stem}.exe")
        }
    }
    #[cfg(not(windows))]
    {
        stem.to_owned()
    }
}

/// Returns a writable temp binary path for standalone `rustc` runs.
pub fn temp_run_bin() -> PathBuf {
    std::env::temp_dir().join(exe_name(&format!("rscode-run-{}", std::process::id())))
}

/// Opens a validated external `https://` / `http://` URL with the system handler.
pub fn open_external_url(url: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(url).spawn();
    }
    #[cfg(windows)]
    {
        let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = Command::new("xdg-open").arg("--").arg(url).spawn();
    }
}

/// Attempts to move `path` to the OS Trash / Recycle Bin. Returns `true` on success.
pub fn trash_path(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        let escaped = path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("tell application \"Finder\" to delete POSIX file \"{escaped}\"");
        Command::new("osascript")
            .args(["-e", &script])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
    #[cfg(windows)]
    {
        let escaped = path.to_string_lossy().replace('\'', "''");
        let kind = if path.is_dir() { "Directory" } else { "File" };
        let ps = format!(
            "Add-Type -AssemblyName Microsoft.VisualBasic; \
             [Microsoft.VisualBasic.FileIO.FileSystem]::Delete{kind}('{escaped}', 'OnlyErrorDialogs', 'SendToRecycleBin')"
        );
        Command::new("powershell")
            .args(["-NoProfile", "-Command", &ps])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        Command::new("gio")
            .args(["trash", "--"])
            .arg(path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
}

/// Builds a shell command targeting the host OS and places it in its own process group on Unix.
pub fn shell_command(cmd: &str, cwd: &Path) -> Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let mut c = Command::new("bash");
        c.args(["--noprofile", "--norc", "-c", cmd])
            .current_dir(cwd)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }
    #[cfg(windows)]
    {
        let mut c = Command::new("cmd");
        c.args(["/C", cmd])
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }
}

/// Force-kills a spawned process tree (process group on Unix, `/T /F` on Windows).
pub fn kill_process_tree(pid: u32) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", &format!("-{pid}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_non_empty_dirs_and_temp_bin() {
        assert!(!home_dir().as_os_str().is_empty());
        assert!(!config_base_dir().as_os_str().is_empty());
        assert!(!cache_base_dir().as_os_str().is_empty());
        let tb = temp_run_bin();
        assert!(tb.to_string_lossy().contains("rscode-run-"));
    }

    #[test]
    fn exe_name_matches_platform() {
        let out = exe_name("rust-analyzer");
        #[cfg(windows)]
        assert_eq!(out, "rust-analyzer.exe");
        #[cfg(not(windows))]
        assert_eq!(out, "rust-analyzer");
    }
}
