use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub theme: String,
    pub font_family: String,
    pub font_size: f32,
    pub zoom_level: f32,
    pub sidebar_width: f32,
    pub bottom_height: f32,
    pub sidebar_right: bool,
    pub sidebar_visible: bool,
    pub status_bar_visible: bool,
    pub multi_tab: bool,
    pub sticky_scroll: bool,
    pub closing_brace_hints: bool,
    pub inlay_hints: bool,
    pub code_lens: bool,
    pub auto_save: bool,
    pub auto_save_delay_ms: u64,
    pub run_in_terminal: bool,
    pub terminal: Option<String>,
    pub recent_folders: Vec<PathBuf>,
    pub recent_files: Vec<PathBuf>,
    pub recent_commands: Vec<String>,
    pub disabled_extensions: Vec<String>,
    pub color_overrides: std::collections::HashMap<String, String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: "Default".into(),
            font_family: "SF Pro Rounded".into(),
            font_size: 14.0,
            zoom_level: 0.0,
            sidebar_width: 268.0,
            bottom_height: 260.0,
            sidebar_right: true,
            sidebar_visible: true,
            status_bar_visible: true,
            multi_tab: true,
            sticky_scroll: true,
            closing_brace_hints: true,
            inlay_hints: true,
            code_lens: true,
            auto_save: true,
            auto_save_delay_ms: 800,
            run_in_terminal: true,
            terminal: None,
            recent_folders: Vec::new(),
            recent_files: Vec::new(),
            recent_commands: Vec::new(),
            disabled_extensions: Vec::new(),
            color_overrides: std::collections::HashMap::new(),
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        crate::platform::config_base_dir()
            .join("rscode-custom")
            .join("config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let mut cfg: Self = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        cfg.import_vscode_colors_if_empty();
        cfg
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(tmp, path);
            }
        }
    }

    /// Reads local VS Code colorCustomizations / font if the user has no overrides yet.
    pub fn import_vscode_colors_if_empty(&mut self) {
        if !self.color_overrides.is_empty() {
            return;
        }
        let home = crate::platform::home_dir();
        let candidates = [
            crate::platform::config_base_dir().join("Code/User/settings.json"),
            home.join(".config/Code/User/settings.json"),
            home.join(".rscode/User/settings.json"),
        ];
        for path in candidates {
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) else { continue };
            if let Some(Value::Object(colors)) = map.get("workbench.colorCustomizations") {
                for (k, v) in colors {
                    if let Some(hex) = v.as_str() {
                        self.color_overrides.insert(k.clone(), hex.to_owned());
                    }
                }
            }
            if let Some(font) = map.get("editor.fontFamily").and_then(Value::as_str)
                && !font.trim().is_empty()
            {
                self.font_family = font.split(',').next().unwrap_or(font).trim().trim_matches(['\'', '"']).to_owned();
            }
            if let Some(size) = map.get("editor.fontSize").and_then(Value::as_f64) {
                self.font_size = size.clamp(8.0, 48.0) as f32;
            }
            if let Some(side) = map.get("workbench.sideBar.location").and_then(Value::as_str) {
                self.sidebar_right = side == "right";
            }
            if !self.color_overrides.is_empty() {
                break;
            }
        }
    }

    pub fn zoom_scale(&self) -> f32 {
        1.2_f32.powf(self.zoom_level).clamp(0.5, 3.0)
    }

    pub fn push_recent_folder(&mut self, path: &Path) {
        let p = path.to_path_buf();
        self.recent_folders.retain(|x| x != &p);
        self.recent_folders.insert(0, p);
        self.recent_folders.truncate(10);
    }

    pub fn push_recent_file(&mut self, path: &Path) {
        let p = path.to_path_buf();
        self.recent_files.retain(|x| x != &p);
        self.recent_files.insert(0, p);
        self.recent_files.truncate(12);
    }

    pub fn remove_recent_file(&mut self, path: &Path) {
        self.recent_files.retain(|x| x != path);
    }

    pub fn push_recent_command(&mut self, action: &str) {
        self.recent_commands.retain(|x| x != action);
        self.recent_commands.insert(0, action.to_owned());
        self.recent_commands.truncate(10);
    }

    pub fn remove_recent_command(&mut self, action: &str) {
        self.recent_commands.retain(|x| x != action);
    }

    pub fn is_extension_disabled(&self, id: &str) -> bool {
        self.disabled_extensions.iter().any(|x| x.eq_ignore_ascii_case(id))
    }

    pub fn toggle_extension_disabled(&mut self, id: &str) -> bool {
        if let Some(pos) = self.disabled_extensions.iter().position(|x| x.eq_ignore_ascii_case(id)) {
            self.disabled_extensions.remove(pos);
            false
        } else {
            self.disabled_extensions.push(id.to_owned());
            true
        }
    }
}

