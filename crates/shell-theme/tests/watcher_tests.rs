//! Integration tests for the debounced theme watcher and hot-reload generation pipeline.

use crossbeam_channel::Receiver;
use shell_state::ErrorCode;
use shell_theme::{CompiledTheme, ThemeEvent, ThemeWatcher, compile_file, theme_channel};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let unique = DIR_COUNTER.fetch_add(1, Ordering::SeqCst);
    let mut dir = std::env::temp_dir();
    dir.push(format!("winshell-{label}-{}-{unique}", std::process::id()));
    dir
}

fn theme_ron(name: &str) -> String {
    format!(
        r#"(
    schema_version: 1,
    name: "{name}",
    backdrop: Acrylic,
    bar_height_px: 40.0,
    tokens: [
        (name: "bg", value: Color((r: 10, g: 12, b: 16, a: 255))),
        (name: "fg", value: Color((r: 240, g: 240, b: 240, a: 255))),
        (name: "pad", value: Float(4.0)),
    ],
    styles: [
        (name: "bar", background: Some("bg"), foreground: Some("fg"), padding_x: Some("pad")),
    ],
    root_node: "root",
    nodes: [
        (name: "root", style: "bar", kind: Row, children: ["label"]),
        (name: "label", style: "bar", kind: Text(Static("{name}")), children: []),
    ],
)"#
    )
}

fn alias_cycle_ron() -> &'static str {
    r#"(
    schema_version: 1,
    name: "Alias Cycle",
    backdrop: Acrylic,
    bar_height_px: 40.0,
    tokens: [
        (name: "accent", value: Alias("primary")),
        (name: "primary", value: Alias("accent")),
    ],
    styles: [
        (name: "bar", foreground: Some("accent")),
    ],
    root_node: "root",
    nodes: [
        (name: "root", style: "bar", kind: Row, children: []),
    ],
)"#
}

fn wait_for_compiled(rx: &Receiver<ThemeEvent>) -> Arc<CompiledTheme> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for compiled theme");
        match rx.recv_timeout(remaining) {
            Ok(ThemeEvent::Compiled(theme)) => return theme,
            Ok(ThemeEvent::Diagnostic(_)) => continue,
            Err(error) => panic!("timed out waiting for compiled theme: {error}"),
        }
    }
}

fn wait_for_diagnostic(rx: &Receiver<ThemeEvent>) -> shell_state::DiagnosticEvent {
    let remaining = Duration::from_secs(10);
    match rx.recv_timeout(remaining) {
        Ok(ThemeEvent::Diagnostic(diagnostic)) => diagnostic,
        Ok(ThemeEvent::Compiled(theme)) => {
            panic!(
                "unexpected compiled theme at generation {} while waiting for diagnostic",
                theme.generation
            )
        }
        Err(error) => panic!("timed out waiting for diagnostic event: {error}"),
    }
}

#[test]
fn watcher_reports_broken_themes_and_increments_generation_on_success() {
    let dir = unique_temp_dir("watcher-hot-reload");
    fs::create_dir_all(&dir).expect("create temp theme directory");
    let path = dir.join("theme.ron");
    fs::write(&path, theme_ron("Watcher v1")).expect("write initial theme");

    // Initial compile succeeds at generation 1.
    let initial = compile_file(&path, 1).expect("initial theme compiles");
    assert_eq!(initial.generation, 1);
    assert_eq!(initial.name.as_str(), "Watcher v1");
    assert_eq!(
        initial.strings.last().map(|s| s.as_str()),
        Some("Watcher v1")
    );

    let (tx, rx) = theme_channel();
    let watcher = ThemeWatcher::start(&path, 1, tx).expect("watcher starts");
    assert_eq!(watcher.path(), path.as_path());

    // 1. Save a syntactically broken theme -> Diagnostic(E_THEME_PARSE), generation untouched.
    fs::write(&path, "(schema_version: 1, name: \"broken\"").expect("write broken theme");
    let diagnostic = wait_for_diagnostic(&rx);
    assert_eq!(diagnostic.code, ErrorCode::EThemeParse);
    assert_eq!(diagnostic.severity, shell_state::Severity::Error);

    // 2. Save an alias-cycle theme -> Diagnostic(E_THEME_ALIAS_CYCLE), generation still untouched.
    fs::write(&path, alias_cycle_ron()).expect("write alias-cycle theme");
    let diagnostic = wait_for_diagnostic(&rx);
    assert_eq!(diagnostic.code, ErrorCode::EThemeAliasCycle);

    // 3. Save a valid updated theme -> Compiled with generation 1 + 1 == 2.
    fs::write(&path, theme_ron("Watcher v2")).expect("write valid v2 theme");
    let compiled = wait_for_compiled(&rx);
    assert_eq!(compiled.generation, 2);
    assert_eq!(compiled.name.as_str(), "Watcher v2");
    assert_eq!(compiled.schema_version, 1);

    // 4. Atomic editor save-by-rename (temp file renamed over the target) -> generation 3.
    let tmp_path = dir.join("theme.ron.tmp");
    fs::write(&tmp_path, theme_ron("Watcher v3")).expect("write temporary theme");
    fs::rename(&tmp_path, &path).expect("rename temp theme over target");
    let compiled = wait_for_compiled(&rx);
    assert_eq!(compiled.generation, 3);
    assert_eq!(compiled.name.as_str(), "Watcher v3");

    // Dropping/stopping the watcher joins the worker thread cleanly.
    watcher.stop();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn manual_trigger_reload_recompiles_without_filesystem_change() {
    let dir = unique_temp_dir("watcher-manual-trigger");
    fs::create_dir_all(&dir).expect("create temp theme directory");
    let path = dir.join("theme.ron");
    fs::write(&path, theme_ron("Trigger v1")).expect("write initial theme");

    let initial = compile_file(&path, 1).expect("initial theme compiles");
    assert_eq!(initial.generation, 1);

    let (tx, rx) = theme_channel();
    let watcher = ThemeWatcher::start(&path, 1, tx).expect("watcher starts");
    watcher.trigger_reload();
    let compiled = wait_for_compiled(&rx);
    assert_eq!(compiled.generation, 2);
    assert_eq!(compiled.name.as_str(), "Trigger v1");

    watcher.stop();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn watcher_retries_transient_io_failure_and_emits_io_diagnostic_when_file_disappears() {
    let dir = unique_temp_dir("watcher-missing-file");
    fs::create_dir_all(&dir).expect("create temp theme directory");
    let path = dir.join("theme.ron");
    fs::write(&path, theme_ron("Retry v1")).expect("write initial theme");
    assert!(compile_file(&path, 1).is_ok());

    let (tx, rx) = theme_channel();
    let _watcher = ThemeWatcher::start(&path, 1, tx).expect("watcher starts");

    // Removing the theme file makes the next compile fail with E_THEME_IO after retries.
    fs::remove_file(&path).expect("remove theme file");
    let diagnostic = wait_for_diagnostic(&rx);
    assert_eq!(diagnostic.code, ErrorCode::EThemeIo);
    assert_eq!(diagnostic.severity, shell_state::Severity::Error);

    // Restoring the file produces a compiled theme at generation 2.
    fs::write(&path, theme_ron("Retry v2")).expect("restore theme file");
    let compiled = wait_for_compiled(&rx);
    assert_eq!(compiled.generation, 2);
    assert_eq!(compiled.name.as_str(), "Retry v2");

    let _ = fs::remove_dir_all(&dir);
}
