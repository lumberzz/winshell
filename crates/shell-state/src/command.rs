//! Commands sent from the UI / input layer to the Win32 backend.

use crate::ids::{AppEntryId, WindowKey};
use crate::snapshot::{BarEdge, BarMode};
use serde::{Deserialize, Serialize};

/// Bounded command payload (`cmd_tx` / `cmd_rx`, capacity [`crate::channels::CMD_QUEUE_CAP`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ShellCommand {
    /// Focus a taskbar window; the UI input thread executes the fast path first.
    FocusWindow(WindowKey),
    /// Post `WM_CLOSE` only if the `WindowKey` still matches.
    CloseWindow(WindowKey),
    /// Set master volume (clamped `0.0..=1.0`).
    SetVolume(f32),
    /// Adjust master volume by a relative delta (for example `+0.05` / `-0.05`).
    AdjustVolume(f32),
    /// Toggle master mute.
    ToggleMute,
    /// Switch between overlay and appbar ownership.
    SetBarMode(BarMode),
    /// Move the bar to the top or bottom edge.
    SetBarEdge(BarEdge),
    /// Launch an indexed Start Menu entry.
    LaunchApp(AppEntryId),
    /// Recompile the active theme file.
    ReloadTheme,
    /// Restore the Explorer taskbar and stop the backend.
    Shutdown,
}
