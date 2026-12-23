# WinShell — Step-by-Step Implementation Plan (`v0.1.0`)

Execution rules:
- Follow dependencies strictly. Parallelizable steps are explicitly marked `parallel-with:` and touch disjoint files.
- After completing each step, run its verification command, confirm the expected output, and update its line from `status: todo` to `status: done`.
- Do not modify `.agents/handoff/schema.md` without owner confirmation.

---

## Step 1 — Workspace Scaffold, Toolchain Pin, and Root Configs
- status: done
- dependencies: none
- parallel-with: none
- affected files:
  - `Cargo.toml`
  - `rust-toolchain.toml`
  - `.cargo/config.toml`
  - `rustfmt.toml`
  - `clippy.toml`
  - `crates/shell-state/Cargo.toml`
  - `crates/shell-state/src/lib.rs`
  - `crates/shell-theme/Cargo.toml`
  - `crates/shell-theme/src/lib.rs`
  - `crates/shell-win32/Cargo.toml`
  - `crates/shell-win32/src/lib.rs`
  - `crates/shell-ui/Cargo.toml`
  - `crates/shell-ui/src/main.rs`
- changes:
  1. Create root `Cargo.toml` with `resolver = "3"`, members `crates/shell-state`, `crates/shell-theme`, `crates/shell-win32`, `crates/shell-ui`, `[workspace.package]` (`version = "0.1.0"`, `edition = "2024"`, `rust-version = "1.100.1"`), `[workspace.lints.rust]` (`unsafe_op_in_unsafe_fn = "deny"`), and all `[workspace.dependencies]` versions and `windows` features listed in `schema.md` Section 2.2.
  2. Create `rust-toolchain.toml` pinning `channel = "1.100.1"`, `components = ["clippy", "rustfmt"]`, `targets = ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"]`.
  3. Create `.cargo/config.toml` setting `rustflags = ["-C", "target-feature=-crt-static"]` only if needed (or empty MSVC defaults with alias notes) and `[build]` jobs left to default.
  4. Create `rustfmt.toml` (`edition = "2024"`, `max_width = 100`) and `clippy.toml` (`msrv = "1.100.1"`).
  5. Create the 4 crate `Cargo.toml` files inheriting workspace dependencies (`[target.'cfg(windows)'.dependencies]` for `windows`, `windows-core`, `windows-version`, `gpui` where needed) and minimal compiling `lib.rs` / `main.rs` stubs (`fn main() {}`).
  6. Note: In `crates/shell-ui/Cargo.toml`, define `[[bin]] name = "winshell" path = "src/main.rs"`.
- verification command:
  - `cargo check --workspace`
- expected output:
  - Exit code `0`, `Finished dev profile` with zero errors.

---

## Step 2 — `shell-state` Shared Types, Error Registry, Channels, and JSON Contracts
- status: done
- dependencies: Step 1
- parallel-with: none
- affected files:
  - `crates/shell-state/src/lib.rs`
  - `crates/shell-state/src/ids.rs`
  - `crates/shell-state/src/error.rs`
  - `crates/shell-state/src/snapshot.rs`
  - `crates/shell-state/src/command.rs`
  - `crates/shell-state/src/config.rs`
  - `crates/shell-state/src/launcher.rs`
  - `crates/shell-state/src/channels.rs`
  - `crates/shell-state/tests/contract_tests.rs`
