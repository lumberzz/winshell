//! Launcher index entries, cache file schema, search messages, and icon messages.

use crate::ids::{AppEntryId, IconKey};
use serde::{Deserialize, Serialize};
use smol_str::SmolStr;
use std::sync::Arc;

/// Schema version for `%LOCALAPPDATA%\WinShell\launcher-cache.json`.
pub const LAUNCHER_CACHE_SCHEMA_VERSION: u32 = 1;

/// One indexed Start Menu entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherEntry {
    pub id: AppEntryId,
    pub name: SmolStr,
    pub target_path: SmolStr,
    pub args: SmolStr,
    pub working_dir: SmolStr,
    pub icon_key: IconKey,
}

/// Disposable launcher cache persisted as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherCacheFile {
    pub schema_version: u32,
    pub entries: Vec<LauncherEntry>,
}

impl LauncherCacheFile {
    /// Creates a cache file stamped with the current schema version.
    pub fn new(entries: Vec<LauncherEntry>) -> Self {
        Self {
            schema_version: LAUNCHER_CACHE_SCHEMA_VERSION,
            entries,
        }
    }
}

/// Search request sent from the UI to the indexer worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherQuery {
    pub request_id: u64,
    pub text: SmolStr,
    pub limit: usize,
}

/// One ranked launcher search hit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherHit {
    pub id: AppEntryId,
    pub name: SmolStr,
    pub target_path: SmolStr,
    pub icon_key: IconKey,
    pub score: u32,
}

/// Search response tagged with the originating request id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherResults {
    pub request_id: u64,
    pub entries: Vec<LauncherHit>,
}

/// Request for the icon worker to decode an icon to RGBA8.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconRequest {
    pub key: IconKey,
    pub path: SmolStr,
    pub size_px: u32,
}

/// Decoded icon bitmap; pixel format is RGBA8 (4 bytes per pixel, premultiplied alpha).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconBitmap {
    pub key: IconKey,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

impl IconBitmap {
    /// Number of bytes expected for the bitmap's dimensions.
    pub fn expected_len(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }

    /// Returns `true` when the buffer length matches `width * height * 4`.
    pub fn is_well_formed(&self) -> bool {
        self.rgba.len() == self.expected_len()
    }
}
