//! Public backend handle and single-snapshot capture for `--dump-snapshot`.

use crate::message_loop::{BackendLoopParams, WM_APP_CMD_WAKE, run_backend_loop};
use crossbeam_channel::{Sender, bounded};
use parking_lot::Mutex;
use shell_state::{
    DiagnosticEvent, ErrorCode, ShellChannels, ShellCommand, ShellConfig, ShellSnapshot,
    create_channels,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Timeout for waiting on the backend thread's startup handshake / first snapshot.
pub const BACKEND_START_TIMEOUT: Duration = Duration::from_secs(5);

/// Handle to the running Win32 backend thread.
pub struct Win32BackendHandle {
    thread: Option<JoinHandle<()>>,
    cmd_tx: Sender<ShellCommand>,
    wake_hwnd: Arc<AtomicIsize>,
    shutdown: Arc<AtomicBool>,
    snapshot_slot: Arc<Mutex<Arc<ShellSnapshot>>>,
}

impl Win32BackendHandle {
    /// Latest published snapshot.
    pub fn latest_snapshot(&self) -> Arc<ShellSnapshot> {
        Arc::clone(&self.snapshot_slot.lock())
    }

    /// Sends a bounded command and wakes the backend loop.
    ///
    /// Returns the command back when the queue is full or disconnected so callers can emit
    /// `E_WIN32_QUEUE_FULL`.
    pub fn send_command(&self, command: ShellCommand) -> Result<(), ShellCommand> {
        match self.cmd_tx.try_send(command) {
            Ok(()) => {
                self.wake();
                Ok(())
            }
            Err(crossbeam_channel::TrySendError::Full(command)) => Err(command),
            Err(crossbeam_channel::TrySendError::Disconnected(command)) => Err(command),
        }
    }

    /// Posts `WM_APP_CMD_WAKE` to the hidden message window.
    pub fn wake(&self) {
        let hwnd_value = self.wake_hwnd.load(Ordering::SeqCst);
        if hwnd_value == 0 {
            return;
        }
        let hwnd = windows::Win32::Foundation::HWND(hwnd_value as usize as *mut core::ffi::c_void);
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(hwnd),
                WM_APP_CMD_WAKE,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
        }
    }

    /// Requests shutdown, wakes the backend thread, joins it, and restores Explorer's taskbar.
    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.wake();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Win32BackendHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Starts the backend thread and waits for COM/apartment + message-window initialization.
pub fn start(
    config: ShellConfig,
    channels: ShellChannels,
    notify_ui: Arc<dyn Fn() + Send + Sync>,
) -> Result<Win32BackendHandle, DiagnosticEvent> {
    let (ready_tx, ready_rx) = bounded::<Result<(), DiagnosticEvent>>(1);
    let snapshot_slot = Arc::new(Mutex::new(Arc::new(ShellSnapshot::new(
        0,
        config.bar_mode,
        config.bar_edge,
    ))));
    let shutdown = Arc::new(AtomicBool::new(false));
    let wake_hwnd = Arc::new(AtomicIsize::new(0));

    let params = BackendLoopParams {
        config,
        channels: channels.clone(),
        notify_ui,
        snapshot_slot: Arc::clone(&snapshot_slot),
        shutdown: Arc::clone(&shutdown),
        ready_tx,
        wake_hwnd: Arc::clone(&wake_hwnd),
    };

    let thread = thread::Builder::new()
        .name("winshell-backend".to_string())
        .spawn(move || run_backend_loop(params))
        .map_err(|error| {
            DiagnosticEvent::now(
                ErrorCode::EWin32ComInit,
                format!("Failed to spawn backend thread: {error}"),
                "backend",
            )
        })?;

    match ready_rx.recv_timeout(BACKEND_START_TIMEOUT) {
        Ok(Ok(())) => Ok(Win32BackendHandle {
            thread: Some(thread),
            cmd_tx: channels.cmd_tx.clone(),
            wake_hwnd,
            shutdown,
            snapshot_slot,
        }),
        Ok(Err(diagnostic)) => {
            let _ = thread.join();
            Err(diagnostic)
        }
        Err(_) => {
            // Timed out waiting for startup: request shutdown and report.
            shutdown.store(true, Ordering::SeqCst);
            let hwnd_value = wake_hwnd.load(Ordering::SeqCst);
            if hwnd_value != 0 {
                let hwnd =
                    windows::Win32::Foundation::HWND(hwnd_value as usize as *mut core::ffi::c_void);
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(hwnd),
                        WM_APP_CMD_WAKE,
                        windows::Win32::Foundation::WPARAM(0),
                        windows::Win32::Foundation::LPARAM(0),
                    );
                }
            }
            Err(DiagnosticEvent::now(
                ErrorCode::EWin32ComInit,
                "Backend thread did not acknowledge startup within 5 seconds",
                "backend",
            ))
        }
    }
}

/// Starts the backend, captures the first published snapshot, and shuts down cleanly.
pub fn capture_single_snapshot(config: &ShellConfig) -> Result<ShellSnapshot, DiagnosticEvent> {
    let channels = create_channels();
    let (published_tx, published_rx) = bounded::<()>(1);
    let notify_ui: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        let _ = published_tx.try_send(());
    });

    let mut handle = start(config.clone(), channels, notify_ui)?;
    let first_publish = published_rx.recv_timeout(BACKEND_START_TIMEOUT);
    let snapshot = handle.latest_snapshot();
    handle.shutdown();
    first_publish.map_err(|_| {
        DiagnosticEvent::now(
            ErrorCode::EWin32ComInit,
            "Backend did not publish an initial snapshot within 5 seconds",
            "backend",
        )
    })?;
    Ok((*snapshot).clone())
}

/// Serializes a snapshot for `--dump-snapshot`.
pub fn snapshot_to_json(snapshot: &ShellSnapshot) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(snapshot)
}
