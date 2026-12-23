//! RAII guard for out-of-context WinEvent hooks.

use shell_state::{DiagnosticEvent, ErrorCode};

/// Coarse classification of a WinEvent notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WinEventKind {
    Create,
    Destroy,
    Show,
    Hide,
    NameChange,
    Cloaked,
    Uncloaked,
    Foreground,
    MinimizeStart,
    MinimizeEnd,
    Other(u32),
}

impl WinEventKind {
    /// Classifies a raw WinEvent id.
    pub const fn from_raw(event: u32) -> Self {
        match event {
            windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_CREATE => WinEventKind::Create,
            windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_DESTROY => WinEventKind::Destroy,
            windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_SHOW => WinEventKind::Show,
            windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_HIDE => WinEventKind::Hide,
            windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_NAMECHANGE => {
                WinEventKind::NameChange
            }
            windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_CLOAKED => WinEventKind::Cloaked,
            windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_UNCLOAKED => {
                WinEventKind::Uncloaked
            }
            windows::Win32::UI::WindowsAndMessaging::EVENT_SYSTEM_FOREGROUND => {
                WinEventKind::Foreground
            }
            windows::Win32::UI::WindowsAndMessaging::EVENT_SYSTEM_MINIMIZESTART => {
                WinEventKind::MinimizeStart
            }
            windows::Win32::UI::WindowsAndMessaging::EVENT_SYSTEM_MINIMIZEEND => {
                WinEventKind::MinimizeEnd
            }
            other => WinEventKind::Other(other),
        }
    }
}

/// Event delivered to the installed handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WinEventNotice {
    pub kind: WinEventKind,
    pub hwnd: u64,
    pub raw_event: u32,
}

type Handler = std::sync::Arc<dyn Fn(WinEventNotice) + Send + Sync + 'static>;

/// Events watched by [`WinEventGuard`].
pub const WATCHED_EVENTS: [u32; 10] = [
    windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_CREATE,
    windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_DESTROY,
    windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_SHOW,
    windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_HIDE,
    windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_NAMECHANGE,
    windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_CLOAKED,
    windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_UNCLOAKED,
    windows::Win32::UI::WindowsAndMessaging::EVENT_SYSTEM_FOREGROUND,
    windows::Win32::UI::WindowsAndMessaging::EVENT_SYSTEM_MINIMIZESTART,
    windows::Win32::UI::WindowsAndMessaging::EVENT_SYSTEM_MINIMIZEEND,
];

static EVENT_HANDLER: std::sync::OnceLock<parking_lot::Mutex<Option<Handler>>> =
    std::sync::OnceLock::new();

fn handler_slot() -> &'static parking_lot::Mutex<Option<Handler>> {
    EVENT_HANDLER.get_or_init(|| parking_lot::Mutex::new(None))
}

unsafe extern "system" fn win_event_proc(
    _hook: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
    event: u32,
    hwnd: windows::Win32::Foundation::HWND,
    id_object: i32,
    id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    // Only window-level events (OBJID_WINDOW == 0, CHILDID_SELF == 0) are relevant.
    if id_object != 0 || id_child != 0 {
        return;
    }
    let handler = handler_slot().lock().clone();
    if let Some(handler) = handler {
        let notice = WinEventNotice {
            kind: WinEventKind::from_raw(event),
            hwnd: hwnd.0 as usize as u64,
            raw_event: event,
        };
        handler(notice);
    }
}

/// Owns every installed `HWINEVENTHOOK`; unhooks and clears the handler on `Drop`.
pub struct WinEventGuard {
    hooks: Vec<windows::Win32::UI::Accessibility::HWINEVENTHOOK>,
}

impl WinEventGuard {
    /// Installs `EVENT_OBJECT_*` / `EVENT_SYSTEM_*` hooks with
    /// `WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS`.
    ///
    /// Must be called on the thread that runs the Win32 message loop; the handler is
    /// invoked on that thread. Returns `E_WIN32_HOOK_INSTALL` if any hook fails.
    pub fn install(
        handler: impl Fn(WinEventNotice) + Send + Sync + 'static,
    ) -> Result<Self, DiagnosticEvent> {
        use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent};
        use windows::Win32::UI::WindowsAndMessaging::{
            WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
        };

        *handler_slot().lock() = Some(std::sync::Arc::new(handler));
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let mut hooks = Vec::with_capacity(WATCHED_EVENTS.len());
        for &event in &WATCHED_EVENTS {
            let hook =
                unsafe { SetWinEventHook(event, event, None, Some(win_event_proc), 0, 0, flags) };
            if hook.0.is_null() {
                for installed in hooks {
                    unsafe {
                        let _ = UnhookWinEvent(installed);
                    }
                }
                *handler_slot().lock() = None;
                return Err(DiagnosticEvent::now(
                    ErrorCode::EWin32HookInstall,
                    format!("SetWinEventHook failed for event 0x{event:x}; degrading to poll"),
                    format!("0x{event:x}"),
                ));
            }
            hooks.push(hook);
        }
        Ok(Self { hooks })
    }

    /// Number of installed hooks.
    pub fn hook_count(&self) -> usize {
        self.hooks.len()
    }
}

