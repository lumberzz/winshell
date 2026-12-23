//! Taskbar window eligibility filter and Windows window/monitor enumeration.

use shell_state::{
    IconKey, MonitorId, MonitorInfo, RectPx, WindowFlags, WindowHandle, WindowInfo, WindowKey,
};
use smol_str::SmolStr;

/// Raw per-window properties gathered before applying taskbar eligibility rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RawWindowProps {
    pub is_visible: bool,
    pub is_cloaked: bool,
    pub has_toolwindow: bool,
    pub has_appwindow: bool,
    pub has_owner: bool,
    pub has_title: bool,
    pub is_shell_window: bool,
    pub is_self_process: bool,
}

/// Standard Windows taskbar eligibility rules, kept pure for cross-platform testing.
///
/// A window is eligible when it is visible, not cloaked (DWM), not a shell window,
/// owned by another process, has a non-empty title, has no owner, and is not a
/// `WS_EX_TOOLWINDOW` window without `WS_EX_APPWINDOW`.
pub fn is_taskbar_eligible(props: &RawWindowProps) -> bool {
    if !props.is_visible
        || props.is_cloaked
        || props.is_self_process
        || props.is_shell_window
        || props.has_owner
        || !props.has_title
    {
        return false;
    }
    if props.has_toolwindow && !props.has_appwindow {
        return false;
    }
    true
}

/// Pure helper mirroring the `WindowKey` identity checks used by focus/close paths.
pub fn identity_matches(key: &WindowKey, pid: u32, created_filetime: u64) -> bool {
    key.pid == pid && key.created_filetime == created_filetime
}

