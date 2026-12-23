//! Centered launcher overlay (`Alt+Space` / `Ctrl+Space` or the launcher button).

use crate::appbar;
use crate::icon_cache::ICON_REQUEST_SIZE_PX;
use crate::state::ShellGlobal;
use crate::theme_renderer::render_icon;
use gpui::{
    AppContext, BorrowAppContext, Context, FocusHandle, KeyDownEvent, MouseButton, ParentElement,
    Render, Stateful, Styled, Window, div, prelude::*, px, rgb,
};
use shell_state::{AppEntryId, ErrorCode, LauncherHit, LauncherQuery, ShellCommand};
use smol_str::SmolStr;
use std::sync::atomic::Ordering;

const LAUNCHER_RESULT_LIMIT: usize = 8;

/// Toggles the launcher window from any GPUI context (e.g. the bar button).
pub fn toggle_launcher<C: AppContext + BorrowAppContext>(cx: &mut C) {
    let handle = cx.update_global::<ShellGlobal, _>(|global, _| *global.launcher_window.lock());
    if let Some(handle) = handle {
        let _ = handle.update(cx, |view, window, cx| view.toggle(window, cx));
    }
}

/// Launcher overlay root view.
pub struct LauncherView {
    focus_handle: FocusHandle,
    query: String,
    selected_index: usize,
    request_id: u64,
    is_open: bool,
}

impl LauncherView {
    /// Creates the view with its focus handle.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            query: String::new(),
            selected_index: 0,
            request_id: 0,
            is_open: false,
        }
    }

    fn set_window_hidden(hidden: bool, cx: &mut Context<Self>) {
        let hwnd = cx.update_global::<ShellGlobal, _>(|global, _| *global.launcher_hwnd.lock());
        if let Some(hwnd) = hwnd {
            if hidden {
                appbar::hide_window(hwnd);
            } else {
                appbar::show_window_no_activate(hwnd);
            }
        }
    }

    /// Opens the overlay, clears the query, focuses the key handler, and issues an empty search.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_open = true;
        self.query.clear();
        self.selected_index = 0;
        Self::set_window_hidden(false, cx);
        cx.update_global::<ShellGlobal, _>(|global, _| global.set_launcher_open(true));
        window.activate_window();
        window.focus(&self.focus_handle, cx);
        self.issue_search(cx);
        cx.notify();
    }

    /// Closes the overlay and hides its window.
    pub fn close(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.is_open = false;
        Self::set_window_hidden(true, cx);
        cx.update_global::<ShellGlobal, _>(|global, _| global.set_launcher_open(false));
        cx.notify();
    }

    /// Opens when closed, closes when open.
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_open {
            self.close(window, cx);
        } else {
            self.open(window, cx);
        }
    }

    fn issue_search(&mut self, cx: &mut Context<Self>) {
        self.request_id = self.request_id.saturating_add(1);
        let request_id = self.request_id;
        let text = SmolStr::new(self.query.as_str());
        cx.update_global::<ShellGlobal, _>(|global, _| {
            global
                .active_launcher_request
                .store(request_id, Ordering::SeqCst);
            let query = LauncherQuery {
                request_id,
                text,
                limit: LAUNCHER_RESULT_LIMIT,
            };
            if global.channels.search_req_tx.try_send(query).is_err() {
                tracing::warn!(
                    code = %ErrorCode::EWin32QueueFull,
                    "Launcher search request queue full; dropped query {request_id}"
                );
            }
        });
        cx.notify();
    }

    fn current_results(&mut self, cx: &mut Context<Self>) -> Vec<LauncherHit> {
        cx.update_global::<ShellGlobal, _>(|global, _| {
            global.latest_launcher_results.lock().entries.clone()
        })
    }

    fn move_selection(&mut self, delta: i32, cx: &mut Context<Self>) {
        let len = self.current_results(cx).len();
        if len == 0 {
            self.selected_index = 0;
            return;
        }
        let current = self.selected_index.min(len - 1) as i32;
        let next = (current + delta).rem_euclid(len as i32) as usize;
        self.selected_index = next;
        cx.notify();
    }

    /// Launches an indexed entry and closes the overlay.
    pub fn launch(&mut self, id: AppEntryId, window: &mut Window, cx: &mut Context<Self>) {
        let result = cx.update_global::<ShellGlobal, _>(|global, _| {
            global.send_command(ShellCommand::LaunchApp(id))
        });
        if result.is_err() {
            tracing::warn!(
                code = %ErrorCode::EWin32QueueFull,
                "Command queue full; LaunchApp({}) dropped",
                id.0
            );
        }
        self.close(window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_open {
            return;
        }
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => {
                self.close(window, cx);
                return;
            }
            "enter" => {
                let results = self.current_results(cx);
                if !results.is_empty() {
                    let index = self.selected_index.min(results.len() - 1);
                    let id = results[index].id;
                    self.launch(id, window, cx);
                }
                return;
            }
            "up" => {
                self.move_selection(-1, cx);
                return;
            }
            "down" => {
                self.move_selection(1, cx);
                return;
            }
            "backspace" => {
                if self.query.pop().is_some() {
                    self.selected_index = 0;
                    self.issue_search(cx);
                }
                return;
            }
            _ => {}
        }

        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        if let Some(key_char) = event.keystroke.key_char.as_ref()
            && key_char.chars().any(|character| !character.is_control())
        {
            self.query.push_str(key_char);
            self.selected_index = 0;
            self.issue_search(cx);
        }
    }
}

