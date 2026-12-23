//! Compiler and validator tests for `shell-theme`, including one negative test per
//! `E_THEME_*` error code.

use shell_state::{BackdropKind, ErrorCode, Severity};
use shell_theme::ir::{
    ChildRange, CompiledNodeKind, CompiledTheme, NodeId, StringId, TextBinding, ThemeCounts,
};
use shell_theme::source::{
    ColorValue, MAX_THEME_BYTES, NodeDef, NodeKindDef, StyleDef, TextBindingDef, ThemeSource,
    TokenDef, TokenExpr, WidgetAction,
};
use shell_theme::{ClockFormat, compile_file, compile_source, compile_str, validate_file_report};
use std::path::{Path, PathBuf};

fn color(r: u8, g: u8, b: u8, a: u8) -> TokenExpr {
    TokenExpr::Color(ColorValue { r, g, b, a })
}

fn tok(name: &str, value: TokenExpr) -> TokenDef {
    TokenDef {
        name: name.to_string(),
        value,
    }
}

fn style(name: &str) -> StyleDef {
    StyleDef {
        name: name.to_string(),
        ..StyleDef::default()
    }
}

fn node(name: &str, style: &str, kind: NodeKindDef, children: &[&str]) -> NodeDef {
    NodeDef {
        name: name.to_string(),
        style: style.to_string(),
        kind,
        children: children.iter().map(|s| s.to_string()).collect(),
    }
}

fn valid_source() -> ThemeSource {
    let mut bar = style("bar");
    bar.background = Some("bg".to_string());
    bar.foreground = Some("fg".to_string());
    bar.border_color = Some("accent".to_string());
    bar.radius = Some("radius".to_string());
    bar.padding_x = Some("pad".to_string());
    bar.font_family = Some("font_family".to_string());
    bar.font_size = Some("font_size".to_string());

    let mut button = style("button");
    button.foreground = Some("fg".to_string());
    button.hover_background = Some("hover".to_string());
    button.active_background = Some("active".to_string());
    button.urgent_background = Some("urgent".to_string());
    button.padding_y = Some("pad".to_string());
    button.gap = Some("gap".to_string());

    ThemeSource {
        schema_version: 1,
        name: "Test Theme".to_string(),
        backdrop: BackdropKind::Mica,
        bar_height_px: 40.0,
        tokens: vec![
            tok("bg", color(18, 20, 24, 255)),
            tok("fg", color(236, 239, 244, 255)),
            tok("hover", color(42, 46, 56, 255)),
            tok("active", color(30, 64, 112, 255)),
            tok("urgent", color(150, 40, 36, 255)),
            tok("radius", TokenExpr::Float(6.0)),
            tok("pad", TokenExpr::Float(4.0)),
            tok("gap", TokenExpr::Float(8.0)),
            tok("font_size", TokenExpr::Float(13.0)),
            tok("font_family", TokenExpr::FontFamily("Segoe UI".to_string())),
            tok("accent", TokenExpr::Alias("fg".to_string())),
        ],
        styles: vec![bar, button],
        root_node: "root".to_string(),
        nodes: vec![
            node(
                "root",
                "bar",
                NodeKindDef::Row,
                &["label", "launcher", "spacer"],
            ),
            node(
                "label",
                "button",
                NodeKindDef::Text(TextBindingDef::Static("Hello".to_string())),
                &[],
            ),
            node(
                "launcher",
                "button",
                NodeKindDef::Button {
                    action: WidgetAction::ToggleLauncher,
                    label: Some("Apps".to_string()),
                },
                &[],
            ),
            node("spacer", "button", NodeKindDef::Spacer, &[]),
        ],
    }
}

fn error_codes_from_source(source: ThemeSource) -> Vec<ErrorCode> {
    match compile_source(source, 1) {
        Ok(_) => panic!("expected validation failure, but theme compiled"),
        Err(diagnostics) => diagnostics.into_iter().map(|d| d.code).collect(),
    }
}

