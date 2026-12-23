//! AppBar registration (`SHAppBarMessage`), overlay window styles, subclassed `WndProc`
//! handling for `ABN_POSCHANGED` / `ABN_FULLSCREENAPP`, and raw show/hide helpers.

use parking_lot::Mutex;
use shell_state::{BarEdge, DiagnosticEvent, ErrorCode};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, OnceLock};

/// Callback message the shell sends to the appbar window (ABN_* notifications).
pub const APPBAR_CALLBACK_MESSAGE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 3;

/// Extracts the Win32 `HWND` from a GPUI window via `raw_window_handle::HasWindowHandle`.
///
/// Note: `gpui::Window::window_handle()` returns `AnyWindowHandle`; the trait method must be
/// called explicitly to obtain the raw Win32 handle.
pub fn extract_hwnd(window: &gpui::Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
        _ => None,
    }
}

type WakeCallback = Arc<dyn Fn() + Send + Sync>;

struct AppBarShared {
    original_wndproc: AtomicIsize,
    pos_changed: AtomicBool,
    fullscreen_occluded: AtomicBool,
    /// Non-blocking wake callback invoked on ABN_POSCHANGED / ABN_FULLSCREENAPP.
    wake: Mutex<Option<WakeCallback>>,
}

static APPBAR_REGISTRY: OnceLock<Mutex<HashMap<isize, Arc<AppBarShared>>>> = OnceLock::new();

fn registry() -> &'static Mutex<HashMap<isize, Arc<AppBarShared>>> {
    APPBAR_REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

unsafe extern "system" fn appbar_subclass_proc(
    hwnd: windows::Win32::Foundation::HWND,
    message: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::Shell::{ABN_FULLSCREENAPP, ABN_POSCHANGED};
    use windows::Win32::UI::WindowsAndMessaging::{CallWindowProcW, DefWindowProcW, WNDPROC};

    let key = hwnd.0 as usize as isize;
    let shared = registry().lock().get(&key).cloned();
    let Some(shared) = shared else {
        // SAFETY: forwarding an unmodified message to the default window procedure.
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };

    if message == APPBAR_CALLBACK_MESSAGE {
        let mut notified = false;
        match wparam.0 as u32 {
            ABN_POSCHANGED => {
                shared.pos_changed.store(true, Ordering::SeqCst);
                notified = true;
            }
            ABN_FULLSCREENAPP => {
                let occluded = lparam.0 != 0;
                shared.fullscreen_occluded.store(occluded, Ordering::SeqCst);
                // A hidden GPUI window does not render, so apply show/hide immediately and
                // queue a position re-sync for the next frame after it becomes visible.
                shared.pos_changed.store(true, Ordering::SeqCst);
                if occluded {
                    hide_window(key);
                } else {
                    show_window_no_activate(key);
                }
                notified = true;
            }
            _ => {}
        }
        if notified {
            // Clone the callback and release the lock before invoking it (non-blocking).
            let wake = shared.wake.lock().clone();
            if let Some(wake) = wake {
                wake();
            }
        }
        return windows::Win32::Foundation::LRESULT(0);
    }

    let original = shared.original_wndproc.load(Ordering::SeqCst);
    if original != 0 {
        let previous: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(original) };
        // SAFETY: `previous` is the window procedure returned by GetWindowLongPtrW.
        return unsafe { CallWindowProcW(previous, hwnd, message, wparam, lparam) };
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn raw_hwnd(value: isize) -> windows::Win32::Foundation::HWND {
    windows::Win32::Foundation::HWND(value as usize as *mut core::ffi::c_void)
}

fn edge_to_abe(edge: BarEdge) -> u32 {
    use windows::Win32::UI::Shell::{ABE_BOTTOM, ABE_TOP};
    match edge {
        BarEdge::Top => ABE_TOP,
        BarEdge::Bottom => ABE_BOTTOM,
    }
}

/// Applies `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST` and keeps the window topmost.
pub fn apply_overlay_window_styles(hwnd: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SET_WINDOW_POS_FLAGS, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };
    if hwnd == 0 {
        return;
    }
    let handle = raw_hwnd(hwnd);
    let current = unsafe { GetWindowLongPtrW(handle, GWL_EXSTYLE) };
    let wanted = (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOPMOST.0) as isize;
    if (current & wanted) != wanted {
        unsafe {
            SetWindowLongPtrW(handle, GWL_EXSTYLE, current | wanted);
        }
    }
    let flags =
        SET_WINDOW_POS_FLAGS(SWP_NOMOVE.0 | SWP_NOSIZE.0 | SWP_NOACTIVATE.0 | SWP_FRAMECHANGED.0);
    unsafe {
        let _ = SetWindowPos(handle, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
    }
}

/// Applies `WS_EX_TOOLWINDOW | WS_EX_TOPMOST` for the launcher window and explicitly clears
/// `WS_EX_NOACTIVATE` so the overlay can receive keyboard focus.
pub fn apply_launcher_window_styles(hwnd: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SET_WINDOW_POS_FLAGS, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };
    if hwnd == 0 {
        return;
    }
    let handle = raw_hwnd(hwnd);
    let current = unsafe { GetWindowLongPtrW(handle, GWL_EXSTYLE) };
    let wanted = (WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0) as isize;
    let cleared = WS_EX_NOACTIVATE.0 as isize;
    let updated = (current | wanted) & !cleared;
    if updated != current {
        unsafe {
            SetWindowLongPtrW(handle, GWL_EXSTYLE, updated);
        }
    }
    let flags =
        SET_WINDOW_POS_FLAGS(SWP_NOMOVE.0 | SWP_NOSIZE.0 | SWP_NOACTIVATE.0 | SWP_FRAMECHANGED.0);
    unsafe {
        let _ = SetWindowPos(handle, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
    }
}

/// Shows a hidden launcher window with `SW_SHOW` and re-asserts topmost Z-order so it can be
/// activated and receive keyboard input.
pub fn show_window_activate(hwnd: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, SET_WINDOW_POS_FLAGS, SW_SHOW, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        ShowWindow,
    };
    if hwnd == 0 {
        return;
    }
    unsafe {
        let _ = ShowWindow(raw_hwnd(hwnd), SW_SHOW);
        let _ = SetWindowPos(
            raw_hwnd(hwnd),
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SET_WINDOW_POS_FLAGS(SWP_NOMOVE.0 | SWP_NOSIZE.0),
        );
    }
}

