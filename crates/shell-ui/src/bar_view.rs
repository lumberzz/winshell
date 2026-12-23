//! Bar root view: renders the compiled theme and maintains DWM backdrop / AppBar state.

use crate::appbar::{AppBarController, apply_overlay_window_styles, extract_hwnd};
use crate::dwm_backdrop;
use crate::state::ShellGlobal;
use crate::theme_renderer;
use gpui::{BorrowAppContext, Context, IntoElement, ParentElement, Render, Styled, Window, div};
use shell_state::{BarMode, DiagnosticEvent, ErrorCode, ShellCommand, ShellSnapshot, WindowKey};
use shell_theme::WidgetAction;
use shell_win32::OsCapabilities;
use shell_win32::window_filter::enumerate_monitors;
use std::sync::atomic::Ordering;

/// Root view rendered inside the visible bar window.
pub struct BarView {
    hwnd: isize,
    os_caps: OsCapabilities,
    appbar: Option<AppBarController>,
    #[allow(dead_code)]
    effective_mode: BarMode,
    appbar_monitor_bounds: Option<(i32, i32, i32, i32)>,
    last_dwm_generation: u64,
    backdrop_fallback: bool,
    fullscreen_occluded: bool,
}

impl BarView {
    /// Builds the bar view for `window`; registers the AppBar when configured.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hwnd = extract_hwnd(window).unwrap_or(0);
        let (os_caps, config, theme, snapshot, appbar_wake) = {
            let global = cx.global::<ShellGlobal>();
            (
                global.os_caps,
                global.config.clone(),
                global.theme_arc(),
                global.snapshot_arc(),
                global.appbar_wake_handle(),
            )
        };
        if hwnd != 0 {
            apply_overlay_window_styles(hwnd);
        }

        let mut appbar = None;
        let mut effective_mode = config.bar_mode;
        let mut diagnostics: Vec<DiagnosticEvent> = Vec::new();
        let mut used_bounds = None;

        if config.bar_mode == BarMode::AppBar {
            let monitors = if snapshot.monitors.is_empty() {
                enumerate_monitors()
            } else {
                snapshot.monitors.clone()
            };
            if let Some(primary) = monitors
                .iter()
                .find(|monitor| monitor.is_primary)
                .or_else(|| monitors.first())
            {
                let bounds = (
                    primary.bounds.left,
                    primary.bounds.top,
                    primary.bounds.right,
                    primary.bounds.bottom,
                );
                let height_px = (theme.bar_height_px * primary.dpi_scale).round().max(1.0) as i32;
                match AppBarController::register(hwnd, config.bar_edge, height_px, bounds) {
                    Ok(controller) => {
                        if let Some(wake) = appbar_wake.clone() {
                            controller.set_wake_callback(wake);
                        }
                        appbar = Some(controller);
                        used_bounds = Some(bounds);
                    }
                    Err(diagnostic) => {
                        effective_mode = BarMode::Overlay;
                        diagnostics.push(diagnostic);
                    }
                }
            } else {
                effective_mode = BarMode::Overlay;
                diagnostics.push(DiagnosticEvent::now(
                    ErrorCode::EWin32AppbarRegister,
                    "No monitor available for AppBar registration; falling back to Overlay mode",
                    "bar",
                ));
            }
        }

        for diagnostic in &diagnostics {
            tracing::warn!(
                code = %diagnostic.code,
                target = %diagnostic.target,
                "{}",
                diagnostic.message
            );
        }

        cx.update_global::<ShellGlobal, _>(|global, _| {
            *global.bar_hwnd.lock() = Some(hwnd);
            if effective_mode != config.bar_mode || !diagnostics.is_empty() {
                let mut next = (*global.snapshot.load_full()).clone();
                next.bar_mode = effective_mode;
                for diagnostic in &diagnostics {
                    next.push_diagnostic(diagnostic.clone());
                }
                global.snapshot.store(std::sync::Arc::new(next));
            }
        });