fn error_codes(src: &str) -> Vec<ErrorCode> {
    match compile_str(src, 1) {
        Ok(_) => panic!("expected compile failure, but theme compiled"),
        Err(diagnostics) => diagnostics.into_iter().map(|d| d.code).collect(),
    }
}

fn assert_single_code(codes: &[ErrorCode], expected: ErrorCode) {
    assert!(
        codes.contains(&expected),
        "expected {expected}, got {codes:?}"
    );
    assert!(
        codes.iter().all(|code| *code == expected),
        "expected only {expected}, got {codes:?}"
    );
}

fn default_theme_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/default.ron")
}

fn check_fk_invariants(theme: &CompiledTheme) {
    assert!(theme.schema_version == 1);
    assert!(!theme.nodes.is_empty());
    let node_count = theme.nodes.len() as u32;
    let style_count = theme.styles.len() as u32;
    let child_count = theme.child_indices.len() as u32;
    let string_count = theme.strings.len() as u32;

    // 1. root in bounds
    assert!(theme.root.0 < node_count, "root out of bounds");
    // 2. style in bounds, 3. child range in bounds
    for (index, node) in theme.nodes.iter().enumerate() {
        assert!(
            node.style.0 < style_count,
            "node {index} style {} out of bounds",
            node.style.0
        );
        let end = node.children.start as usize + node.children.len as usize;
        assert!(
            end <= child_count as usize,
            "node {index} child range out of bounds"
        );
        assert_eq!(
            node.children.slice(&theme.child_indices).len(),
            node.children.len as usize
        );
    }
    // 4. child ids in bounds
    for child in &theme.child_indices {
        assert!(child.0 < node_count, "child id {} out of bounds", child.0);
    }
    // 5. StringIds in bounds
    for style in &theme.styles {
        if let Some(StringId(id)) = style.font_family {
            assert!(id < string_count, "font_family StringId out of bounds");
        }
    }
    for node in &theme.nodes {
        match &node.kind {
            CompiledNodeKind::Text(TextBinding::Static(StringId(id))) => {
                assert!(*id < string_count, "static StringId out of bounds");
            }
            CompiledNodeKind::Button {
                label: Some(StringId(id)),
                ..
            } => {
                assert!(*id < string_count, "label StringId out of bounds");
            }
            _ => {}
        }
    }
    // 6. acyclic graph (three-color DFS)
    let mut colors = vec![0u8; theme.nodes.len()];
    fn visit(theme: &CompiledTheme, index: usize, colors: &mut [u8]) {
        colors[index] = 1;
        let children = theme.nodes[index].children.slice(&theme.child_indices);
        for child in children {
            let child_index = child.0 as usize;
            assert_ne!(colors[child_index], 1, "cycle detected in compiled graph");
            if colors[child_index] == 0 {
                visit(theme, child_index, colors);
            }
        }
        colors[index] = 2;
    }
    for index in 0..theme.nodes.len() {
        if colors[index] == 0 {
            visit(theme, index, &mut colors);
        }
    }
}

