//! DWM system-backdrop adapter (Win11 `DWMWA_SYSTEMBACKDROP_TYPE`, Win10 fallback flag).

use shell_state::BackdropKind;
use shell_win32::OsCapabilities;

/// Applies the theme backdrop to `hwnd`.
///
/// - Windows 11 build `>= 22621`: sets `DWMWA_SYSTEMBACKDROP_TYPE` to
///   `DWMSBT_MAINWINDOW` (Mica), `DWMSBT_TRANSIENTWINDOW` (Acrylic), or `DWMSBT_NONE`.
/// - Windows 10 22H2 (build `19045`) and earlier: no DWM backdrop API call is made; returns
///   `true` so the caller can fall back to a solid translucent alpha fill.
///
/// Returns `true` when the solid translucent fallback should be used.
pub fn apply_backdrop(hwnd: isize, backdrop: BackdropKind, os_caps: OsCapabilities) -> bool {
    if hwnd == 0 {
        return backdrop != BackdropKind::None && !os_caps.supports_system_backdrop;
    }
    if !os_caps.supports_system_backdrop {
        // Windows 10 22H2: DWMWA_SYSTEMBACKDROP_TYPE is unsupported; no-op.
        return backdrop != BackdropKind::None;
    }
    apply_backdrop_windows11(hwnd, backdrop);
    false
}

#[cfg(windows)]
fn apply_backdrop_windows11(hwnd: isize, backdrop: BackdropKind) {
    use core::ffi::c_void;
    use std::mem::size_of;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
        DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
    };

    let hwnd = HWND(hwnd as usize as *mut c_void);
    let value = match backdrop {
        BackdropKind::None => DWMSBT_NONE,
        BackdropKind::Acrylic => DWMSBT_TRANSIENTWINDOW,
        BackdropKind::Mica => DWMSBT_MAINWINDOW,
    };
    // SAFETY: `value` is a valid i32 for the duration of the DwmSetWindowAttribute call and
    // its size matches DWMWA_SYSTEMBACKDROP_TYPE.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &value as *const _ as *const c_void,
            size_of::<i32>() as u32,
        );
        // Best-effort dark-mode frame on builds that support the backdrop attribute.
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const c_void,
            size_of::<i32>() as u32,
        );
    }
}

#[cfg(not(windows))]
fn apply_backdrop_windows11(_hwnd: isize, _backdrop: BackdropKind) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_10_19045_uses_translucent_fallback_without_os_call() {
        let caps = OsCapabilities::from_build(19045);
        assert!(apply_backdrop(0, BackdropKind::Acrylic, caps));
        assert!(apply_backdrop(0, BackdropKind::Mica, caps));
        assert!(!apply_backdrop(0, BackdropKind::None, caps));
    }

    #[test]
    fn windows_11_uses_system_backdrop() {
        for build in [22621, 26100, 26200, 26300] {
            let caps = OsCapabilities::from_build(build);
            assert!(!apply_backdrop(0, BackdropKind::Acrylic, caps));
            assert!(!apply_backdrop(0, BackdropKind::Mica, caps));
        }
    }
}
