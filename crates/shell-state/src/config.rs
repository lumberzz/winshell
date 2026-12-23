//! Persistent `config.ron` schema and defaults.

use crate::error::{DiagnosticEvent, ErrorCode};
use crate::snapshot::{BarEdge, BarMode};
use serde::{Deserialize, Serialize};

/// Supported `config.ron` schema version.
pub const CONFIG_SCHEMA_VERSION: u32 = 1;
/// Default theme path relative to the working directory.
pub const DEFAULT_THEME_PATH: &str = "themes/default.ron";
/// Default launcher hotkey.
pub const DEFAULT_LAUNCHER_HOTKEY: &str = "Alt+Space";
/// Hotkeys accepted in `v0.1.0`.
pub const SUPPORTED_HOTKEYS: [&str; 2] = ["Alt+Space", "Ctrl+Space"];
/// Lower clamp bound for `icon_cache_capacity`.
pub const MIN_ICON_CACHE_CAPACITY: usize = 32;
/// Upper clamp bound for `icon_cache_capacity`.
pub const MAX_ICON_CACHE_CAPACITY: usize = 1024;
/// Default icon cache capacity.
pub const DEFAULT_ICON_CACHE_CAPACITY: usize = 256;

/// Contents of `%APPDATA%\WinShell\config.ron`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellConfig {
    pub schema_version: u32,
    pub bar_mode: BarMode,
    pub bar_edge: BarEdge,
    pub theme_path: String,
    pub hide_explorer_taskbar: bool,
    pub launcher_hotkey: String,
    pub icon_cache_capacity: usize,
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            bar_mode: BarMode::Overlay,
            bar_edge: BarEdge::Top,
            theme_path: DEFAULT_THEME_PATH.to_string(),
            hide_explorer_taskbar: false,
            launcher_hotkey: DEFAULT_LAUNCHER_HOTKEY.to_string(),
            icon_cache_capacity: DEFAULT_ICON_CACHE_CAPACITY,
        }
    }
}

impl ShellConfig {
    /// Returns `true` when `hotkey` is one of the supported `v0.1.0` hotkeys.
    pub fn is_supported_hotkey(hotkey: &str) -> bool {
        SUPPORTED_HOTKEYS.contains(&hotkey)
    }

    /// Normalizes the config in place and returns diagnostics for every adjusted field.
    ///
    /// - Unsupported `launcher_hotkey` values fall back to `"Alt+Space"`.
    /// - `icon_cache_capacity` is clamped to `32..=1024`.
    pub fn validate(&mut self) -> Vec<DiagnosticEvent> {
        let mut diagnostics = Vec::new();

        if !Self::is_supported_hotkey(&self.launcher_hotkey) {
            diagnostics.push(DiagnosticEvent::now(
                ErrorCode::EConfigParse,
                format!(
                    "Unsupported launcher_hotkey '{}'; falling back to '{}'",
                    self.launcher_hotkey, DEFAULT_LAUNCHER_HOTKEY
                ),
                "launcher_hotkey",
            ));
            self.launcher_hotkey = DEFAULT_LAUNCHER_HOTKEY.to_string();
        }

        let clamped = self
            .icon_cache_capacity
            .clamp(MIN_ICON_CACHE_CAPACITY, MAX_ICON_CACHE_CAPACITY);
        if clamped != self.icon_cache_capacity {
            diagnostics.push(DiagnosticEvent::now(
                ErrorCode::EConfigParse,
                format!(
                    "icon_cache_capacity {} clamped to {} (allowed {}..={})",
                    self.icon_cache_capacity,
                    clamped,
                    MIN_ICON_CACHE_CAPACITY,
                    MAX_ICON_CACHE_CAPACITY
                ),
                "icon_cache_capacity",
            ));
            self.icon_cache_capacity = clamped;
        }

        diagnostics
    }
}
