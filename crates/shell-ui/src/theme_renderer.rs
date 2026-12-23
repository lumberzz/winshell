//! Theme renderer: walks the compiled arena IR directly (no parsing, no hash lookups).

use crate::bar_view::BarView;
use crate::icon_cache::ICON_REQUEST_SIZE_PX;
use crate::state::ShellGlobal;
use gpui::{
    BorrowAppContext, Div, ImageSource, InteractiveElement, MouseButton, ParentElement, Stateful,
    Styled, div, img, px,
};
use shell_state::{NetworkKind, ShellSnapshot, WindowFlags, WindowInfo};
use shell_theme::{
    ColorValue, CompiledNodeKind, CompiledStyle, CompiledTheme, NodeId, StringId, TextBinding,
    WidgetAction,
};
use std::sync::Arc;

/// Converts a theme RGBA8 color into a GPUI color.
pub fn to_rgba(color: ColorValue) -> gpui::Rgba {
    gpui::Rgba {
        r: f32::from(color.r) / 255.0,
        g: f32::from(color.g) / 255.0,
        b: f32::from(color.b) / 255.0,
        a: f32::from(color.a) / 255.0,
    }
}

/// Fallback dark color when a style omits a background.
pub const FALLBACK_BAR_BG: gpui::Rgba = gpui::Rgba {
    r: 0.07,
    g: 0.08,
    b: 0.094,
    a: 1.0,
};

/// Applies the compiled style of one node to a `Div`.
fn base_styled(style: Option<&CompiledStyle>, theme: &CompiledTheme) -> Div {
    let mut element = div();
    let Some(style) = style else {
        return element;
    };
    if let Some(background) = style.background {
        element = element.bg(to_rgba(background));
    }
    if let Some(foreground) = style.foreground {
        element = element.text_color(to_rgba(foreground));
    }
    if style.border_width > 0.0 {
        element = element.border(px(style.border_width));
        if let Some(color) = style.border_color {
            element = element.border_color(to_rgba(color));
        }
    }
    if style.radius > 0.0 {
        element = element.rounded(px(style.radius));
    }
    if style.padding_x > 0.0 {
        element = element.px(px(style.padding_x));
    }
    if style.padding_y > 0.0 {
        element = element.py(px(style.padding_y));
    }
    if style.gap > 0.0 {
        element = element.gap(px(style.gap));
    }
    if style.font_size > 0.0 {
        element = element.text_size(px(style.font_size));
    }
    if let Some(StringId(font_index)) = style.font_family
        && let Some(family) = theme.strings.get(font_index as usize)
    {
        element = element.font_family(family.to_string());
    }
    element
}

/// Renders the theme root node.
pub fn render_root(
    theme: &CompiledTheme,
    snapshot: &ShellSnapshot,
    cx: &mut gpui::Context<BarView>,
) -> Div {
    render_node(theme.root, theme, snapshot, cx).size_full()
}

/// Recursively renders the node at `node_id`.
pub fn render_node(
    node_id: NodeId,
    theme: &CompiledTheme,
    snapshot: &ShellSnapshot,
    cx: &mut gpui::Context<BarView>,
) -> Div {
    let Some(node) = theme.nodes.get(node_id.0 as usize) else {
        return div();
    };
    let style = theme.styles.get(node.style.0 as usize);
    let mut element = base_styled(style, theme);

    match &node.kind {
        CompiledNodeKind::Row => {
            element = element.flex().flex_row().items_center();
        }
        CompiledNodeKind::Column => {
            element = element.flex().flex_col();
        }
        CompiledNodeKind::Box => {
            element = element.flex().flex_col();
        }
        CompiledNodeKind::Spacer => {
            element = element.flex_1();
        }
        CompiledNodeKind::WindowList => {
            return render_window_list(element, style, snapshot, cx);
        }
        CompiledNodeKind::Text(binding) => {
            let text = resolve_text(binding, snapshot, theme);
            return element.child(text);
        }
        CompiledNodeKind::Button { action, label } => {
            return render_button(element, style, *action, *label, theme, snapshot, cx);
        }
    }

    for child_id in node.children.slice(&theme.child_indices) {
        element = element.child(render_node(*child_id, theme, snapshot, cx));
    }
    element
}

