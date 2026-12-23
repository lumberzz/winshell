//! Shared data contracts, error registry, snapshot model, and channel types for WinShell.
//!
//! This crate is pure Rust: it contains zero `unsafe` code and no OS-specific dependencies.

#![forbid(unsafe_code)]

pub mod channels;
pub mod command;
pub mod config;
pub mod error;
pub mod ids;
pub mod launcher;
pub mod snapshot;

pub use channels::{
    CMD_QUEUE_CAP, DIAG_CAP, ICON_REQ_CAP, ICON_RES_CAP, SEARCH_REQ_CAP, SEARCH_RES_CAP,
    ShellChannels, THEME_RES_CAP, create_channels,
};
pub use command::ShellCommand;
pub use config::{
    CONFIG_SCHEMA_VERSION, DEFAULT_ICON_CACHE_CAPACITY, DEFAULT_LAUNCHER_HOTKEY,
    DEFAULT_THEME_PATH, MAX_ICON_CACHE_CAPACITY, MIN_ICON_CACHE_CAPACITY, SUPPORTED_HOTKEYS,
    ShellConfig,
};
pub use error::{DiagnosticEvent, ErrorCode, Severity, ShellStateError, error_code_str, now_ms};
pub use ids::{AppEntryId, IconKey, MonitorId, WindowHandle, WindowKey};
pub use launcher::{
    IconBitmap, IconRequest, LAUNCHER_CACHE_SCHEMA_VERSION, LauncherCacheFile, LauncherEntry,
    LauncherHit, LauncherQuery, LauncherResults,
};
pub use snapshot::{
    AudioState, BackdropKind, BarEdge, BarMode, BatteryState, ClockSnapshot,
    MAX_SNAPSHOT_DIAGNOSTICS, MonitorInfo, NetworkKind, NetworkState, RectPx, SCHEMA_VERSION,
    ShellSnapshot, WindowFlags, WindowInfo,
};
