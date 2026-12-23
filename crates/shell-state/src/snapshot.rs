//! Runtime state model published from the Win32 backend to the UI thread.

use crate::error::DiagnosticEvent;
use crate::ids::{IconKey, MonitorId, WindowKey};
use bitflags::bitflags;
use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

/// Schema version stamped into every [`ShellSnapshot`].
pub const SCHEMA_VERSION: u32 = 1;
/// Maximum number of diagnostics retained in a snapshot.
pub const MAX_SNAPSHOT_DIAGNOSTICS: usize = 16;

/// How the shell bar owns desktop space.
///
/// JSON serializes `AppBar` as `"app_bar"`; RON config files may also spell variants in
/// PascalCase or CLI form (`Overlay`, `AppBar`, `appbar`) via aliases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BarMode {
    #[default]
    #[serde(alias = "Overlay")]
    Overlay,
    #[serde(alias = "AppBar", alias = "appbar")]
    AppBar,
}

impl BarMode {
    /// Parses CLI / config spellings (`overlay`, `appbar`, `app_bar`).
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "overlay" => Some(BarMode::Overlay),
            "appbar" | "app_bar" => Some(BarMode::AppBar),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            BarMode::Overlay => "overlay",
            BarMode::AppBar => "appbar",
        }
    }
}

impl std::fmt::Display for BarMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which screen edge the bar is docked to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BarEdge {
    #[default]
    #[serde(alias = "Top")]
    Top,
    #[serde(alias = "Bottom")]
    Bottom,
}

impl BarEdge {
    /// Parses CLI / config spellings (`top`, `bottom`).
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "top" => Some(BarEdge::Top),
            "bottom" => Some(BarEdge::Bottom),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            BarEdge::Top => "top",
            BarEdge::Bottom => "bottom",
        }
    }
}

impl std::fmt::Display for BarEdge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Window backdrop treatment requested from DWM.
///
/// Serialized in `snake_case` for JSON; RON theme files may spell variants in
/// PascalCase (`Acrylic`, `Mica`, `None`) via aliases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackdropKind {
    #[default]
    #[serde(alias = "None")]
    None,
    #[serde(alias = "Acrylic")]
    Acrylic,
    #[serde(alias = "Mica")]
    Mica,
}

/// Rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct RectPx {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectPx {
    #[inline]
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    #[inline]
    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    #[inline]
    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

/// Information about one display monitor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub id: MonitorId,
    pub device_name: SmolStr,
    pub bounds: RectPx,
    pub work_area: RectPx,
    pub dpi_scale: f32,
    pub is_primary: bool,
}

bitflags! {
    /// Per-window taskbar state flags.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub struct WindowFlags: u32 {
        const ACTIVE = 1;
        const MINIMIZED = 2;
        const MAXIMIZED = 4;
        const URGENT = 8;
    }
}

impl Default for WindowFlags {
    fn default() -> Self {
        Self::empty()
    }
}

impl Serialize for WindowFlags {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_u32(self.bits())
    }
}

impl<'de> Deserialize<'de> for WindowFlags {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let bits = u32::deserialize(deserializer)?;
        Ok(WindowFlags::from_bits_truncate(bits))
    }
}

/// One taskbar-eligible top-level window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub key: WindowKey,
    pub title: SmolStr,
    pub exe_path: SmolStr,
    pub icon_key: IconKey,
    pub monitor_id: MonitorId,
    pub flags: WindowFlags,
    pub z_order_rank: u32,
}

/// Default audio render endpoint state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioState {
    pub available: bool,
    /// Master volume clamped to `0.0..=1.0`.
    pub volume: f32,
    pub muted: bool,
    pub endpoint_name: SmolStr,
}

impl Default for AudioState {
    fn default() -> Self {
        Self {
            available: false,
            volume: 0.0,
            muted: false,
            endpoint_name: SmolStr::new_static(""),
        }
    }
}

/// Battery / power state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct BatteryState {
    pub present: bool,
    pub percent: Option<u8>,
    pub charging: bool,
    pub ac_online: bool,
}

/// Link-layer kind classification for the active network adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NetworkKind {
    #[default]
    #[serde(alias = "Disconnected")]
    Disconnected,
    #[serde(alias = "Ethernet")]
    Ethernet,
    #[serde(alias = "Wifi", alias = "WiFi")]
    Wifi,
    #[serde(alias = "Cellular")]
    Cellular,
    #[serde(alias = "Other")]
    Other,
}

/// Network connectivity state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct NetworkState {
    pub connected: bool,
    pub kind: NetworkKind,
    pub interface_name: SmolStr,
}

/// Local wall-clock snapshot sourced from Win32 `GetLocalTime`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct ClockSnapshot {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    /// `0 = Sunday ..= 6 = Saturday` (matches `SYSTEMTIME.wDayOfWeek`).
    pub weekday: u8,
}

/// Complete runtime snapshot published to the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShellSnapshot {
    pub schema_version: u32,
    pub generation: u64,
    pub os_build: u32,
    pub bar_mode: BarMode,
    pub bar_edge: BarEdge,
    pub fullscreen_occluded: bool,
    pub monitors: Vec<MonitorInfo>,
    pub windows: Vec<WindowInfo>,
    pub active_window: Option<WindowKey>,
    pub audio: AudioState,
    pub battery: BatteryState,
    pub network: NetworkState,
    pub clock: ClockSnapshot,
    pub recent_diagnostics: Vec<DiagnosticEvent>,
}

impl Default for ShellSnapshot {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            generation: 1,
            os_build: 0,
            bar_mode: BarMode::Overlay,
            bar_edge: BarEdge::Top,
            fullscreen_occluded: false,
            monitors: Vec::new(),
            windows: Vec::new(),
            active_window: None,
            audio: AudioState::default(),
            battery: BatteryState::default(),
            network: NetworkState::default(),
            clock: ClockSnapshot::default(),
            recent_diagnostics: Vec::new(),
        }
    }
}

impl ShellSnapshot {
    /// Creates an empty snapshot stamped with `SCHEMA_VERSION` and generation `1`.
    pub fn new(os_build: u32, bar_mode: BarMode, bar_edge: BarEdge) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            generation: 1,
            os_build,
            bar_mode,
            bar_edge,
            ..Self::default()
        }
    }

    /// Appends a diagnostic, retaining at most [`MAX_SNAPSHOT_DIAGNOSTICS`] newest entries.
    pub fn push_diagnostic(&mut self, event: DiagnosticEvent) {
        if self.recent_diagnostics.len() >= MAX_SNAPSHOT_DIAGNOSTICS {
            let overflow = self.recent_diagnostics.len() + 1 - MAX_SNAPSHOT_DIAGNOSTICS;
            self.recent_diagnostics.drain(0..overflow);
        }
        self.recent_diagnostics.push(event);
    }
}