impl Drop for WinEventGuard {
    fn drop(&mut self) {
        use windows::Win32::UI::Accessibility::UnhookWinEvent;
        *handler_slot().lock() = None;
        for hook in self.hooks.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
        }
    }
}

/// Parses the supported `v0.1.0` hotkeys into `(modifiers, virtual-key)`.
pub fn parse_hotkey(
    hotkey: &str,
) -> Option<(
    windows::Win32::UI::Input::KeyboardAndMouse::HOT_KEY_MODIFIERS,
    u32,
)> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VK_SPACE,
    };
    match hotkey {
        "Alt+Space" => Some((
            HOT_KEY_MODIFIERS(MOD_ALT.0 | MOD_NOREPEAT.0),
            VK_SPACE.0 as u32,
        )),
        "Ctrl+Space" => Some((
            HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_NOREPEAT.0),
            VK_SPACE.0 as u32,
        )),
        _ => None,
    }
}

/// Global hotkey listener backed by a dedicated message-loop thread using `RegisterHotKey`.
pub struct HotkeyListener {
    thread_id: u32,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl HotkeyListener {
    /// Registers `hotkey` (`"Alt+Space"` or `"Ctrl+Space"`) and invokes `on_hotkey` whenever
    /// the chord is pressed. Returns `E_WIN32_HOOK_INSTALL` when registration fails.
    pub fn register(
        hotkey: &str,
        on_hotkey: impl Fn() + Send + 'static,
    ) -> Result<Self, DiagnosticEvent> {
        use crossbeam_channel::{RecvTimeoutError, bounded};
        use std::thread;
        use std::time::Duration;
        use windows::Win32::System::Threading::GetCurrentThreadId;
        use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
        use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_APP, WM_HOTKEY};

        const HOTKEY_ID: i32 = 0x5753;
        const STOP_MESSAGE: u32 = WM_APP + 0x40;

        let Some((modifiers, virtual_key)) = parse_hotkey(hotkey) else {
            return Err(DiagnosticEvent::now(
                ErrorCode::EConfigParse,
                format!("Unsupported launcher hotkey '{hotkey}'"),
                "hotkey",
            ));
        };

        let (ready_tx, ready_rx) = bounded::<Result<u32, DiagnosticEvent>>(1);
        let hotkey_label = hotkey.to_string();
        let thread = thread::Builder::new()
            .name("winshell-hotkey".to_string())
            .spawn(move || {
                let registered = unsafe { RegisterHotKey(None, HOTKEY_ID, modifiers, virtual_key) };
                if let Err(error) = registered {
                    let _ = ready_tx.try_send(Err(DiagnosticEvent::now(
                        ErrorCode::EWin32HookInstall,
                        format!("RegisterHotKey failed for '{hotkey_label}': {error}"),
                        "hotkey",
                    )));
                    return;
                }
                let thread_id = unsafe { GetCurrentThreadId() };
                let _ = ready_tx.try_send(Ok(thread_id));

                let mut message = MSG::default();
                loop {
                    let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
                    if result.0 <= 0 {
                        break;
                    }
                    if message.message == WM_HOTKEY && message.wParam.0 as i32 == HOTKEY_ID {
                        on_hotkey();
                    } else if message.message == STOP_MESSAGE {
                        break;
                    }
                }
                unsafe {
                    let _ = UnregisterHotKey(None, HOTKEY_ID);
                }
            })
            .map_err(|error| {
                DiagnosticEvent::now(
                    ErrorCode::EWin32HookInstall,
                    format!("Failed to spawn hotkey thread: {error}"),
                    "hotkey",
                )
            })?;

        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(thread_id)) => Ok(Self {
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(diagnostic)) => {
                let _ = thread.join();
                Err(diagnostic)
            }
            Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => {
                // The thread never reported a thread id; drop our handle and report failure.
                // (The thread's own GetMessage loop exits if registration failed.)
                Err(DiagnosticEvent::now(
                    ErrorCode::EWin32HookInstall,
                    "Hotkey thread did not acknowledge registration in time",
                    "hotkey",
                ))
            }
        }
    }
}

impl Drop for HotkeyListener {
    fn drop(&mut self) {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_APP};
        const STOP_MESSAGE: u32 = WM_APP + 0x40;
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, STOP_MESSAGE, WPARAM(0), LPARAM(0));
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
