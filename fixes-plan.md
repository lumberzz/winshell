Step	Priority	Parallel With	Affected Files
F1 — Launcher focus & styles	High	F2, F3, F5, F6	crates/shell-ui/src/appbar.rs, crates/shell-ui/src/launcher_view.rs, crates/shell-ui/src/runtime.rs
F2 — Hidden broadcast HWND	High	F1, F3, F5, F6	crates/shell-win32/src/message_loop.rs
F3 — Supervisor exit-code mapping & logging	High	F1, F2, F5, F6	crates/shell-ui/src/supervisor.rs
F4 — In-place Core Audio volume refresh	Medium	F1, F3, F5, F6	crates/shell-win32/src/audio.rs, crates/shell-win32/src/message_loop.rs (wait for F2)
F5 — Theme seam, icon error code, stable window IDs	Low	F1, F2, F3, F6	themes/default.ron, crates/shell-win32/src/icons.rs, crates/shell-ui/src/theme_renderer.rs
F6 — Evict dropped RenderImages from GPUI atlas	Low	F1, F2, F3, F5	crates/shell-ui/src/icon_cache.rs, crates/shell-ui/src/bar_view.rs, crates/shell-ui/src/runtime.rs (wait for F1)
F7 — Wire ReloadTheme & wake GPUI on AppBar events	Medium	none	crates/shell-theme/src/watcher.rs, crates/shell-ui/src/state.rs, crates/shell-ui/src/appbar.rs, crates/shell-ui/src/bar_view.rs, crates/shell-ui/src/runtime.rs (wait for F1, F6)
F8 — Final workspace verification	Gate	none	none (wait for F1–F7)
Step Details

    Step F1 — Fix launcher window focus (WS_EX_NOACTIVATE)

        Changes:

            In crates/shell-ui/src/appbar.rs: add apply_launcher_window_styles(hwnd: isize) setting WS_EX_TOOLWINDOW | WS_EX_TOPMOST without WS_EX_NOACTIVATE (and clearing WS_EX_NOACTIVATE if present), plus show_window_activate(hwnd: isize) using ShowWindow(hwnd, SW_SHOW) and SetWindowPos(..., HWND_TOPMOST, ..., SWP_NOMOVE | SWP_NOSIZE). Keep apply_overlay_window_styles and show_window_no_activate strictly for the bar window.

            In crates/shell-ui/src/runtime.rs (spawn_runtime_tasks): replace appbar::apply_overlay_window_styles(launcher_hwnd) with appbar::apply_launcher_window_styles(launcher_hwnd).

            In crates/shell-ui/src/launcher_view.rs (set_window_hidden): call appbar::show_window_activate(hwnd) when showing instead of appbar::show_window_no_activate(hwnd).

        Verify: cargo check -p shell-ui --target x86_64-pc-windows-msvc (exit 0).

    Step F2 — Replace HWND_MESSAGE with a hidden top-level broadcast window

        Changes:

            In crates/shell-win32/src/message_loop.rs (run_backend_loop): pass None instead of Some(HWND_MESSAGE) as parent in CreateWindowExW (keep window unshown, 0, 0, 0, 0, WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) so it actually receives top-level HWND_BROADCAST messages (TaskbarCreated, WM_DISPLAYCHANGE, WM_POWERBROADCAST).

            Keep the 1s WM_TIMER monitor check as a lightweight fallback, or only run enumerate_monitors() on DIRTY_MONITORS | DIRTY_TASKBAR (still safe to refresh on DIRTY_TIMER if you want extra resilience—document why).

            Verify DestroyWindow and UnregisterClassW still run cleanly in teardown.

        Verify: cargo check -p shell-win32 --target x86_64-pc-windows-msvc (exit 0).

    Step F3 — Fix --supervisor negative/out-of-range exit codes and crash error log

        Changes:

            In crates/shell-ui/src/supervisor.rs (exit_code_from_i32): map 0 => ExitCode::SUCCESS, 1..=255 => ExitCode::from(code as u8), and any negative or > 255 non-zero value (e.g. Windows NTSTATUS -1073741819 / 0xC0000005) to ExitCode::from(1).

            Update unit test exit_codes_are_clamped_to_valid_range to assert exit_code_from_i32(-5) == ExitCode::from(1), exit_code_from_i32(-1073741819) == ExitCode::from(1), and exit_code_from_i32(300) == ExitCode::from(1) (or document 255—just never 0 for non-zero crashes).

            In run_supervisor: remove the misleading code = %ErrorCode::EWin32ComInit field from the restart-limit-exceeded error log; log the raw exit_code and restart count cleanly instead (do not add a new ErrorCode variant unless confirmed).

        Verify: cargo test -p shell-ui supervisor::tests (exit 0, all tests passing).

    Step F4 — Split Core Audio volume updates from device rebinds

        Changes:

            In crates/shell-win32/src/audio.rs:

                Add pub fn refresh_volume(&mut self) -> Vec<DiagnosticEvent> that reads GetMasterVolumeLevelScalar() and GetMute() on the existing self.endpoint without unregistering callbacks or recreating COM interfaces; only fall back to bind_default_endpoint() if either call returns an error (e.g. AUDCLNT_E_DEVICE_INVALIDATED).

                Keep pub fn refresh_device(&mut self) -> Vec<DiagnosticEvent> calling bind_default_endpoint() (or keep refresh() as an alias if anything else calls it).

            In crates/shell-win32/src/message_loop.rs:

                Split DIRTY_AUDIO into DIRTY_AUDIO_VOLUME (wparam.0 == AUDIO_EVENT_VOLUME_CHANGED) and DIRTY_AUDIO_DEVICE (wparam.0 == AUDIO_EVENT_DEVICE_CHANGED).

                Handle DIRTY_AUDIO_DEVICE first with refresh_device(); only run refresh_volume() if DIRTY_AUDIO_VOLUME is set and DIRTY_AUDIO_DEVICE was not already handled in the same tick.

        Verify: cargo test -p shell-win32 (exit 0, zero warnings).

    Step F5 — Fix spacer alpha seam, icon queue error code, and taskbar item IDs

        Changes:

            In themes/default.ron: remove background: Some("bg") from the "spacer" style so it doesn't double-blend translucent alpha over "root".

            In crates/shell-win32/src/icons.rs (worker_loop): when icon_res_tx.try_send(bitmap).is_err(), log ErrorCode::EWin32QueueFull instead of ErrorCode::EWin32IconTimeout.

            In crates/shell-ui/src/theme_renderer.rs (render_window_item): change .id(("winshell-window-item", index)) to .id(("winshell-window-item", window_info.key.hwnd.0)) (remove unused index parameter and _muted parameter if dead).

        Verify: cargo test -p shell-theme --test compiler_tests && cargo check --workspace --target x86_64-pc-windows-msvc (exit 0).

    Step F6 — Reclaim evicted RenderImages from GPUI's atlas

        Changes:

            In crates/shell-ui/src/icon_cache.rs: return evicted Option<Arc<RenderImage>> values from insert_bitmap (or store evicted images in a small Vec<Arc<RenderImage>> drained via pub fn take_evicted(&self) -> Vec<Arc<RenderImage>>). Keep unit tests passing.

            In crates/shell-ui/src/bar_view.rs (BarView::render) and/or crates/shell-ui/src/runtime.rs (handle_ui_events): drain evicted images and call window.drop_image(image) on the owning GPUI window handle (ignore Err if window is closing). Do not hold the IconCache mutex while calling window.drop_image.

        Verify: cargo test -p shell-ui icon_cache::tests && cargo check -p shell-ui --target x86_64-pc-windows-msvc (exit 0).

    Step F7 — Wire manual ReloadTheme and AppBar WndProc wakeups

        Changes:

            In crates/shell-theme/src/watcher.rs: add pub fn trigger_reload(&self) sending () on a cloned raw_tx (try_send, ignoring full since debounce coalesces). Retain raw_tx on ThemeWatcher.

            In crates/shell-ui/src/state.rs: add theme_watcher_trigger: Mutex<Option<Arc<dyn Fn() + Send + Sync>>> (or store ThemeWatcher trigger closure) with pub fn trigger_theme_reload(&self).

            In crates/shell-ui/src/bar_view.rs (on_widget_action): for WidgetAction::ReloadTheme, call global.trigger_theme_reload() instead of routing a no-op command to shell-win32.

            In crates/shell-ui/src/appbar.rs: store an optional wake callback (Arc<dyn Fn() + Send + Sync>) in AppBarShared (or register it when BarView initializes / runtime.rs connects UiSignal). Invoke it inside appbar_subclass_proc on ABN_POSCHANGED and ABN_FULLSCREENAPP so GPUI immediately processes sync_appbar without waiting for an unrelated tick. (Ensure the callback is non-blocking—only try_send / push+wake.)

            In crates/shell-ui/src/runtime.rs: add UiEvent::AppBarChanged (sets bar_dirty = true) and connect both the theme-reload trigger and AppBar wake callback.

        Verify: cargo test -p shell-theme && cargo check -p shell-ui --target x86_64-pc-windows-msvc (exit 0).

    Step F8 — Full Verification Pass

        Verify:
        Powershell

        cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo build --release -p shell-ui --target x86_64-pc-windows-msvc && cargo check --workspace --target aarch64-pc-windows-msvc && cargo run -p shell-ui -- --validate-theme themes/default.ron --json && cargo run -p shell-ui -- --dump-snapshot

        Expected: Exit code 0 for every command; zero warnings under -D warnings; valid JSON from --validate-theme ("ok": true) and --dump-snapshot.