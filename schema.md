# WinShell — Architecture and Contracts (`v0.1.0`, Phase 1)

## 1. Scope

### 1.1 Definition of Done (`v0.1.0` — Phase 1: Core Bar and Launcher)
- Cargo workspace builds cleanly on `x86_64-pc-windows-msvc` (`cargo build --release --target x86_64-pc-windows-msvc`) and type-checks on `aarch64-pc-windows-msvc` (`cargo check --workspace --target aarch64-pc-windows-msvc`).
- `shell-state` and `shell-theme` compile and pass all unit/integration tests with zero `unsafe` code and zero OS-specific dependencies.
- `winshell` runs as a standard-user (medium-integrity) native Rust process using standalone `gpui 0.3.0` on DirectX 11 + DirectWrite, with zero WebView/browser runtime and zero listening network sockets.
- Top or bottom bar window renders natively in both:
  - `Overlay` mode (default, safe coexistence alongside `explorer.exe`), optionally hiding the native Explorer taskbar via `--hide-explorer-taskbar` and restoring it on graceful exit, panic hook, or `--supervisor` child termination.
  - `AppBar` mode (reserves desktop edge via `SHAppBarMessage` across multi-monitor DPI changes and responds to `ABN_POSCHANGED` and `ABN_FULLSCREENAPP`).
- Taskbar window list shows taskbar-eligible top-level windows with active-state styling, monitor awareness, click-to-focus (preserving Windows foreground lock from the UI input thread), and middle-click close.
- Built-in status widgets bind to static typed IR enums (`Clock`, `VolumePercent`, `MuteIcon`, `BatteryPercent`, `BatteryState`, `NetworkLabel`, `ActiveWindowTitle`) — zero scripting interpreter per frame.
- Keyboard-triggered launcher overlay (`Alt+Space` via `RegisterHotKey`) indexes Start Menu `.lnk` files in the background, performs fuzzy filtering via `nucleo-matcher`, displays pre-decoded RGBA icons, and launches selected entries.
- Background file watcher (`notify 9.0.1`) debounces theme edits (`75 ms`), validates and compiles a fresh `CompiledTheme` off the UI thread, atomically swaps `Arc<CompiledTheme>` via `arc-swap` on success, and emits structured diagnostics while keeping the active theme untouched on failure.
- CLI flags `--validate-theme`, `--dump-snapshot`, `--mode`, `--edge`, `--theme`, `--config`, `--hide-explorer-taskbar`, and `--supervisor` match Section 5 exactly.
- DWM backdrop adapter uses `DWMWA_SYSTEMBACKDROP_TYPE` on Windows 11 build `>= 22621` and gracefully falls back to solid translucent alpha fill on Windows 10 22H2 (build `19045`).

### 1.2 Explicitly Out of Scope (`v0.1.0`)
- Native `Shell_TrayWnd` / `Shell_NotifyIcon` system tray hosting and tray overflow flyouts (Phase 2/3).
- Volume/brightness OSD popup overlays (Phase 2).
- Tiling window manager / keyboard-driven layout engine (Phase 2).
- Elevated NTFS USN Journal / MFT indexing service (`shell-indexd`) and integrated file manager UI (Phase 2).
- Replacing `HKCU`/`HKLM` `Winlogon\Shell` registry entry (Phase 3).
- WebAssembly plugin host or user-authored scripting widgets (Phase 3).
- Windows builds `< 19045` (Windows 10 pre-22H2, Windows 7/8/8.1).
- Non-Windows GUI execution (only `shell-state`, `shell-theme`, and pure-Rust modules of `shell-win32` run tests off Windows).
- Embedded HTTP/REST/WebSocket server or telemetry pipeline.

---

## 2. Stack, Versions, Toolchain, and Commands

### 2.1 Toolchain & Package Manager
- Package manager: Cargo (`resolver = "3"`, Rust Edition `2024`).
- Pinned toolchain (`rust-toolchain.toml`): `channel = "1.100.1"`, `components = ["clippy", "rustfmt"]`, `targets = ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"]`.
- Target OS builds:
  - Primary: Windows 11 builds `26100`–`26300` (24H2, 25H2, 26H2 Germanium, LTSC 2024).
  - Backward compatibility: Windows 10 22H2 build `19045` (no undocumented build-specific COM interfaces).
  - Architectures: `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`.

### 2.2 Workspace Dependencies (Verified December 2026)

