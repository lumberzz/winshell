//! Arena-based compiled theme IR.
//!
//! A [`CompiledTheme`] contains no `HashMap` / `BTreeMap`: rendering walks integer
//! indices into flat `Vec` arenas only.

use crate::source::{ClockFormat, ColorValue, WidgetAction};
use serde::{Deserialize, Serialize};
use shell_state::BackdropKind;
use smol_str::SmolStr;

/// Index into [`CompiledTheme::tokens`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TokenId(pub u32);

/// Index into [`CompiledTheme::styles`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StyleId(pub u32);

/// Index into [`CompiledTheme::nodes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub u32);

/// Index into [`CompiledTheme::strings`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StringId(pub u32);

/// Slice into [`CompiledTheme::child_indices`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct ChildRange {
    pub start: u32,
    pub len: u32,
}

impl ChildRange {
    /// Returns the child ids in `child_indices` covered by this range.
    pub fn slice<'a>(&self, child_indices: &'a [NodeId]) -> &'a [NodeId] {
        let start = self.start as usize;
        let end = start.saturating_add(self.len as usize);
        child_indices.get(start..end).unwrap_or(&[])
    }
}

/// Fully resolved token value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ResolvedToken {
    Color(ColorValue),
    Float(f32),
    FontFamily(StringId),
}

/// Fully resolved style with numeric defaults applied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    pub font_size: f32,
}

impl Default for CompiledStyle {
    fn default() -> Self {
        Self {
            background: None,
            foreground: None,
            border_color: None,
            hover_background: None,
            active_background: None,
            urgent_background: None,
            border_width: 0.0,
            radius: 0.0,
            padding_x: 0.0,
            padding_y: 0.0,
            gap: 0.0,
            font_family: None,
            font_size: 13.0,
        }
    }
}

/// Compiled text binding (strings are interned in `CompiledTheme::strings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextBinding {
    Static(StringId),
    Clock(ClockFormat),
    VolumePercent,
    MuteIcon,
    BatteryPercent,
    BatteryState,
    NetworkLabel,
    ActiveWindowTitle,
}

/// Compiled node kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompiledNodeKind {
    Row,
    Column,
    Box,
    Spacer,
    WindowList,
    Text(TextBinding),
    Button {
        action: WidgetAction,
        label: Option<StringId>,
    },
}

/// One node in the compiled arena.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompiledNode {
    pub style: StyleId,
    pub kind: CompiledNodeKind,
    pub children: ChildRange,
}

/// Complete compiled theme ready for rendering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompiledTheme {
    pub schema_version: u32,
    pub generation: u64,
    pub name: SmolStr,
    pub backdrop: BackdropKind,
    pub bar_height_px: f32,
    pub root: NodeId,
    pub tokens: Vec<ResolvedToken>,
    pub styles: Vec<CompiledStyle>,
    pub nodes: Vec<CompiledNode>,
    pub child_indices: Vec<NodeId>,
    pub strings: Vec<SmolStr>,
}

/// Arena counts reported by `--validate-theme --json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeCounts {
    pub tokens: usize,
    pub styles: usize,
    pub nodes: usize,
    pub child_indices: usize,
    pub strings: usize,
}

impl ThemeCounts {
    /// Captures the arena lengths of a compiled theme.
    pub fn of(theme: &CompiledTheme) -> Self {
        Self {
            tokens: theme.tokens.len(),
            styles: theme.styles.len(),
            nodes: theme.nodes.len(),
            child_indices: theme.child_indices.len(),
            strings: theme.strings.len(),
        }
    }
}

/// JSON response for `--validate-theme <PATH> --json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeValidationResponse {
    pub ok: bool,
    pub file_path: String,
    pub schema_version: Option<u32>,
    pub generation: Option<u64>,
    pub counts: Option<ThemeCounts>,
    pub diagnostics: Vec<shell_state::DiagnosticEvent>,
}