/// Resolves a typed text binding against the live snapshot (no interpreter).
pub fn resolve_text(
    binding: &TextBinding,
    snapshot: &ShellSnapshot,
    theme: &CompiledTheme,
) -> String {
    match binding {
        TextBinding::Static(StringId(index)) => theme
            .strings
            .get(*index as usize)
            .map(|value| value.to_string())
            .unwrap_or_default(),
        TextBinding::Clock(format) => {
            shell_win32::format_clock(&snapshot.clock, *format).to_string()
        }
        TextBinding::VolumePercent => {
            if snapshot.audio.available {
                format!("{}%", volume_percent(snapshot.audio.volume))
            } else {
                "--".to_string()
            }
        }
        TextBinding::MuteIcon => {
            if !snapshot.audio.available {
                "--".to_string()
            } else if snapshot.audio.muted {
                "Muted".to_string()
            } else {
                format!("Vol {}%", volume_percent(snapshot.audio.volume))
            }
        }
        TextBinding::BatteryPercent => match snapshot.battery.percent {
            Some(percent) if snapshot.battery.present => format!("{percent}%"),
            _ => "--".to_string(),
        },
        TextBinding::BatteryState => {
            if !snapshot.battery.present {
                "AC".to_string()
            } else {
                match snapshot.battery.percent {
                    Some(percent) if snapshot.battery.charging => format!("{percent}% +"),
                    Some(percent) => format!("{percent}%"),
                    None => "Battery".to_string(),
                }
            }
        }
        TextBinding::NetworkLabel => {
            if !snapshot.network.connected {
                "Offline".to_string()
            } else {
                match snapshot.network.kind {
                    NetworkKind::Ethernet => "Ethernet".to_string(),
                    NetworkKind::Wifi => "Wi-Fi".to_string(),
                    NetworkKind::Cellular => "Cellular".to_string(),
                    NetworkKind::Other => "Network".to_string(),
                    NetworkKind::Disconnected => "Offline".to_string(),
                }
            }
        }
        TextBinding::ActiveWindowTitle => snapshot
            .active_window
            .and_then(|key| snapshot.windows.iter().find(|window| window.key == key))
            .map(|window| window.title.to_string())
            .unwrap_or_default(),
    }
}

fn volume_percent(volume: f32) -> u32 {
    if volume.is_finite() {
        (volume.clamp(0.0, 1.0) * 100.0).round() as u32
    } else {
        0
    }
}

fn default_action_label(action: WidgetAction, snapshot: &ShellSnapshot) -> String {
    match action {
        WidgetAction::ToggleLauncher => "Apps".to_string(),
        WidgetAction::ToggleMute => {
            if snapshot.audio.available && snapshot.audio.muted {
                "Muted".to_string()
            } else if snapshot.audio.available {
                format!("Vol {}%", volume_percent(snapshot.audio.volume))
            } else {
                "Volume".to_string()
            }
        }
        WidgetAction::VolumeUp => "+".to_string(),
        WidgetAction::VolumeDown => "-".to_string(),
        WidgetAction::ReloadTheme => "Reload".to_string(),
        WidgetAction::Shutdown => "Exit".to_string(),
    }
}

fn action_element_id(action: WidgetAction) -> &'static str {
    match action {
        WidgetAction::ToggleLauncher => "winshell-button-toggle-launcher",
        WidgetAction::ToggleMute => "winshell-button-toggle-mute",
        WidgetAction::VolumeUp => "winshell-button-volume-up",
        WidgetAction::VolumeDown => "winshell-button-volume-down",
        WidgetAction::ReloadTheme => "winshell-button-reload-theme",
        WidgetAction::Shutdown => "winshell-button-shutdown",
    }
}