| Crate | Version | Features | Used By | Purpose |
|---|---|---|---|---|
| `gpui` | `=0.3.0` | default | `shell-ui` | Standalone Apache-2.0 DX11 + DirectWrite + Taffy UI runtime |
| `gpui_platform` | `=0.3.0` | default | `shell-ui` | Selects GPUI's Windows platform backend (DX11/DirectWrite) |
| `raw-window-handle` | `0.6.2` | default | `shell-ui` | Extracts Win32 `HWND` from a GPUI `Window` via `HasWindowHandle` |
| `windows` | `0.101.0` | see list below | `shell-win32`, `shell-ui` | Typed Win32 / COM bindings |
| `windows-core` | `0.101.0` | default | `shell-win32` | COM apartment setup (`init_sta`, `#[implement]`) |
| `windows-version` | `0.101.0` | default | `shell-win32`, `shell-ui` | Manifest-free `OsVersion::current()` build detection |
| `serde` | `1.0.230` | `["derive"]` | all crates | Serialization framework |
| `serde_json` | `1.0.157` | default | `shell-state`, `shell-theme`, `shell-ui` | JSON CLI/diagnostic output (`>=1.0.157` fixes `RUSTSEC-2026-0650`) |
| `ron` | `0.12.3` | default | `shell-theme`, `shell-win32` | `.ron` theme and config parsing |
| `thiserror` | `2.0.21` | default | all crates | Typed error enums |
| `bitflags` | `2.13.2` | default | `shell-state`, `shell-win32` | Window state flags |
| `arc-swap` | `1.9.5` | default | `shell-ui` | Lock-free atomic `Arc<CompiledTheme>` / `Arc<ShellSnapshot>` swap |
| `crossbeam-channel` | `0.5.17` | default | `shell-state`, `shell-win32`, `shell-ui` | Bounded MPMC queues |
| `notify` | `9.0.1` | default | `shell-theme` | Theme directory filesystem watcher |
| `tracing` | `0.1.45` | default | all crates | Structured tracing spans/events |
| `tracing-subscriber` | `0.3.24` | `["env-filter", "fmt", "json"]` | `shell-ui` | Structured JSON/text logs |
| `clap` | `4.6.10` | `["derive"]` | `shell-ui` | CLI flag parsing |
| `smol_str` | `0.3.7` | `["serde"]` | `shell-state`, `shell-theme` | Compact immutable stack-inlined strings (`<= 23` bytes) |
| `dirs` | `7.0.0` | default | `shell-win32`, `shell-ui` | `%APPDATA%` / `%LOCALAPPDATA%` lookup |
| `image` | `0.25.10` | `default-features = false, features = ["png"]` | `shell-ui` | Optional PNG/RGBA icon buffer validation |
| `nucleo-matcher` | `0.3.1` | default | `shell-win32` | Fuzzy launcher matching (note: MPL-2.0 license) |
| `parking_lot` | `0.13.0` | default | `shell-win32`, `shell-ui` | Compact mutex for LRU icon cache & debouncer |

Exact `windows = "0.101.0"` feature list in root `Cargo.toml`:
```toml
[workspace.dependencies.windows]
version = "0.101.0"
features = [
    "Win32_Foundation",
    "Win32_Graphics_Dwm",
    "Win32_Graphics_Gdi",
    "Win32_Media_Audio",
    "Win32_Media_Audio_Endpoints",
    "Win32_NetworkManagement_IpHelper",
    "Win32_NetworkManagement_Ndis",
    "Win32_Networking_NetworkListManager",
    "Win32_Networking_WinSock",
    "Win32_Security",
    "Win32_Storage_FileSystem",
    "Win32_System_Com",
    "Win32_System_Com_StructuredStorage",
    "Win32_System_LibraryLoader",
    "Win32_System_Power",
    "Win32_System_ProcessStatus",
    "Win32_System_Registry",
    "Win32_System_SystemInformation",
    "Win32_System_Threading",
    "Win32_System_Time",
    "Win32_System_Variant",
    "Win32_UI_Accessibility",
    "Win32_UI_HiDpi",
    "Win32_UI_Input_KeyboardAndMouse",
    "Win32_UI_Shell",
    "Win32_UI_WindowsAndMessaging",
]
```

> `chrono` is **forbidden** (`RUSTSEC-2026-0543` — marked unmaintained on Nov 17, 2026). Local clock snapshots use Win32 `GetLocalTime` via `Win32_System_Time`. Note also `Win32_System_Com_StructuredStorage`, `Win32_System_Variant`, and `Win32_Security` are required under `windows 0.101.0` for `IMMDevice::Activate` and `CreateMutexW`.

### 2.3 Canonical Build, Lint, Format, and Test Commands
```powershell
# Format check
cargo fmt --all -- --check

# Lint (warnings are errors)
cargo clippy --workspace --all-targets -- -D warnings

# Pure-Rust unit & integration tests (cross-platform)
cargo test -p shell-state -p shell-theme

# Full workspace tests (Windows host)
cargo test --workspace

# Debug build (x64)
cargo build --workspace --target x86_64-pc-windows-msvc

# Release build (x64)
cargo build --release -p shell-ui --target x86_64-pc-windows-msvc

# ARM64 compile check
cargo check --workspace --target aarch64-pc-windows-msvc

# Validate default theme (JSON output)
cargo run -p shell-ui -- --validate-theme themes/default.ron --json

# Dump one live snapshot and exit (JSON output)
cargo run -p shell-ui -- --dump-snapshot

# Launch shell in safe overlay mode
cargo run -p shell-ui -- --mode overlay --edge top --theme themes/default.ron
```

---

## 3. Repository File Tree

Pre-existing files (after saving this handoff):
```text
.agents/handoff/schema.md
.agents/handoff/plan.md
.agents/handoff/start-prompt.md
```

