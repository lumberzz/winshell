//! OS build detection and capability flags.
//!
//! The pure capability computation is available on every platform for testing;
//! [`detect`] is only compiled on Windows.

/// Operating-system capabilities derived from the Windows build number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct OsCapabilities {
    pub build: u32,
    /// `DWMWA_SYSTEMBACKDROP_TYPE` is supported starting with Windows 11 22H2 (build 22621).
    pub supports_system_backdrop: bool,
}

impl OsCapabilities {
    /// First build that supports `DWMWA_SYSTEMBACKDROP_TYPE` (`Mica` / `Acrylic`).
    pub const SYSTEM_BACKDROP_MIN_BUILD: u32 = 22621;

    /// Derives capabilities from a raw build number (pure; works on all platforms).
    pub const fn from_build(build: u32) -> Self {
        Self {
            build,
            supports_system_backdrop: build >= Self::SYSTEM_BACKDROP_MIN_BUILD,
        }
    }

    /// Windows 11 builds start at 22000.
    pub const fn is_windows_11(&self) -> bool {
        self.build >= 22000
    }

    /// Windows 10 22H2 build.
    pub const fn is_windows_10_22h2(&self) -> bool {
        self.build == 19045
    }
}

/// Detects the running Windows build via `windows_version::OsVersion::current()`.
#[cfg(windows)]
pub fn detect() -> OsCapabilities {
    let version = windows_version::OsVersion::current();
    OsCapabilities::from_build(version.build)
}

/// Returns `true` when the current process is running with an elevated token.
///
/// Phase 1 never requests UAC elevation; callers only log a warning when this is `true`.
#[cfg(windows)]
pub fn is_process_elevated() -> bool {
    use core::mem::size_of;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token = HANDLE(core::ptr::null_mut());
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut returned: u32 = 0;
    let queried = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut TOKEN_ELEVATION as *mut core::ffi::c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    };
    unsafe {
        let _ = CloseHandle(token);
    }
    queried.is_ok() && elevation.TokenIsElevated != 0
}
