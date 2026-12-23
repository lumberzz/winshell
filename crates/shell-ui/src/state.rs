//! GPUI global state shared by the bar and launcher views.

use crate::bar_view::BarView;
use crate::icon_cache::IconCache;
use crate::launcher_view::LauncherView;
use arc_swap::ArcSwap;
use gpui::{Global, WindowHandle};
use parking_lot::Mutex;
use shell_state::{
    DiagnosticEvent, LauncherResults, ShellChannels, ShellCommand, ShellConfig, ShellSnapshot,
};
use shell_theme::CompiledTheme;
use shell_win32::{OsCapabilities, Win32BackendHandle};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Global state stored in `gpui::App` (`cx.global::<ShellGlobal>()`).
pub struct ShellGlobal {
    /// Latest snapshot published by the Win32 backend (lock-free reads during render).
    pub snapshot: ArcSwap<ShellSnapshot>,
    /// Latest compiled theme (lock-free reads during render).
    pub theme: ArcSwap<CompiledTheme>,
    /// Bounded channel endpoints shared across the app.
    pub channels: ShellChannels,
    /// Generation of the compiled theme most recently applied to DWM backdrop.
    pub last_theme_generation: AtomicU64,
    /// Latest launcher results (stale `request_id`s are discarded before storing).
    pub latest_launcher_results: Mutex<LauncherResults>,
    /// Newest launcher query id issued by the launcher view.
    pub active_launcher_request: AtomicU64,
    /// Bounded LRU icon cache (RGBA worker output -> GPUI images).
    pub icons: IconCache,
    /// Running Win32 backend handle (also restores Explorer taskbar on drop).
    pub backend: Mutex<Option<Win32BackendHandle>>,
    pub bar_window: Mutex<Option<WindowHandle<BarView>>>,
    pub launcher_window: Mutex<Option<WindowHandle<LauncherView>>>,
    pub bar_hwnd: Mutex<Option<isize>>,
    pub launcher_hwnd: Mutex<Option<isize>>,
    pub os_caps: OsCapabilities,
    pub config: ShellConfig,
    pub launcher_open: AtomicBool,
    pub fullscreen_occluded: AtomicBool,
    pub shutdown_requested: AtomicBool,
    /// Trigger closure for the active theme watcher (manual `ReloadTheme` button).
    pub theme_reload_trigger: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Non-blocking wake closure invoked from the AppBar `WndProc` subclass.
    pub appbar_wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl Global for ShellGlobal {}

impl ShellGlobal {
    /// Builds the global state.
    pub fn new(
        config: ShellConfig,
        channels: ShellChannels,
        theme: CompiledTheme,
        snapshot: ShellSnapshot,
        os_caps: OsCapabilities,
    ) -> Self {
        let capacity = config.icon_cache_capacity;
        Self {
            snapshot: ArcSwap::from_pointee(snapshot),
            theme: ArcSwap::from_pointee(theme),
            channels,
            last_theme_generation: AtomicU64::new(1),
            latest_launcher_results: Mutex::new(LauncherResults {
                request_id: 0,
                entries: Vec::new(),
            }),
            active_launcher_request: AtomicU64::new(0),
            icons: IconCache::new(capacity),
            backend: Mutex::new(None),
            bar_window: Mutex::new(None),
            launcher_window: Mutex::new(None),
            bar_hwnd: Mutex::new(None),
            launcher_hwnd: Mutex::new(None),
            os_caps,
            config,
            launcher_open: AtomicBool::new(false),
            fullscreen_occluded: AtomicBool::new(false),
            shutdown_requested: AtomicBool::new(false),
            theme_reload_trigger: Mutex::new(None),
            appbar_wake: Mutex::new(None),
        }
    }

    /// Current snapshot.
    pub fn snapshot_arc(&self) -> Arc<ShellSnapshot> {
        self.snapshot.load_full()
    }

    /// Current compiled theme.
    pub fn theme_arc(&self) -> Arc<CompiledTheme> {
        self.theme.load_full()
    }

    /// Sends a command to the Win32 backend and wakes its message loop.
    ///
    /// Returns the command back when the queue is saturated or the backend is gone.
    pub fn send_command(&self, command: ShellCommand) -> Result<(), ShellCommand> {
        {
            let backend = self.backend.lock();
            if let Some(handle) = backend.as_ref() {
                return handle.send_command(command);
            }
        }
        match self.channels.cmd_tx.try_send(command) {
            Ok(()) => Ok(()),
            Err(crossbeam_channel::TrySendError::Full(command)) => Err(command),
            Err(crossbeam_channel::TrySendError::Disconnected(command)) => Err(command),
        }
    }

    /// Appends a diagnostic to the in-memory snapshot (visible in the next render).
    pub fn store_diagnostic(&self, diagnostic: DiagnosticEvent) {
        let current = self.snapshot.load_full();
        let mut next = (*current).clone();
        next.push_diagnostic(diagnostic);
        self.snapshot.store(Arc::new(next));
    }

    /// Installs the backend handle.
    pub fn install_backend(&self, handle: Option<Win32BackendHandle>) {
        *self.backend.lock() = handle;
    }

    /// Replaces the snapshot from the backend's latest published snapshot.
    ///
    /// Compares full content (not just generation) so the first real snapshot replaces the
    /// placeholder snapshot that also starts at generation 1.
    pub fn refresh_snapshot_from_backend(&self) -> Option<u64> {
        let backend = self.backend.lock();
        let handle = backend.as_ref()?;
        let latest = handle.latest_snapshot();
        let generation = latest.generation;
        let changed = {
            let current = self.snapshot.load();
            current.generation != latest.generation || **current != *latest
        };
        self.snapshot.store(latest);
        changed.then_some(generation)
    }

    /// Records that the launcher was opened/closed.
    pub fn set_launcher_open(&self, open: bool) {
        self.launcher_open.store(open, Ordering::SeqCst);
    }

    /// Installs the optional manual theme-reload trigger (from the active `ThemeWatcher`).
    pub fn install_theme_reload_trigger(&self, trigger: Option<Arc<dyn Fn() + Send + Sync>>) {
        *self.theme_reload_trigger.lock() = trigger;
    }

    /// Asks the active theme watcher to recompile immediately (debounced).
    ///
    /// Returns `false` when no watcher trigger is installed.
    pub fn trigger_theme_reload(&self) -> bool {
        let trigger = self.theme_reload_trigger.lock().clone();
        match trigger {
            Some(trigger) => {
                trigger();
                true
            }
            None => false,
        }
    }

    /// Installs the non-blocking AppBar wake callback (wired to the UI event signal).
    pub fn install_appbar_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        *self.appbar_wake.lock() = Some(wake);
    }

    /// Returns a clone of the AppBar wake callback, if installed.
    pub fn appbar_wake_handle(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        self.appbar_wake.lock().clone()
    }
}