#[test]
fn default_theme_compiles_with_fk_invariants() {
    let path = default_theme_path();
    let theme = compile_file(&path, 1).expect("themes/default.ron compiles");
    check_fk_invariants(&theme);

    assert_eq!(theme.schema_version, 1);
    assert_eq!(theme.generation, 1);
    assert_eq!(theme.name.as_str(), "Default Dark");
    assert_eq!(theme.backdrop, BackdropKind::Acrylic);
    assert_eq!(theme.bar_height_px, 40.0);

    // Arena counts match the documented `--validate-theme --json` example.
    assert_eq!(
        ThemeCounts::of(&theme),
        ThemeCounts {
            tokens: 12,
            styles: 6,
            nodes: 10,
            child_indices: 9,
            strings: 4,
        }
    );
    assert_eq!(theme.child_indices.len(), 9);
    assert_eq!(theme.strings.len(), 4);

    // Root is a Row containing the documented widget nodes.
    let root = &theme.nodes[theme.root.0 as usize];
    assert_eq!(root.kind, CompiledNodeKind::Row);
    let children = root.children.slice(&theme.child_indices);
    assert_eq!(children.len(), 9);
    let has_window_list = children
        .iter()
        .any(|id| theme.nodes[id.0 as usize].kind == CompiledNodeKind::WindowList);
    let has_spacer = children
        .iter()
        .any(|id| theme.nodes[id.0 as usize].kind == CompiledNodeKind::Spacer);
    let has_clock = children.iter().any(|id| {
        matches!(
            theme.nodes[id.0 as usize].kind,
            CompiledNodeKind::Text(TextBinding::Clock(ClockFormat::Hm24))
        )
    });
    let has_network = children.iter().any(|id| {
        matches!(
            theme.nodes[id.0 as usize].kind,
            CompiledNodeKind::Text(TextBinding::NetworkLabel)
        )
    });
    let has_battery = children.iter().any(|id| {
        matches!(
            theme.nodes[id.0 as usize].kind,
            CompiledNodeKind::Text(TextBinding::BatteryState)
        )
    });
    let has_launcher_button = children.iter().any(|id| {
        matches!(
            theme.nodes[id.0 as usize].kind,
            CompiledNodeKind::Button {
                action: WidgetAction::ToggleLauncher,
                ..
            }
        )
    });
    let has_volume_button = children.iter().any(|id| {
        matches!(
            theme.nodes[id.0 as usize].kind,
            CompiledNodeKind::Button {
                action: WidgetAction::ToggleMute,
                ..
            }
        )
    });
    assert!(has_window_list && has_spacer && has_clock && has_network && has_battery);
    assert!(has_launcher_button && has_volume_button);

    // Every compiled style keeps its default font size when omitted.
    let spacer_style = theme
        .nodes
        .iter()
        .find(|n| n.kind == CompiledNodeKind::Spacer)
        .map(|n| &theme.styles[n.style.0 as usize])
        .expect("spacer node exists");
    assert_eq!(spacer_style.font_size, 13.0);
    assert_eq!(spacer_style.radius, 0.0);
}

#[test]
fn validate_file_report_matches_json_contract() {
    let path = default_theme_path();
    let report = validate_file_report(&path);
    assert!(report.ok);
    assert_eq!(report.schema_version, Some(1));
    assert_eq!(report.generation, Some(1));
    assert_eq!(
        report.counts,
        Some(ThemeCounts {
            tokens: 12,
            styles: 6,
            nodes: 10,
            child_indices: 9,
            strings: 4,
        })
    );
    assert!(report.diagnostics.is_empty());

    let value = serde_json::to_value(&report).expect("report serializes");
    assert_eq!(value["ok"], serde_json::json!(true));
    assert_eq!(
        value["file_path"],
        serde_json::json!(path.display().to_string())
    );
    assert_eq!(value["schema_version"], serde_json::json!(1));
    assert_eq!(value["generation"], serde_json::json!(1));
    assert_eq!(
        value["counts"],
        serde_json::json!({
            "tokens": 12,
            "styles": 6,
            "nodes": 10,
            "child_indices": 9,
            "strings": 4
        })
    );
    assert_eq!(value["diagnostics"], serde_json::json!([]));

    // Failure report uses nulls for schema_version/generation/counts.
    let missing = Path::new("definitely-missing-theme-file-12345.ron");
    let failed = validate_file_report(missing);
    assert!(!failed.ok);
    assert_eq!(failed.schema_version, None);
    assert_eq!(failed.generation, None);
    assert_eq!(failed.counts, None);
    assert_eq!(failed.diagnostics.len(), 1);
    assert_eq!(failed.diagnostics[0].code, ErrorCode::EThemeIo);
    assert_eq!(failed.diagnostics[0].severity, Severity::Error);
    let failed_value = serde_json::to_value(&failed).expect("failure report serializes");
    assert_eq!(failed_value["ok"], serde_json::json!(false));
    assert_eq!(failed_value["schema_version"], serde_json::Value::Null);
    assert_eq!(failed_value["generation"], serde_json::Value::Null);
    assert_eq!(failed_value["counts"], serde_json::Value::Null);
    assert_eq!(
        failed_value["diagnostics"][0]["code"],
        serde_json::json!("E_THEME_IO")
    );
    assert_eq!(
        failed_value["diagnostics"][0]["severity"],
        serde_json::json!("error")
    );
}

