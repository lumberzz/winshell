//! Debounced theme file watcher and atomic hot-reload event stream.

use crate::compile::compile_file;
use crate::ir::CompiledTheme;
use crate::source::MAX_THEME_BYTES;
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded, select};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use shell_state::channels::THEME_RES_CAP;
use shell_state::{DiagnosticEvent, ErrorCode};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Quiet period before recompiling after the last relevant filesystem event.
pub const WATCHER_DEBOUNCE_MS: u64 = 75;
/// Delay between retries for transient I/O / sharing errors.
pub const WATCHER_RETRY_DELAY_MS: u64 = 25;
/// Maximum number of retries after the initial compile attempt.
pub const WATCHER_MAX_RETRIES: u32 = 3;

/// Events delivered from the theme watcher to the UI thread.
#[derive(Debug, Clone)]
pub enum ThemeEvent {
    Compiled(Arc<CompiledTheme>),
    Diagnostic(DiagnosticEvent),
}

/// Creates the bounded `theme_tx` / `theme_rx` pair (capacity [`THEME_RES_CAP`]).
pub fn theme_channel() -> (Sender<ThemeEvent>, Receiver<ThemeEvent>) {
    bounded(THEME_RES_CAP)
}

/// Watches a theme file's parent directory and emits recompiled themes.
pub struct ThemeWatcher {
    stop_tx: Sender<()>,
    raw_tx: Sender<()>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    path: PathBuf,
}

impl ThemeWatcher {
    /// Starts watching `path`.
    ///
    /// `initial_generation` is the generation of the currently active theme; successful
    /// recompilations increment it by one. Failures leave it untouched.
    pub fn start(
        path: impl Into<PathBuf>,
        initial_generation: u64,
        tx: Sender<ThemeEvent>,
    ) -> Result<Self, DiagnosticEvent> {
        let path = path.into();
        let watch_dir = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => PathBuf::from("."),
        };
        let file_name: OsString = match path.file_name() {
            Some(name) => name.to_os_string(),
            None => {
                return Err(DiagnosticEvent::now(
                    ErrorCode::EThemeIo,
                    format!("Theme path '{}' has no file name", path.display()),
                    path.display().to_string(),
                ));
            }
        };

        let (raw_tx, raw_rx) = bounded::<()>(16);
        let (stop_tx, stop_rx) = bounded::<()>(1);
        let stop = Arc::new(AtomicBool::new(false));

        let callback_name = file_name.clone();
        let callback_tx = raw_tx.clone();
        let watcher: RecommendedWatcher =
            notify::recommended_watcher(move |result: notify::Result<Event>| {
                let relevant = match result {
                    Ok(event) => event_is_relevant(&event, &callback_name),
                    Err(_) => true,
                };
                if relevant {
                    // Ignore overflow: the worker debounces and recompiles once.
                    let _ = callback_tx.try_send(());
                }
            })
            .map_err(|error| {
                DiagnosticEvent::now(
                    ErrorCode::EThemeIo,
                    format!("Failed to create theme watcher: {error}"),
                    path.display().to_string(),
                )
            })?;

        let mut watcher = watcher;
        if let Err(error) = watcher.watch(&watch_dir, RecursiveMode::NonRecursive) {
            return Err(DiagnosticEvent::now(
                ErrorCode::EThemeIo,
                format!(
                    "Failed to watch theme directory '{}': {error}",
                    watch_dir.display()
                ),
                path.display().to_string(),
            ));
        }

        let worker_path = path.clone();
        let worker_stop = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("theme-watcher".to_string())
            .spawn(move || {
                // Keep the watcher alive for the lifetime of the worker thread.
                let _watcher = watcher;
                worker_loop(
                    worker_path,
                    file_name,
                    initial_generation,
                    tx,
                    raw_rx,
                    stop_rx,
                    worker_stop,
                );
            })
            .map_err(|error| {
                DiagnosticEvent::now(
                    ErrorCode::EThemeIo,
                    format!("Failed to spawn theme watcher thread: {error}"),
                    path.display().to_string(),
                )
            })?;

