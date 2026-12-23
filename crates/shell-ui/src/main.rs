//! WinShell binary entry point: CLI dispatch for validation, snapshot dump, supervisor,
//! and the normal / `--child` GPUI runtime.

mod appbar;
mod bar_view;
mod cli;
mod dwm_backdrop;
mod icon_cache;
mod launcher_view;
mod runtime;
mod state;
mod supervisor;
mod theme_renderer;

use clap::Parser;
use cli::Cli;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let cli = Cli::parse();

    if let Some(path) = &cli.validate_theme {
        return run_validate_theme(path, cli.json);
    }
    if cli.dump_snapshot {
        return runtime::dump_snapshot(&cli);
    }
    if cli.supervisor {
        return supervisor::run_supervisor(&cli);
    }
    runtime::run(cli)
}

fn run_validate_theme(path: &Path, json: bool) -> ExitCode {
    let report = shell_theme::validate_file_report(path);
    if json {
        match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("winshell: failed to serialize validation report: {error}");
                return ExitCode::from(2);
            }
        }
    } else if report.ok {
        let (tokens, styles, nodes, children, strings) = match report.counts {
            Some(counts) => (
                counts.tokens,
                counts.styles,
                counts.nodes,
                counts.child_indices,
                counts.strings,
            ),
            None => (0, 0, 0, 0, 0),
        };
        println!(
            "Theme '{}' is valid (schema_version {}, generation {}, tokens {}, styles {}, nodes {}, child_indices {}, strings {}).",
            report.file_path,
            report.schema_version.unwrap_or_default(),
            report.generation.unwrap_or_default(),
            tokens,
            styles,
            nodes,
            children,
            strings
        );
    } else {
        eprintln!("Theme '{}' is invalid:", report.file_path);
        for diagnostic in &report.diagnostics {
            eprintln!(
                "  [{}] {} ({}): {}",
                diagnostic.severity, diagnostic.code, diagnostic.target, diagnostic.message
            );
        }
    }
    if report.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}