#[test]
fn valid_source_compiles_and_alias_resolves() {
    let theme = compile_source(valid_source(), 7).expect("valid source compiles");
    check_fk_invariants(&theme);
    assert_eq!(theme.generation, 7);
    assert_eq!(theme.bar_height_px, 40.0);
    // accent aliases fg -> bar.border_color resolves to fg's color.
    let bar = &theme.styles[0];
    assert_eq!(
        bar.border_color,
        Some(ColorValue {
            r: 236,
            g: 239,
            b: 244,
            a: 255
        })
    );
    assert_eq!(bar.font_size, 13.0);
    assert_eq!(&theme.strings[0], "Segoe UI");
    assert_eq!(&theme.strings[1], "Hello");
    assert_eq!(&theme.strings[2], "Apps");
    assert_eq!(theme.root, NodeId(0));
    let root = &theme.nodes[0];
    assert_eq!(root.children, ChildRange { start: 0, len: 3 });
    // Default compiled style values.
    assert_eq!(theme.styles[0].border_width, 0.0);
    assert_eq!(theme.styles[1].font_size, 13.0);
    assert_eq!(theme.styles[1].border_width, 0.0);
}

// ---- Negative tests: one per E_THEME_* code ----------------------------------------

#[test]
fn e_theme_io_missing_file_and_oversized_source() {
    let codes = compile_file(Path::new("no-such-theme-file-xyz.ron"), 1)
        .expect_err("missing file fails")
        .into_iter()
        .map(|d| d.code)
        .collect::<Vec<_>>();
    assert_single_code(&codes, ErrorCode::EThemeIo);

    // Oversized in-memory source is rejected before parsing.
    let oversized = " ".repeat(MAX_THEME_BYTES + 1);
    assert_single_code(&error_codes(&oversized), ErrorCode::EThemeIo);

    // Oversized file on disk is rejected before reading the full buffer.
    let mut path = std::env::temp_dir();
    path.push(format!(
        "winshell-oversized-theme-{}.ron",
        std::process::id()
    ));
    let contents = "a".repeat(MAX_THEME_BYTES + 1);
    std::fs::write(&path, &contents).expect("write oversized temp theme");
    let codes = compile_file(&path, 1)
        .expect_err("oversized file fails")
        .into_iter()
        .map(|d| d.code)
        .collect::<Vec<_>>();
    let _ = std::fs::remove_file(&path);
    assert_single_code(&codes, ErrorCode::EThemeIo);
}

#[test]
fn e_theme_parse_invalid_ron() {
    let codes = error_codes("this is not valid ron {{{");
    assert_single_code(&codes, ErrorCode::EThemeParse);

    // Valid RON but wrong shape / wrong types for ThemeSource.
    let codes = error_codes("(schema_version: 1, name: 42)");
    assert_single_code(&codes, ErrorCode::EThemeParse);
}

#[test]
fn e_theme_schema_version() {
    let mut source = valid_source();
    source.schema_version = 2;
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeSchemaVersion,
    );

    let mut source = valid_source();
    source.schema_version = 0;
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeSchemaVersion,
    );
}