- changes:
  1. Implement `ids.rs`: `WindowHandle`, `WindowKey`, `MonitorId`, `AppEntryId`, `IconKey` (with `IconKey::from_path(&str)` using 64-bit FNV-1a on ASCII-lowercased path).
  2. Implement `error.rs`: `ErrorCode` enum containing all 22 codes from `schema.md` Section 5.4, `Severity` (`Info`, `Warn`, `Error`), `DiagnosticEvent { code, severity, message, target, timestamp_ms }`, and `DiagnosticEvent::now(...)` using `std::time::SystemTime`.
  3. Implement `snapshot.rs`: `BarMode`, `BarEdge`, `BackdropKind`, `RectPx`, `MonitorInfo`, `WindowFlags` (`bitflags!`), `WindowInfo`, `AudioState`, `BatteryState`, `NetworkKind`, `NetworkState`, `ClockSnapshot`, `ShellSnapshot` (with `SCHEMA_VERSION: u32 = 1`, `MAX_SNAPSHOT_DIAGNOSTICS: usize = 16`, `#[serde(rename_all = "snake_case")]` where shown in `schema.md` Section 5.3).
  4. Implement `command.rs`: `ShellCommand` enum matching `schema.md` Section 5.1.
  5. Implement `config.rs`: `ShellConfig` with `schema_version: u32 = 1`, `Default` impl, and `validate()` checking `launcher_hotkey` (`"Alt+Space"` or `"Ctrl+Space"`) and clamping `icon_cache_capacity` to `32..=1024`.
  6. Implement `launcher.rs`: `LauncherEntry`, `LauncherCacheFile`, `LauncherQuery`, `LauncherHit`, `LauncherResults`, `IconRequest`, `IconBitmap`.
  7. Implement `channels.rs`: bounded capacity constants (`CMD_QUEUE_CAP = 128`, `ICON_REQ_CAP = 256`, `ICON_RES_CAP = 256`, `THEME_RES_CAP = 8`, `SEARCH_REQ_CAP = 32`, `SEARCH_RES_CAP = 32`, `DIAG_CAP = 64`), `ShellChannels`, and `create_channels()`.
  8. Add `contract_tests.rs` testing `ShellSnapshot` JSON round-trip, `WindowKey` inequality on PID/creation mismatch, `IconKey` case-insensitivity, `ShellConfig::default()` invariants, and bounded channel capacity enforcement.
- verification command:
  - `cargo test -p shell-state`
- expected output:
  - Exit code `0`, all `contract_tests` passing (`0 failed`).

---

## Step 3 — `shell-theme` Schema, Validator, Arena IR Compiler, and Default Theme
- status: done
- dependencies: Step 2
- parallel-with: Step 4
- affected files:
  - `crates/shell-theme/src/lib.rs`
  - `crates/shell-theme/src/error.rs`
  - `crates/shell-theme/src/source.rs`
  - `crates/shell-theme/src/ir.rs`
  - `crates/shell-theme/src/validate.rs`
  - `crates/shell-theme/src/compile.rs`
  - `crates/shell-theme/tests/compiler_tests.rs`
  - `themes/default.ron`
- changes:
  1. Implement `error.rs`: `ThemeError` via `thiserror`, mapping cleanly to `DiagnosticEvent` using exact `E_THEME_*` codes.
  2. Implement `source.rs`: `ThemeSource`, `TokenDef`, `TokenExpr`, `ColorValue`, `StyleDef`, `NodeDef`, `NodeKindDef`, `TextBindingDef`, `ClockFormat`, `WidgetAction`, plus `MAX_THEME_BYTES`, `MAX_ALIAS_DEPTH`, `MAX_NODE_COUNT`, `MAX_TREE_DEPTH`, `SUPPORTED_THEME_SCHEMA_VERSION`.
  3. Implement `ir.rs`: `TokenId`, `StyleId`, `NodeId`, `StringId`, `ChildRange`, `ResolvedToken`, `CompiledStyle`, `CompiledNode`, `CompiledNodeKind`, `TextBinding`, `CompiledTheme`, and `ThemeCounts` / `ThemeValidationResponse` matching `schema.md` Section 5.3.
  4. Implement `validate.rs`: reject `schema_version != 1`, duplicate token/style/node names, unknown token/style/child/`root_node`, alias cycles and depth `> 32`, type mismatches (`Color`/`Float`/`FontFamily`), non-finite or negative numeric properties, `bar_height_px` outside `24.0..=96.0`, leaf nodes with children, node count `> 2_048`, tree depth `> 32`, and node graph cycles (3-color DFS).
  5. Implement `compile.rs`: `compile_str(src: &str, generation: u64) -> Result<CompiledTheme, Vec<DiagnosticEvent>>`, `compile_file(path: &Path, generation: u64) -> Result<CompiledTheme, Vec<DiagnosticEvent>>` (enforcing `1_048_576` byte limit before reading full buffer), and `validate_file_report(path: &Path) -> ThemeValidationResponse`. Intern strings into `strings: Vec<SmolStr>` and drop compile-time `HashMap`s before returning `CompiledTheme`.
  6. Author `themes/default.ron`: clean dark native bar (`bar_height_px: 40.0`, `backdrop: Acrylic`, `schema_version: 1`) containing tokens for backgrounds/foregrounds/hover/active/urgent/radii/padding/font, styles, and a root `Row` containing `LauncherButton`, `WindowList`, `Spacer`, `NetworkLabel`, `BatteryState`, `VolumeButton`, and `Clock`.
  7. Add `compiler_tests.rs` verifying `themes/default.ron` compiles with all FK invariants intact, plus negative tests for every single `E_THEME_*` error code.