New files created during implementation:
```text
Cargo.toml
rust-toolchain.toml
.cargo/config.toml
rustfmt.toml
clippy.toml
themes/default.ron

crates/shell-state/Cargo.toml
crates/shell-state/src/lib.rs
crates/shell-state/src/ids.rs
crates/shell-state/src/error.rs
crates/shell-state/src/snapshot.rs
crates/shell-state/src/command.rs
crates/shell-state/src/config.rs
crates/shell-state/src/launcher.rs
crates/shell-state/src/channels.rs
crates/shell-state/tests/contract_tests.rs

crates/shell-theme/Cargo.toml
crates/shell-theme/src/lib.rs
crates/shell-theme/src/error.rs
crates/shell-theme/src/source.rs
crates/shell-theme/src/ir.rs
crates/shell-theme/src/validate.rs
crates/shell-theme/src/compile.rs
crates/shell-theme/src/watcher.rs
crates/shell-theme/tests/compiler_tests.rs
crates/shell-theme/tests/watcher_tests.rs

crates/shell-win32/Cargo.toml
crates/shell-win32/src/lib.rs
crates/shell-win32/src/os_version.rs
crates/shell-win32/src/window_filter.rs
crates/shell-win32/src/focus.rs
crates/shell-win32/src/win_events.rs
crates/shell-win32/src/audio.rs
crates/shell-win32/src/power.rs
crates/shell-win32/src/network.rs
crates/shell-win32/src/clock.rs
crates/shell-win32/src/explorer_bar.rs
crates/shell-win32/src/commands.rs
crates/shell-win32/src/message_loop.rs
crates/shell-win32/src/icons.rs
crates/shell-win32/src/app_index.rs
crates/shell-win32/src/config_io.rs
crates/shell-win32/src/backend.rs
crates/shell-win32/tests/window_filter_tests.rs
crates/shell-win32/tests/app_index_tests.rs

crates/shell-ui/Cargo.toml
crates/shell-ui/src/main.rs
crates/shell-ui/src/cli.rs
crates/shell-ui/src/supervisor.rs
crates/shell-ui/src/dwm_backdrop.rs
crates/shell-ui/src/appbar.rs
crates/shell-ui/src/icon_cache.rs
crates/shell-ui/src/state.rs
crates/shell-ui/src/theme_renderer.rs
crates/shell-ui/src/bar_view.rs
crates/shell-ui/src/launcher_view.rs
crates/shell-ui/src/runtime.rs
```

---

## 4. Complete Data Schema (In-Memory Arenas + Persistent Files)

No SQL database is used in `v0.1.0`. Persistence consists solely of declarative `.ron` config/theme files and an optional disposable JSON launcher cache.

### 4.1 Newtyped IDs (`crates/shell-state/src/ids.rs` and `crates/shell-theme/src/ir.rs`)

| Type | Representation | Purpose / Constraints |
|---|---|---|
| `WindowHandle` | `pub struct WindowHandle(pub u64)` | Win32 `HWND` cast via `hwnd.0 as usize as u64` |
| `WindowKey` | `{ hwnd: WindowHandle, pid: u32, created_filetime: u64 }` | Recycled-`HWND` guard; equality requires all 3 fields |
| `MonitorId` | `pub struct MonitorId(pub u64)` | `HMONITOR` value cast to `u64` |
| `AppEntryId` | `pub struct AppEntryId(pub u32)` | Index into immutable launcher entry snapshot |
| `IconKey` | `pub struct IconKey(pub u64)` | 64-bit FNV-1a hash of lowercased normalized executable/target path |
| `TokenId` | `pub struct TokenId(pub u32)` | Index into `CompiledTheme::tokens` |
| `StyleId` | `pub struct StyleId(pub u32)` | Index into `CompiledTheme::styles` |
| `NodeId` | `pub struct NodeId(pub u32)` | Index into `CompiledTheme::nodes` |
| `StringId` | `pub struct StringId(pub u32)` | Index into `CompiledTheme::strings` |
| `ChildRange` | `{ start: u32, len: u32 }` | Slice `child_indices[start as usize .. (start + len) as usize]` |

### 4.2 Runtime State Model (`crates/shell-state/src/snapshot.rs`)