#[test]
fn e_theme_duplicate_name_tokens_styles_nodes() {
    let mut source = valid_source();
    source.tokens.push(tok("bg", color(1, 2, 3, 255)));
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeDuplicateName,
    );

    let mut source = valid_source();
    source.styles.push(style("bar"));
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeDuplicateName,
    );

    let mut source = valid_source();
    source
        .nodes
        .push(node("label", "button", NodeKindDef::Spacer, &[]));
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeDuplicateName,
    );
}

#[test]
fn e_theme_unknown_token_alias_and_style_slot() {
    let mut source = valid_source();
    source.tokens.push(tok(
        "broken_alias",
        TokenExpr::Alias("missing_token".to_string()),
    ));
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeUnknownToken,
    );

    let mut source = valid_source();
    source.styles[1].background = Some("no_such_token".to_string());
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeUnknownToken,
    );
}

#[test]
fn e_theme_alias_cycle_and_depth() {
    // Direct cycle: accent -> primary -> accent.
    let mut source = valid_source();
    let accent_index = source
        .tokens
        .iter()
        .position(|t| t.name == "accent")
        .expect("accent token exists");
    source.tokens[accent_index].value = TokenExpr::Alias("primary".to_string());
    source
        .tokens
        .push(tok("primary", TokenExpr::Alias("accent".to_string())));
    let codes = error_codes_from_source(source);
    assert_single_code(&codes, ErrorCode::EThemeAliasCycle);

    // Self cycle.
    let mut source = valid_source();
    source.tokens[accent_index].value = TokenExpr::Alias("accent".to_string());
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeAliasCycle,
    );

    // Alias depth within the limit (32 hops) is accepted.
    let mut deep_ok = valid_source();
    for i in 0..32 {
        let target = if i == 31 {
            "fg".to_string()
        } else {
            format!("chain_{}", i + 1)
        };
        deep_ok
            .tokens
            .push(tok(&format!("chain_{i}"), TokenExpr::Alias(target)));
    }
    assert!(
        compile_source(deep_ok, 1).is_ok(),
        "32 alias hops should be allowed"
    );

    // Alias depth beyond the limit (33 hops) is rejected.
    let mut deep_bad = valid_source();
    for i in 0..33 {
        let target = if i == 32 {
            "fg".to_string()
        } else {
            format!("chain_{}", i + 1)
        };
        deep_bad
            .tokens
            .push(tok(&format!("chain_{i}"), TokenExpr::Alias(target)));
    }
    assert_single_code(
        &error_codes_from_source(deep_bad),
        ErrorCode::EThemeAliasCycle,
    );
}

#[test]
fn e_theme_type_mismatch() {
    let mut source = valid_source();
    source.styles[0].background = Some("radius".to_string()); // Float in Color slot
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeTypeMismatch,
    );

    let mut source = valid_source();
    source.styles[0].radius = Some("bg".to_string()); // Color in Float slot
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeTypeMismatch,
    );

    let mut source = valid_source();
    source.styles[0].font_family = Some("radius".to_string()); // Float in FontFamily slot
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeTypeMismatch,
    );

    let mut source = valid_source();
    source.styles[1].font_size = Some("font_family".to_string()); // FontFamily in Float slot
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeTypeMismatch,
    );
}

#[test]
fn e_theme_node_limit_count_and_depth() {
    let mut source = valid_source();
    // 2049 total nodes: the 4 valid nodes plus 2045 extra spacers.
    let extra = 2045usize;
    for i in 0..extra {
        source.nodes.push(node(
            &format!("extra_{i}"),
            "button",
            NodeKindDef::Spacer,
            &[],
        ));
    }
    assert_single_code(&error_codes_from_source(source), ErrorCode::EThemeNodeLimit);

    let mut source = valid_source();
    source.nodes = vec![node("root", "bar", NodeKindDef::Row, &["n1"])];
    let depth = 33usize; // root -> n1 -> ... -> n33 has 33 edges (> MAX_TREE_DEPTH 32)
    for i in 1..=depth {
        let name = format!("n{i}");
        let children = if i == depth {
            vec![]
        } else {
            vec![format!("n{}", i + 1)]
        };
        let child_refs: Vec<&str> = children.iter().map(String::as_str).collect();
        source
            .nodes
            .push(node(&name, "bar", NodeKindDef::Row, &child_refs));
    }
    assert_single_code(&error_codes_from_source(source), ErrorCode::EThemeNodeLimit);
}