- verification command:
  - `cargo test -p shell-theme --test compiler_tests`
- expected output:
  - Exit code `0`, all compiler and negative validation tests passing (`0 failed`).

---

## Step 4 — `shell-win32` OS Detection, Window Filter, `SetWinEventHook`, and `FocusWindow` Guard
- status: done
- dependencies: Step 2
- parallel-with: Step 3
- affected files:
  - `crates/shell-win32/src/lib.rs`
  - `crates/shell-win32/src/os_version.rs`
  - `crates/shell-win32/src/window_filter.rs`
  - `crates/shell-win32/src/focus.rs`
  - `crates/shell-win32/src/win_events.rs`
  - `crates/shell-win32/tests/window_filter_tests.rs`
- changes:
  1. Implement `os_version.rs`: pure-Rust `OsCapabilities { build: u32, supports_system_backdrop: bool }` (`build >= 22621`), plus `#[cfg(windows)] pub fn detect() -> OsCapabilities` using `windows_version::OsVersion::current()`.
  2. Implement `window_filter.rs`: pure-Rust `RawWindowProps` (`is_visible`, `is_cloaked`, `has_toolwindow`, `has_appwindow`, `has_owner`, `has_title`, `is_shell_window`, `is_self_process`) and `is_taskbar_eligible(props: &RawWindowProps) -> bool` matching standard Windows taskbar rules. Add `#[cfg(windows)] pub fn enumerate_windows(...)` using `EnumWindows`, `DwmGetWindowAttribute(DWMWA_CLOAKED)`, `SendMessageTimeoutW(..., SMTO_ABORTIFHUNG, 50, ...)`, `GetWindowThreadProcessId`, `GetProcessTimes` (`created_filetime`), and `QueryFullProcessImageNameW`.
  3. Implement `focus.rs`: `#[cfg(windows)] pub fn verify_window_key(key: WindowKey) -> Result<HWND, DiagnosticEvent>` and `focus_window_on_input_thread(key: WindowKey) -> Result<(), DiagnosticEvent>` (`SW_RESTORE` if iconic + `SetForegroundWindow`, returning `E_WIN32_HWND_STALE` or `E_WIN32_FOCUS_DENIED` on failure) and `close_window(key: WindowKey)` posting `WM_CLOSE`.
  4. Implement `win_events.rs`: `#[cfg(windows)]` RAII guard owning `HWINEVENTHOOK` handles for `EVENT_OBJECT_CREATE`, `EVENT_OBJECT_DESTROY`, `EVENT_OBJECT_SHOW`, `EVENT_OBJECT_HIDE`, `EVENT_OBJECT_NAMECHANGE`, `EVENT_OBJECT_CLOAKED`, `EVENT_OBJECT_UNCLOAKED`, `EVENT_SYSTEM_FOREGROUND`, `EVENT_SYSTEM_MINIMIZESTART`, `EVENT_SYSTEM_MINIMIZEEND`, using `WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS`, unhooked on `Drop`.
  5. Add `window_filter_tests.rs` testing `is_taskbar_eligible` (cloaked UWP rejected, `WS_EX_TOOLWINDOW` without `WS_EX_APPWINDOW` rejected, owned dialog rejected, self process rejected, normal visible window accepted) and `OsCapabilities` for builds `19045` vs `26100`/`26200`/`26300`.
- verification command:
  - `cargo test -p shell-win32 --test window_filter_tests`
- expected output:
  - Exit code `0`, all window-filter and OS-capability tests passing (`0 failed`).

---

## Step 5 — `shell-win32` Core Audio, Power, Network, Clock, Explorer Guard, and Commands
- status: done
- dependencies: Step 4
- parallel-with: Step 6
- affected files:
  - `crates/shell-win32/src/lib.rs`
  - `crates/shell-win32/src/audio.rs`
  - `crates/shell-win32/src/power.rs`
  - `crates/shell-win32/src/network.rs`
  - `crates/shell-win32/src/clock.rs`
  - `crates/shell-win32/src/explorer_bar.rs`
  - `crates/shell-win32/src/commands.rs`
