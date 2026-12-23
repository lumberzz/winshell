//! Hidden top-level broadcast window and Win32 backend event loop.
//!
//! Message ids handled by the hidden window:
//! - `WM_APP_CMD_WAKE` (`WM_APP + 2`): command queue / shutdown wake-up
//! - `WM_APP_AUDIO_CHANGED` (`WM_APP + 1`): Core Audio callback ping
//! - `WM_DISPLAYCHANGE`: monitor topology changed
//! - `WM_POWERBROADCAST`: power status changed
//! - `WM_TIMER`: 1000 ms clock tick
//! - `RegisterWindowMessageW("TaskbarCreated")`: Explorer restarted
//!
//! The window is an unshown `WS_POPUP` top-level window (not `HWND_MESSAGE`) so Windows
//! delivers `HWND_BROADCAST` messages such as `TaskbarCreated` and `WM_DISPLAYCHANGE`.

use crate::app_index::{
    AppIndex, SearchWorker, default_cache_path, launch_entry, load_or_build_entries,
    scan_start_menu_entries,
};
use crate::audio::{AUDIO_EVENT_VOLUME_CHANGED, AudioController, WM_APP_AUDIO_CHANGED};
use crate::clock::read_clock;
use crate::commands::{CommandContext, dispatch};
use crate::explorer_bar::ExplorerTaskbarGuard;
use crate::focus::{close_window, focus_window_on_input_thread};
use crate::icons::IconWorker;
use crate::network::read_network_state;
use crate::os_version::detect;
use crate::power::read_battery_state;
use crate::win_events::WinEventGuard;
use crate::window_filter::{enumerate_monitors, enumerate_windows};
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use shell_state::{
    AppEntryId, BarEdge, BarMode, DiagnosticEvent, ErrorCode, LauncherEntry, SCHEMA_VERSION,
    ShellChannels, ShellConfig, ShellSnapshot, WindowFlags, WindowKey,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

/// Custom message posted by the backend handle to wake the command loop.
pub const WM_APP_CMD_WAKE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 2;
/// Clock tick interval for `WM_TIMER`.
pub const TIMER_CLOCK_TICK_MS: u32 = 1000;

// Coalesced dirty flags written by the window procedure / WinEvent callback.
const DIRTY_COMMANDS: u32 = 1 << 0;
const DIRTY_WINDOWS: u32 = 1 << 1;
const DIRTY_MONITORS: u32 = 1 << 2;
const DIRTY_AUDIO_VOLUME: u32 = 1 << 3;
const DIRTY_POWER: u32 = 1 << 4;
const DIRTY_NETWORK: u32 = 1 << 5;
const DIRTY_CLOCK: u32 = 1 << 6;
const DIRTY_TIMER: u32 = 1 << 7;
const DIRTY_TASKBAR: u32 = 1 << 8;
const DIRTY_AUDIO_DEVICE: u32 = 1 << 9;

/// Parameters passed to the backend thread.
pub struct BackendLoopParams {
    pub config: ShellConfig,
    pub channels: ShellChannels,
    pub notify_ui: Arc<dyn Fn() + Send + Sync>,
    pub snapshot_slot: Arc<Mutex<Arc<ShellSnapshot>>>,
    pub shutdown: Arc<AtomicBool>,
    pub ready_tx: Sender<Result<(), DiagnosticEvent>>,
    pub wake_hwnd: Arc<AtomicIsize>,
}

struct WindowState {
    dirty: Arc<AtomicU32>,
    taskbar_created_message: u32,
}

unsafe extern "system" fn wnd_proc(
    hwnd: windows::Win32::Foundation::HWND,
    message: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GWLP_USERDATA, GetWindowLongPtrW, WM_DISPLAYCHANGE, WM_POWERBROADCAST,
        WM_TIMER,
    };

    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const WindowState;
    if !state_ptr.is_null() {
        let state = unsafe { &*state_ptr };
        let handled =
            if state.taskbar_created_message != 0 && message == state.taskbar_created_message {
                state.dirty.fetch_or(DIRTY_TASKBAR, Ordering::SeqCst);
                true
            } else if message == WM_APP_CMD_WAKE {
                state.dirty.fetch_or(DIRTY_COMMANDS, Ordering::SeqCst);
                true
            } else if message == WM_APP_AUDIO_CHANGED {
                let flag = if wparam.0 == AUDIO_EVENT_VOLUME_CHANGED {
                    DIRTY_AUDIO_VOLUME
                } else {
                    // AUDIO_EVENT_DEVICE_CHANGED (or unknown): full endpoint rebind.
                    DIRTY_AUDIO_DEVICE
                };
                state.dirty.fetch_or(flag, Ordering::SeqCst);
                true
            } else if message == WM_DISPLAYCHANGE {
                state
                    .dirty
                    .fetch_or(DIRTY_MONITORS | DIRTY_WINDOWS, Ordering::SeqCst);
                true
            } else if message == WM_POWERBROADCAST {
                state
                    .dirty
                    .fetch_or(DIRTY_POWER | DIRTY_NETWORK, Ordering::SeqCst);
                true
            } else if message == WM_TIMER {
                state.dirty.fetch_or(DIRTY_TIMER, Ordering::SeqCst);
                true
            } else {
                false
            };
        if handled {
            return windows::Win32::Foundation::LRESULT(0);
        }
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn emit_diagnostic(
    diagnostic: DiagnosticEvent,
    current: &mut ShellSnapshot,
    diag_tx: &Sender<DiagnosticEvent>,
) {
    if diag_tx.try_send(diagnostic.clone()).is_err() {
        tracing::warn!(
            code = %ErrorCode::EWin32QueueFull,
            "Diagnostic queue full; snapshot still records the event"
        );
    }
    current.push_diagnostic(diagnostic);
}

fn sync_active_window(current: &mut ShellSnapshot) {
    current.active_window = current
        .windows
        .iter()
        .find(|window| window.flags.contains(WindowFlags::ACTIVE))
        .map(|window| window.key);
}

fn refresh_windows(current: &mut ShellSnapshot) {
    current.windows = enumerate_windows();
    sync_active_window(current);
}

/// Publishes a new snapshot only when visible fields changed; generation starts at 1 and
/// is strictly monotonic.
fn publish_if_changed(
    current: &mut ShellSnapshot,
    last_published: &mut Option<ShellSnapshot>,
    snapshot_slot: &Mutex<Arc<ShellSnapshot>>,
    notify_ui: &(dyn Fn() + Send + Sync),
) {
    if let Some(previous) = last_published.as_ref() {
        let mut probe = current.clone();
        probe.generation = previous.generation;
        if &probe == previous {
            return;
        }
    }
    let next_generation = last_published
        .as_ref()
        .map(|previous| previous.generation.saturating_add(1))
        .unwrap_or(1);
    current.generation = next_generation;
    current.schema_version = SCHEMA_VERSION;
    *snapshot_slot.lock() = Arc::new(current.clone());
    *last_published = Some(current.clone());
    notify_ui();
}

struct BackendContext<'a> {
    audio: &'a mut AudioController,
    entries: &'a [LauncherEntry],
    bar_mode: &'a mut BarMode,
    bar_edge: &'a mut BarEdge,
    local_shutdown: &'a mut bool,
}

impl CommandContext for BackendContext<'_> {
    fn focus_window(&mut self, key: WindowKey) -> Result<(), DiagnosticEvent> {
        focus_window_on_input_thread(key)
    }

    fn close_window(&mut self, key: WindowKey) -> Result<(), DiagnosticEvent> {
        close_window(key)
    }

    fn set_volume(&mut self, volume: f32) -> Result<(), DiagnosticEvent> {
        self.audio.set_volume(volume)
    }

    fn adjust_volume(&mut self, delta: f32) -> Result<(), DiagnosticEvent> {
        self.audio.adjust_volume(delta)
    }

    fn toggle_mute(&mut self) -> Result<(), DiagnosticEvent> {
        self.audio.toggle_mute()
    }

    fn set_bar_mode(&mut self, mode: BarMode) {
        *self.bar_mode = mode;
    }

    fn set_bar_edge(&mut self, edge: BarEdge) {
        *self.bar_edge = edge;
    }

    fn launch_app(&mut self, id: AppEntryId) -> Result<(), DiagnosticEvent> {
        match self.entries.iter().find(|entry| entry.id == id) {
            Some(entry) => launch_entry(entry),
            None => Err(DiagnosticEvent::now(
                ErrorCode::ELauncherExec,
                format!("Launcher entry {} is not indexed", id.0),
                id.0.to_string(),
            )),
        }
    }

    fn reload_theme(&mut self) {
        tracing::info!("ReloadTheme command observed by backend (theme watcher owns reloads)");
    }

    fn shutdown(&mut self) {
        *self.local_shutdown = true;
    }
}

