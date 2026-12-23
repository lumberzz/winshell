//! Launcher index: pure-Rust fuzzy search (`nucleo-matcher`) plus Windows Start Menu
//! `.lnk` resolution, JSON cache persistence, and `ShellExecuteExW` launching.

use crossbeam_channel::{Receiver, Sender, bounded, select};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use shell_state::{
    AppEntryId, DiagnosticEvent, ErrorCode, IconKey, LAUNCHER_CACHE_SCHEMA_VERSION,
    LauncherCacheFile, LauncherEntry, LauncherHit, LauncherQuery, LauncherResults,
};
use smol_str::SmolStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

/// Fuzzy-searchable launcher index.
pub struct AppIndex {
    entries: Arc<Vec<LauncherEntry>>,
    matcher: Matcher,
}

impl AppIndex {
    /// Builds an index from immutable entries.
    pub fn new(entries: Vec<LauncherEntry>) -> Self {
        Self::from_shared(Arc::new(entries))
    }

    /// Builds an index around an already-shared entry list.
    pub fn from_shared(entries: Arc<Vec<LauncherEntry>>) -> Self {
        Self {
            entries,
            matcher: Matcher::new(Config::DEFAULT),
        }
    }

    /// Shared immutable entries.
    pub fn entries_shared(&self) -> Arc<Vec<LauncherEntry>> {
        Arc::clone(&self.entries)
    }

    /// Borrowed entries slice.
    pub fn entries(&self) -> &[LauncherEntry] {
        self.entries.as_slice()
    }

    /// Number of indexed entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the index has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Looks up an entry by its stable id.
    pub fn entry(&self, id: AppEntryId) -> Option<&LauncherEntry> {
        self.entries
            .iter()
            .find(|entry| entry.id == id)
            .or_else(|| {
                self.entries
                    .get(id.0 as usize)
                    .filter(|entry| entry.id == id)
            })
    }

    /// Fuzzy-searches the index.
    ///
    /// An empty or whitespace-only query returns the first `limit` entries sorted
    /// deterministically by display name (case-insensitive) then id. Non-empty queries are
    /// scored with `nucleo-matcher`; ties break by name then id.
    pub fn search(&mut self, query: &str, limit: usize) -> Vec<LauncherHit> {
        if limit == 0 || self.entries.is_empty() {
            return Vec::new();
        }
        let trimmed = query.trim();
        if trimmed.is_empty() {
            let entries = Arc::clone(&self.entries);
            let mut order: Vec<&LauncherEntry> = entries.iter().collect();
            order.sort_by(|left, right| {
                left.name
                    .to_ascii_lowercase()
                    .cmp(&right.name.to_ascii_lowercase())
                    .then_with(|| left.id.0.cmp(&right.id.0))
            });
            return order
                .into_iter()
                .take(limit)
                .map(hit_with_score_zero)
                .collect();
        }

        let AppIndex { entries, matcher } = self;
        let mut needle_buffer: Vec<char> = Vec::new();
        let needle = Utf32Str::new(trimmed, &mut needle_buffer);
        let mut haystack_buffer: Vec<char> = Vec::new();
        let mut scored: Vec<(u32, &LauncherEntry)> = Vec::new();
        for entry in entries.iter() {
            let haystack = Utf32Str::new(&entry.name, &mut haystack_buffer);
            if let Some(score) = matcher.fuzzy_match(haystack, needle) {
                scored.push((u32::from(score), entry));
            }
        }
        scored.sort_by(|(left_score, left), (right_score, right)| {
            right_score
                .cmp(left_score)
                .then_with(|| {
                    left.name
                        .to_ascii_lowercase()
                        .cmp(&right.name.to_ascii_lowercase())
                })
                .then_with(|| left.id.0.cmp(&right.id.0))
        });
        scored
            .into_iter()
            .take(limit)
            .map(|(score, entry)| hit_with_score(entry, score))
            .collect()
    }
}

fn hit_with_score_zero(entry: &LauncherEntry) -> LauncherHit {
    hit_with_score(entry, 0)
}

fn hit_with_score(entry: &LauncherEntry, score: u32) -> LauncherHit {
    LauncherHit {
        id: entry.id,
        name: entry.name.clone(),
        target_path: entry.target_path.clone(),
        icon_key: entry.icon_key,
        score,
    }
}