/// Discovers kitty or the user's default Linux terminal.
pub fn resolve_terminal(preferred: Option<&str>) -> String {
    if let Some(t) = preferred.filter(|s| !s.trim().is_empty())
        && command_exists(t)
    {
        return t.to_owned();
    }
    if let Ok(env_term) = std::env::var("TERMINAL")
        && !env_term.trim().is_empty()
        && command_exists(&env_term)
    {
        return env_term;
    }
    for candidate in ["kitty", "alacritty", "foot", "wezterm", "ghostty", "gnome-terminal", "konsole", "xterm"] {
        if command_exists(candidate) {
            return candidate.to_owned();
        }
    }
    "xterm".to_owned()
}

pub fn command_exists(name: &str) -> bool {
    let p = Path::new(name);
    if p.components().count() > 1 {
        return p.is_file();
    }
    let Some(path_var) = std::env::var_os("PATH") else { return false };
    let exe = crate::platform::exe_name(name);
    std::env::split_paths(&path_var).any(|dir| dir.join(name).is_file() || dir.join(&exe).is_file())
}

pub fn launch_terminal(preferred: Option<&str>, cwd: &Path, command: Option<&str>) -> anyhow::Result<String> {
    let term = resolve_terminal(preferred);
    let mut cmd = std::process::Command::new(&term);
    match term.as_str() {
        "kitty" => {
            cmd.arg("--directory").arg(cwd);
            if let Some(shell_cmd) = command {
                cmd.args(["bash", "-lc", &format!("{shell_cmd}; echo; read -n 1 -s -r -p 'Press any key to close...'")]);
            }
        }
        "alacritty" => {
            cmd.arg("--working-directory").arg(cwd);
            if let Some(shell_cmd) = command {
                cmd.args(["-e", "bash", "-lc", &format!("{shell_cmd}; echo; read -n 1 -s -r -p 'Press any key to close...'")]);
            }
        }
        "foot" => {
            cmd.arg("-D").arg(cwd);
            if let Some(shell_cmd) = command {
                cmd.args(["bash", "-lc", &format!("{shell_cmd}; echo; read -n 1 -s -r -p 'Press any key to close...'")]);
            }
        }
        _ => {
            cmd.current_dir(cwd);
            if let Some(shell_cmd) = command {
                cmd.args(["-e", "bash", "-lc", &format!("{shell_cmd}; echo; read -n 1 -s -r -p 'Press any key to close...'")]);
            }
        }
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    Ok(term)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_scale_is_monotonic_and_clamped() {
        let mut cfg = AppConfig::default();
        assert!((cfg.zoom_scale() - 1.0).abs() < 1e-4);
        cfg.zoom_level = 1.0;
        assert!(cfg.zoom_scale() > 1.15);
        cfg.zoom_level = -1.0;
        assert!(cfg.zoom_scale() < 0.85);
        cfg.zoom_level = 50.0;
        assert_eq!(cfg.zoom_scale(), 3.0);
        cfg.zoom_level = -50.0;
        assert_eq!(cfg.zoom_scale(), 0.5);
    }

    #[test]
    fn run_in_terminal_defaults_to_true_for_old_configs() {
        assert!(AppConfig::default().run_in_terminal);
        let legacy: AppConfig = serde_json::from_str("{}").unwrap();
        assert!(legacy.run_in_terminal);
        let custom: AppConfig = serde_json::from_str(r#"{"run_in_terminal": false}"#).unwrap();
        assert!(!custom.run_in_terminal);
    }
}