        Ok(Self {
            stop_tx,
            raw_tx,
            stop,
            thread: Some(thread),
            path,
        })
    }

    /// The watched theme path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Triggers an immediate (debounced) recompile of the watched theme file.
    ///
    /// Non-blocking: if the bounded event queue is already full the request is coalesced
    /// away because the worker is already scheduled to recompile.
    pub fn trigger_reload(&self) {
        let _ = self.raw_tx.try_send(());
    }

    /// Requests the watcher thread to stop and waits for it to exit.
    pub fn stop(mut self) {
        self.stop_inner();
    }

    fn stop_inner(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.stop_tx.try_send(());
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ThemeWatcher {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

/// Filters filesystem events down to the watched theme filename.
fn event_is_relevant(event: &Event, target_file_name: &OsString) -> bool {
    if matches!(event.kind, EventKind::Access(_)) {
        return false;
    }
    let target = target_file_name.to_string_lossy();
    event.paths.iter().any(|path| {
        path.file_name()
            .map(|name| name.to_string_lossy().eq_ignore_ascii_case(&target))
            .unwrap_or(false)
    })
}

#[allow(clippy::too_many_arguments)]
fn worker_loop(
    path: PathBuf,
    _file_name: OsString,
    mut generation: u64,
    tx: Sender<ThemeEvent>,
    raw_rx: Receiver<()>,
    stop_rx: Receiver<()>,
    stop: Arc<AtomicBool>,
) {
    loop {
        // Wait for the first change notification or a stop request.
        select! {
            recv(stop_rx) -> _ => return,
            recv(raw_rx) -> message => {
                if message.is_err() {
                    return;
                }
            }
        }
        if stop.load(Ordering::SeqCst) {
            return;
        }

        // Debounce until WATCHER_DEBOUNCE_MS passes without another relevant event.
        loop {
            select! {
                recv(stop_rx) -> _ => return,
                recv(raw_rx) -> message => {
                    if message.is_err() {
                        return;
                    }
                }
                default(Duration::from_millis(WATCHER_DEBOUNCE_MS)) => break,
            }
        }
        if stop.load(Ordering::SeqCst) {
            return;
        }

        let next_generation = generation.saturating_add(1);
        let mut attempt: u32 = 0;
        loop {
            match compile_file(&path, next_generation) {
                Ok(theme) => {
                    generation = next_generation;
                    send_theme_event(&tx, ThemeEvent::Compiled(Arc::new(theme)));
                    break;
                }
                Err(diagnostics) => {
                    let retryable = diagnostics
                        .iter()
                        .any(|diagnostic| diagnostic.code == ErrorCode::EThemeIo);
                    if retryable && attempt < WATCHER_MAX_RETRIES {
                        attempt += 1;
                        // Sleep in small slices so Drop/stop stays responsive.
                        let mut waited = 0u64;
                        while waited < WATCHER_RETRY_DELAY_MS {
                            if stop.load(Ordering::SeqCst) {
                                return;
                            }
                            thread::sleep(Duration::from_millis(5));
                            waited += 5;
                        }
                        continue;
                    }
                    for diagnostic in diagnostics {
                        send_theme_event(&tx, ThemeEvent::Diagnostic(diagnostic));
                    }
                    break;
                }
            }
        }
    }
}

/// Sends a theme event without blocking the watcher worker.
///
/// When the bounded queue is full the event is dropped and an `E_WIN32_QUEUE_FULL`
/// warning is logged. Consumers should drain the receiver and pass the batch through
/// [`coalesce_theme_events`] so the newest compiled theme wins.
pub fn send_theme_event(tx: &Sender<ThemeEvent>, event: ThemeEvent) {
    match tx.try_send(event) {
        Ok(()) | Err(TrySendError::Disconnected(_)) => {}
        Err(TrySendError::Full(dropped)) => {
            let kind = match &dropped {
                ThemeEvent::Compiled(_) => "compiled theme",
                ThemeEvent::Diagnostic(_) => "diagnostic",
            };
            tracing::warn!(
                code = %ErrorCode::EWin32QueueFull,
                "Theme event queue is full (capacity {}); dropped newest {kind}",
                THEME_RES_CAP
            );
        }
    }
}

/// Drops superseded `Compiled` events, keeping only the newest compiled theme and
/// preserving every diagnostic in order.
pub fn coalesce_theme_events(events: impl IntoIterator<Item = ThemeEvent>) -> Vec<ThemeEvent> {
    let mut newest_compiled: Option<ThemeEvent> = None;
    let mut output: Vec<ThemeEvent> = Vec::new();
    for event in events {
        match event {
            ThemeEvent::Compiled(_) => newest_compiled = Some(event),
            ThemeEvent::Diagnostic(_) => output.push(event),
        }
    }
    if let Some(compiled) = newest_compiled {
        output.push(compiled);
    }
    output
}

/// Maximum accepted theme file size, re-exported for convenience.
pub const MAX_WATCHED_THEME_BYTES: usize = MAX_THEME_BYTES;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_events_are_ignored() {
        let event = Event {
            kind: EventKind::Access(notify::event::AccessKind::Close(
                notify::event::AccessMode::Read,
            )),
            paths: vec![PathBuf::from("/tmp/theme.ron")],
            attrs: Default::default(),
        };
        assert!(!event_is_relevant(&event, &OsString::from("theme.ron")));
    }

    #[test]
    fn filename_filter_is_case_insensitive() {
        let event = Event {
            kind: EventKind::Modify(notify::event::ModifyKind::Any),
            paths: vec![PathBuf::from(r"C:\themes\DEFAULT.RON")],
            attrs: Default::default(),
        };
        assert!(event_is_relevant(&event, &OsString::from("default.ron")));
        assert!(!event_is_relevant(&event, &OsString::from("other.ron")));
    }

    #[test]
    fn coalesce_keeps_newest_compiled_and_all_diagnostics() {
        let parsed = compile_file(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/default.ron"),
            1,
        )
        .expect("default theme compiles");
        let first = Arc::new(CompiledTheme {
            generation: 1,
            ..parsed.clone()
        });
        let second = Arc::new(CompiledTheme {
            generation: 2,
            ..parsed
        });
        let diag = DiagnosticEvent::now(ErrorCode::EThemeParse, "broken", "theme.ron");
        let events = vec![
            ThemeEvent::Compiled(first),
            ThemeEvent::Diagnostic(diag.clone()),
            ThemeEvent::Compiled(second),
        ];
        let out = coalesce_theme_events(events);
        assert_eq!(out.len(), 2);
        assert!(matches!(&out[0], ThemeEvent::Diagnostic(d) if d == &diag));
        match &out[1] {
            ThemeEvent::Compiled(theme) => assert_eq!(theme.generation, 2),
            other => panic!("expected compiled theme, got {other:?}"),
        }
    }
}
