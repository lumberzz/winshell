# WinShell (`v0.1.0`)

Native, GPU-accelerated Windows shell bar and launcher written in Rust on top of
standalone [`gpui 0.3.0`](https://crates.io/crates/gpui) (DirectX 11 + DirectWrite + Taffy)
and typed Win32 bindings (`windows 0.101.0`). No WebView, no browser runtime, no listening
sockets, and no scripting interpreter.

## Workspace

| Crate | Purpose |
|---|---|
| `crates/shell-state` | Shared data contracts: newtyped IDs, `E_*` error registry, `ShellSnapshot` model, `ShellCommand`, `ShellConfig`, launcher/icon messages, bounded channel bundles (pure Rust, no `unsafe`). |
| `crates/shell-theme` | `.ron` theme schema, validator, arena-based `CompiledTheme` IR compiler, and debounced (75 ms) hot-reload watcher (pure Rust, no `unsafe`). |
| `crates/shell-win32` | Win32/COM backend: OS build detection, taskbar window filter, `SetWinEventHook` guard, `WindowKey` focus/close guard, Core Audio controller, power/network/clock readers, Explorer taskbar hide/restore guard, STA icon pool, Start Menu `.lnk` indexer with `nucleo-matcher`, config I/O, hidden message window and event loop, `Win32BackendHandle`. |
| `crates/shell-ui` | `winshell` binary: CLI, GPUI bar + launcher views, theme renderer, DWM backdrop adapter, `SHAppBarMessage` controller, bounded LRU icon cache, event pump, `--supervisor` watchdog. |

The full architecture, data schemas, JSON contracts, CLI flags and error codes are in
[`schema.md`](schema.md); the numbered implementation plan (all steps completed) is in
[`plan.md`](plan.md).

## Requirements

- Windows 10 22H2 (build `19045`) or Windows 11 (builds `22621`–`26300` target range).
- Rust toolchain pinned by `rust-toolchain.toml` (`1.100.1`, components `clippy`/`rustfmt`,
  targets `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`).

## Common commands

```powershell
# Quick theme validation (JSON report, exit 0 valid / 2 invalid)
cargo run -p shell-ui -- --validate-theme themes/default.ron --json

# Print one live backend snapshot as JSON and exit
cargo run -p shell-ui -- --dump-snapshot

# Launch the bar in safe overlay mode
cargo run -p shell-ui -- --mode overlay --edge top --theme themes/default.ron

# Full verification
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p shell-ui --target x86_64-pc-windows-msvc
cargo check --workspace --target aarch64-pc-windows-msvc
```

## CLI flags

`--mode <overlay|appbar>`, `--edge <top|bottom>`, `--theme <PATH>`, `--config <PATH>`,
`--hide-explorer-taskbar`, `--validate-theme <PATH>`, `--json`, `--dump-snapshot`,
`--supervisor`, `--child`.

## Highlights

- Overlay or AppBar bar mode on top/bottom edge, with automatic fallback to Overlay
  (`E_WIN32_APPBAR_REGISTER`) and `ABN_POSCHANGED` / `ABN_FULLSCREENAPP` handling.
- Taskbar window list with active/urgent styling, icons, left-click synchronous focus
  (foreground-lock preserving) and middle-click close guarded by `WindowKey`.
- Typed status widgets (`Clock`, `VolumePercent`, `MuteIcon`, `BatteryPercent`,
  `BatteryState`, `NetworkLabel`, `ActiveWindowTitle`) bound to the compiled theme IR.
- Launcher overlay (`Alt+Space` / `Ctrl+Space` or the launcher button) with fuzzy Start Menu
  `.lnk` indexing, JSON cache rebuild on stale/corrupt cache, and `ShellExecuteExW` launch
  with separated `lpFile`/`lpParameters`.
- Debounced theme hot reload with atomic `ArcSwap<CompiledTheme>` swap; invalid themes keep
  the active theme untouched.
- DWM system backdrop (`DWMWA_SYSTEMBACKDROP_TYPE`) on Windows 11 build `>= 22621` with a
  solid translucent fallback on Windows 10 22H2.

## Notes

- Dependency pins follow `schema.md` §2.2 with two approved amendments: `gpui_platform = "=0.3.0"`
  and `raw-window-handle = "0.6.2"` were added because `gpui 0.3.0` requires the separate
  platform backend crate; the `windows` feature list additionally enables
  `Win32_NetworkManagement_Ndis` and `Win32_Networking_WinSock` for `GetAdaptersAddresses`
  (no WinSock socket APIs are used).
- `unsafe` is confined to `crates/shell-win32` and `crates/shell-ui/src/{dwm_backdrop,appbar}.rs`,
  with `unsafe_op_in_unsafe_fn = "deny"` across the workspace.