/// Background search worker draining `search_req_rx` and publishing `search_res_rx`.
///
/// Before each search the worker drains pending requests and keeps only the newest
/// `request_id` so stale queries never waste work.
pub struct SearchWorker {
    stop_tx: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl SearchWorker {
    /// Spawns the search worker thread; returns `None` if the thread cannot be created.
    pub fn spawn(
        search_req_rx: Receiver<LauncherQuery>,
        search_res_tx: Sender<LauncherResults>,
        mut index: AppIndex,
    ) -> Option<Self> {
        let (stop_tx, stop_rx) = bounded::<()>(1);
        let thread = thread::Builder::new()
            .name("winshell-search".to_string())
            .spawn(move || {
                loop {
                    let mut query = select! {
                        recv(stop_rx) -> _ => return,
                        recv(search_req_rx) -> message => match message {
                            Ok(query) => query,
                            Err(_) => return,
                        },
                    };
                    // Drain to the latest request_id.
                    while let Ok(later) = search_req_rx.try_recv() {
                        if later.request_id >= query.request_id {
                            query = later;
                        }
                    }
                    let entries = index.search(&query.text, query.limit);
                    let results = LauncherResults {
                        request_id: query.request_id,
                        entries,
                    };
                    if search_res_tx.try_send(results).is_err() {
                        tracing::warn!(
                            code = %ErrorCode::EWin32QueueFull,
                            "Launcher search response queue full; dropping response for request {}",
                            query.request_id
                        );
                    }
                }
            })
            .ok()?;
        Some(Self {
            stop_tx,
            thread: Some(thread),
        })
    }
}

impl Drop for SearchWorker {
    fn drop(&mut self) {
        let _ = self.stop_tx.try_send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

// ---- Cache persistence (pure; all platforms) --------------------------------------

/// Default launcher cache path: `%LOCALAPPDATA%\WinShell\launcher-cache.json`.
pub fn default_cache_path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|base| base.join("WinShell").join("launcher-cache.json"))
}

/// Start Menu Programs directories (machine-wide then per-user).
pub fn start_menu_programs_dirs() -> Vec<PathBuf> {
    let mut dirs_found = Vec::new();
    if let Some(program_data) = std::env::var_os("ProgramData") {
        dirs_found.push(
            PathBuf::from(program_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    if let Some(app_data) = std::env::var_os("APPDATA") {
        dirs_found.push(
            PathBuf::from(app_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    dirs_found
}

/// Parses cache JSON, returning `None` when corrupt or when `schema_version != 1`.
pub fn parse_launcher_cache(json: &str) -> Option<LauncherCacheFile> {
    let cache: LauncherCacheFile = serde_json::from_str(json).ok()?;
    (cache.schema_version == LAUNCHER_CACHE_SCHEMA_VERSION).then_some(cache)
}

/// Loads the JSON cache from disk; missing, corrupt, or stale files return `None`.
pub fn load_launcher_cache(path: &Path) -> Option<LauncherCacheFile> {
    let text = std::fs::read_to_string(path).ok()?;
    parse_launcher_cache(&text)
}

/// Atomically persists the cache (write temp file, then rename).
pub fn save_launcher_cache(path: &Path, entries: &[LauncherEntry]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let cache = LauncherCacheFile::new(entries.to_vec());
    let json = serde_json::to_string_pretty(&cache).map_err(|error| error.to_string())?;
    let temp_path = path.with_extension("json.tmp");
    std::fs::write(&temp_path, json).map_err(|error| error.to_string())?;
    std::fs::rename(&temp_path, path).map_err(|error| error.to_string())?;
    Ok(())
}

/// Loads the cache or rebuilds it with `builder`; the second value is `true` when rebuilt.
///
/// A missing, corrupt, or stale (`schema_version != 1`) cache triggers a clean rebuild and
/// rewrites the cache file with the fresh entries.
pub fn load_or_build_entries(
    cache_path: Option<&Path>,
    builder: impl FnOnce() -> Vec<LauncherEntry>,
) -> (Vec<LauncherEntry>, bool) {
    if let Some(path) = cache_path
        && let Some(cache) = load_launcher_cache(path)
    {
        return (cache.entries, false);
    }
    let entries = builder();
    if let Some(path) = cache_path
        && let Err(error) = save_launcher_cache(path, &entries)
    {
        tracing::warn!(
            code = %ErrorCode::EConfigParse,
            "Failed to persist launcher cache: {error}"
        );
    }
    (entries, true)
}

// ---- Windows Start Menu `.lnk` resolver -------------------------------------------

/// Scans Start Menu `.lnk` files and builds launcher entries.
///
/// COM must already be initialized on the calling thread (the backend thread runs in an STA).
#[cfg(windows)]
pub fn scan_start_menu_entries() -> Vec<LauncherEntry> {
    let mut lnk_paths = Vec::new();
    for dir in start_menu_programs_dirs() {
        collect_lnk_files(&dir, &mut lnk_paths, 0);
    }
    lnk_paths.sort_by(|left, right| {
        left.to_string_lossy()
            .to_ascii_lowercase()
            .cmp(&right.to_string_lossy().to_ascii_lowercase())
    });
    lnk_paths.dedup_by(|left, right| {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    });

    let mut entries = Vec::new();
    for path in lnk_paths {
        if entries.len() >= u32::MAX as usize {
            break;
        }
        let id = AppEntryId(entries.len() as u32);
        if let Some(entry) = resolve_lnk(&path, id) {
            entries.push(entry);
        }
    }
    entries
}

#[cfg(windows)]
fn collect_lnk_files(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 8 {
        return;
    }
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_lnk_files(&path, out, depth + 1);
        } else if path
            .extension()
            .map(|ext| ext.to_string_lossy().eq_ignore_ascii_case("lnk"))
            .unwrap_or(false)
        {
            out.push(path);
        }
    }
}

#[cfg(windows)]
fn resolve_lnk(path: &Path, id: AppEntryId) -> Option<LauncherEntry> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::PCWSTR;

    let name = path.file_stem()?.to_string_lossy().to_string();
    let wide_path: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistFile = windows::core::Interface::cast(&link).ok()?;
        persist.Load(PCWSTR(wide_path.as_ptr()), STGM_READ).ok()?;

        let mut target_buffer = [0u16; 1024];
        link.GetPath(&mut target_buffer, core::ptr::null_mut(), 0)
            .ok()?;
        let target_path = wide_buffer_to_string(&target_buffer);
        if target_path.is_empty() {
            return None;
        }

        let mut args_buffer = [0u16; 1024];
        let args = match link.GetArguments(&mut args_buffer) {
            Ok(()) => wide_buffer_to_string(&args_buffer),
            Err(_) => String::new(),
        };
        let mut dir_buffer = [0u16; 1024];
        let working_dir = match link.GetWorkingDirectory(&mut dir_buffer) {
            Ok(()) => wide_buffer_to_string(&dir_buffer),
            Err(_) => String::new(),
        };

        Some(LauncherEntry {
            id,
            name: SmolStr::new(name),
            icon_key: IconKey::from_path(&target_path),
            target_path: SmolStr::new(target_path),
            args: SmolStr::new(args),
            working_dir: SmolStr::new(working_dir),
        })
    }
}

#[cfg(windows)]
fn wide_buffer_to_string(buffer: &[u16]) -> String {
    let len = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}

/// Scans Start Menu entries (empty on non-Windows targets).
#[cfg(not(windows))]
pub fn scan_start_menu_entries() -> Vec<LauncherEntry> {
    Vec::new()
}

/// Launches an indexed entry with `ShellExecuteExW`, keeping `lpFile` and `lpParameters`
/// strictly separate (never interpolating arguments into the executable path or a shell).
#[cfg(windows)]
pub fn launch_entry(entry: &LauncherEntry) -> Result<(), DiagnosticEvent> {
    use std::mem::size_of;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::PCWSTR;

    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() };
    let verb = wide("open");
    let file = wide(&entry.target_path);
    let params = wide(&entry.args);
    let directory = wide(&entry.working_dir);

    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        hwnd: HWND(core::ptr::null_mut()),
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: if entry.args.is_empty() {
            PCWSTR(core::ptr::null())
        } else {
            PCWSTR(params.as_ptr())
        },
        lpDirectory: if entry.working_dir.is_empty() {
            PCWSTR(core::ptr::null())
        } else {
            PCWSTR(directory.as_ptr())
        },
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };

    let result = unsafe { ShellExecuteExW(&mut info) };
    if let Err(error) = result {
        return Err(DiagnosticEvent::now(
            ErrorCode::ELauncherExec,
            format!(
                "ShellExecuteExW failed for '{}': {error}",
                entry.target_path
            ),
            entry.target_path.to_string(),
        ));
    }
    if !info.hProcess.0.is_null() {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(info.hProcess);
        }
    }
    Ok(())
}

/// Non-Windows stub (never reached in supported builds).
#[cfg(not(windows))]
pub fn launch_entry(entry: &LauncherEntry) -> Result<(), DiagnosticEvent> {
    Err(DiagnosticEvent::now(
        ErrorCode::ELauncherExec,
        format!(
            "Launching '{}' is only supported on Windows",
            entry.target_path
        ),
        entry.target_path.to_string(),
    ))
}
