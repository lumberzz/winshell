//! Foreground-lock-preserving window focus, close, and `WindowKey` verification.

use shell_state::{DiagnosticEvent, ErrorCode, WindowKey};

/// Pure identity check shared with the platform implementation.
pub fn key_matches_identity(key: &WindowKey, pid: u32, created_filetime: u64) -> bool {
    key.pid == pid && key.created_filetime == created_filetime
}

#[cfg(windows)]
mod platform {
    use super::*;
    use core::ffi::c_void;
    use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM, WPARAM};
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowThreadProcessId, IsIconic, IsWindow, PostMessageW, SW_RESTORE,
        SetForegroundWindow, ShowWindow, WM_CLOSE,
    };

    /// Converts a `WindowKey` handle into a Win32 `HWND`.
    pub fn hwnd_from_key(key: WindowKey) -> HWND {
        HWND(key.hwnd.0 as usize as *mut c_void)
    }

    /// Reads a process creation timestamp as a 64-bit FILETIME value.
    pub(crate) fn process_creation_filetime(pid: u32) -> Option<u64> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut creation = FILETIME::default();
            let mut exit = FILETIME::default();
            let mut kernel = FILETIME::default();
            let mut user = FILETIME::default();
            let result = GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user);
            let _ = CloseHandle(handle);
            result.ok()?;
            Some((u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime))
        }
    }

    fn stale_event(key: WindowKey, reason: &str) -> DiagnosticEvent {
        DiagnosticEvent::now(
            ErrorCode::EWin32HwndStale,
            format!(
                "WindowKey rejected: PID/creation time did not match HWND {} ({reason})",
                key.hwnd.0
            ),
            key.hwnd.0.to_string(),
        )
    }

    /// Verifies that `key` still refers to the same live window instance.
    ///
    /// Returns `E_WIN32_HWND_STALE` when the window is gone or its owning PID or
    /// process creation timestamp differs from the key.
    pub fn verify_window_key(key: WindowKey) -> Result<HWND, DiagnosticEvent> {
        let hwnd = hwnd_from_key(key);
        unsafe {
            if !IsWindow(Some(hwnd)).as_bool() {
                return Err(stale_event(key, "window no longer exists"));
            }
            let mut pid: u32 = 0;
            let thread_id = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if thread_id == 0 || pid == 0 {
                return Err(stale_event(key, "could not query owning process"));
            }
            if pid != key.pid {
                return Err(stale_event(
                    key,
                    &format!("PID mismatch (expected {}, found {pid})", key.pid),
                ));
            }
            match process_creation_filetime(pid) {
                Some(created) if created == key.created_filetime => Ok(hwnd),
                Some(created) => Err(stale_event(
                    key,
                    &format!(
                        "creation time mismatch (expected {}, found {created})",
                        key.created_filetime
                    ),
                )),
                None => Err(stale_event(key, "could not query process creation time")),
            }
        }
    }

    /// Synchronous focus path executed on the UI input thread to retain the foreground lock.
    ///
    /// Restores a minimized window with `SW_RESTORE` before calling `SetForegroundWindow`;
    /// failures return `E_WIN32_HWND_STALE` or `E_WIN32_FOCUS_DENIED`.
    pub fn focus_window_on_input_thread(key: WindowKey) -> Result<(), DiagnosticEvent> {
        let hwnd = verify_window_key(key)?;
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            if SetForegroundWindow(hwnd).as_bool() {
                Ok(())
            } else {
                Err(DiagnosticEvent::now(
                    ErrorCode::EWin32FocusDenied,
                    format!(
                        "SetForegroundWindow was denied for HWND {} (foreground lock)",
                        key.hwnd.0
                    ),
                    key.hwnd.0.to_string(),
                ))
            }
        }
    }

    /// Posts `WM_CLOSE` only when `key` still matches the live window instance.
    pub fn close_window(key: WindowKey) -> Result<(), DiagnosticEvent> {
        let hwnd = verify_window_key(key)?;
        unsafe {
            PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).map_err(|error| {
                DiagnosticEvent::now(
                    ErrorCode::EWin32HwndStale,
                    format!("Failed to post WM_CLOSE to HWND {}: {error}", key.hwnd.0),
                    key.hwnd.0.to_string(),
                )
            })
        }
    }
}

#[cfg(windows)]
pub(crate) use platform::process_creation_filetime;
#[cfg(windows)]
pub use platform::{close_window, focus_window_on_input_thread, hwnd_from_key, verify_window_key};

#[cfg(test)]
mod tests {
    use super::*;
    use shell_state::WindowHandle;

    #[test]
    fn key_identity_requires_pid_and_creation_time() {
        let key = WindowKey::new(WindowHandle(100), 42, 1_000);
        assert!(key_matches_identity(&key, 42, 1_000));
        assert!(!key_matches_identity(&key, 43, 1_000));
        assert!(!key_matches_identity(&key, 42, 1_001));
    }
}