impl Render for LauncherView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hits = self.current_results(cx);
        let selected = if hits.is_empty() {
            0
        } else {
            self.selected_index.min(hits.len() - 1)
        };

        let placeholder = self.query.is_empty();
        let query_display = if placeholder {
            "Type to search apps...".to_string()
        } else {
            self.query.clone()
        };

        let input_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(14.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(16.0))
                    .text_color(if placeholder {
                        rgb(0x7b8496)
                    } else {
                        rgb(0xf0f3f7)
                    })
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(query_display),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(0x7b8496))
                    .child("WinShell Launcher"),
            );

        let list: gpui::AnyElement = if hits.is_empty() {
            div()
                .px(px(16.0))
                .py(px(18.0))
                .text_color(rgb(0x9aa4b2))
                .child("No matching apps")
                .into_any_element()
        } else {
            let mut column = div().flex().flex_col().gap(px(2.0)).px(px(8.0)).py(px(8.0));
            for (index, hit) in hits.iter().enumerate() {
                let icon = cx.update_global::<ShellGlobal, _>(|global, _| {
                    global.icons.resolve_or_request(
                        hit.icon_key,
                        &hit.target_path,
                        ICON_REQUEST_SIZE_PX,
                        &global.channels.icon_req_tx,
                    )
                });
                let hit_id = hit.id;
                let mut row: Stateful<gpui::Div> = div()
                    .id(("winshell-launcher-result", index))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, _event, window, cx| {
                            view.launch(hit_id, window, cx);
                        }),
                    );
                if index == selected {
                    row = row.bg(rgb(0x1e4070));
                } else {
                    row = row.hover(|style| style.bg(rgb(0x2a2e38)));
                }
                row = if let Some(image) = icon {
                    row.child(render_icon(image, 18.0))
                } else {
                    row.child(div().size(px(18.0)).flex_none())
                };
                row = row.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .text_color(rgb(0xf0f3f7))
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .child(hit.name.to_string()),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(0x9aa4b2))
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .child(hit.target_path.to_string()),
                        ),
                );
                column = column.child(row);
            }
            column.into_any_element()
        };

        let footer = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px(px(16.0))
            .py(px(8.0))
            .bg(rgb(0x101319))
            .text_size(px(11.0))
            .text_color(rgb(0x7b8496))
            .child("Enter Launch   Esc Close   Up/Down Navigate")
            .child(format!("{} result(s)", hits.len()));

        let card = div()
            .w(px(640.0))
            .flex()
            .flex_col()
            .bg(rgb(0x14171d))
            .border(px(1.0))
            .border_color(rgb(0x303744))
            .rounded(px(12.0))
            .overflow_hidden()
            .shadow_lg()
            .child(input_row)
            .child(div().h(px(1.0)).bg(rgb(0x2a2f3a)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .max_h(px(340.0))
                    .overflow_hidden()
                    .child(list),
            )
            .child(footer);

        let dim = gpui::Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.35,
        };

        div()
            .id("winshell-launcher-root")
            .size_full()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(96.0))
            .bg(dim)
            .child(card)
    }
}