```rust
pub struct ShellSnapshot {
    pub schema_version: u32,          // Always 1
    pub generation: u64,              // Strictly monotonic, starts at 1
    pub os_build: u32,                // e.g. 26100, 26200, 26300, 19045
    pub bar_mode: BarMode,            // Overlay | AppBar
    pub bar_edge: BarEdge,            // Top | Bottom
    pub fullscreen_occluded: bool,    // True when ABN_FULLSCREENAPP active on primary
    pub monitors: Vec<MonitorInfo>,   // Sorted by is_primary desc, then id asc
    pub windows: Vec<WindowInfo>,     // Sorted by z_order_rank asc, hwnd asc
    pub active_window: Option<WindowKey>,
    pub audio: AudioState,
    pub battery: BatteryState,
    pub network: NetworkState,
    pub clock: ClockSnapshot,
    pub recent_diagnostics: Vec<DiagnosticEvent>, // Capped at MAX_SNAPSHOT_DIAGNOSTICS = 16
}

pub struct MonitorInfo {
    pub id: MonitorId,
    pub device_name: SmolStr,
    pub bounds: RectPx,       // Physical pixels
    pub work_area: RectPx,    // Physical pixels
    pub dpi_scale: f32,       // 96 DPI = 1.0
    pub is_primary: bool,
}

pub struct RectPx {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

pub struct WindowInfo {
    pub key: WindowKey,
    pub title: SmolStr,
    pub exe_path: SmolStr,
    pub icon_key: IconKey,
    pub monitor_id: MonitorId,
    pub flags: WindowFlags,   // bitflags u32: ACTIVE=1, MINIMIZED=2, MAXIMIZED=4, URGENT=8
    pub z_order_rank: u32,
}

pub struct AudioState {
    pub available: bool,
    pub volume: f32,          // Clamped 0.0..=1.0
    pub muted: bool,
    pub endpoint_name: SmolStr,
}

pub struct BatteryState {
    pub present: bool,        // false when SYSTEM_POWER_STATUS.BatteryFlag == 128
    pub percent: Option<u8>,  // 0..=100, None when unknown (255)
    pub charging: bool,
    pub ac_online: bool,
}

pub struct NetworkState {
    pub connected: bool,
    pub kind: NetworkKind,    // Disconnected | Ethernet | Wifi | Cellular | Other
    pub interface_name: SmolStr,
}

pub struct ClockSnapshot {
    pub year: u16,
    pub month: u8,            // 1..=12
    pub day: u8,              // 1..=31
    pub hour: u8,             // 0..=23
    pub minute: u8,           // 0..=59
    pub second: u8,           // 0..=59
    pub weekday: u8,          // 0=Sun..=6=Sat (matches SYSTEMTIME.wDayOfWeek)
}
```

### 4.3 Theme Source Schema (`themes/default.ron`, `crates/shell-theme/src/source.rs`)

Limits (enforced before/during validation):
- `MAX_THEME_BYTES = 1_048_576` (`1 MiB`)
- `MAX_ALIAS_DEPTH = 32`
- `MAX_NODE_COUNT = 2_048`
- `MAX_TREE_DEPTH = 32`
- `SUPPORTED_THEME_SCHEMA_VERSION = 1`

```rust
pub struct ThemeSource {
    pub schema_version: u32,             // Must equal 1
    pub name: String,
    pub backdrop: BackdropKind,          // None | Acrylic | Mica
    pub bar_height_px: f32,              // Must be finite and in 24.0..=96.0
    pub tokens: Vec<TokenDef>,           // Unique `name` required
    pub styles: Vec<StyleDef>,           // Unique `name` required
    pub root_node: String,               // Must match a NodeDef.name
    pub nodes: Vec<NodeDef>,             // Unique `name` required, acyclic graph
}

pub struct TokenDef {
    pub name: String,
    pub value: TokenExpr,
}

pub enum TokenExpr {
    Color(ColorValue),                   // { r: u8, g: u8, b: u8, a: u8 }
    Float(f32),                          // Finite
    FontFamily(String),
    Alias(String),                       // Points to another TokenDef.name
}

pub struct StyleDef {
    pub name: String,
    pub background: Option<String>,      // Token name -> Color
    pub foreground: Option<String>,      // Token name -> Color
    pub border_color: Option<String>,    // Token name -> Color
    pub hover_background: Option<String>,// Token name -> Color
    pub active_background: Option<String>,// Token name -> Color
    pub urgent_background: Option<String>,// Token name -> Color
    pub border_width: Option<String>,    // Token name -> Float (>= 0.0)
    pub radius: Option<String>,          // Token name -> Float (>= 0.0)
    pub padding_x: Option<String>,       // Token name -> Float (>= 0.0)
    pub padding_y: Option<String>,       // Token name -> Float (>= 0.0)
    pub gap: Option<String>,             // Token name -> Float (>= 0.0)
    pub font_family: Option<String>,     // Token name -> FontFamily
    pub font_size: Option<String>,       // Token name -> Float (> 0.0)
}

pub struct NodeDef {
    pub name: String,
    pub style: String,                   // Must match a StyleDef.name
    pub kind: NodeKindDef,
    pub children: Vec<String>,           // Must match NodeDef.name; leaf kinds disallow children
}

pub enum NodeKindDef {
    Row,
    Column,
    Box,
    Spacer,
    WindowList,
    Text(TextBindingDef),                // Static(String) | Clock(ClockFormat) | VolumePercent | MuteIcon | BatteryPercent | BatteryState | NetworkLabel | ActiveWindowTitle
    Button { action: WidgetAction, label: Option<String> },
}

pub enum ClockFormat {
    Hm24,                                // "HH:MM"
    Hms24,                               // "HH:MM:SS"
    DateHm24,                            // "YYYY-MM-DD HH:MM"
}
```

### 4.4 Compiled Theme Arena IR (`crates/shell-theme/src/ir.rs`)

Zero `HashMap`/`BTreeMap` inside `CompiledTheme` — render walks integer indices only:

