//! Runtime wiring: tracing, panic hook, backend, theme watcher, event pump, GPUI app.

use crate::appbar;
use crate::bar_view::BarView;
use crate::cli::{Cli, load_effective_config};
use crate::launcher_view::LauncherView;
use crate::state::ShellGlobal;
use crossbeam_channel::{Receiver, bounded, select};
use gpui::{
    App, AppContext, AsyncApp, BorrowAppContext, Bounds, Render, TitlebarOptions,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, point, px,
    size,
};
use parking_lot::Mutex;
use shell_state::{BarEdge, DiagnosticEvent, IconBitmap, LauncherResults, create_channels};
use shell_theme::{
    ChildRange, ColorValue, CompiledNode, CompiledNodeKind, CompiledStyle, CompiledTheme, NodeId,
    StyleId, ThemeEvent, ThemeWatcher, coalesce_theme_events, theme_channel,
};
use shell_win32::HotkeyListener;
use smol_str::SmolStr;
use std::collections::VecDeque;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::task::{Context as TaskContext, Poll, Waker};
use std::thread;

const EMBEDDED_DEFAULT_THEME: &str = include_str!("../../../themes/default.ron");

fn init_tracing() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let json = std::env::var("WINSHELL_LOG_JSON")
        .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let result = if json {
        tracing_subscriber::fmt()
            .json()
            .with_env_filter(filter)
            .with_writer(std::io::stderr)
            .try_init()
    } else {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(std::io::stderr)
            .try_init()
    };
    let _ = result;
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Never leave Explorer's taskbar hidden after a panic.
        shell_win32::explorer_bar::restore_explorer_taskbar();
        default_hook(info);
    }));
}

/// Loads and compiles the theme file, falling back to the embedded default theme on failure.
pub fn load_initial_theme(path: &Path) -> (CompiledTheme, Vec<DiagnosticEvent>) {
    match shell_theme::compile_file(path, 1) {
        Ok(theme) => (theme, Vec::new()),
        Err(diagnostics) => {
            let fallback = shell_theme::compile_str(EMBEDDED_DEFAULT_THEME, 1)
                .unwrap_or_else(|_| minimal_theme());
            (fallback, diagnostics)
        }
    }
}

fn minimal_theme() -> CompiledTheme {
    CompiledTheme {
        schema_version: 1,
        generation: 1,
        name: SmolStr::new_static("Fallback"),
        backdrop: shell_state::BackdropKind::None,
        bar_height_px: 40.0,
        root: NodeId(0),
        tokens: Vec::new(),
        styles: vec![CompiledStyle {
            background: Some(ColorValue::new(18, 20, 24, 240)),
            foreground: Some(ColorValue::new(236, 239, 244, 255)),
            font_size: 13.0,
            ..CompiledStyle::default()
        }],
        nodes: vec![CompiledNode {
            style: StyleId(0),
            kind: CompiledNodeKind::Row,
            children: ChildRange::default(),
        }],
        child_indices: Vec::new(),
        strings: vec![SmolStr::new_static("WinShell")],
    }
}