#[cfg(windows)]
mod platform {
    use super::*;
    use crate::focus::process_creation_filetime;
    use core::ffi::c_void;
    use std::mem::size_of;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
        MONITORINFOEXW, MonitorFromWindow,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetWindow,
        GetWindowLongW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed,
        MONITORINFOF_PRIMARY, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_GETTEXT, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW,
    };
    use windows::core::PWSTR;

    const MAX_TITLE_CHARS: usize = 256;
    const MAX_CLASS_CHARS: usize = 128;
    const MAX_PATH_CHARS: usize = 1024;

    struct EnumContext {
        windows: Vec<WindowInfo>,
        next_rank: u32,
        self_pid: u32,
        foreground: HWND,
    }

    /// Enumerates taskbar-eligible top-level windows sorted by `z_order_rank` ascending.
    pub fn enumerate_windows() -> Vec<WindowInfo> {
        let self_pid = std::process::id();
        let foreground = unsafe { GetForegroundWindow() };
        let mut context = EnumContext {
            windows: Vec::new(),
            next_rank: 0,
            self_pid,
            foreground,
        };
        let context_ptr = &mut context as *mut EnumContext;
        unsafe {
            let _ = EnumWindows(Some(enum_windows_proc), LPARAM(context_ptr as isize));
        }
        context.windows.sort_by(|left, right| {
            left.z_order_rank
                .cmp(&right.z_order_rank)
                .then_with(|| left.key.hwnd.0.cmp(&right.key.hwnd.0))
        });
        context.windows
    }

    unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        let context = unsafe { &mut *(lparam.0 as *mut EnumContext) };
        if let Some(info) = unsafe { inspect_window(hwnd, context) } {
            context.windows.push(info);
        }
        windows::core::BOOL(1)
    }

    unsafe fn inspect_window(hwnd: HWND, context: &mut EnumContext) -> Option<WindowInfo> {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return None;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 {
                return None;
            }

            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let has_toolwindow = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
            let has_appwindow = (ex_style & WS_EX_APPWINDOW.0) != 0;
            let has_owner = GetWindow(hwnd, GW_OWNER).is_ok();
            let class_name = window_class_name(hwnd);
            let is_shell_window = is_shell_class(&class_name);
            let is_self_process = pid == context.self_pid;

            let title = window_title(hwnd);
            let has_title = !title.is_empty();
            let is_cloaked = is_window_cloaked(hwnd);

            let props = RawWindowProps {
                is_visible: true,
                is_cloaked,
                has_toolwindow,
                has_appwindow,
                has_owner,
                has_title,
                is_shell_window,
                is_self_process,
            };
            if !is_taskbar_eligible(&props) {
                return None;
            }

            let created_filetime = process_creation_filetime(pid)?;
            let exe_path = process_image_path(pid).unwrap_or_default();

            let mut flags = WindowFlags::empty();
            if hwnd == context.foreground {
                flags |= WindowFlags::ACTIVE;
            }
            if IsIconic(hwnd).as_bool() {
                flags |= WindowFlags::MINIMIZED;
            }
            if IsZoomed(hwnd).as_bool() {
                flags |= WindowFlags::MAXIMIZED;
            }

            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let monitor_id = MonitorId(monitor.0 as usize as u64);
            let rank = context.next_rank;
            context.next_rank = context.next_rank.saturating_add(1);

            Some(WindowInfo {
                key: WindowKey::new(WindowHandle(hwnd.0 as usize as u64), pid, created_filetime),
                title: SmolStr::new(title),
                icon_key: IconKey::from_path(&exe_path),
                exe_path: SmolStr::new(exe_path),
                monitor_id,
                flags,
                z_order_rank: rank,
            })
        }
    }

    fn window_title(hwnd: HWND) -> String {
        let mut buffer = [0u16; MAX_TITLE_CHARS];
        let mut copied: usize = 0;
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETTEXT,
                WPARAM(buffer.len()),
                LPARAM(buffer.as_mut_ptr() as isize),
                SMTO_ABORTIFHUNG,
                50,
                Some(&mut copied),
            )
        };
        if ok.0 == 0 || copied == 0 {
            return String::new();
        }
        let len = copied.min(buffer.len());
        String::from_utf16_lossy(&buffer[..len])
    }

    fn window_class_name(hwnd: HWND) -> String {
        let mut buffer = [0u16; MAX_CLASS_CHARS];
        let len = unsafe { GetClassNameW(hwnd, &mut buffer) };
        if len <= 0 {
            return String::new();
        }
        let len = (len as usize).min(buffer.len());
        String::from_utf16_lossy(&buffer[..len])
    }

    fn is_shell_class(class_name: &str) -> bool {
        const SHELL_CLASSES: [&str; 4] = [
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            "Progman",
            "WorkerW",
        ];
        SHELL_CLASSES
            .iter()
            .any(|class| class_name.eq_ignore_ascii_case(class))
    }

    fn is_window_cloaked(hwnd: HWND) -> bool {
        let mut cloaked: u32 = 0;
        let result = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut c_void,
                size_of::<u32>() as u32,
            )
        };
        result.is_ok() && cloaked != 0
    }

    fn process_image_path(pid: u32) -> Option<String> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buffer = [0u16; MAX_PATH_CHARS];
            let mut size = buffer.len() as u32;
            let result = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut size,
            );
            let _ = CloseHandle(handle);
            result.ok()?;
            let len = (size as usize).min(buffer.len());
            if len == 0 {
                return None;
            }
            Some(String::from_utf16_lossy(&buffer[..len]))
        }
    }

    struct MonitorContext {
        monitors: Vec<MonitorInfo>,
    }

    /// Enumerates display monitors sorted by `is_primary` descending, then `id` ascending.
    pub fn enumerate_monitors() -> Vec<MonitorInfo> {
        let mut context = MonitorContext {
            monitors: Vec::new(),
        };
        let context_ptr = &mut context as *mut MonitorContext;
        unsafe {
            let _ =
                EnumDisplayMonitors(None, None, Some(monitor_proc), LPARAM(context_ptr as isize));
        }
        context.monitors.sort_by(|left, right| {
            right
                .is_primary
                .cmp(&left.is_primary)
                .then_with(|| left.id.0.cmp(&right.id.0))
        });
        context.monitors
    }

    unsafe extern "system" fn monitor_proc(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        lparam: LPARAM,
    ) -> windows::core::BOOL {
        let context = unsafe { &mut *(lparam.0 as *mut MonitorContext) };
        if let Some(info) = unsafe { inspect_monitor(hmonitor) } {
            context.monitors.push(info);
        }
        windows::core::BOOL(1)
    }

    unsafe fn inspect_monitor(hmonitor: HMONITOR) -> Option<MonitorInfo> {
        unsafe {
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if !GetMonitorInfoW(hmonitor, &mut info.monitorInfo).as_bool() {
                return None;
            }
            let name_len = info
                .szDevice
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(info.szDevice.len());
            let device_name = String::from_utf16_lossy(&info.szDevice[..name_len]);

            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            let dpi_ok =
                GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok();
            let dpi_scale = if dpi_ok && dpi_x > 0 {
                dpi_x as f32 / 96.0
            } else {
                1.0
            };

            let to_rect = |rect: RECT| RectPx::new(rect.left, rect.top, rect.right, rect.bottom);
            Some(MonitorInfo {
                id: MonitorId(hmonitor.0 as usize as u64),
                device_name: SmolStr::new(device_name),
                bounds: to_rect(info.monitorInfo.rcMonitor),
                work_area: to_rect(info.monitorInfo.rcWork),
                dpi_scale,
                is_primary: (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0,
            })
        }
    }
}

#[cfg(windows)]
pub use platform::{enumerate_monitors, enumerate_windows};
