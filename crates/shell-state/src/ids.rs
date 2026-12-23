//! Newtyped identifiers shared across shell crates.
//!
//! These are plain `#[repr(transparent)]`-style newtypes over integers so they can be
//! serialized directly as JSON numbers while preventing accidental mixing of ID kinds.

use serde::{Deserialize, Serialize};
use std::fmt;

/// A Win32 `HWND` value stored as an integer (`hwnd.0 as usize as u64`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WindowHandle(pub u64);

impl WindowHandle {
    /// Returns the raw handle value as a `usize`.
    #[inline]
    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }
}

impl fmt::Display for WindowHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Stable identity for a top-level window, guarding against recycled `HWND`s.
///
/// Equality requires all three components (`hwnd`, `pid`, `created_filetime`) to match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct WindowKey {
    pub hwnd: WindowHandle,
    pub pid: u32,
    pub created_filetime: u64,
}

impl WindowKey {
    /// Constructs a new `WindowKey`.
    #[inline]
    pub const fn new(hwnd: WindowHandle, pid: u32, created_filetime: u64) -> Self {
        Self {
            hwnd,
            pid,
            created_filetime,
        }
    }

    /// Returns `true` if both keys refer to the exact same window instance.
    #[inline]
    pub const fn matches(&self, other: &Self) -> bool {
        self.hwnd.0 == other.hwnd.0
            && self.pid == other.pid
            && self.created_filetime == other.created_filetime
    }
}

impl fmt::Display for WindowKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.hwnd)
    }
}

/// A Win32 `HMONITOR` value stored as an integer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MonitorId(pub u64);

/// Index into the immutable launcher entry list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AppEntryId(pub u32);

/// 64-bit FNV-1a hash of a lowercased, normalized executable/target path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct IconKey(pub u64);

impl IconKey {
    /// 64-bit FNV-1a offset basis.
    pub const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    /// 64-bit FNV-1a prime.
    pub const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

    /// Computes the icon key from a normalized target path.
    ///
    /// Each byte is ASCII-lowercased before hashing so that case differences in Windows
    /// paths yield the same key.
    pub fn from_path(path: &str) -> Self {
        let mut hash = Self::FNV_OFFSET_BASIS;
        for byte in path.as_bytes() {
            hash ^= u64::from(byte.to_ascii_lowercase());
            hash = hash.wrapping_mul(Self::FNV_PRIME);
        }
        Self(hash)
    }

    /// Computes the icon key directly from raw bytes (useful for `OsStr` paths).
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut hash = Self::FNV_OFFSET_BASIS;
        for &byte in bytes {
            hash ^= u64::from(byte.to_ascii_lowercase());
            hash = hash.wrapping_mul(Self::FNV_PRIME);
        }
        Self(hash)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a_known_vectors() {
        // Standard FNV-1a 64-bit test vectors.
        assert_eq!(IconKey::from_path("").0, 0xcbf2_9ce4_8422_2325);
        assert_eq!(IconKey::from_path("a").0, 0xaf63_dc4c_8601_ec8c);
        assert_eq!(IconKey::from_path("foobar").0, 0x8594_4171_f739_67e8);
    }

    #[test]
    fn icon_key_is_ascii_case_insensitive() {
        assert_eq!(
            IconKey::from_path(r"C:\Windows\System32\Notepad.EXE"),
            IconKey::from_path(r"c:\windows\system32\notepad.exe")
        );
    }

    #[test]
    fn window_key_requires_all_components() {
        let base = WindowKey::new(WindowHandle(100), 42, 999);
        assert_eq!(base, WindowKey::new(WindowHandle(100), 42, 999));
        assert_ne!(base, WindowKey::new(WindowHandle(100), 43, 999));
        assert_ne!(base, WindowKey::new(WindowHandle(100), 42, 1000));
        assert_ne!(base, WindowKey::new(WindowHandle(101), 42, 999));
        assert!(!base.matches(&WindowKey::new(WindowHandle(100), 43, 999)));
    }
}