/// `--dump-snapshot`: start the backend, print one live snapshot as JSON, and exit.
pub fn dump_snapshot(cli: &Cli) -> ExitCode {
    let (config, diagnostics, _path) = load_effective_config(cli);
    for diagnostic in &diagnostics {
        eprintln!(
            "[{}] {}: {}",
            diagnostic.severity, diagnostic.code, diagnostic.message
        );
    }
    match shell_win32::capture_single_snapshot(&config) {
        Ok(snapshot) => match shell_win32::snapshot_to_json(&snapshot) {
            Ok(json) => {
                println!("{json}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("winshell: failed to serialize snapshot: {error}");
                ExitCode::from(1)
            }
        },
        Err(diagnostic) => {
            eprintln!(
                "[{}] {}: {}",
                diagnostic.severity, diagnostic.code, diagnostic.message
            );
            ExitCode::from(1)
        }
    }
}

/// Events funneled from backend/watcher/workers to the GPUI foreground task.
enum UiEvent {
    Snapshot,
    Theme(ThemeEvent),
    Icon(IconBitmap),
    LauncherResults(LauncherResults),
    Diagnostic(DiagnosticEvent),
    ToggleLauncher,
    /// AppBar `WndProc` received `ABN_POSCHANGED` / `ABN_FULLSCREENAPP`.
    AppBarChanged,
}

struct SignalState {
    queue: Mutex<VecDeque<UiEvent>>,
    waker: Mutex<Option<Waker>>,
}

/// Thread-safe wake signal with a custom `Future` for the GPUI foreground executor.
struct UiSignal {
    state: Arc<SignalState>,
}

impl UiSignal {
    fn new() -> Self {
        Self {
            state: Arc::new(SignalState {
                queue: Mutex::new(VecDeque::new()),
                waker: Mutex::new(None),
            }),
        }
    }

    fn push(&self, event: UiEvent) {
        let waker = {
            let mut queue = self.state.queue.lock();
            queue.push_back(event);
            self.state.waker.lock().take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    fn next_batch(&self) -> UiBatchFuture {
        UiBatchFuture {
            state: Arc::clone(&self.state),
        }
    }
}

struct UiBatchFuture {
    state: Arc<SignalState>,
}

impl Future for UiBatchFuture {
    type Output = Vec<UiEvent>;

    fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
        let mut queue = self.state.queue.lock();
        if !queue.is_empty() {
            return Poll::Ready(queue.drain(..).collect());
        }
        *self.state.waker.lock() = Some(cx.waker().clone());
        // Re-check while still holding the queue lock to prevent lost wakeups.
        if !queue.is_empty() {
            return Poll::Ready(queue.drain(..).collect());
        }
        Poll::Pending
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_pump_thread(
    signal: Arc<UiSignal>,
    wake_rx: Receiver<()>,
    theme_rx: Receiver<ThemeEvent>,
    icon_res_rx: Receiver<IconBitmap>,
    search_res_rx: Receiver<LauncherResults>,
    diag_rx: Receiver<DiagnosticEvent>,
    hotkey_rx: Receiver<()>,
    stop_rx: Receiver<()>,
) -> Option<thread::JoinHandle<()>> {
    thread::Builder::new()
        .name("winshell-event-pump".to_string())
        .spawn(move || {
            loop {
                select! {
                    recv(stop_rx) -> _ => break,
                    recv(wake_rx) -> message => {
                        if message.is_err() {
                            break;
                        }
                        signal.push(UiEvent::Snapshot);
                        for event in coalesce_theme_events(theme_rx.try_iter()) {
                            signal.push(UiEvent::Theme(event));
                        }
                        for bitmap in icon_res_rx.try_iter() {
                            signal.push(UiEvent::Icon(bitmap));
                        }
                        for results in search_res_rx.try_iter() {
                            signal.push(UiEvent::LauncherResults(results));
                        }
                        for diagnostic in diag_rx.try_iter() {
                            signal.push(UiEvent::Diagnostic(diagnostic));
                        }
                        for _ in hotkey_rx.try_iter() {
                            signal.push(UiEvent::ToggleLauncher);
                        }
                    }
                    recv(theme_rx) -> message => match message {
                        Ok(event) => {
                            for coalesced in coalesce_theme_events(std::iter::once(event)) {
                                signal.push(UiEvent::Theme(coalesced));
                            }
                        }
                        Err(_) => break,
                    },
                    recv(icon_res_rx) -> message => match message {
                        Ok(bitmap) => signal.push(UiEvent::Icon(bitmap)),
                        Err(_) => break,
                    },
                    recv(search_res_rx) -> message => match message {
                        Ok(results) => signal.push(UiEvent::LauncherResults(results)),
                        Err(_) => break,
                    },
                    recv(diag_rx) -> message => match message {
                        Ok(diagnostic) => signal.push(UiEvent::Diagnostic(diagnostic)),
                        Err(_) => break,
                    },
                    recv(hotkey_rx) -> message => match message {
                        Ok(()) => signal.push(UiEvent::ToggleLauncher),
                        Err(_) => break,
                    },
                }
            }
        })
        .ok()
}

fn notify_window<V: Render + 'static>(app: &mut App, handle: WindowHandle<V>) {
    let _ = handle.update(app, |_view, _window, cx| cx.notify());
}

fn handle_ui_events(app: &mut App, events: Vec<UiEvent>) {
    let mut bar_dirty = false;
    let mut launcher_dirty = false;

    for event in events {
        match event {
            UiEvent::Snapshot => {
                let changed = app.update_global::<ShellGlobal, _>(|global, _| {
                    global.refresh_snapshot_from_backend().is_some()
                });
                if changed {
                    bar_dirty = true;
                }
            }
            UiEvent::Theme(theme_event) => match theme_event {
                ThemeEvent::Compiled(theme) => {
                    app.update_global::<ShellGlobal, _>(|global, _| {
                        global.theme.store(theme);
                    });
                    bar_dirty = true;
                }
                ThemeEvent::Diagnostic(diagnostic) => {
                    tracing::warn!(
                        code = %diagnostic.code,
                        target = %diagnostic.target,
                        "{}",
                        diagnostic.message
                    );
                    app.update_global::<ShellGlobal, _>(|global, _| {
                        global.store_diagnostic(diagnostic);
                    });
                    bar_dirty = true;
                }
            },
            UiEvent::Icon(bitmap) => {
                let inserted = app.update_global::<ShellGlobal, _>(|global, _| {
                    global.icons.insert_bitmap(&bitmap).is_some()
                });
                if inserted {
                    bar_dirty = true;
                    launcher_dirty = true;
                }
            }
            UiEvent::LauncherResults(results) => {
                let accepted = app.update_global::<ShellGlobal, _>(|global, _| {
                    let active = global.active_launcher_request.load(Ordering::SeqCst);
                    if results.request_id < active {
                        // Stale response: discard.
                        false
                    } else {
                        *global.latest_launcher_results.lock() = results;
                        true
                    }
                });
                if accepted {
                    launcher_dirty = true;
                }
            }
            UiEvent::Diagnostic(diagnostic) => {
                tracing::warn!(
                    code = %diagnostic.code,
                    target = %diagnostic.target,
                    "{}",
                    diagnostic.message
                );
                app.update_global::<ShellGlobal, _>(|global, _| {
                    global.store_diagnostic(diagnostic);
                });
                bar_dirty = true;
            }
            UiEvent::ToggleLauncher => {
                let handle =
                    app.update_global::<ShellGlobal, _>(|global, _| *global.launcher_window.lock());
                if let Some(handle) = handle {
                    let _ = handle.update(app, |view, window, cx| view.toggle(window, cx));
                }
            }
            UiEvent::AppBarChanged => {
                // Run `sync_appbar` immediately instead of waiting for an unrelated tick.
                bar_dirty = true;
            }
        }
    }

    // Reclaim icon textures evicted from the LRU cache from every GPUI window atlas.
    // `take_evicted` releases the IconCache mutex before returning; `App::drop_image`
    // ignores windows that are already closing.
    let evicted = app.update_global::<ShellGlobal, _>(|global, _| global.icons.take_evicted());
    for image in evicted {
        app.drop_image(image, None);
    }

    let bar_handle = app.update_global::<ShellGlobal, _>(|global, _| *global.bar_window.lock());
    if bar_dirty && let Some(handle) = bar_handle {
        notify_window(app, handle);
    }
    if launcher_dirty {
        let launcher_handle =
            app.update_global::<ShellGlobal, _>(|global, _| *global.launcher_window.lock());
        if let Some(handle) = launcher_handle {
            notify_window(app, handle);
        }
    }
}

fn compute_window_bounds(app: &mut App) -> (Bounds<gpui::Pixels>, Bounds<gpui::Pixels>) {
    let (dx, dy, dw, dh) = match app.primary_display() {
        Some(display) => {
            let bounds = display.bounds();
            let x = f32::from(bounds.origin.x);
            let y = f32::from(bounds.origin.y);
            let w = f32::from(bounds.size.width).max(320.0);
            let h = f32::from(bounds.size.height).max(200.0);
            (x, y, w, h)
        }
        None => (0.0, 0.0, 1280.0, 720.0),
    };
    let global = app.global::<ShellGlobal>();
    let bar_height = if global.theme.load().bar_height_px.is_finite() {
        global.theme.load().bar_height_px.clamp(24.0, 96.0)
    } else {
        40.0
    };
    let bar_y = if global.config.bar_edge == BarEdge::Bottom {
        dy + dh - bar_height
    } else {
        dy
    };
    let bar = Bounds::new(point(px(dx), px(bar_y)), size(px(dw), px(bar_height)));

    let launcher_width = 640.0f32.min(dw - 16.0).max(320.0);
    let launcher_height = 420.0f32.min(dh - 16.0).max(220.0);
    let launcher_x = dx + (dw - launcher_width) / 2.0;
    let launcher_y = dy + (dh - launcher_height) / 2.0 - 48.0;
    let launcher_y = launcher_y.max(dy).min(dy + dh - launcher_height);
    let launcher = Bounds::new(
        point(px(launcher_x), px(launcher_y)),
        size(px(launcher_width), px(launcher_height)),
    );
    (bar, launcher)
}

fn spawn_runtime_tasks(cx: &mut App, signal: Arc<UiSignal>) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let (bar_bounds, launcher_bounds) = cx.update(compute_window_bounds);

        let bar_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bar_bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("WinShell Bar".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let bar_handle = match cx
            .open_window(bar_options, |window, cx| {
                cx.new(|cx| BarView::new(window, cx))
            })
            .await
        {
            Ok(handle) => handle,
            Err(error) => {
                tracing::error!("winshell: failed to open bar window: {error}");
                return;
            }
        };

        let launcher_hwnd_slot = Arc::new(AtomicIsize::new(0));
        let slot_for_build = Arc::clone(&launcher_hwnd_slot);
        let launcher_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(launcher_bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("WinShell Launcher".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            focus: false,
            show: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let launcher_handle = match cx
            .open_window(launcher_options, move |window, cx| {
                let hwnd = appbar::extract_hwnd(window).unwrap_or(0);
                slot_for_build.store(hwnd, Ordering::SeqCst);
                cx.new(LauncherView::new)
            })
            .await
        {
            Ok(handle) => handle,
            Err(error) => {
                tracing::error!("winshell: failed to open launcher window: {error}");
                return;
            }
        };

        let launcher_hwnd = launcher_hwnd_slot.load(Ordering::SeqCst);
        if launcher_hwnd != 0 {
            appbar::apply_launcher_window_styles(launcher_hwnd);
        }
        cx.update(|app| {
            app.update_global::<ShellGlobal, _>(|global, _| {
                *global.bar_window.lock() = Some(bar_handle);
                *global.launcher_window.lock() = Some(launcher_handle);
                *global.launcher_hwnd.lock() = if launcher_hwnd != 0 {
                    Some(launcher_hwnd)
                } else {
                    None
                };
            });
        });
        tracing::info!("winshell windows created (bar visible, launcher hidden)");

        let loop_signal = Arc::clone(&signal);
        let loop_task = cx.spawn(async move |cx: &mut AsyncApp| {
            loop {
                let events = loop_signal.next_batch().await;
                if events.is_empty() {
                    continue;
                }
                cx.update(|app| {
                    handle_ui_events(app, events);
                });
            }
        });
        loop_task.detach();
    })
    .detach();
}

/// Normal / `--child` runtime entry point.
pub fn run(cli: Cli) -> ExitCode {
    init_tracing();
    install_panic_hook();
    if shell_win32::os_version::is_process_elevated() {
        tracing::warn!(
            "WinShell is running elevated; Phase 1 expects a standard-user medium-integrity process"
        );
    }

    let (config, mut startup_diagnostics, config_path) = load_effective_config(&cli);
    tracing::info!("config loaded from {}", config_path.display());
    let os_caps = shell_win32::os_version::detect();
    let theme_path = cli.theme_path(&config);
    let (initial_theme, theme_diagnostics) = load_initial_theme(&theme_path);
    startup_diagnostics.extend(theme_diagnostics);

    let channels = create_channels();
    let (theme_tx, theme_rx) = theme_channel();
    let theme_generation = initial_theme.generation;
    let theme_watcher: Option<Arc<ThemeWatcher>> =
        match ThemeWatcher::start(theme_path.clone(), theme_generation, theme_tx) {
            Ok(watcher) => Some(Arc::new(watcher)),
            Err(diagnostic) => {
                startup_diagnostics.push(diagnostic);
                None
            }
        };
    let theme_reload_trigger: Option<Arc<dyn Fn() + Send + Sync>> =
        theme_watcher.as_ref().map(|watcher| {
            let watcher = Arc::clone(watcher);
            Arc::new(move || watcher.trigger_reload()) as Arc<dyn Fn() + Send + Sync>
        });

    let (wake_tx, wake_rx) = crossbeam_channel::unbounded::<()>();
    let (hotkey_tx, hotkey_rx) = bounded::<()>(4);
    let (pump_stop_tx, pump_stop_rx) = bounded::<()>(1);

    let notify_ui: Arc<dyn Fn() + Send + Sync> = {
        let wake_tx = wake_tx.clone();
        Arc::new(move || {
            let _ = wake_tx.try_send(());
        })
    };
    let backend = match shell_win32::backend::start(config.clone(), channels.clone(), notify_ui) {
        Ok(handle) => handle,
        Err(diagnostic) => {
            tracing::error!(code = %diagnostic.code, "{}", diagnostic.message);
            eprintln!(
                "winshell: backend failed to start: [{}] {}",
                diagnostic.code, diagnostic.message
            );
            return ExitCode::from(1);
        }
    };
    let hotkey_listener = match HotkeyListener::register(&config.launcher_hotkey, {
        let hotkey_tx = hotkey_tx.clone();
        move || {
            let _ = hotkey_tx.try_send(());
        }
    }) {
        Ok(listener) => Some(listener),
        Err(diagnostic) => {
            startup_diagnostics.push(diagnostic);
            None
        }
    };

    let initial_snapshot = (*backend.latest_snapshot()).clone();
    let global = ShellGlobal::new(
        config.clone(),
        channels.clone(),
        initial_theme,
        initial_snapshot,
        os_caps,
    );
    global.install_backend(Some(backend));
    global.install_theme_reload_trigger(theme_reload_trigger);
    for diagnostic in &startup_diagnostics {
        tracing::warn!(
            code = %diagnostic.code,
            target = %diagnostic.target,
            "{}",
            diagnostic.message
        );
        global.store_diagnostic(diagnostic.clone());
    }

    let signal = Arc::new(UiSignal::new());
    global.install_appbar_wake({
        let signal = Arc::clone(&signal);
        Arc::new(move || signal.push(UiEvent::AppBarChanged))
    });
    let pump_handle = spawn_pump_thread(
        Arc::clone(&signal),
        wake_rx,
        theme_rx,
        channels.icon_res_rx.clone(),
        channels.search_res_rx.clone(),
        channels.diag_rx.clone(),
        hotkey_rx,
        pump_stop_rx,
    );

    gpui_platform::application().run(move |cx: &mut App| {
        cx.set_global(global);
        spawn_runtime_tasks(cx, signal);
    });

    let _ = pump_stop_tx.try_send(());
    if let Some(handle) = pump_handle {
        let _ = handle.join();
    }
    drop(hotkey_listener);
    drop(theme_watcher);
    ExitCode::SUCCESS
}