- changes:
  1. Implement `audio.rs`: `#[cfg(windows)] AudioController` wrapping `IMMDeviceEnumerator` + `IAudioEndpointVolume` (`Win32_Media_Audio`, `Win32_Media_Audio_Endpoints`, `Win32_System_Com_StructuredStorage`, `Win32_System_Variant`). Register `IMMNotificationClient` and `IAudioEndpointVolumeCallback` via `#[implement(...)]` whose callbacks **only** `PostMessageW` custom `WM_APP_AUDIO_CHANGED` to the hidden message `HWND`. Handle missing/unplugged endpoints cleanly (`available = false`, `E_WIN32_AUDIO_ENDPOINT`).
  2. Implement `power.rs`: `read_battery_state() -> BatteryState` via `GetSystemPowerStatus`, returning `present: false` when `BatteryFlag == 128` and `percent: None` when `BatteryLifePercent == 255`.
  3. Implement `network.rs`: `read_network_state() -> NetworkState` via `INetworkListManager` / `GetAdaptersAddresses` (`IpHelper`) classifying `Disconnected`, `Ethernet`, `Wifi`, `Cellular`, `Other`.
  4. Implement `clock.rs`: `read_clock() -> ClockSnapshot` via Win32 `GetLocalTime` and `format_clock(clock: &ClockSnapshot, format: ClockFormat) -> SmolStr` (pure Rust, testable on all OSes).
  5. Implement `explorer_bar.rs`: `ExplorerTaskbarGuard` finding `Shell_TrayWnd` (and `Shell_SecondaryTrayWnd`), hiding via `ShowWindow(..., SW_HIDE)` when opted in, exposing `restore()`, and calling `restore()` in `Drop`.
  6. Implement `commands.rs`: dispatcher executing `ShellCommand` (`CloseWindow`, `SetVolume`, `AdjustVolume`, `ToggleMute`, `FocusWindow` fallback, `LaunchApp`, `SetBarMode`, `SetBarEdge`, `ReloadTheme`, `Shutdown`).
- verification command:
  - `cargo check -p shell-win32 --target x86_64-pc-windows-msvc`
- expected output:
  - Exit code `0`, zero warnings/errors.

---

## Step 6 — `shell-theme` Debounced File Watcher & Atomic Hot-Reload Pipeline
- status: done
- dependencies: Step 3
- parallel-with: Step 5
- affected files:
  - `crates/shell-theme/src/lib.rs`
  - `crates/shell-theme/src/watcher.rs`
  - `crates/shell-theme/tests/watcher_tests.rs`
- changes:
  1. Implement `watcher.rs`: `ThemeWatcher` spawning a dedicated background thread using `notify 9.0.1` watching the theme file's parent directory (handles atomic editor save-by-rename), filtering to the target filename, debouncing `75 ms`, retrying transient file-lock/share errors up to 3 times with `25 ms` backoff, compiling via `compile_file(path, next_gen)`, incrementing `generation` only on success, sending `ThemeEvent::Compiled(Arc<CompiledTheme>)` or `ThemeEvent::Diagnostic(DiagnosticEvent)` over `theme_tx`, and stopping cleanly on `Drop`.
  2. Add `watcher_tests.rs` creating a temp directory with a valid theme: verify initial compile succeeds, saving a broken theme emits `ThemeEvent::Diagnostic` with `code == ErrorCode::EThemeParse` (or `EThemeAliasCycle`) without replacing generation, and saving a valid updated theme increments `generation` by `1`.
- verification command:
  - `cargo test -p shell-theme`
- expected output:
  - Exit code `0`, both `compiler_tests` and `watcher_tests` passing (`0 failed`).

---

## Step 7 — `shell-win32` STA Icon Pool, Start Menu Indexer, Config I/O, and Message Loop Backend
- status: done
- dependencies: Step 5
- parallel-with: none
- affected files:
  - `crates/shell-win32/src/lib.rs`
  - `crates/shell-win32/src/icons.rs`
  - `crates/shell-win32/src/app_index.rs`
  - `crates/shell-win32/src/config_io.rs`
  - `crates/shell-win32/src/message_loop.rs`
  - `crates/shell-win32/src/backend.rs`
  - `crates/shell-win32/tests/app_index_tests.rs`
