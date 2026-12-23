//! Bounded in-process channel contracts.
//!
//! Note: the `theme_tx` / `theme_rx` channel carries `ThemeEvent`, whose `Compiled`
//! variant owns a `shell_theme::CompiledTheme`. Because `shell-theme` depends on
//! `shell-state`, that channel is created in `shell-theme` using
//! [`THEME_RES_CAP`] to avoid a dependency cycle.

use crate::command::ShellCommand;
use crate::error::DiagnosticEvent;
use crate::launcher::{IconBitmap, IconRequest, LauncherQuery, LauncherResults};
use crossbeam_channel::{Receiver, Sender, bounded};

/// Capacity of `cmd_tx` / `cmd_rx`.
pub const CMD_QUEUE_CAP: usize = 128;
/// Capacity of `icon_req_tx` / `icon_req_rx`.
pub const ICON_REQ_CAP: usize = 256;
/// Capacity of `icon_res_tx` / `icon_res_rx`.
pub const ICON_RES_CAP: usize = 256;
/// Capacity of `theme_tx` / `theme_rx` (created in `shell-theme`).
pub const THEME_RES_CAP: usize = 8;
/// Capacity of `search_req_tx` / `search_req_rx`.
pub const SEARCH_REQ_CAP: usize = 32;
/// Capacity of `search_res_tx` / `search_res_rx`.
pub const SEARCH_RES_CAP: usize = 32;
/// Capacity of `diag_tx` / `diag_rx`.
pub const DIAG_CAP: usize = 64;

/// Bundle of every bounded channel shared between the UI and backend workers.
#[derive(Debug, Clone)]
pub struct ShellChannels {
    pub cmd_tx: Sender<ShellCommand>,
    pub cmd_rx: Receiver<ShellCommand>,
    pub icon_req_tx: Sender<IconRequest>,
    pub icon_req_rx: Receiver<IconRequest>,
    pub icon_res_tx: Sender<IconBitmap>,
    pub icon_res_rx: Receiver<IconBitmap>,
    pub search_req_tx: Sender<LauncherQuery>,
    pub search_req_rx: Receiver<LauncherQuery>,
    pub search_res_tx: Sender<LauncherResults>,
    pub search_res_rx: Receiver<LauncherResults>,
    pub diag_tx: Sender<DiagnosticEvent>,
    pub diag_rx: Receiver<DiagnosticEvent>,
}

/// Creates all bounded channels with the exact capacities from `schema.md` Section 5.1.
pub fn create_channels() -> ShellChannels {
    let (cmd_tx, cmd_rx) = bounded(CMD_QUEUE_CAP);
    let (icon_req_tx, icon_req_rx) = bounded(ICON_REQ_CAP);
    let (icon_res_tx, icon_res_rx) = bounded(ICON_RES_CAP);
    let (search_req_tx, search_req_rx) = bounded(SEARCH_REQ_CAP);
    let (search_res_tx, search_res_rx) = bounded(SEARCH_RES_CAP);
    let (diag_tx, diag_rx) = bounded(DIAG_CAP);
    ShellChannels {
        cmd_tx,
        cmd_rx,
        icon_req_tx,
        icon_req_rx,
        icon_res_tx,
        icon_res_rx,
        search_req_tx,
        search_req_rx,
        search_res_tx,
        search_res_rx,
        diag_tx,
        diag_rx,
    }
}