        Self {
            hwnd,
            os_caps,
            appbar,
            effective_mode,
            appbar_monitor_bounds: used_bounds,
            last_dwm_generation: 0,
            backdrop_fallback: false,
            fullscreen_occluded: false,
        }
    }

    fn record_diagnostic(&mut self, diagnostic: DiagnosticEvent, cx: &mut Context<Self>) {
        tracing::warn!(
            code = %diagnostic.code,
            target = %diagnostic.target,
            "{}",
            diagnostic.message
        );
        cx.update_global::<ShellGlobal, _>(|global, _| {
            global.store_diagnostic(diagnostic);
        });
        cx.notify();
    }

    fn send_command(&mut self, command: ShellCommand, cx: &mut Context<Self>) {
        let result = cx.update_global::<ShellGlobal, _>(|global, _| global.send_command(command));
        if result.is_err() {
            self.record_diagnostic(
                DiagnosticEvent::now(
                    ErrorCode::EWin32QueueFull,
                    "Command queue is full; dropped shell command",
                    "cmd",
                ),
                cx,
            );
        }
    }

    /// Left click on a window-list item: synchronous foreground-lock-preserving focus path.
    pub fn on_window_left_click(&mut self, key: WindowKey, cx: &mut Context<Self>) {
        if let Err(diagnostic) = shell_win32::focus::focus_window_on_input_thread(key) {
            self.record_diagnostic(diagnostic, cx);
        }
    }

    /// Middle click on a window-list item: queues `CloseWindow` for backend verification.
    pub fn on_window_middle_click(&mut self, key: WindowKey, cx: &mut Context<Self>) {
        self.send_command(ShellCommand::CloseWindow(key), cx);
    }

    /// Built-in button action.
    pub fn on_widget_action(&mut self, action: WidgetAction, cx: &mut Context<Self>) {
        match action {
            WidgetAction::ToggleLauncher => {
                crate::launcher_view::toggle_launcher(cx);
            }
            WidgetAction::ToggleMute => self.send_command(ShellCommand::ToggleMute, cx),
            WidgetAction::VolumeUp => self.send_command(ShellCommand::AdjustVolume(0.05), cx),
            WidgetAction::VolumeDown => self.send_command(ShellCommand::AdjustVolume(-0.05), cx),
            WidgetAction::ReloadTheme => {
                let triggered =
                    cx.update_global::<ShellGlobal, _>(|global, _| global.trigger_theme_reload());
                if !triggered {
                    tracing::warn!(
                        "ReloadTheme requested but no theme watcher trigger is installed"
                    );
                }
            }
            WidgetAction::Shutdown => {
                self.send_command(ShellCommand::Shutdown, cx);
                cx.update_global::<ShellGlobal, _>(|global, _| {
                    global.shutdown_requested.store(true, Ordering::SeqCst);
                });
                cx.quit();
            }
        }
    }

    fn sync_appbar(&mut self, snapshot: &ShellSnapshot, cx: &mut Context<Self>) {
        let Some(appbar) = self.appbar.as_mut() else {
            return;
        };
        if let Some(primary) = snapshot
            .monitors
            .iter()
            .find(|monitor| monitor.is_primary)
            .or_else(|| snapshot.monitors.first())
        {
            let bounds = (
                primary.bounds.left,
                primary.bounds.top,
                primary.bounds.right,
                primary.bounds.bottom,
            );
            if self.appbar_monitor_bounds != Some(bounds) {
                self.appbar_monitor_bounds = Some(bounds);
                appbar.update_monitor_bounds(bounds);
            }
        }
        if appbar.take_pos_changed() {
            appbar.apply_position();
        }
        let occluded = appbar.fullscreen_occluded();
        if occluded != self.fullscreen_occluded {
            self.fullscreen_occluded = occluded;
            appbar.sync_fullscreen_visibility(occluded);
            cx.update_global::<ShellGlobal, _>(|global, _| {
                global.fullscreen_occluded.store(occluded, Ordering::SeqCst);
            });
        }
    }
}

impl Render for BarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Reclaim evicted icon textures from the GPUI atlas (the cache mutex is released
        // inside `take_evicted` before `drop_image` is called).
        let evicted = cx.update_global::<ShellGlobal, _>(|global, _| global.icons.take_evicted());
        for image in evicted {
            let _ = window.drop_image(image);
        }

        let (theme, snapshot) = {
            let global = cx.global::<ShellGlobal>();
            (global.theme_arc(), global.snapshot_arc())
        };

        // DWM backdrop is updated only when the compiled theme generation changes.
        if self.last_dwm_generation != theme.generation {
            self.backdrop_fallback =
                dwm_backdrop::apply_backdrop(self.hwnd, theme.backdrop, self.os_caps);
            self.last_dwm_generation = theme.generation;
            cx.update_global::<ShellGlobal, _>(|global, _| {
                global
                    .last_theme_generation
                    .store(theme.generation, Ordering::SeqCst);
            });
        }

        self.sync_appbar(&snapshot, cx);

        let root = theme_renderer::render_root(&theme, &snapshot, cx);
        let mut outer = div().size_full().overflow_hidden();
        if self.backdrop_fallback {
            // Windows 10 22H2: solid translucent alpha fill instead of DWM system backdrop.
            outer = outer.bg(theme_renderer::FALLBACK_BAR_BG);
        }
        outer.child(root)
    }
}