```rust
pub struct CompiledTheme {
    pub schema_version: u32,
    pub generation: u64,
    pub name: SmolStr,
    pub backdrop: BackdropKind,
    pub bar_height_px: f32,
    pub root: NodeId,
    pub tokens: Vec<ResolvedToken>,      // Indexed by TokenId(u32)
    pub styles: Vec<CompiledStyle>,      // Indexed by StyleId(u32)
    pub nodes: Vec<CompiledNode>,        // Indexed by NodeId(u32)
    pub child_indices: Vec<NodeId>,      // Referenced by ChildRange
    pub strings: Vec<SmolStr>,           // Indexed by StringId(u32)
}

pub enum ResolvedToken {
    Color(ColorValue),
    Float(f32),
    FontFamily(StringId),
}

pub struct CompiledStyle {
    pub background: Option<ColorValue>,
    pub foreground: Option<ColorValue>,
    pub border_color: Option<ColorValue>,
    pub hover_background: Option<ColorValue>,
    pub active_background: Option<ColorValue>,
    pub urgent_background: Option<ColorValue>,
    pub border_width: f32,
    pub radius: f32,
    pub padding_x: f32,
    pub padding_y: f32,
    pub gap: f32,
    pub font_family: Option<StringId>,
    pub font_size: f32,                  // Default 13.0 if omitted
}

pub struct CompiledNode {
    pub style: StyleId,
    pub kind: CompiledNodeKind,
    pub children: ChildRange,
}
```

Foreign-key invariants verified by unit tests in `compiler_tests.rs`:
1. `root.0 < nodes.len() as u32`
2. For every `CompiledNode`: `node.style.0 < styles.len() as u32`
3. For every `CompiledNode`: `(node.children.start as usize) + (node.children.len as usize) <= child_indices.len()`
4. Every `child_id` in `child_indices` satisfies `child_id.0 < nodes.len() as u32`
5. Every `StringId` satisfies `id.0 < strings.len() as u32`
6. Node graph is strictly acyclic (DFS three-color check during `validate.rs`)

### 4.5 Config & Launcher Cache Files

1. **`%APPDATA%\WinShell\config.ron`** (`ShellConfig`, `schema_version: 1`):
   - `bar_mode: BarMode` (default `Overlay`)
   - `bar_edge: BarEdge` (default `Top`)
   - `theme_path: String` (default `"themes/default.ron"`)
   - `hide_explorer_taskbar: bool` (default `false`)
   - `launcher_hotkey: String` (default `"Alt+Space"`, only `"Alt+Space"` and `"Ctrl+Space"` supported in `v0.1.0`)
   - `icon_cache_capacity: usize` (default `256`, clamped `32..=1024`)
2. **`%LOCALAPPDATA%\WinShell\launcher-cache.json`** (`LauncherCacheFile`, `schema_version: 1`):
   - `{ "schema_version": 1, "entries": [ { "id": 0, "name": "...", "target_path": "...", "args": "...", "working_dir": "...", "icon_key": 12345 } ] }`

### 4.6 Migration Rules
- `ThemeSource`: no automatic coercion in `v0.1.0`. If `schema_version != 1`, reject with `E_THEME_SCHEMA_VERSION`, log diagnostic, and retain currently loaded `Arc<CompiledTheme>`.
- `ShellConfig`: if `schema_version != 1` or parse fails, emit `E_CONFIG_VERSION` / `E_CONFIG_PARSE`, leave the file untouched on disk (never overwrite user edits), and boot with `ShellConfig::default()`.
- `LauncherCacheFile`: disposable derived cache. If missing, corrupt, or `schema_version != 1`, discard in memory and rebuild from Start Menu `.lnk` folders (`%ProgramData%\Microsoft\Windows\Start Menu\Programs` and `%APPDATA%\Microsoft\Windows\Start Menu\Programs`).

---

## 5. API Contracts, Channels, JSON Schemas, and Error Codes

### 5.1 Bounded In-Process Channel Contracts (`crates/shell-state/src/channels.rs`)

| Channel | Payload Type | Capacity | Overflow Policy |
|---|---|---|---|
| `cmd_tx` / `cmd_rx` | `ShellCommand` | `128` | `try_send`; drop & emit `E_WIN32_QUEUE_FULL` |
| `icon_req_tx` / `icon_req_rx` | `IconRequest { key: IconKey, path: SmolStr, size_px: u32 }` | `256` | `try_send`; drop duplicate or oldest non-active request |
| `icon_res_tx` / `icon_res_rx` | `IconBitmap { key: IconKey, width: u32, height: u32, rgba: Arc<[u8]> }` | `256` | `try_send`; log warning, UI retries on next miss |
| `theme_tx` / `theme_rx` | `ThemeEvent { Compiled(Arc<CompiledTheme>) \| Diagnostic(DiagnosticEvent) }` | `8` | Keep newest compiled theme; emit diagnostic if dropped |
| `search_req_tx` / `search_req_rx` | `LauncherQuery { request_id: u64, text: SmolStr, limit: usize }` | `32` | Drain to latest `request_id` on worker |
| `search_res_tx` / `search_res_rx` | `LauncherResults { request_id: u64, entries: Vec<LauncherHit> }` | `32` | Discard stale `request_id < active_id` on UI |
| `diag_tx` / `diag_rx` | `DiagnosticEvent` | `64` | Drop & increment atomic drop counter |

