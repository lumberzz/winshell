//! Win32 / COM backend for WinShell: OS detection, window tracking, audio, power, network,
//! clock, Explorer taskbar guard, icon pool, Start Menu indexer, and message-loop backend.

pub mod app_index;
#[cfg(windows)]
pub mod audio;
#[cfg(windows)]
pub mod backend;
pub mod clock;
pub mod commands;
pub mod config_io;
pub mod explorer_bar;
pub mod focus;
#[cfg(windows)]
pub mod icons;
#[cfg(windows)]
pub mod message_loop;
pub mod network;
pub mod os_version;
pub mod power;
#[cfg(windows)]
pub mod win_events;
pub mod window_filter;

pub use app_index::{
    AppIndex, SearchWorker, default_cache_path, launch_entry, load_launcher_cache,
    load_or_build_entries, parse_launcher_cache, save_launcher_cache, scan_start_menu_entries,
    start_menu_programs_dirs,
};
#[cfg(windows)]
pub use audio::{AudioController, WM_APP_AUDIO_CHANGED};
#[cfg(windows)]
pub use backend::{
    BACKEND_START_TIMEOUT, Win32BackendHandle, capture_single_snapshot, snapshot_to_json, start,
};
pub use clock::{format_clock, read_clock};
pub use commands::{CommandContext, clamp_volume, dispatch};
pub use config_io::{LoadedConfig, default_config_path, load_config, load_config_detailed};
pub use explorer_bar::{
    ExplorerTaskbarGuard, restore_explorer_taskbar, set_explorer_taskbar_visible,
};
#[cfg(windows)]
pub use icons::{ICON_SOFT_DEADLINE_MS, IconWorker};
#[cfg(windows)]
pub use message_loop::{BackendLoopParams, TIMER_CLOCK_TICK_MS, WM_APP_CMD_WAKE};
pub use network::{classify_if_type, read_network_state};
pub use os_version::OsCapabilities;
pub use power::read_battery_state;
#[cfg(windows)]
pub use win_events::{HotkeyListener, WinEventGuard, WinEventKind, WinEventNotice, parse_hotkey};
pub use window_filter::{RawWindowProps, identity_matches, is_taskbar_eligible};
