//! Command-line interface (`clap`) matching `schema.md` Section 5.2.

use clap::Parser;
use shell_state::{BarEdge, BarMode, DiagnosticEvent, ShellConfig};
use shell_win32::config_io::{default_config_path, load_config};
use std::ffi::OsString;
use std::path::PathBuf;

/// WinShell — native GPU-accelerated Windows shell bar and launcher.
#[derive(Debug, Clone, Parser)]
#[command(
    name = "winshell",
    version,
    about = "Native GPU-accelerated Windows shell"
)]
pub struct Cli {
    /// Bar mode: overlay or appbar
    #[arg(long, value_name = "OVERLAY|APPBAR", value_parser = parse_bar_mode, default_value = None)]
    pub mode: Option<BarMode>,

    /// Bar edge: top or bottom
    #[arg(long, value_name = "TOP|BOTTOM", value_parser = parse_bar_edge, default_value = None)]
    pub edge: Option<BarEdge>,

    /// Path to a .ron theme file
    #[arg(long, value_name = "PATH")]
    pub theme: Option<PathBuf>,

    /// Path to a .ron config file (defaults to %APPDATA%\WinShell\config.ron)
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Hide Explorer's taskbar while running (restored on exit)
    #[arg(long)]
    pub hide_explorer_taskbar: bool,

    /// Validate a theme file, print a report, and exit (0 valid / 2 invalid)
    #[arg(long, value_name = "PATH")]
    pub validate_theme: Option<PathBuf>,

    /// Emit JSON for --validate-theme
    #[arg(long)]
    pub json: bool,

    /// Start the backend, print one live snapshot as JSON, and exit (0 / 1)
    #[arg(long)]
    pub dump_snapshot: bool,

    /// Run as a parent watchdog supervising a --child worker process
    #[arg(long)]
    pub supervisor: bool,

    /// Internal flag used for the supervised worker process
    #[arg(long)]
    pub child: bool,
}

fn parse_bar_mode(value: &str) -> Result<BarMode, String> {
    BarMode::parse(value)
        .ok_or_else(|| format!("invalid bar mode '{value}' (expected overlay or appbar)"))
}

fn parse_bar_edge(value: &str) -> Result<BarEdge, String> {
    BarEdge::parse(value)
        .ok_or_else(|| format!("invalid bar edge '{value}' (expected top or bottom)"))
}

impl Cli {
    /// Path of the config file to load.
    pub fn config_path(&self) -> PathBuf {
        self.config
            .clone()
            .or_else(default_config_path)
            .unwrap_or_else(|| PathBuf::from("config.ron"))
    }

    /// Applies CLI overrides onto the loaded config.
    pub fn apply_overrides(&self, config: &mut ShellConfig) {
        if let Some(mode) = self.mode {
            config.bar_mode = mode;
        }
        if let Some(edge) = self.edge {
            config.bar_edge = edge;
        }
        if self.hide_explorer_taskbar {
            config.hide_explorer_taskbar = true;
        }
    }

    /// Resolved theme path (CLI `--theme` overrides `config.theme_path`).
    pub fn theme_path(&self, config: &ShellConfig) -> PathBuf {
        match &self.theme {
            Some(path) => path.clone(),
            None => PathBuf::from(&config.theme_path),
        }
    }

    /// Arguments forwarded to the supervised `--child` process.
    pub fn forwarded_child_args(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = Vec::new();
        if let Some(mode) = self.mode {
            args.push(OsString::from("--mode"));
            args.push(OsString::from(mode.as_str()));
        }
        if let Some(edge) = self.edge {
            args.push(OsString::from("--edge"));
            args.push(OsString::from(edge.as_str()));
        }
        if let Some(theme) = &self.theme {
            args.push(OsString::from("--theme"));
            args.push(theme.as_os_str().to_os_string());
        }
        if let Some(config) = &self.config {
            args.push(OsString::from("--config"));
            args.push(config.as_os_str().to_os_string());
        }
        if self.hide_explorer_taskbar {
            args.push(OsString::from("--hide-explorer-taskbar"));
        }
        args
    }
}

/// Loads the effective config (file + CLI overrides), returning any diagnostics.
pub fn load_effective_config(cli: &Cli) -> (ShellConfig, Vec<DiagnosticEvent>, PathBuf) {
    let path = cli.config_path();
    let (mut config, mut diagnostics) = load_config(&path);
    cli.apply_overrides(&mut config);
    diagnostics.shrink_to_fit();
    (config, diagnostics, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_documented_flags() {
        let cli = Cli::try_parse_from([
            "winshell",
            "--mode",
            "appbar",
            "--edge",
            "bottom",
            "--theme",
            "themes/custom.ron",
            "--config",
            "config.ron",
            "--hide-explorer-taskbar",
            "--json",
            "--child",
        ])
        .expect("flags parse");
        assert_eq!(cli.mode, Some(BarMode::AppBar));
        assert_eq!(cli.edge, Some(BarEdge::Bottom));
        assert_eq!(
            cli.theme.as_deref(),
            Some(std::path::Path::new("themes/custom.ron"))
        );
        assert_eq!(
            cli.config.as_deref(),
            Some(std::path::Path::new("config.ron"))
        );
        assert!(cli.hide_explorer_taskbar);
        assert!(cli.json);
        assert!(cli.child);
        assert!(!cli.supervisor);
    }

    #[test]
    fn parses_validate_and_dump_flags() {
        let cli = Cli::try_parse_from([
            "winshell",
            "--validate-theme",
            "themes/default.ron",
            "--json",
        ])
        .expect("validate flags parse");
        assert_eq!(
            cli.validate_theme.as_deref(),
            Some(std::path::Path::new("themes/default.ron"))
        );
        assert!(cli.json);

        let cli = Cli::try_parse_from(["winshell", "--dump-snapshot"]).expect("dump flags parse");
        assert!(cli.dump_snapshot);
    }

    #[test]
    fn rejects_invalid_mode_and_edge() {
        assert!(Cli::try_parse_from(["winshell", "--mode", "sideways"]).is_err());
        assert!(Cli::try_parse_from(["winshell", "--edge", "left"]).is_err());
    }

    #[test]
    fn forwarded_child_args_exclude_supervision_flags() {
        let cli = Cli::try_parse_from([
            "winshell",
            "--supervisor",
            "--mode",
            "overlay",
            "--edge",
            "top",
            "--theme",
            "themes/default.ron",
            "--hide-explorer-taskbar",
        ])
        .expect("flags parse");
        let forwarded = cli.forwarded_child_args();
        let text: Vec<String> = forwarded
            .iter()
            .map(|value| value.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            text,
            vec![
                "--mode",
                "overlay",
                "--edge",
                "top",
                "--theme",
                "themes/default.ron",
                "--hide-explorer-taskbar"
            ]
        );
        assert!(
            !text
                .iter()
                .any(|arg| arg == "--supervisor" || arg == "--child")
        );
    }
}