`ShellCommand` enum (`crates/shell-state/src/command.rs`):
```rust
pub enum ShellCommand {
    FocusWindow(WindowKey),     // Input-thread fast path runs first; fallback/verify here
    CloseWindow(WindowKey),     // Posts WM_CLOSE only if WindowKey still matches
    SetVolume(f32),             // Clamped 0.0..=1.0
    AdjustVolume(f32),          // Relative delta, e.g. +0.05 / -0.05
    ToggleMute,
    SetBarMode(BarMode),
    SetBarEdge(BarEdge),
    LaunchApp(AppEntryId),
    ReloadTheme,
    Shutdown,
}
```

### 5.2 CLI Interface (`crates/shell-ui/src/cli.rs`)

| Flag | Default | Behavior |
|---|---|---|
| `--mode <overlay\|appbar>` | config default (`overlay`) | Sets bar mode |
| `--edge <top\|bottom>` | config default (`top`) | Sets bar edge |
| `--theme <PATH>` | config default (`themes/default.ron`) | Path to `.ron` theme |
| `--config <PATH>` | `%APPDATA%\WinShell\config.ron` | Path to `.ron` config |
| `--hide-explorer-taskbar` | `false` | Hides Explorer `Shell_TrayWnd` while running; restores on exit |
| `--validate-theme <PATH>` | none | Compiles theme and exits (`0` valid, `2` invalid) |
| `--json` | `false` | Emits JSON for `--validate-theme` |
| `--dump-snapshot` | `false` | Starts backend, captures initial snapshot, prints JSON, shuts down (`0` success, `1` backend error) |
| `--supervisor` | `false` | Runs parent watchdog spawning `--child` |
| `--child` | `false` | Internal flag for supervised worker process |

### 5.3 JSON Schemas

#### `ThemeValidationResponseJson` (`--validate-theme <PATH> --json`)
```json
{
  "ok": true,
  "file_path": "themes/default.ron",
  "schema_version": 1,
  "generation": 1,
  "counts": {
    "tokens": 12,
    "styles": 6,
    "nodes": 10,
    "child_indices": 9,
    "strings": 4
  },
  "diagnostics": []
}
```
On validation failure (`exit code 2`):
```json
{
  "ok": false,
  "file_path": "themes/broken.ron",
  "schema_version": null,
  "generation": null,
  "counts": null,
  "diagnostics": [
    {
      "code": "E_THEME_ALIAS_CYCLE",
      "severity": "error",
      "message": "Token alias cycle detected: accent -> primary -> accent",
      "target": "accent",
      "timestamp_ms": 1766516340000
    }
  ]
}
```

#### `ShellSnapshotJson` (`--dump-snapshot`)
```json
{
  "schema_version": 1,
  "generation": 1,
  "os_build": 26200,
  "bar_mode": "overlay",
  "bar_edge": "top",
  "fullscreen_occluded": false,
  "monitors": [
    {
      "id": 65537,
      "device_name": "\\\\.\\DISPLAY1",
      "bounds": { "left": 0, "top": 0, "right": 2560, "bottom": 1440 },
      "work_area": { "left": 0, "top": 0, "right": 2560, "bottom": 1392 },
      "dpi_scale": 1.25,
      "is_primary": true
    }
  ],
  "windows": [
    {
      "key": { "hwnd": 131234, "pid": 4820, "created_filetime": 134100000000000000 },
      "title": "Terminal",
      "exe_path": "C:\\Program Files\\WindowsApps\\...\\WindowsTerminal.exe",
      "icon_key": 9876543210123456789,
      "monitor_id": 65537,
      "flags": 1,
      "z_order_rank": 0
    }
  ],
  "active_window": { "hwnd": 131234, "pid": 4820, "created_filetime": 134100000000000000 },
  "audio": { "available": true, "volume": 0.65, "muted": false, "endpoint_name": "Speakers" },
  "battery": { "present": false, "percent": null, "charging": false, "ac_online": true },
  "network": { "connected": true, "kind": "ethernet", "interface_name": "Ethernet" },
  "clock": { "year": 2026, "month": 12, "day": 23, "hour": 19, "minute": 59, "second": 0, "weekday": 3 },
  "recent_diagnostics": []
}
```

#### `DiagnosticEventJson` (structured JSON log & snapshot field)
```json
{
  "code": "E_WIN32_HWND_STALE",
  "severity": "warn",
  "message": "Skipped FocusWindow because PID/creation time did not match HWND",
  "target": "131234",
  "timestamp_ms": 1766516340000
}
```

### 5.4 Error Code Registry (`crates/shell-state/src/error.rs`)