fn unique_class_name() -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("WinShellMessageWindow-{}-{unique}", std::process::id())
}

fn register_taskbar_created_message() -> u32 {
    use windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;
    use windows::core::PCWSTR;
    let wide: Vec<u16> = "TaskbarCreated"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe { RegisterWindowMessageW(PCWSTR(wide.as_ptr())) }
}

/// Entry point of the backend thread.
pub fn run_backend_loop(params: BackendLoopParams) {
    use std::mem::size_of;
    use windows::Win32::Foundation::HINSTANCE;
    use windows::Win32::Graphics::Gdi::HBRUSH;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, HCURSOR, HICON, KillTimer,
        MSG, PM_REMOVE, PeekMessageW, QS_ALLINPUT, RegisterClassExW, SetTimer, SetWindowLongPtrW,
        TranslateMessage, UnregisterClassW, WINDOW_EX_STYLE, WNDCLASS_STYLES, WNDCLASSEXW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };
    use windows::core::PCWSTR;

    let BackendLoopParams {
        config,
        channels,
        notify_ui,
        snapshot_slot,
        shutdown,
        ready_tx,
        wake_hwnd,
    } = params;

    // --- COM STA apartment -------------------------------------------------
    let _apartment = match windows_core::init_sta() {
        Ok(apartment) => apartment,
        Err(error) => {
            let _ = ready_tx.try_send(Err(DiagnosticEvent::now(
                ErrorCode::EWin32ComInit,
                format!("windows_core::init_sta failed on backend thread: {error}"),
                "backend",
            )));
            return;
        }
    };

    // --- Hidden top-level broadcast window --------------------------------
    // Unshown 0x0 WS_POPUP top-level window (not HWND_MESSAGE) so HWND_BROADCAST
    // messages (TaskbarCreated, WM_DISPLAYCHANGE, WM_POWERBROADCAST) are delivered.
    let dirty = Arc::new(AtomicU32::new(0));
    let taskbar_created_message = register_taskbar_created_message();
    let class_name = unique_class_name();
    let class_name_wide: Vec<u16> = class_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let window_title_wide: Vec<u16> = "WinShell Message Window"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hinstance = match unsafe { GetModuleHandleW(None) } {
        Ok(module) => HINSTANCE(module.0),
        Err(_) => HINSTANCE(core::ptr::null_mut()),
    };
    let window_class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: WNDCLASS_STYLES(0),
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: HICON(core::ptr::null_mut()),
        hCursor: HCURSOR(core::ptr::null_mut()),
        hbrBackground: HBRUSH(core::ptr::null_mut()),
        lpszMenuName: PCWSTR(core::ptr::null()),
        lpszClassName: PCWSTR(class_name_wide.as_ptr()),
        hIconSm: HICON(core::ptr::null_mut()),
    };
    if unsafe { RegisterClassExW(&window_class) } == 0 {
        let _ = ready_tx.try_send(Err(DiagnosticEvent::now(
            ErrorCode::EWin32ComInit,
            "RegisterClassExW failed for hidden backend message window",
            "backend",
        )));
        return;
    }
    let hwnd = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0),
            PCWSTR(class_name_wide.as_ptr()),
            PCWSTR(window_title_wide.as_ptr()),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance),
            None,
        )
    } {
        Ok(hwnd) => hwnd,
        Err(error) => {
            let _ = ready_tx.try_send(Err(DiagnosticEvent::now(
                ErrorCode::EWin32ComInit,
                format!("CreateWindowExW failed for hidden backend message window: {error}"),
                "backend",
            )));
            return;
        }
    };

    let state = Box::new(WindowState {
        dirty: Arc::clone(&dirty),
        taskbar_created_message,
    });
    let state_ptr = Box::into_raw(state);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
    }
    let hwnd_value = hwnd.0 as usize as isize;
    wake_hwnd.store(hwnd_value, Ordering::SeqCst);

    let timer_id = unsafe { SetTimer(Some(hwnd), 1, TIMER_CLOCK_TICK_MS, None) };
    let timer_installed = timer_id != 0;

    // Startup succeeded: the backend handle may now be returned to the caller.
    let _ = ready_tx.try_send(Ok(()));

    // --- Subsystems --------------------------------------------------------
    let os_caps = detect();
    let mut bar_mode = config.bar_mode;
    let mut bar_edge = config.bar_edge;
    let mut explorer_guard = ExplorerTaskbarGuard::new(config.hide_explorer_taskbar);
    let mut startup_diagnostics: Vec<DiagnosticEvent> = Vec::new();

    let hook_dirty = Arc::clone(&dirty);
    let mut poll_fallback = false;
    let event_guard = match WinEventGuard::install(move |_notice| {
        hook_dirty.fetch_or(DIRTY_WINDOWS, Ordering::SeqCst);
    }) {
        Ok(guard) => Some(guard),
        Err(diagnostic) => {
            poll_fallback = true;
            startup_diagnostics.push(diagnostic);
            None
        }
    };

    let (mut audio, audio_diagnostics) = AudioController::new(hwnd_value);
    startup_diagnostics.extend(audio_diagnostics);
    let diag_tx = channels.diag_tx.clone();

    let cache_path = default_cache_path();
    let (entries_vec, _rebuilt) =
        load_or_build_entries(cache_path.as_deref(), scan_start_menu_entries);
    let entries = Arc::new(entries_vec);
    let index = AppIndex::from_shared(Arc::clone(&entries));
    let search_worker = SearchWorker::spawn(
        channels.search_req_rx.clone(),
        channels.search_res_tx.clone(),
        index,
    );
    let icon_worker = IconWorker::spawn(
        channels.icon_req_rx.clone(),
        channels.icon_res_tx.clone(),
        channels.diag_tx.clone(),
    );

    // --- Initial snapshot --------------------------------------------------
    let mut current = ShellSnapshot::new(os_caps.build, bar_mode, bar_edge);
    current.monitors = enumerate_monitors();
    refresh_windows(&mut current);
    current.audio = audio.state();
    current.battery = read_battery_state();
    current.network = read_network_state();
    current.clock = read_clock();
    for diagnostic in startup_diagnostics {
        emit_diagnostic(diagnostic, &mut current, &diag_tx);
    }

    let mut last_published: Option<ShellSnapshot> = None;
    let mut local_shutdown = false;
    publish_if_changed(
        &mut current,
        &mut last_published,
        &snapshot_slot,
        notify_ui.as_ref(),
    );

    // --- Event loop --------------------------------------------------------
    loop {
        if shutdown.load(Ordering::SeqCst) || local_shutdown {
            break;
        }

        // Drain every queued window message (WndProc folds them into `dirty`).
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }

        let pending = dirty.swap(0, Ordering::SeqCst);

        if pending & DIRTY_COMMANDS != 0 {
            for command in channels.cmd_rx.try_iter() {
                let mut context = BackendContext {
                    audio: &mut audio,
                    entries: entries.as_slice(),
                    bar_mode: &mut bar_mode,
                    bar_edge: &mut bar_edge,
                    local_shutdown: &mut local_shutdown,
                };
                let diagnostics = dispatch(command, &mut context);
                for diagnostic in diagnostics {
                    emit_diagnostic(diagnostic, &mut current, &diag_tx);
                }
            }
            refresh_windows(&mut current);
        }
        if pending & DIRTY_WINDOWS != 0 {
            refresh_windows(&mut current);
        }
        if pending & DIRTY_MONITORS != 0 {
            current.monitors = enumerate_monitors();
        }
        let mut audio_device_refreshed = false;
        if pending & DIRTY_AUDIO_DEVICE != 0 {
            let diagnostics = audio.refresh_device();
            for diagnostic in diagnostics {
                emit_diagnostic(diagnostic, &mut current, &diag_tx);
            }
            audio_device_refreshed = true;
        }
        // In-place volume/mute read (no callback teardown) unless a device rebind already
        // refreshed the endpoint in this tick.
        if pending & DIRTY_AUDIO_VOLUME != 0 && !audio_device_refreshed {
            let diagnostics = audio.refresh_volume();
            for diagnostic in diagnostics {
                emit_diagnostic(diagnostic, &mut current, &diag_tx);
            }
        }
        if pending & DIRTY_POWER != 0 {
            current.battery = read_battery_state();
        }
        if pending & DIRTY_NETWORK != 0 {
            current.network = read_network_state();
        }
        if pending & DIRTY_CLOCK != 0 {
            current.clock = read_clock();
        }
        if pending & DIRTY_TASKBAR != 0 {
            if config.hide_explorer_taskbar {
                explorer_guard.reapply();
            }
            current.monitors = enumerate_monitors();
            refresh_windows(&mut current);
        }
        if pending & DIRTY_TIMER != 0 {
            current.clock = read_clock();
            current.battery = read_battery_state();
            current.network = read_network_state();
            // Lightweight fallback in case a display-change broadcast is missed; the
            // publish-only-on-change check dedupes unchanged topology.
            current.monitors = enumerate_monitors();
            if poll_fallback {
                refresh_windows(&mut current);
            }
        }

        // Always reflect commands that changed bar state or cached audio values.
        current.bar_mode = bar_mode;
        current.bar_edge = bar_edge;
        current.audio = audio.state();

        publish_if_changed(
            &mut current,
            &mut last_published,
            &snapshot_slot,
            notify_ui.as_ref(),
        );

        if shutdown.load(Ordering::SeqCst) || local_shutdown {
            break;
        }

        let wait_ms = if timer_installed {
            u32::MAX
        } else {
            TIMER_CLOCK_TICK_MS
        };
        let wait_result = unsafe {
            windows::Win32::UI::WindowsAndMessaging::MsgWaitForMultipleObjects(
                None,
                false,
                wait_ms,
                QS_ALLINPUT,
            )
        };
        if wait_result.0 == 258 {
            // WAIT_TIMEOUT: no WM_TIMER (timer creation failed); synthesize the tick.
            dirty.fetch_or(DIRTY_TIMER, Ordering::SeqCst);
        } else if wait_result.0 == u32::MAX {
            // WAIT_FAILED: avoid spinning and retry on the next tick.
            thread::sleep(Duration::from_millis(50));
            dirty.fetch_or(DIRTY_TIMER, Ordering::SeqCst);
        }
    }

    // --- Teardown ----------------------------------------------------------
    unsafe {
        if timer_installed {
            let _ = KillTimer(Some(hwnd), timer_id);
        }
    }
    drop(event_guard);
    drop(audio);
    drop(icon_worker);
    drop(search_worker);
    drop(explorer_guard);
    unsafe {
        let _ = DestroyWindow(hwnd);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = UnregisterClassW(PCWSTR(class_name_wide.as_ptr()), Some(hinstance));
    }
    drop(unsafe { Box::from_raw(state_ptr) });
    wake_hwnd.store(0, Ordering::SeqCst);
}
