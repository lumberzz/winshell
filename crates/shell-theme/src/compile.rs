//! Compilation entry points: `.ron` source string / file -> [`CompiledTheme`].

use crate::error::{ThemeError, into_diagnostics};
use crate::ir::{CompiledTheme, ThemeCounts, ThemeValidationResponse};
use crate::source::{MAX_THEME_BYTES, ThemeSource};
use crate::validate::validate;
use shell_state::DiagnosticEvent;
use smol_str::SmolStr;
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Parses and compiles theme source text with the given generation.
pub fn compile_str(src: &str, generation: u64) -> Result<CompiledTheme, Vec<DiagnosticEvent>> {
    if src.len() > MAX_THEME_BYTES {
        return Err(into_diagnostics(vec![ThemeError::Io {
            path: "<memory>".to_string(),
            reason: format!(
                "theme source size {} exceeds maximum {} bytes",
                src.len(),
                MAX_THEME_BYTES
            ),
        }]));
    }
    let source: ThemeSource = ron::from_str(src).map_err(|error| {
        into_diagnostics(vec![ThemeError::Parse {
            detail: error.to_string(),
        }])
    })?;
    compile_source(source, generation)
}

/// Validates an already-parsed [`ThemeSource`] and compiles it into a [`CompiledTheme`].
pub fn compile_source(
    source: ThemeSource,
    generation: u64,
) -> Result<CompiledTheme, Vec<DiagnosticEvent>> {
    let validated = validate(&source).map_err(into_diagnostics)?;
    Ok(CompiledTheme {
        schema_version: source.schema_version,
        generation,
        name: SmolStr::new(source.name),
        backdrop: validated.backdrop,
        bar_height_px: validated.bar_height_px,
        root: validated.root,
        tokens: validated.tokens,
        styles: validated.styles,
        nodes: validated.nodes,
        child_indices: validated.child_indices,
        strings: validated.strings,
    })
}

/// Compiles a theme file.
///
/// The file size is checked against [`MAX_THEME_BYTES`] before reading the full buffer.
pub fn compile_file(path: &Path, generation: u64) -> Result<CompiledTheme, Vec<DiagnosticEvent>> {
    let display = path.display().to_string();
    let io_error = |reason: String| {
        into_diagnostics(vec![ThemeError::Io {
            path: display.clone(),
            reason,
        }])
    };

    let file = File::open(path).map_err(|error| io_error(error.to_string()))?;
    let metadata = file
        .metadata()
        .map_err(|error| io_error(error.to_string()))?;
    if metadata.len() > MAX_THEME_BYTES as u64 {
        return Err(io_error(format!(
            "theme file size {} exceeds maximum {} bytes",
            metadata.len(),
            MAX_THEME_BYTES
        )));
    }

    let mut bytes = Vec::with_capacity(metadata.len().min(MAX_THEME_BYTES as u64) as usize);
    file.take((MAX_THEME_BYTES as u64) + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(error.to_string()))?;
    if bytes.len() > MAX_THEME_BYTES {
        return Err(io_error(format!(
            "theme file exceeds maximum {} bytes",
            MAX_THEME_BYTES
        )));
    }

    let text = String::from_utf8(bytes).map_err(|error| {
        into_diagnostics(vec![ThemeError::Parse {
            detail: format!("{display}: theme file is not valid UTF-8: {error}"),
        }])
    })?;

    let source: ThemeSource = ron::from_str(&text).map_err(|error| {
        into_diagnostics(vec![ThemeError::Parse {
            detail: format!("{display}: {error}"),
        }])
    })?;
    compile_source(source, generation)
}

/// Runs the full validation pipeline for a file and builds the `--validate-theme --json` report.
pub fn validate_file_report(path: &Path) -> ThemeValidationResponse {
    let file_path = path.display().to_string();
    match compile_file(path, 1) {
        Ok(theme) => ThemeValidationResponse {
            ok: true,
            file_path,
            schema_version: Some(theme.schema_version),
            generation: Some(theme.generation),
            counts: Some(ThemeCounts::of(&theme)),
            diagnostics: Vec::new(),
        },
        Err(diagnostics) => ThemeValidationResponse {
            ok: false,
            file_path,
            schema_version: None,
            generation: None,
            counts: None,
            diagnostics,
        },
    }
}
