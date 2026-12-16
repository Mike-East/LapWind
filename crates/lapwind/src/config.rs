//! The app's own preferences (not the fans or lighting, which the service keeps):
//! `%APPDATA%\Lapwind\app.toml`. A missing or damaged file means the defaults.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Cycles the fan modes, for example "Ctrl+Alt+F". Empty: no shortcut.
    pub hotkey: String,
    /// A short on-screen message when the shortcut changes the mode.
    pub popup: bool,
}

impl Default for AppConfig {
    fn default() -> AppConfig {
        AppConfig { hotkey: "Ctrl+Alt+F".into(), popup: true }
    }
}

fn path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").or_else(|| std::env::var_os("XDG_CONFIG_HOME"))?;
    Some(PathBuf::from(base).join("Lapwind").join("app.toml"))
}

impl AppConfig {
    pub fn load() -> AppConfig {
        path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let p = path().ok_or("no folder for app settings")?;
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&p, text).map_err(|e| format!("could not save {}: {e}", p.display()))
    }
}