- changes:
  1. Implement `icons.rs`: dedicated STA worker thread (`windows_core::init_sta()`) draining `icon_req_rx`, extracting icons via `SHGetFileInfoW` + `GetDIBits` into premultiplied RGBA8 `IconBitmap`, enforcing a `500 ms` soft deadline logging `E_WIN32_ICON_TIMEOUT` for slow extensions, and sending results to `icon_res_tx`.
  2. Implement `app_index.rs`: pure-Rust `AppIndex` backed by `nucleo-matcher 0.3.1` (`search(&mut self, query: &str, limit: usize) -> Vec<LauncherHit>`), plus `#[cfg(windows)]` Start Menu `.lnk` resolver (`IShellLinkW` + `IPersistFile`) scanning machine and user Programs folders, persisting/loading `%LOCALAPPDATA%\WinShell\launcher-cache.json` (`schema_version == 1`, rebuild on mismatch/corruption), and `launch_entry(entry: &LauncherEntry)` using `ShellExecuteExW` with separated `lpFile`/`lpParameters`.
  3. Implement `config_io.rs`: `load_config(path: &Path) -> (ShellConfig, Vec<DiagnosticEvent>)` never overwriting corrupt/wrong-version files and returning `E_CONFIG_PARSE` / `E_CONFIG_VERSION`.
  4. Implement `message_loop.rs`: hidden message-only `HWND`, `WM_APP_CMD_WAKE`, `WM_APP_AUDIO_CHANGED`, `WM_DISPLAYCHANGE`, `WM_POWERBROADCAST`, `WM_TIMER` (`1000 ms` clock tick), and `RegisterWindowMessageW("TaskbarCreated")` handling inside `MsgWaitForMultipleObjects`. Coalesce dirty flags and publish a new `Arc<ShellSnapshot>` only when visible snapshot fields change.
  5. Implement `backend.rs`: `Win32BackendHandle` with `start(config, channels, notify_ui)`, `capture_single_snapshot(config)` (for `--dump-snapshot`), and graceful `shutdown()` joining threads and restoring Explorer taskbar.
  6. Add `app_index_tests.rs` verifying `nucleo-matcher` ranking (`"term"` ranks `"Windows Terminal"` above `"Settings"`), empty query returns top deterministic entries, and stale cache `schema_version` triggers clean rebuild.
- verification command:
  - `cargo test -p shell-win32`
- expected output:
  - Exit code `0`, all `window_filter_tests` and `app_index_tests` passing (`0 failed`).

---

## Step 8 — `shell-ui` GPUI Shell Surfaces, Theme Renderer, DWM Backdrop, and `AppBar`
- status: done
- dependencies: Step 6, Step 7
- parallel-with: none
- affected files:
  - `Cargo.toml`
  - `crates/shell-ui/Cargo.toml`
  - `crates/shell-ui/src/state.rs`
  - `crates/shell-ui/src/dwm_backdrop.rs`
  - `crates/shell-ui/src/appbar.rs`
  - `crates/shell-ui/src/icon_cache.rs`
  - `crates/shell-ui/src/theme_renderer.rs`
  - `crates/shell-ui/src/bar_view.rs`
- changes:
  1. Add `gpui_platform = "=0.3.0"` (default features, no Linux/macOS features) and `raw-window-handle = "0.6.2"` to the workspace and `shell-ui` dependencies; pin `gpui` to `"=0.3.0"`.
  2. Extract the Win32 `HWND` via `raw_window_handle::HasWindowHandle::window_handle(window)` -> `RawWindowHandle::Win32(h)` -> `h.hwnd.get()` (not `gpui::Window::window_handle()`, which returns `AnyWindowHandle`); use it for `dwm_backdrop.rs` and `appbar.rs`.
  1. Implement `state.rs`: `ShellGlobal` stored in `gpui::Global` holding `ArcSwap<ShellSnapshot>`, `ArcSwap<CompiledTheme>`, `ShellChannels`, `last_theme_generation: u64`, and `latest_launcher_results: Vec<LauncherHit>`.
  2. Implement `dwm_backdrop.rs`: `#[cfg(windows)] apply_backdrop(hwnd: isize, backdrop: BackdropKind, os_caps: OsCapabilities)` calling `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE, ...)` on Win11 `>= 22621` (`DWMSBT_MAINWINDOW` for `Mica`, `DWMSBT_TRANSIENTWINDOW` for `Acrylic`, `DWMSBT_NONE` for `None`), and no-op returning fallback translucent flag on Win10 `19045`.
  3. Implement `appbar.rs`: `#[cfg(windows)] AppBarController` applying `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST`, registering/updating/unregistering `SHAppBarMessage` (`ABM_NEW`, `ABM_QUERYPOS`, `ABM_SETPOS`, `ABM_REMOVE`) on the visible bar `HWND`, handling `ABN_POSCHANGED` and `ABN_FULLSCREENAPP` via subclassed `WndProc`, and falling back to `BarMode::Overlay` with `E_WIN32_APPBAR_REGISTER` if registration fails.
  4. Implement `icon_cache.rs`: bounded LRU cache (`parking_lot::Mutex`, capacity from `config.icon_cache_capacity`) converting incoming `IconBitmap` RGBA buffers into GPUI `RenderImage`, returning `None` on miss while avoiding duplicate `IconRequest`s.
  5. Implement `theme_renderer.rs`: recursive non-allocating walk over `CompiledTheme` starting at `theme.root`, reading `nodes[id.0]`, `styles[node.style.0]`, `child_indices[start..start+len]`, and `strings[sid.0]` directly — zero parsing, zero hash lookups during `render()`. Bind `TextBinding` variants to `ShellSnapshot`, `WindowList` to clickable taskbar items calling `shell_win32::focus::focus_window_on_input_thread(win.key)` synchronously on left click and `ShellCommand::CloseWindow` on middle click.
  6. Implement `bar_view.rs`: GPUI `Render` view invoking `theme_renderer::render_node`, updating DWM backdrop only when `last_theme_generation != theme.generation`, and notifying only on snapshot/theme/icon updates (zero idle frames).