| Code | Severity | Trigger | Recovery |
|---|---|---|---|
| `E_THEME_IO` | `error` | Cannot read theme file or exceeds `1_048_576` bytes | Keep active theme |
| `E_THEME_PARSE` | `error` | Invalid `.ron` syntax | Keep active theme |
| `E_THEME_SCHEMA_VERSION` | `error` | `schema_version != 1` | Keep active theme |
| `E_THEME_DUPLICATE_NAME` | `error` | Duplicate token, style, or node name | Keep active theme |
| `E_THEME_UNKNOWN_TOKEN` | `error` | Style or alias references missing token | Keep active theme |
| `E_THEME_ALIAS_CYCLE` | `error` | Token alias cycle or depth `> 32` | Keep active theme |
| `E_THEME_TYPE_MISMATCH` | `error` | Float slot receives Color/FontFamily, etc. | Keep active theme |
| `E_THEME_NODE_LIMIT` | `error` | Node count `> 2_048` or depth `> 32` | Keep active theme |
| `E_THEME_NODE_CYCLE` | `error` | Cyclic node children or leaf with children | Keep active theme |
| `E_THEME_MISSING_ROOT` | `error` | `root_node` or referenced style/child missing | Keep active theme |
| `E_THEME_INVALID_VALUE` | `error` | Non-finite float, negative radius/padding, `bar_height_px` outside `24.0..=96.0` | Keep active theme |
| `E_WIN32_COM_INIT` | `error` | `init_sta` fails on Win32 thread | Abort backend startup cleanly (`exit 1`) |
| `E_WIN32_HOOK_INSTALL` | `error` | `SetWinEventHook` returns null | Emit diagnostic; degrade to periodic poll fallback |
| `E_WIN32_APPBAR_REGISTER` | `warn` | `SHAppBarMessage(ABM_NEW)` fails | Fall back to `BarMode::Overlay` |
| `E_WIN32_AUDIO_ENDPOINT` | `warn` | No render audio endpoint or device unplugged | Publish `audio.available = false` |
| `E_WIN32_HWND_STALE` | `warn` | `WindowKey` PID or creation time mismatch | Drop command, trigger window re-sync |
| `E_WIN32_FOCUS_DENIED` | `warn` | `SetForegroundWindow` returns false | Log diagnostic, do not retry loop |
| `E_WIN32_QUEUE_FULL` | `warn` | Bounded channel saturated | Drop command and increment counter |
| `E_WIN32_ICON_TIMEOUT` | `warn` | Shell icon worker exceeded `500 ms` soft deadline | Use fallback placeholder glyph |
| `E_CONFIG_PARSE` | `warn` | Invalid `config.ron` syntax | Boot with `ShellConfig::default()`, keep file intact |
| `E_CONFIG_VERSION` | `warn` | `config.ron` `schema_version != 1` | Boot with `ShellConfig::default()`, keep file intact |
| `E_LAUNCHER_EXEC` | `error` | `ShellExecuteExW` failed or target missing | Emit diagnostic, keep launcher responsive |

---

## 6. Key Data Flows (Mermaid)

```mermaid
flowchart TB
    subgraph Process["winshell Process (standard user, optional --supervisor parent)"]
        direction LR

        subgraph Win32["Win32 / COM Thread (STA + MsgWaitForMultipleObjects)"]
            W1["Hidden message HWND\n+ RegisterWindowMessage('TaskbarCreated')"]
            W2["SetWinEventHook\n(WINEVENT_OUTOFCONTEXT)"]
            W3["Core Audio (MTA callbacks -> PostMessageW)\nPower / Network / GetLocalTime"]
            W4["Taskbar filter & WindowKey coalescer"]
        end

        subgraph Workers["Background Workers"]
            direction TB
            B1["notify watcher (75ms debounce)\n+ shell-theme IR compiler"]
            B2["STA icon pool\n(500ms soft timeout)"]
            B3["Start Menu .lnk scanner\n+ nucleo-matcher index"]
        end

        subgraph UI["GPUI UI Thread (DX11 + DirectWrite + Taffy)"]
            U1["Visible HWNDs (bar + launcher)\nWS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST"]
            U2["SHAppBarMessage + WndProc\n(ABN_POSCHANGED / ABN_FULLSCREENAPP)"]
            U3["ArcSwap<ShellSnapshot>\nArcSwap<CompiledTheme>"]
            U4["Event-driven render / cx.notify()\n+ FocusWindow fast path"]
        end

        Win32 -- "Arc<ShellSnapshot>" --> UI
        UI -- "Bounded ShellCommand (128)" --> Win32
        Win32 -- "IconRequest (256)" --> B2
        B1 -- "ThemeEvent (8, gen++)" --> UI
        B2 -- "IconBitmap RGBA (256)" --> UI
        UI -- "LauncherQuery (32)" --> B3
        B3 -- "LauncherResults (32)" --> UI
    end

    OS["Windows User-Mode APIs\n(user32, shell32, shcore, Core Audio)"]
    DWM["DWM Compositor\n(Mica/Acrylic Win11, solid alpha Win10 19045)"]

    Win32 <--> OS
    B2 <--> OS
    B3 <--> OS
    UI <--> DWM
```

---

## 7. Decisions, Rejected Alternatives, Edge Cases, and Security Constraints

