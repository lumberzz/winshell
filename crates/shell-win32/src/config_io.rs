//! `config.ron` loading with strict schema-version handling and never overwriting bad files.

use shell_state::{CONFIG_SCHEMA_VERSION, DiagnosticEvent, ErrorCode, ShellConfig};
use std::path::{Path, PathBuf};

/// Default config path: `%APPDATA%\WinShell\config.ron`.
pub fn default_config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|base| base.join("WinShell").join("config.ron"))
}

/// Outcome of loading the config file.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedConfig {
    /// Config to boot with (either parsed + validated, or `ShellConfig::default()`).
    pub config: ShellConfig,
    /// Diagnostics to publish (parse errors, version mismatch, clamped fields).
    pub diagnostics: Vec<DiagnosticEvent>,
    /// Whether the on-disk config was used (false when missing/corrupt/wrong version).
    pub used_file: bool,
}

/// Loads `config.ron`.
///
/// - Missing file: returns `ShellConfig::default()` with no diagnostics.
/// - Unreadable / invalid RON: emits `E_CONFIG_PARSE` (warn), returns defaults, leaves file intact.
/// - `schema_version != 1`: emits `E_CONFIG_VERSION` (warn), returns defaults, leaves file intact.
/// - Valid file: runs [`ShellConfig::validate`] (clamps capacity, normalizes hotkey) and returns it.
pub fn load_config(path: &Path) -> (ShellConfig, Vec<DiagnosticEvent>) {
    let loaded = load_config_detailed(path);
    (loaded.config, loaded.diagnostics)
}

/// Detailed variant of [`load_config`] exposing whether the file was used.
pub fn load_config_detailed(path: &Path) -> LoadedConfig {
    let target = path.display().to_string();
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return LoadedConfig {
                config: ShellConfig::default(),
                diagnostics: Vec::new(),
                used_file: false,
            };
        }
        Err(error) => {
            return LoadedConfig {
                config: ShellConfig::default(),
                diagnostics: vec![DiagnosticEvent::now(
                    ErrorCode::EConfigParse,
                    format!("Failed to read config: {error}; using defaults"),
                    target,
                )],
                used_file: false,
            };
        }
    };

    let parsed: ShellConfig = match ron::from_str(&text) {
        Ok(config) => config,
        Err(error) => {
            return LoadedConfig {
                config: ShellConfig::default(),
                diagnostics: vec![DiagnosticEvent::now(
                    ErrorCode::EConfigParse,
                    format!("Failed to parse config: {error}; using defaults"),
                    target,
                )],
                used_file: false,
            };
        }
    };

    if parsed.schema_version != CONFIG_SCHEMA_VERSION {
        return LoadedConfig {
            config: ShellConfig::default(),
            diagnostics: vec![DiagnosticEvent::now(
                ErrorCode::EConfigVersion,
                format!(
                    "Unsupported config schema_version {} (expected {}); using defaults",
                    parsed.schema_version, CONFIG_SCHEMA_VERSION
                ),
                target,
            )],
            used_file: false,
        };
    }

    let mut config = parsed;
    let diagnostics = config.validate();
    LoadedConfig {
        config,
        diagnostics,
        used_file: true,
    }
}

/// Serializes the default config (used by documentation tooling/tests; never auto-writes).
pub fn serialize_config(config: &ShellConfig, target: &Path) -> Result<(), std::io::Error> {
    let text = ron::ser::to_string_pretty(config, ron::ser::PrettyConfig::default())
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string()))?;
    std::fs::write(target, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_config_path(label: &str) -> PathBuf {
        let unique = COUNTER.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!(
            "winshell-config-{label}-{}-{unique}.ron",
            std::process::id()
        ))
    }

    #[test]
    fn missing_file_returns_default_without_diagnostics() {
        let path = temp_config_path("missing");
        let loaded = load_config_detailed(&path);
        assert_eq!(loaded.config, ShellConfig::default());
        assert!(loaded.diagnostics.is_empty());
        assert!(!loaded.used_file);
    }

    #[test]
    fn corrupt_file_emits_config_parse_and_is_left_untouched() {
        let path = temp_config_path("corrupt");
        let contents = "(schema_version: 1, bar_mode: NotAMode";
        std::fs::write(&path, contents).expect("write corrupt config");
        let loaded = load_config_detailed(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.config, ShellConfig::default());
        assert!(!loaded.used_file);
        assert_eq!(loaded.diagnostics.len(), 1);
        assert_eq!(loaded.diagnostics[0].code, ErrorCode::EConfigParse);
        assert_eq!(loaded.diagnostics[0].severity, shell_state::Severity::Warn);
        // load_config must not overwrite the file (checked before cleanup in a second run below).
    }

    #[test]
    fn corrupt_file_contents_survive_loading() {
        let path = temp_config_path("untouched");
        let contents = "this is definitely not valid ron";
        std::fs::write(&path, contents).expect("write corrupt config");
        let _ = load_config(&path);
        let after = std::fs::read_to_string(&path).expect("read config back");
        let _ = std::fs::remove_file(&path);
        assert_eq!(after, contents);
    }

    #[test]
    fn wrong_schema_version_emits_config_version_and_is_not_overwritten() {
        let path = temp_config_path("version");
        let contents = "(schema_version: 2, bar_mode: AppBar, bar_edge: Bottom, theme_path: \"t.ron\", hide_explorer_taskbar: true, launcher_hotkey: \"Ctrl+Space\", icon_cache_capacity: 512)";
        std::fs::write(&path, contents).expect("write wrong-version config");
        let loaded = load_config_detailed(&path);
        let after = std::fs::read_to_string(&path).expect("read config back");
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.config, ShellConfig::default());
        assert!(!loaded.used_file);
        assert_eq!(loaded.diagnostics.len(), 1);
        assert_eq!(loaded.diagnostics[0].code, ErrorCode::EConfigVersion);
        assert_eq!(after, contents);
    }

    #[test]
    fn valid_config_round_trips_and_validates() {
        let path = temp_config_path("valid");
        let mut original = ShellConfig {
            bar_mode: shell_state::BarMode::AppBar,
            bar_edge: shell_state::BarEdge::Bottom,
            theme_path: "themes/custom.ron".to_string(),
            hide_explorer_taskbar: true,
            launcher_hotkey: "Ctrl+Space".to_string(),
            icon_cache_capacity: 128,
            ..ShellConfig::default()
        };
        serialize_config(&original, &path).expect("write valid config");
        let loaded = load_config_detailed(&path);
        let _ = std::fs::remove_file(&path);
        assert!(loaded.used_file);
        assert!(loaded.diagnostics.is_empty());
        original.validate();
        assert_eq!(loaded.config, original);
    }

    #[test]
    fn out_of_range_values_are_clamped_with_diagnostics() {
        let path = temp_config_path("clamp");
        let config = ShellConfig {
            launcher_hotkey: "Win+X".to_string(),
            icon_cache_capacity: 5,
            ..ShellConfig::default()
        };
        serialize_config(&config, &path).expect("write config");
        let loaded = load_config_detailed(&path);
        let _ = std::fs::remove_file(&path);
        assert!(loaded.used_file);
        assert_eq!(loaded.config.icon_cache_capacity, 32);
        assert_eq!(loaded.config.launcher_hotkey, "Alt+Space");
        assert_eq!(loaded.diagnostics.len(), 2);
        assert!(
            loaded
                .diagnostics
                .iter()
                .all(|d| d.code == ErrorCode::EConfigParse)
        );
    }
}
