//! Typed theme errors mapped onto the `E_THEME_*` diagnostic registry.

use shell_state::{DiagnosticEvent, ErrorCode, Severity};

/// Alias for a list of validation/compile errors.
pub type ThemeErrors = Vec<ThemeError>;

/// Errors produced while reading, parsing, or validating a theme.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ThemeError {
    #[error("Theme I/O error for '{path}': {reason}")]
    Io { path: String, reason: String },

    #[error("Theme parse error: {detail}")]
    Parse { detail: String },

    #[error("Unsupported theme schema_version {found}; expected 1")]
    SchemaVersion { found: u32 },

    #[error("Duplicate {section} name '{name}'")]
    DuplicateName { section: &'static str, name: String },

    #[error("Unknown token '{token}' referenced by {context}")]
    UnknownToken { context: String, token: String },

    #[error("Token alias cycle detected: {chain}")]
    AliasCycle { chain: String, target: String },

    #[error("Type mismatch for {context}: expected {expected}, found {found}")]
    TypeMismatch {
        context: String,
        expected: &'static str,
        found: &'static str,
    },

    #[error("Theme node limit exceeded: {detail}")]
    NodeLimit { detail: String },

    #[error("Invalid node graph: {detail}")]
    NodeCycle { detail: String },

    #[error("Missing or unknown reference: {detail}")]
    MissingRoot { detail: String },

    #[error("Invalid value for {context}: {detail}")]
    InvalidValue { context: String, detail: String },
}

impl ThemeError {
    /// Maps the error to its registry code.
    pub fn code(&self) -> ErrorCode {
        match self {
            ThemeError::Io { .. } => ErrorCode::EThemeIo,
            ThemeError::Parse { .. } => ErrorCode::EThemeParse,
            ThemeError::SchemaVersion { .. } => ErrorCode::EThemeSchemaVersion,
            ThemeError::DuplicateName { .. } => ErrorCode::EThemeDuplicateName,
            ThemeError::UnknownToken { .. } => ErrorCode::EThemeUnknownToken,
            ThemeError::AliasCycle { .. } => ErrorCode::EThemeAliasCycle,
            ThemeError::TypeMismatch { .. } => ErrorCode::EThemeTypeMismatch,
            ThemeError::NodeLimit { .. } => ErrorCode::EThemeNodeLimit,
            ThemeError::NodeCycle { .. } => ErrorCode::EThemeNodeCycle,
            ThemeError::MissingRoot { .. } => ErrorCode::EThemeMissingRoot,
            ThemeError::InvalidValue { .. } => ErrorCode::EThemeInvalidValue,
        }
    }

    /// Diagnostic target (token, style, node, or field name).
    pub fn target(&self) -> String {
        match self {
            ThemeError::Io { path, .. } => path.clone(),
            ThemeError::Parse { .. } => "theme".to_string(),
            ThemeError::SchemaVersion { .. } => "schema_version".to_string(),
            ThemeError::DuplicateName { section, name } => {
                format!("{section}:{name}")
            }
            ThemeError::UnknownToken { token, .. } => token.clone(),
            ThemeError::AliasCycle { target, .. } => target.clone(),
            ThemeError::TypeMismatch { context, .. } => context.clone(),
            ThemeError::NodeLimit { .. } => "nodes".to_string(),
            ThemeError::NodeCycle { .. } => "nodes".to_string(),
            ThemeError::MissingRoot { .. } => "root_node".to_string(),
            ThemeError::InvalidValue { context, .. } => context.clone(),
        }
    }

    /// Converts this error into a structured diagnostic event.
    pub fn to_diagnostic(&self) -> DiagnosticEvent {
        DiagnosticEvent::at(
            self.code(),
            self.code().severity(),
            self.to_string(),
            self.target(),
            shell_state::now_ms(),
        )
    }

    /// Converts this error into a diagnostic with an explicit timestamp.
    pub fn to_diagnostic_at(&self, timestamp_ms: u64) -> DiagnosticEvent {
        DiagnosticEvent::at(
            self.code(),
            self.code().severity(),
            self.to_string(),
            self.target(),
            timestamp_ms,
        )
    }
}

impl From<ThemeError> for DiagnosticEvent {
    fn from(error: ThemeError) -> Self {
        error.to_diagnostic()
    }
}

/// Maps a list of theme errors into diagnostic events.
pub fn into_diagnostics(errors: ThemeErrors) -> Vec<DiagnosticEvent> {
    errors.into_iter().map(Into::into).collect()
}

/// Ensures a diagnostic created from a theme error uses the error severity (all `E_THEME_*`
/// codes are `error`).
pub const fn theme_severity() -> Severity {
    Severity::Error
}