### 7.1 Architectural Decisions
- **Standalone `gpui 0.3.0`** (Apache-2.0): direct DX11 + DirectWrite rendering with Taffy layout and event-driven redraws (`cx.notify()`).
- **Split `HWND` ownership**: Win32 thread owns only the hidden hook/event `HWND`; GPUI UI thread owns visible bar/launcher `HWND`s, DWM backdrop attributes, and `SHAppBarMessage` callbacks — eliminates cross-thread `SendMessage` deadlocks.
- **`FocusWindow` fast path**: Bar click handler executes `SetForegroundWindow` (after `WindowKey` PID+creation check) on the UI input thread to retain Windows' foreground-lock token; async queue fallback validates and handles restore-if-minimized (`SW_RESTORE`).
- **Core Audio callback forwarding**: `IMMNotificationClient` / `IAudioEndpointVolumeCallback` execute on MTA/RPC threads and only `PostMessageW` a lightweight integer event to the Win32 STA pump — zero shared mutable lock on state tables.
- **Newtyped `u32` arenas in `CompiledTheme`**: Cache-friendly flat `Vec` buffers with zero hash lookups during render.
- **Direct Win32 `GetLocalTime`** instead of `chrono` (`RUSTSEC-2026-0543`).
- **Optional `--supervisor` parent process**: Same executable spawns `--child`, detects non-zero exit/crash, restores Explorer taskbar (`ShowWindow(Shell_TrayWnd, SW_SHOW)`), and restarts up to 3 times inside 30 seconds before falling back to showing Explorer and exiting.

### 7.2 Rejected Alternatives
- **WebView2 / Electron / Tauri**: Violates zero browser runtime and near-zero idle overhead goals.
- **Interpreted theme scripting (Lua/JS/Rhai)**: Rejected for Phase 1; typed IR enums prevent frame-pacing spikes and arbitrary code execution.
- **Raw `usize` arena indices**: Larger memory footprint and allows cross-buffer indexing bugs.
- **Running the shell elevated**: Breaks UIPI drag-and-drop from standard apps and expands attack surface unnecessarily.
- **`tokio` multi-threaded runtime for the Win32 hook pump**: `SetWinEventHook(WINEVENT_OUTOFCONTEXT)` requires a classic message pump on the registering thread.
- **Blindly calling `DWMWA_SYSTEMBACKDROP_TYPE` on Win10 19045**: Unsupported prior to Windows 11 22H2 (build `22621`); gated by `windows_version::OsVersion::current()`.
- **`explorer.exe` `Shell_TrayWnd` hijacking in Phase 1**: Unsafe during coexistence; deferred to Phase 3 full shell replacement.

### 7.3 Edge Cases
- **Cloaked UWP / virtual desktop windows**: Filter using `DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED)` (`!= 0` excluded) alongside `IsWindowVisible`, `WS_EX_TOOLWINDOW`, `WS_EX_APPWINDOW`, and owner checks.
- **Recycled `HWND`s**: Always match `WindowKey { hwnd, pid, created_filetime }` before focusing or closing; if mismatch, emit `E_WIN32_HWND_STALE` and refresh window table.
- **Hung third-party windows**: Never call blocking `GetWindowTextW` / `SendMessageW`; use `SendMessageTimeoutW(..., SMTO_ABORTIFHUNG, 50, ...)`.
- **Explorer restart**: Register `RegisterWindowMessageW("TaskbarCreated")` and re-apply taskbar hide flag (if enabled) and AppBar registration when Explorer respawns.
- **No-battery desktops**: `SYSTEM_POWER_STATUS.BatteryFlag == 128` maps to `BatteryState { present: false, percent: None, .. }`.
- **Audio device hot-plug / unplug**: Catch endpoint invalidation (`AUDCLNT_E_DEVICE_INVALIDATED` / `OnDefaultDeviceChanged`), release old COM reference, publish `available = false`, and re-bind cleanly.
- **Rapid/partial editor saves**: `notify` watcher debounces `75 ms` and retries transient sharing-violation opens up to 3 times (`25 ms` spacing) before emitting `E_THEME_IO`.
- **Icon GPU texture growth**: GPUI `icon_cache.rs` enforces an LRU cap (`config.icon_cache_capacity`, default `256`) and evicts stale icons cleanly.
- **Fullscreen games/video**: When `ABN_FULLSCREENAPP` arrives with `lparam != 0`, set `fullscreen_occluded = true` and lower bar Z-order / hide until cleared.

### 7.4 Security Constraints
- Medium integrity (standard user) only; abort with warning log if launched elevated unless explicitly overridden? No — Phase 1 simply warns via `tracing::warn!` if running elevated and never requests UAC elevation.
- Zero listening TCP/UDP ports or named pipes in `v0.1.0`.
- `Win32_Networking_WinSock` is enabled solely for `GetAdaptersAddresses` / `IP_ADAPTER_ADDRESSES_LH` struct types — zero socket creation or listening calls are permitted.
- Strict `.ron` resource caps (`1 MiB` file size, `32` alias/tree depth, `2_048` nodes) prevent denial-of-service from malformed themes.
- `serde_json >= 1.0.157` mitigates `RUSTSEC-2026-0650`.
- Launcher launches only indexed `AppEntryId` targets via `ShellExecuteExW` with `lpFile` + `lpParameters` separated — never passes user query strings to `cmd.exe` or PowerShell.
- All `unsafe` blocks live exclusively in `shell-win32` and `shell-ui/{dwm_backdrop,appbar}.rs`, with `#![deny(unsafe_op_in_unsafe_fn)]` across the workspace.
- No `.unwrap()` / `.expect()` on runtime OS/IO results outside tests.