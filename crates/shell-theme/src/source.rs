//! Declarative `.ron` theme source schema (`ThemeSource`).

use serde::{Deserialize, Serialize};
use shell_state::BackdropKind;

/// Maximum accepted theme file size (`1 MiB`).
pub const MAX_THEME_BYTES: usize = 1_048_576;
/// Maximum token alias chain depth.
pub const MAX_ALIAS_DEPTH: usize = 32;
/// Maximum number of nodes in one theme.
pub const MAX_NODE_COUNT: usize = 2_048;
/// Maximum node tree depth.
pub const MAX_TREE_DEPTH: usize = 32;
/// Only theme schema version supported by `v0.1.0`.
pub const SUPPORTED_THEME_SCHEMA_VERSION: u32 = 1;

/// Top-level `.ron` theme document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeSource {
    pub schema_version: u32,
    pub name: String,
    pub backdrop: BackdropKind,
    pub bar_height_px: f32,
    pub tokens: Vec<TokenDef>,
    pub styles: Vec<StyleDef>,
    pub root_node: String,
    pub nodes: Vec<NodeDef>,
}

/// One named token definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenDef {
    pub name: String,
    pub value: TokenExpr,
}

/// Token expression before alias resolution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TokenExpr {
    Color(ColorValue),
    Float(f32),
    FontFamily(String),
    Alias(String),
}

/// Straight RGBA8 color value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ColorValue {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl ColorValue {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Returns the color as `[r, g, b, a]` bytes.
    pub const fn to_rgba8(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

/// One named style; every property is an optional reference to a token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StyleDef {
    pub name: String,
    pub background: Option<String>,
    pub foreground: Option<String>,
    pub border_color: Option<String>,
    pub hover_background: Option<String>,
    pub active_background: Option<String>,
    pub urgent_background: Option<String>,
    pub border_width: Option<String>,
    pub radius: Option<String>,
    pub padding_x: Option<String>,
    pub padding_y: Option<String>,
    pub gap: Option<String>,
    pub font_family: Option<String>,
    pub font_size: Option<String>,
}

/// One named node in the theme graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeDef {
    pub name: String,
    pub style: String,
    pub kind: NodeKindDef,
    pub children: Vec<String>,
}

/// Static node kinds available to themes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeKindDef {
    Row,
    Column,
    Box,
    Spacer,
    WindowList,
    Text(TextBindingDef),
    Button {
        action: WidgetAction,
        label: Option<String>,
    },
}

impl NodeKindDef {
    /// Container kinds may declare children; leaf kinds must have an empty child list.
    pub const fn is_leaf(&self) -> bool {
        matches!(
            self,
            NodeKindDef::Spacer
                | NodeKindDef::WindowList
                | NodeKindDef::Text(_)
                | NodeKindDef::Button { .. }
        )
    }
}

/// Typed status/widget text bindings; there is no scripting interpreter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextBindingDef {
    Static(String),
    Clock(ClockFormat),
    VolumePercent,
    MuteIcon,
    BatteryPercent,
    BatteryState,
    NetworkLabel,
    ActiveWindowTitle,
}

/// Supported clock display formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ClockFormat {
    /// `HH:MM`
    Hm24,
    /// `HH:MM:SS`
    Hms24,
    /// `YYYY-MM-DD HH:MM`
    DateHm24,
}

/// Built-in actions a theme button may trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WidgetAction {
    ToggleLauncher,
    ToggleMute,
    VolumeUp,
    VolumeDown,
    ReloadTheme,
    Shutdown,
}
