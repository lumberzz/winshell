//! Declarative `.ron` theme schema, validator, arena IR compiler, and debounced watcher.
//!
//! Pure Rust: contains zero `unsafe` code and no OS-specific dependencies.

#![forbid(unsafe_code)]

pub mod compile;
pub mod error;
pub mod ir;
pub mod source;
pub mod validate;
pub mod watcher;

pub use compile::{compile_file, compile_source, compile_str, validate_file_report};
pub use error::{ThemeError, ThemeErrors, into_diagnostics};
pub use ir::{
    ChildRange, CompiledNode, CompiledNodeKind, CompiledStyle, CompiledTheme, NodeId,
    ResolvedToken, StringId, StyleId, TextBinding, ThemeCounts, ThemeValidationResponse, TokenId,
};
pub use source::{
    ClockFormat, ColorValue, MAX_ALIAS_DEPTH, MAX_NODE_COUNT, MAX_THEME_BYTES, MAX_TREE_DEPTH,
    NodeDef, NodeKindDef, SUPPORTED_THEME_SCHEMA_VERSION, StyleDef, TextBindingDef, ThemeSource,
    TokenDef, TokenExpr, WidgetAction,
};
pub use validate::{ValidatedTheme, validate};
pub use watcher::{
    MAX_WATCHED_THEME_BYTES, ThemeEvent, ThemeWatcher, WATCHER_DEBOUNCE_MS, WATCHER_MAX_RETRIES,
    WATCHER_RETRY_DELAY_MS, coalesce_theme_events, send_theme_event, theme_channel,
};
