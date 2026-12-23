//! Error code registry, severity levels, and structured diagnostic events.

use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// Every `E_*` code defined by the WinShell contract (`schema.md` Section 5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    EThemeIo,
    EThemeParse,
    EThemeSchemaVersion,
    EThemeDuplicateName,
    EThemeUnknownToken,
    EThemeAliasCycle,
    EThemeTypeMismatch,
    EThemeNodeLimit,
    EThemeNodeCycle,
    EThemeMissingRoot,
    EThemeInvalidValue,
    EWin32ComInit,
    EWin32HookInstall,
    EWin32AppbarRegister,
    EWin32AudioEndpoint,
    EWin32HwndStale,
    EWin32FocusDenied,
    EWin32QueueFull,
    EWin32IconTimeout,
    EConfigParse,
    EConfigVersion,
    ELauncherExec,
}

impl ErrorCode {
    /// All codes in registry order.
    pub const ALL: [ErrorCode; 22] = [
        ErrorCode::EThemeIo,
        ErrorCode::EThemeParse,
        ErrorCode::EThemeSchemaVersion,
        ErrorCode::EThemeDuplicateName,
        ErrorCode::EThemeUnknownToken,
        ErrorCode::EThemeAliasCycle,
        ErrorCode::EThemeTypeMismatch,
        ErrorCode::EThemeNodeLimit,
        ErrorCode::EThemeNodeCycle,
        ErrorCode::EThemeMissingRoot,
        ErrorCode::EThemeInvalidValue,
        ErrorCode::EWin32ComInit,
        ErrorCode::EWin32HookInstall,
        ErrorCode::EWin32AppbarRegister,
        ErrorCode::EWin32AudioEndpoint,
        ErrorCode::EWin32HwndStale,
        ErrorCode::EWin32FocusDenied,
        ErrorCode::EWin32QueueFull,
        ErrorCode::EWin32IconTimeout,
        ErrorCode::EConfigParse,
        ErrorCode::EConfigVersion,
        ErrorCode::ELauncherExec,
    ];

    /// The canonical `E_*` string for this code.
    pub const fn as_str(self) -> &'static str {
        match self {
            ErrorCode::EThemeIo => "E_THEME_IO",
            ErrorCode::EThemeParse => "E_THEME_PARSE",
            ErrorCode::EThemeSchemaVersion => "E_THEME_SCHEMA_VERSION",
            ErrorCode::EThemeDuplicateName => "E_THEME_DUPLICATE_NAME",
            ErrorCode::EThemeUnknownToken => "E_THEME_UNKNOWN_TOKEN",
            ErrorCode::EThemeAliasCycle => "E_THEME_ALIAS_CYCLE",
            ErrorCode::EThemeTypeMismatch => "E_THEME_TYPE_MISMATCH",
            ErrorCode::EThemeNodeLimit => "E_THEME_NODE_LIMIT",
            ErrorCode::EThemeNodeCycle => "E_THEME_NODE_CYCLE",
            ErrorCode::EThemeMissingRoot => "E_THEME_MISSING_ROOT",
            ErrorCode::EThemeInvalidValue => "E_THEME_INVALID_VALUE",
            ErrorCode::EWin32ComInit => "E_WIN32_COM_INIT",
            ErrorCode::EWin32HookInstall => "E_WIN32_HOOK_INSTALL",
            ErrorCode::EWin32AppbarRegister => "E_WIN32_APPBAR_REGISTER",
            ErrorCode::EWin32AudioEndpoint => "E_WIN32_AUDIO_ENDPOINT",
            ErrorCode::EWin32HwndStale => "E_WIN32_HWND_STALE",
            ErrorCode::EWin32FocusDenied => "E_WIN32_FOCUS_DENIED",
            ErrorCode::EWin32QueueFull => "E_WIN32_QUEUE_FULL",
            ErrorCode::EWin32IconTimeout => "E_WIN32_ICON_TIMEOUT",
            ErrorCode::EConfigParse => "E_CONFIG_PARSE",
            ErrorCode::EConfigVersion => "E_CONFIG_VERSION",
            ErrorCode::ELauncherExec => "E_LAUNCHER_EXEC",
        }
    }

    /// Default severity from the registry table.
    pub const fn severity(self) -> Severity {
        match self {
            ErrorCode::EWin32AppbarRegister
            | ErrorCode::EWin32AudioEndpoint
            | ErrorCode::EWin32HwndStale
            | ErrorCode::EWin32FocusDenied
            | ErrorCode::EWin32QueueFull
            | ErrorCode::EWin32IconTimeout
            | ErrorCode::EConfigParse
            | ErrorCode::EConfigVersion => Severity::Warn,
            _ => Severity::Error,
        }
    }
}

impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Diagnostic severity level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warn,
    #[default]
    Error,
}

impl Severity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Warn => "warn",
            Severity::Error => "error",
        }
    }
}

impl std::fmt::Display for Severity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Structured diagnostic event emitted by any subsystem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticEvent {
    pub code: ErrorCode,
    pub severity: Severity,
    pub message: String,
    pub target: String,
    pub timestamp_ms: u64,
}

/// Error type for JSON contract helpers in this crate.
#[derive(Debug, thiserror::Error)]
pub enum ShellStateError {
    #[error("JSON serialization failed: {0}")]
    Json(#[from] serde_json::Error),
}

impl DiagnosticEvent {
    /// Creates a diagnostic event stamped with the current system time.
    pub fn now(code: ErrorCode, message: impl Into<String>, target: impl Into<String>) -> Self {
        Self {
            code,
            severity: code.severity(),
            message: message.into(),
            target: target.into(),
            timestamp_ms: now_ms(),
        }
    }

    /// Serializes this diagnostic event to a JSON object string.
    pub fn to_json(&self) -> Result<String, ShellStateError> {
        Ok(serde_json::to_string(self)?)
    }

    /// Emits this diagnostic through `tracing` at a severity-appropriate level.
    pub fn log(&self) {
        match self.severity {
            Severity::Info => {
                tracing::info!(code = %self.code, target = %self.target, "{}", self.message);
            }
            Severity::Warn => {
                tracing::warn!(code = %self.code, target = %self.target, "{}", self.message);
            }
            Severity::Error => {
                tracing::error!(code = %self.code, target = %self.target, "{}", self.message);
            }
        }
    }

    /// Creates a diagnostic event with an explicit severity and timestamp.
    pub fn at(
        code: ErrorCode,
        severity: Severity,
        message: impl Into<String>,
        target: impl Into<String>,
        timestamp_ms: u64,
    ) -> Self {
        Self {
            code,
            severity,
            message: message.into(),
            target: target.into(),
            timestamp_ms,
        }
    }
}

/// Milliseconds since the Unix epoch, saturating at 0 if the clock is before the epoch.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Stable uppercase string for a code, e.g. `"E_THEME_IO"`.
pub fn error_code_str(code: ErrorCode) -> &'static str {
    code.as_str()
}

impl std::fmt::Display for DiagnosticEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}: {}", self.severity, self.code, self.message)
    }
}