fn render_button(
    element: Div,
    style: Option<&CompiledStyle>,
    action: WidgetAction,
    label: Option<StringId>,
    theme: &CompiledTheme,
    snapshot: &ShellSnapshot,
    cx: &mut gpui::Context<BarView>,
) -> Div {
    let hover_background = style.and_then(|s| s.hover_background);
    let mut button = element
        .id(action_element_id(action))
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _event, _window, cx| {
                view.on_widget_action(action, cx);
            }),
        );
    if let Some(hover) = hover_background {
        button = button.hover(move |style| style.bg(to_rgba(hover)));
    }
    let text = match label {
        Some(StringId(index)) => theme
            .strings
            .get(index as usize)
            .map(|value| value.to_string())
            .unwrap_or_else(|| default_action_label(action, snapshot)),
        None => default_action_label(action, snapshot),
    };
    div().child(button.child(text))
}

fn render_window_list(
    mut element: Div,
    style: Option<&CompiledStyle>,
    snapshot: &ShellSnapshot,
    cx: &mut gpui::Context<BarView>,
) -> Div {
    element = element.flex().flex_row().items_center().overflow_hidden();
    let active_background = style.and_then(|s| s.active_background);
    let urgent_background = style.and_then(|s| s.urgent_background);
    let hover_background = style.and_then(|s| s.hover_background);
    let foreground = style.and_then(|s| s.foreground);
    let muted = style.and_then(|s| s.foreground).or(foreground);

    for (index, window_info) in snapshot.windows.iter().enumerate() {
        let item = render_window_item(
            index,
            window_info,
            active_background,
            urgent_background,
            hover_background,
            foreground,
            muted,
            cx,
        );
        element = element.child(item);
    }
    element
}

#[allow(clippy::too_many_arguments)]
fn render_window_item(
    index: usize,
    window_info: &WindowInfo,
    active_background: Option<ColorValue>,
    urgent_background: Option<ColorValue>,
    hover_background: Option<ColorValue>,
    foreground: Option<ColorValue>,
    _muted: Option<ColorValue>,
    cx: &mut gpui::Context<BarView>,
) -> Stateful<Div> {
    let key = window_info.key;
    let is_active = window_info.flags.contains(WindowFlags::ACTIVE);
    let is_urgent = window_info.flags.contains(WindowFlags::URGENT);

    let icon = cx.update_global::<ShellGlobal, _>(|global, _| {
        global.icons.resolve_or_request(
            window_info.icon_key,
            &window_info.exe_path,
            ICON_REQUEST_SIZE_PX,
            &global.channels.icon_req_tx,
        )
    });

    let mut item = div()
        .id(("winshell-window-item", index))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(5.0))
        .max_w(px(190.0))
        .overflow_hidden()
        .flex_none()
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _event, _window, cx| {
                view.on_window_left_click(key, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |view, _event, _window, cx| {
                view.on_window_middle_click(key, cx);
            }),
        );

    if let Some(color) = foreground {
        item = item.text_color(to_rgba(color));
    }
    if is_active && let Some(background) = active_background {
        item = item.bg(to_rgba(background));
    } else if is_urgent && let Some(background) = urgent_background {
        item = item.bg(to_rgba(background));
    }
    if let Some(hover) = hover_background {
        item = item.hover(move |style| style.bg(to_rgba(hover)));
    }

    if let Some(image) = icon {
        item = item.child(render_icon(image, 18.0));
    }
    let title = if window_info.title.is_empty() {
        "Window".to_string()
    } else {
        window_info.title.to_string()
    };
    item = item.child(
        div()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(title),
    );
    item
}

/// Builds a fixed-size image element for a cached icon.
pub fn render_icon(image: Arc<gpui::RenderImage>, size_px: f32) -> Div {
    div()
        .size(px(size_px))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            img(ImageSource::Render(image))
                .size(px(size_px))
                .rounded(px(3.0)),
        )
}