- verification command:
  - `cargo check -p shell-ui --target x86_64-pc-windows-msvc`
- expected output:
  - Exit code `0`, zero warnings/errors.

---

## Step 9 — `shell-ui` Launcher Overlay, CLI, and `--supervisor` Watchdog
- status: done
- dependencies: Step 8
- parallel-with: none
- affected files:
  - `crates/shell-ui/src/launcher_view.rs`
  - `crates/shell-ui/src/cli.rs`
  - `crates/shell-ui/src/supervisor.rs`
  - `crates/shell-ui/src/runtime.rs`
  - `crates/shell-ui/src/main.rs`
- changes:
  1. Implement `launcher_view.rs`: centered overlay view toggled by `Alt+Space` (`RegisterHotKey`) or `WidgetAction::ToggleLauncher`, capturing typed query text, incrementing `request_id`, sending `LauncherQuery`, discarding stale `request_id` responses, supporting `Up`/`Down`/`Enter`/`Escape`, displaying icons via `icon_cache`, and emitting `ShellCommand::LaunchApp(entry.id)` on `Enter`/click.
  2. Implement `cli.rs`: `clap` parser matching `schema.md` Section 5.2 (`--mode`, `--edge`, `--theme`, `--config`, `--hide-explorer-taskbar`, `--validate-theme`, `--json`, `--dump-snapshot`, `--supervisor`, `--child`).
  3. Implement `supervisor.rs`: parent loop spawning current executable with `--child` + forwarded flags; on non-zero exit, calls `shell_win32::explorer_bar::restore_explorer_taskbar()`, restarts up to 3 times within a 30-second window, and after exceeding retries restores Explorer taskbar and exits with child's last exit code.
  4. Implement `runtime.rs`: wires `tracing_subscriber` (JSON/text via `RUST_LOG`), panic hook restoring Explorer taskbar, `config_io::load_config`, `shell_theme::compile_file` + `ThemeWatcher`, `Win32BackendHandle::start`, background bridge task waking GPUI via `cx.update(...)` on channel events, and GPUI `gpui_platform::application().run(...)` opening the bar and hidden launcher windows.
  5. Implement `main.rs`: dispatches `--validate-theme` (exit `0`/`2`), `--dump-snapshot` (exit `0`/`1`), `--supervisor`, or normal/child runtime.
- verification command:
  - `cargo run -p shell-ui -- --validate-theme themes/default.ron --json`
- expected output:
  - Exit code `0`, JSON stdout with `"ok": true`, `"schema_version": 1`, `"diagnostics": []`.

---

## Step 10 — Workspace Verification, ARM64 Cross-Check, and Release Build
- status: done
- dependencies: Step 9
- parallel-with: none
- affected files:
  - none (verification only; fix only defects found in Steps 1–9)
- changes:
  1. Run formatting, strict Clippy lints, full workspace tests, x64 release build, ARM64 cross-check, and CLI smoke tests (`--validate-theme`, `--dump-snapshot`).
  2. Confirm zero `unwrap()`/`expect()` calls in runtime paths outside tests and zero `chrono` references in `Cargo.lock`.
- verification command:
  - `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo build --release -p shell-ui --target x86_64-pc-windows-msvc && cargo check --workspace --target aarch64-pc-windows-msvc && cargo run -p shell-ui -- --dump-snapshot`
- expected output:
  - Exit code `0` for every command; `--dump-snapshot` prints valid `ShellSnapshotJson` containing `"schema_version": 1` and at least one monitor.