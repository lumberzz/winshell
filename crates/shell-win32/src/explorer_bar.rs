//! Explorer taskbar (`Shell_TrayWnd` / `Shell_SecondaryTrayWnd`) hide/restore guard.

/// Hides Explorer's taskbar windows while alive (when opted in) and restores them on `Drop`.
pub struct ExplorerTaskbarGuard {
    hide: bool,
    hidden: Vec<isize>,
}

impl ExplorerTaskbarGuard {
    /// Creates a guard; when `hide` is true, currently existing Explorer taskbars are hidden.
    pub fn new(hide: bool) -> Self {
        let mut guard = Self {
            hide,
            hidden: Vec::new(),
        };
        if hide {
            guard.hide_now();
        }
        guard
    }

    /// Whether this guard is responsible for hiding the taskbar.
    pub fn is_hiding(&self) -> bool {
        self.hide
    }

    /// Hides every Explorer taskbar window currently on screen.
    /// Re-invoked on `TaskbarCreated` so an Explorer restart stays hidden.
    pub fn hide_now(&mut self) {
        if !self.hide {
            return;
        }
        let hidden = set_explorer_taskbar_visible(false);
        self.hidden = hidden;
    }

    /// Re-applies the hide state after Explorer restarts (`TaskbarCreated`).
    pub fn reapply(&mut self) {
        self.hide_now();
    }

    /// Restores every hidden Explorer taskbar window.
    pub fn restore(&mut self) {
        self.hidden.clear();
        restore_explorer_taskbar();
    }
}

impl Drop for ExplorerTaskbarGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Shows every Explorer taskbar window (safe to call even if nothing was hidden).
pub fn restore_explorer_taskbar() {
    let _ = set_explorer_taskbar_visible(true);
}

/// Shows or hides Explorer taskbar windows; returns the affected `HWND` values as `isize`.
#[cfg(windows)]
pub fn set_explorer_taskbar_visible(visible: bool) -> Vec<isize> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, IsWindowVisible, SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow,
    };

    struct Ctx {
        visible: bool,
        affected: Vec<isize>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        let context = unsafe { &mut *(lparam.0 as *mut Ctx) };
        let mut buffer = [0u16; 64];
        let len = unsafe { GetClassNameW(hwnd, &mut buffer) };
        if len > 0 {
            let class_name = String::from_utf16_lossy(&buffer[..len as usize]);
            let is_tray = class_name.eq_ignore_ascii_case("Shell_TrayWnd")
                || class_name.eq_ignore_ascii_case("Shell_SecondaryTrayWnd");
            if is_tray {
                unsafe {
                    if context.visible {
                        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    } else if IsWindowVisible(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
                context.affected.push(hwnd.0 as usize as isize);
            }
        }
        windows::core::BOOL(1)
    }

    let mut context = Ctx {
        visible,
        affected: Vec::new(),
    };
    let context_ptr = &mut context as *mut Ctx;
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(context_ptr as isize));
    }
    context.affected
}

/// Non-Windows stub returning no affected windows.
#[cfg(not(windows))]
pub fn set_explorer_taskbar_visible(_visible: bool) -> Vec<isize> {
    Vec::new()
}