#[test]
fn e_theme_node_cycle_and_leaf_children() {
    let mut source = valid_source();
    // root -> label currently; make label a container that points back to root.
    source.nodes[1] = node("label", "button", NodeKindDef::Box, &["root"]);
    assert_single_code(&error_codes_from_source(source), ErrorCode::EThemeNodeCycle);

    let mut source = valid_source();
    source.nodes[1].children = vec!["spacer".to_string()]; // Text is a leaf
    assert_single_code(&error_codes_from_source(source), ErrorCode::EThemeNodeCycle);
}

#[test]
fn e_theme_missing_root_style_child() {
    let mut source = valid_source();
    source.root_node = "does_not_exist".to_string();
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeMissingRoot,
    );

    let mut source = valid_source();
    source.nodes[1].style = "missing_style".to_string();
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeMissingRoot,
    );

    let mut source = valid_source();
    source.nodes[0].children.push("missing_child".to_string());
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeMissingRoot,
    );
}

#[test]
fn e_theme_invalid_value_non_finite_negative_and_bar_height() {
    // Non-finite float token.
    let mut source = valid_source();
    source
        .tokens
        .push(tok("nan_token", TokenExpr::Float(f32::NAN)));
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeInvalidValue,
    );

    let mut source = valid_source();
    source
        .tokens
        .push(tok("inf_token", TokenExpr::Float(f32::INFINITY)));
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeInvalidValue,
    );

    // Negative token used in radius slot.
    let mut source = valid_source();
    source.tokens.push(tok("negative", TokenExpr::Float(-2.0)));
    source.styles[0].radius = Some("negative".to_string());
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeInvalidValue,
    );

    // Negative padding.
    let mut source = valid_source();
    source
        .tokens
        .push(tok("negative_pad", TokenExpr::Float(-0.5)));
    source.styles[0].padding_x = Some("negative_pad".to_string());
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeInvalidValue,
    );

    // Zero font size is invalid (> 0.0 required).
    let mut source = valid_source();
    source.tokens.push(tok("zero_size", TokenExpr::Float(0.0)));
    source.styles[0].font_size = Some("zero_size".to_string());
    assert_single_code(
        &error_codes_from_source(source),
        ErrorCode::EThemeInvalidValue,
    );

    // bar_height_px outside 24.0..=96.0.
    for bad_height in [-1.0, 10.0, 23.9, 96.1, 200.0, f32::NAN] {
        let mut source = valid_source();
        source.bar_height_px = bad_height;
        assert_single_code(
            &error_codes_from_source(source),
            ErrorCode::EThemeInvalidValue,
        );
    }

    // Boundary bar heights are accepted.
    for good_height in [24.0, 40.0, 96.0] {
        let mut source = valid_source();
        source.bar_height_px = good_height;
        assert!(compile_source(source, 1).is_ok());
    }
}

#[test]
fn invalid_ron_theme_file_report_has_diagnostics_and_nulls() {
    let mut path = std::env::temp_dir();
    path.push(format!("winshell-broken-theme-{}.ron", std::process::id()));
    std::fs::write(&path, "(schema_version: 1, name: \"ok\"").expect("write broken theme");
    let report = validate_file_report(&path);
    let _ = std::fs::remove_file(&path);
    assert!(!report.ok);
    assert!(report.schema_version.is_none());
    assert!(report.counts.is_none());
    assert_eq!(report.diagnostics.len(), 1);
    assert_eq!(report.diagnostics[0].code, ErrorCode::EThemeParse);
}
