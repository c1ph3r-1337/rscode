use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarSide {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabMode {
    SingleCentered,
    Multi,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserSettings {
    pub theme: String,
    pub font_family: String,
    pub font_fallbacks: Vec<String>,
    pub font_size: f32,
    pub ui_font_size: f32,
    pub sidebar_side: SidebarSide,
    pub sidebar_visible: bool,
    pub activity_bar_visible: bool,
    pub status_bar_visible: bool,
    pub breadcrumbs: bool,
    pub minimap: bool,
    pub scrollbars: bool,
    pub indent_guides: bool,
    pub highlight_current_line: bool,
    pub smooth_caret: bool,
    pub window_blur: bool,
    pub tab_mode: TabMode,
    pub tab_size: usize,
    pub auto_save_ms: Option<u64>,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            theme: "Ocean Teal".to_string(),
            font_family: "SF Pro Rounded".to_string(),
            font_fallbacks: vec!["Maple Mono".to_string(), "monospace".to_string()],
            font_size: 14.0,
            ui_font_size: 16.0,
            sidebar_side: SidebarSide::Right,
            sidebar_visible: true,
            activity_bar_visible: false,
            status_bar_visible: false,
            breadcrumbs: false,
            minimap: false,
            scrollbars: false,
            indent_guides: false,
            highlight_current_line: false,
            smooth_caret: true,
            window_blur: true,
            tab_mode: TabMode::SingleCentered,
            tab_size: 4,
            auto_save_ms: None,
        }
    }
}

impl UserSettings {
    pub fn default_config_path() -> PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("vscode-rust").join("settings.json")
    }

    pub fn load_or_default(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        fs::write(path, json)?;
        Ok(())
    }

    pub fn zoom_in(&mut self) {
        self.font_size = (self.font_size + 1.0).min(36.0);
    }

    pub fn zoom_out(&mut self) {
        self.font_size = (self.font_size - 1.0).max(8.0);
    }
}