/// Shows a hidden window without activating it and re-asserts topmost Z-order.
pub fn show_window_no_activate(hwnd: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, SET_WINDOW_POS_FLAGS, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SetWindowPos, ShowWindow,
    };
    if hwnd == 0 {
        return;
    }
    unsafe {
        let _ = ShowWindow(raw_hwnd(hwnd), SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            raw_hwnd(hwnd),
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SET_WINDOW_POS_FLAGS(SWP_NOMOVE.0 | SWP_NOSIZE.0 | SWP_NOACTIVATE.0),
        );
    }
}

/// Hides a window (`SW_HIDE`).
pub fn hide_window(hwnd: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
    if hwnd == 0 {
        return;
    }
    unsafe {
        let _ = ShowWindow(raw_hwnd(hwnd), SW_HIDE);
    }
}

/// Owns the `SHAppBarMessage` registration for one bar window.
pub struct AppBarController {
    hwnd: isize,
    edge: BarEdge,
    height_px: i32,
    monitor_bounds: (i32, i32, i32, i32),
    shared: Arc<AppBarShared>,
    registered: bool,
}

impl AppBarController {
    /// Registers `hwnd` as an appbar docked to `edge` with physical thickness `height_px`.
    ///
    /// Returns `E_WIN32_APPBAR_REGISTER` when `SHAppBarMessage(ABM_NEW)` fails; the caller
    /// must then fall back to `BarMode::Overlay` without retaining the controller.
    pub fn register(
        hwnd: isize,
        edge: BarEdge,
        height_px: i32,
        monitor_bounds: (i32, i32, i32, i32),
    ) -> Result<Self, DiagnosticEvent> {
        use std::mem::size_of;
        use windows::Win32::Foundation::LPARAM;
        use windows::Win32::UI::Shell::{ABM_NEW, APPBARDATA, SHAppBarMessage};
        use windows::Win32::UI::WindowsAndMessaging::{
            GWLP_WNDPROC, GetWindowLongPtrW, SetWindowLongPtrW,
        };

        let fail = |detail: &str| {
            DiagnosticEvent::now(
                ErrorCode::EWin32AppbarRegister,
                format!("{detail}; falling back to Overlay mode"),
                hwnd.to_string(),
            )
        };
        if hwnd == 0 {
            return Err(fail("SHAppBarMessage(ABM_NEW) skipped: invalid HWND"));
        }
        apply_overlay_window_styles(hwnd);

        let (left, top, right, bottom) = monitor_bounds;
        let mut data = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: raw_hwnd(hwnd),
            uCallbackMessage: APPBAR_CALLBACK_MESSAGE,
            uEdge: edge_to_abe(edge),
            rc: windows::Win32::Foundation::RECT {
                left,
                top,
                right,
                bottom,
            },
            lParam: LPARAM(0),
        };
        let registered = unsafe { SHAppBarMessage(ABM_NEW, &mut data) };
        if registered == 0 {
            return Err(fail("SHAppBarMessage(ABM_NEW) failed"));
        }

        let shared = Arc::new(AppBarShared {
            original_wndproc: AtomicIsize::new(0),
            pos_changed: AtomicBool::new(false),
            fullscreen_occluded: AtomicBool::new(false),
            wake: Mutex::new(None),
        });
        let original = unsafe { GetWindowLongPtrW(raw_hwnd(hwnd), GWLP_WNDPROC) };
        shared.original_wndproc.store(original, Ordering::SeqCst);
        registry().lock().insert(hwnd, Arc::clone(&shared));
        let subclass_ptr = appbar_subclass_proc as *const () as isize;
        unsafe {
            SetWindowLongPtrW(raw_hwnd(hwnd), GWLP_WNDPROC, subclass_ptr);
        }

        let controller = Self {
            hwnd,
            edge,
            height_px: height_px.max(1),
            monitor_bounds,
            shared,
            registered: true,
        };
        controller.apply_position();
        Ok(controller)
    }

    /// Installs a non-blocking wake callback invoked from the subclassed `WndProc` whenever
    /// `ABN_POSCHANGED` or `ABN_FULLSCREENAPP` arrives, so the UI thread runs `sync_appbar`
    /// immediately instead of waiting for an unrelated tick.
    pub fn set_wake_callback(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        *self.shared.wake.lock() = Some(wake);
    }

    /// Whether `ABN_POSCHANGED` arrived since the last call.
    pub fn take_pos_changed(&self) -> bool {
        self.shared.pos_changed.swap(false, Ordering::SeqCst)
    }

    /// Latest `ABN_FULLSCREENAPP` state (`lparam != 0` means a fullscreen app is active).
    pub fn fullscreen_occluded(&self) -> bool {
        self.shared.fullscreen_occluded.load(Ordering::SeqCst)
    }

    /// Updates the monitor rectangle (physical pixels) and re-applies the appbar position.
    pub fn update_monitor_bounds(&mut self, monitor_bounds: (i32, i32, i32, i32)) {
        if self.monitor_bounds != monitor_bounds {
            self.monitor_bounds = monitor_bounds;
            self.apply_position();
        }
    }

    /// Re-queries and re-applies the appbar reservation (`ABM_QUERYPOS` + `ABM_SETPOS`).
    pub fn apply_position(&self) {
        use std::mem::size_of;
        use windows::Win32::Foundation::{LPARAM, RECT};
        use windows::Win32::UI::Shell::{ABM_QUERYPOS, ABM_SETPOS, APPBARDATA, SHAppBarMessage};
        use windows::Win32::UI::WindowsAndMessaging::{
            HWND_TOPMOST, SET_WINDOW_POS_FLAGS, SWP_NOACTIVATE, SetWindowPos,
        };

        let (left, top, right, bottom) = self.monitor_bounds;
        let mut data = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: raw_hwnd(self.hwnd),
            uCallbackMessage: APPBAR_CALLBACK_MESSAGE,
            uEdge: edge_to_abe(self.edge),
            rc: RECT {
                left,
                top,
                right,
                bottom,
            },
            lParam: LPARAM(0),
        };
        reserve_strip(&mut data.rc, self.edge, self.height_px);
        unsafe {
            let _ = SHAppBarMessage(ABM_QUERYPOS, &mut data);
        }
        // Re-assert the thickness after the shell adjusted the rect for other appbars.
        reserve_strip(&mut data.rc, self.edge, self.height_px);
        unsafe {
            let _ = SHAppBarMessage(ABM_SETPOS, &mut data);
        }
        let rc = data.rc;
        let width = (rc.right - rc.left).max(1);
        let height = (rc.bottom - rc.top).max(1);
        unsafe {
            let _ = SetWindowPos(
                raw_hwnd(self.hwnd),
                Some(HWND_TOPMOST),
                rc.left,
                rc.top,
                width,
                height,
                SET_WINDOW_POS_FLAGS(SWP_NOACTIVATE.0),
            );
        }
    }

    /// Hides the bar while a fullscreen app is active and restores it afterwards.
    pub fn sync_fullscreen_visibility(&self, occluded: bool) {
        if occluded {
            hide_window(self.hwnd);
        } else {
            show_window_no_activate(self.hwnd);
            self.apply_position();
        }
    }
}

fn reserve_strip(rect: &mut windows::Win32::Foundation::RECT, edge: BarEdge, height_px: i32) {
    match edge {
        BarEdge::Top => rect.bottom = rect.top + height_px,
        BarEdge::Bottom => rect.top = rect.bottom - height_px,
    }
}

impl Drop for AppBarController {
    fn drop(&mut self) {
        use std::mem::size_of;
        use windows::Win32::Foundation::LPARAM;
        use windows::Win32::UI::Shell::{ABM_REMOVE, APPBARDATA, SHAppBarMessage};
        use windows::Win32::UI::WindowsAndMessaging::{GWLP_WNDPROC, SetWindowLongPtrW};

        if self.registered {
            let mut data = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                hWnd: raw_hwnd(self.hwnd),
                uCallbackMessage: APPBAR_CALLBACK_MESSAGE,
                uEdge: edge_to_abe(self.edge),
                rc: Default::default(),
                lParam: LPARAM(0),
            };
            unsafe {
                let _ = SHAppBarMessage(ABM_REMOVE, &mut data);
            }
            self.registered = false;
        }
        registry().lock().remove(&self.hwnd);
        let original = self.shared.original_wndproc.load(Ordering::SeqCst);
        if original != 0 {
            unsafe {
                SetWindowLongPtrW(raw_hwnd(self.hwnd), GWLP_WNDPROC, original);
            }
        }
    }
}
