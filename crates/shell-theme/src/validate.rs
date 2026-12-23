//! Theme validator: enforces schema limits, token/alias rules, style typing, and
//! node-graph acyclicity before building the arena IR.

use crate::error::ThemeError;
use crate::ir::{
    ChildRange, CompiledNode, CompiledNodeKind, CompiledStyle, NodeId, ResolvedToken, StringId,
    StyleId, TextBinding,
};
use crate::source::{
    MAX_ALIAS_DEPTH, MAX_NODE_COUNT, MAX_TREE_DEPTH, NodeDef, NodeKindDef,
    SUPPORTED_THEME_SCHEMA_VERSION, StyleDef, TextBindingDef, ThemeSource, TokenDef, TokenExpr,
};
use shell_state::BackdropKind;
use smol_str::SmolStr;
use std::collections::HashMap;

/// Target-architecture-neutral validated theme ready to become a [`crate::ir::CompiledTheme`].
#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedTheme {
    pub backdrop: BackdropKind,
    pub bar_height_px: f32,
    pub root: NodeId,
    pub tokens: Vec<ResolvedToken>,
    pub styles: Vec<CompiledStyle>,
    pub nodes: Vec<CompiledNode>,
    pub child_indices: Vec<NodeId>,
    pub strings: Vec<SmolStr>,
}

struct Interner {
    map: HashMap<String, StringId>,
    strings: Vec<SmolStr>,
}

impl Interner {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            strings: Vec::new(),
        }
    }

    fn intern(&mut self, value: &str) -> StringId {
        if let Some(id) = self.map.get(value) {
            return *id;
        }
        let index = self.strings.len();
        let id = StringId(u32::try_from(index).unwrap_or(u32::MAX));
        self.strings.push(SmolStr::new(value));
        self.map.insert(value.to_string(), id);
        id
    }

    fn into_strings(self) -> Vec<SmolStr> {
        self.strings
    }
}

fn token_type_name(token: &ResolvedToken) -> &'static str {
    match token {
        ResolvedToken::Color(_) => "Color",
        ResolvedToken::Float(_) => "Float",
        ResolvedToken::FontFamily(_) => "FontFamily",
    }
}

fn leaf_kind_name(kind: &NodeKindDef) -> &'static str {
    match kind {
        NodeKindDef::Row => "Row",
        NodeKindDef::Column => "Column",
        NodeKindDef::Box => "Box",
        NodeKindDef::Spacer => "Spacer",
        NodeKindDef::WindowList => "WindowList",
        NodeKindDef::Text(_) => "Text",
        NodeKindDef::Button { .. } => "Button",
    }
}

/// Validates `source` and produces the resolved arena data.
///
/// Returns every diagnostic collected for the first failing validation stage.
pub fn validate(source: &ThemeSource) -> Result<ValidatedTheme, Vec<ThemeError>> {
    if source.schema_version != SUPPORTED_THEME_SCHEMA_VERSION {
        return Err(vec![ThemeError::SchemaVersion {
            found: source.schema_version,
        }]);
    }

    let mut errors: Vec<ThemeError> = Vec::new();

    if !source.bar_height_px.is_finite() || !(24.0..=96.0).contains(&source.bar_height_px) {
        errors.push(ThemeError::InvalidValue {
            context: "bar_height_px".to_string(),
            detail: format!(
                "value {} must be finite and within 24.0..=96.0",
                source.bar_height_px
            ),
        });
    }

    // ---- Tokens -----------------------------------------------------------
    let mut token_index: HashMap<&str, usize> = HashMap::new();
    for (index, token) in source.tokens.iter().enumerate() {
        if token_index.insert(token.name.as_str(), index).is_some() {
            errors.push(ThemeError::DuplicateName {
                section: "token",
                name: token.name.clone(),
            });
        }
    }
    if !errors.is_empty()
        && errors
            .iter()
            .any(|e| matches!(e, ThemeError::DuplicateName { .. }))
    {
        // Rebuild the map keeping the first occurrence so resolution stays deterministic.
        token_index.clear();
        for (index, token) in source.tokens.iter().enumerate() {
            token_index.entry(token.name.as_str()).or_insert(index);
        }
    }

    let mut interner = Interner::new();
    let (resolved_tokens, token_errors) =
        resolve_tokens(&source.tokens, &token_index, &mut interner);
    errors.extend(token_errors);
    if !errors.is_empty() {
        return Err(errors);
    }

    // ---- Styles -----------------------------------------------------------
    let mut style_index: HashMap<&str, usize> = HashMap::new();
    for (index, style) in source.styles.iter().enumerate() {
        if style_index.contains_key(style.name.as_str()) {
            errors.push(ThemeError::DuplicateName {
                section: "style",
                name: style.name.clone(),
            });
        } else {
            style_index.insert(style.name.as_str(), index);
        }
    }

    let tokens_ctx = StyleTokenCtx {
        token_index: &token_index,
        resolved: &resolved_tokens,
    };
    let mut compiled_styles: Vec<CompiledStyle> = Vec::with_capacity(source.styles.len());
    for style in &source.styles {
        let mut style_errors: Vec<ThemeError> = Vec::new();
        let compiled = compile_style(style, &tokens_ctx, &mut style_errors);
        errors.extend(style_errors);
        compiled_styles.push(compiled);
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    // ---- Nodes ------------------------------------------------------------
    if source.nodes.len() > MAX_NODE_COUNT {
        errors.push(ThemeError::NodeLimit {
            detail: format!(
                "node count {} exceeds maximum {}",
                source.nodes.len(),
                MAX_NODE_COUNT
            ),
        });
        return Err(errors);
    }

    let mut node_index: HashMap<&str, usize> = HashMap::new();
    for (index, node) in source.nodes.iter().enumerate() {
        if node_index.contains_key(node.name.as_str()) {
            errors.push(ThemeError::DuplicateName {
                section: "node",
                name: node.name.clone(),
            });
        } else {
            node_index.insert(node.name.as_str(), index);
        }
    }

    let mut edges: Vec<Vec<usize>> = Vec::with_capacity(source.nodes.len());
    for node in &source.nodes {
        if !style_index.contains_key(node.style.as_str()) {
            errors.push(ThemeError::MissingRoot {
                detail: format!(
                    "node '{}' references missing style '{}'",
                    node.name, node.style
                ),
            });
        }
        if node.kind.is_leaf() && !node.children.is_empty() {
            errors.push(ThemeError::NodeCycle {
                detail: format!(
                    "leaf node '{}' ({}) must not declare children",
                    node.name,
                    leaf_kind_name(&node.kind)
                ),
            });
        }
        let mut node_edges = Vec::with_capacity(node.children.len());
        for child in &node.children {
            match node_index.get(child.as_str()) {
                Some(&child_index) => node_edges.push(child_index),
                None => errors.push(ThemeError::MissingRoot {
                    detail: format!("node '{}' references missing child '{}'", node.name, child),
                }),
            }
        }
        edges.push(node_edges);
    }

    let root_index = match node_index.get(source.root_node.as_str()) {
        Some(&index) => index,
        None => {
            errors.push(ThemeError::MissingRoot {
                detail: format!("root_node '{}' not found in nodes", source.root_node),
            });
            return Err(errors);
        }
    };

    if !errors.is_empty() {
        return Err(errors);
    }

    // Three-color DFS for node cycles over every node in the graph.
    let mut color = vec![0u8; source.nodes.len()];
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..source.nodes.len() {
        if color[start] == 0
            && let Some(error) = dfs_cycle(start, &edges, &source.nodes, &mut color, &mut stack)
        {
            return Err(vec![error]);
        }
    }

    // Longest downward path from the root must not exceed MAX_TREE_DEPTH edges.
    let mut height_memo: Vec<Option<usize>> = vec![None; source.nodes.len()];
    let tree_height = longest_path_from_root(root_index, &edges, &mut height_memo);
    if tree_height > MAX_TREE_DEPTH {
        return Err(vec![ThemeError::NodeLimit {
            detail: format!(
                "node tree depth {} exceeds maximum {}",
                tree_height, MAX_TREE_DEPTH
            ),
        }]);
    }

    // ---- Build compiled nodes --------------------------------------------
    let mut compiled_nodes: Vec<CompiledNode> = Vec::with_capacity(source.nodes.len());
    let mut child_indices: Vec<NodeId> = Vec::new();
    for (index, node) in source.nodes.iter().enumerate() {
        let start = u32::try_from(child_indices.len()).unwrap_or(u32::MAX);
        for child in &node.children {
            if let Some(&child_index) = node_index.get(child.as_str()) {
                child_indices.push(NodeId(u32::try_from(child_index).unwrap_or(u32::MAX)));
            }
        }
        let end = u32::try_from(child_indices.len()).unwrap_or(u32::MAX);
        let style_idx = style_index.get(node.style.as_str()).copied().unwrap_or(0);
        let kind = compile_node_kind(node, &mut interner);
        compiled_nodes.push(CompiledNode {
            style: StyleId(u32::try_from(style_idx).unwrap_or(u32::MAX)),
            kind,
            children: ChildRange {
                start,
                len: end.saturating_sub(start),
            },
        });
        let _ = index;
    }

    Ok(ValidatedTheme {
        backdrop: source.backdrop,
        bar_height_px: source.bar_height_px,
        root: NodeId(u32::try_from(root_index).unwrap_or(u32::MAX)),
        tokens: resolved_tokens,
        styles: compiled_styles,
        nodes: compiled_nodes,
        child_indices,
        strings: interner.into_strings(),
    })
}

fn resolve_tokens(
    tokens: &[TokenDef],
    token_index: &HashMap<&str, usize>,
    interner: &mut Interner,
) -> (Vec<ResolvedToken>, Vec<ThemeError>) {
    let mut resolved: Vec<Option<ResolvedToken>> = vec![None; tokens.len()];
    let mut failed = vec![false; tokens.len()];
    let mut errors: Vec<ThemeError> = Vec::new();

    for start in 0..tokens.len() {
        if resolved[start].is_some() || failed[start] {
            continue;
        }

        let mut chain: Vec<usize> = Vec::new();
        let mut current = start;
        let outcome: Option<ResolvedToken> = loop {
            if let Some(done) = resolved[current].as_ref() {
                break Some(done.clone());
            }
            if failed[current] {
                break None;
            }
            if let Some(position) = chain.iter().position(|&entry| entry == current) {
                let mut names: Vec<&str> = chain[position..]
                    .iter()
                    .map(|&index| tokens[index].name.as_str())
                    .collect();
                names.push(tokens[current].name.as_str());
                errors.push(ThemeError::AliasCycle {
                    chain: names.join(" -> "),
                    target: tokens[start].name.clone(),
                });
                break None;
            }

            chain.push(current);
            match &tokens[current].value {
                TokenExpr::Color(color) => break Some(ResolvedToken::Color(*color)),
                TokenExpr::Float(value) => {
                    if !value.is_finite() {
                        errors.push(ThemeError::InvalidValue {
                            context: format!("token '{}'", tokens[current].name),
                            detail: "float value must be finite".to_string(),
                        });
                        break None;
                    }
                    break Some(ResolvedToken::Float(*value));
                }
                TokenExpr::FontFamily(family) => {
                    let id = interner.intern(family);
                    break Some(ResolvedToken::FontFamily(id));
                }
                TokenExpr::Alias(target) => {
                    // `chain.len()` is the hop number being taken right now.
                    if chain.len() > MAX_ALIAS_DEPTH {
                        let mut names: Vec<&str> = chain
                            .iter()
                            .map(|&index| tokens[index].name.as_str())
                            .collect();
                        names.push(target.as_str());
                        errors.push(ThemeError::AliasCycle {
                            chain: format!(
                                "{} (alias depth {} exceeds {})",
                                names.join(" -> "),
                                chain.len(),
                                MAX_ALIAS_DEPTH
                            ),
                            target: tokens[start].name.clone(),
                        });
                        break None;
                    }
                    match token_index.get(target.as_str()) {
                        Some(&next) => current = next,
                        None => {
                            errors.push(ThemeError::UnknownToken {
                                context: format!("token '{}'", tokens[current].name),
                                token: target.clone(),
                            });
                            break None;
                        }
                    }
                }
            }
        };

        match outcome {
            Some(value) => {
                for &index in &chain {
                    resolved[index] = Some(value.clone());
                }
            }
            None => {
                for &index in &chain {
                    failed[index] = true;
                }
            }
        }
    }

    let mut values = Vec::with_capacity(tokens.len());
    for entry in resolved {
        values.push(entry.unwrap_or(ResolvedToken::Float(0.0)));
    }
    (values, errors)
}

struct StyleTokenCtx<'a> {
    token_index: &'a HashMap<&'a str, usize>,
    resolved: &'a [ResolvedToken],
}

impl StyleTokenCtx<'_> {
    fn resolve_slot(
        &self,
        style: &str,
        field: &str,
        token_name: Option<&String>,
        errors: &mut Vec<ThemeError>,
    ) -> Option<ResolvedToken> {
        let name = token_name?;
        match self.token_index.get(name.as_str()) {
            Some(&index) => self.resolved.get(index).cloned(),
            None => {
                errors.push(ThemeError::UnknownToken {
                    context: format!("style '{style}' field '{field}'"),
                    token: name.clone(),
                });
                None
            }
        }
    }

    fn color(
        &self,
        style: &str,
        field: &str,
        token_name: Option<&String>,
        errors: &mut Vec<ThemeError>,
    ) -> Option<crate::source::ColorValue> {
        match self.resolve_slot(style, field, token_name, errors)? {
            ResolvedToken::Color(color) => Some(color),
            other => {
                errors.push(ThemeError::TypeMismatch {
                    context: format!("style '{style}' field '{field}'"),
                    expected: "Color",
                    found: token_type_name(&other),
                });
                None
            }
        }
    }

    fn float(
        &self,
        style: &str,
        field: &str,
        token_name: Option<&String>,
        errors: &mut Vec<ThemeError>,
    ) -> Option<f32> {
        match self.resolve_slot(style, field, token_name, errors)? {
            ResolvedToken::Float(value) => Some(value),
            other => {
                errors.push(ThemeError::TypeMismatch {
                    context: format!("style '{style}' field '{field}'"),
                    expected: "Float",
                    found: token_type_name(&other),
                });
                None
            }
        }
    }

    fn non_negative_float(
        &self,
        style: &str,
        field: &str,
        token_name: Option<&String>,
        errors: &mut Vec<ThemeError>,
    ) -> Option<f32> {
        let value = self.float(style, field, token_name, errors)?;
        if !value.is_finite() || value < 0.0 {
            errors.push(ThemeError::InvalidValue {
                context: format!("style '{style}' field '{field}'"),
                detail: format!("value {value} must be finite and >= 0.0"),
            });
            return None;
        }
        Some(value)
    }

    fn positive_float(
        &self,
        style: &str,
        field: &str,
        token_name: Option<&String>,
        errors: &mut Vec<ThemeError>,
    ) -> Option<f32> {
        let value = self.float(style, field, token_name, errors)?;
        if !value.is_finite() || value <= 0.0 {
            errors.push(ThemeError::InvalidValue {
                context: format!("style '{style}' field '{field}'"),
                detail: format!("value {value} must be finite and > 0.0"),
            });
            return None;
        }
        Some(value)
    }

    fn font_family(
        &self,
        style: &str,
        field: &str,
        token_name: Option<&String>,
        errors: &mut Vec<ThemeError>,
    ) -> Option<StringId> {
        match self.resolve_slot(style, field, token_name, errors)? {
            ResolvedToken::FontFamily(id) => Some(id),
            other => {
                errors.push(ThemeError::TypeMismatch {
                    context: format!("style '{style}' field '{field}'"),
                    expected: "FontFamily",
                    found: token_type_name(&other),
                });
                None
            }
        }
    }
}

fn compile_style(
    style: &StyleDef,
    ctx: &StyleTokenCtx<'_>,
    errors: &mut Vec<ThemeError>,
) -> CompiledStyle {
    let mut compiled = CompiledStyle::default();
    let name = style.name.as_str();

    compiled.background = ctx.color(name, "background", style.background.as_ref(), errors);
    compiled.foreground = ctx.color(name, "foreground", style.foreground.as_ref(), errors);
    compiled.border_color = ctx.color(name, "border_color", style.border_color.as_ref(), errors);
    compiled.hover_background = ctx.color(
        name,
        "hover_background",
        style.hover_background.as_ref(),
        errors,
    );
    compiled.active_background = ctx.color(
        name,
        "active_background",
        style.active_background.as_ref(),
        errors,
    );
    compiled.urgent_background = ctx.color(
        name,
        "urgent_background",
        style.urgent_background.as_ref(),
        errors,
    );

    if let Some(value) =
        ctx.non_negative_float(name, "border_width", style.border_width.as_ref(), errors)
    {
        compiled.border_width = value;
    }
    if let Some(value) = ctx.non_negative_float(name, "radius", style.radius.as_ref(), errors) {
        compiled.radius = value;
    }
    if let Some(value) = ctx.non_negative_float(name, "padding_x", style.padding_x.as_ref(), errors)
    {
        compiled.padding_x = value;
    }
    if let Some(value) = ctx.non_negative_float(name, "padding_y", style.padding_y.as_ref(), errors)
    {
        compiled.padding_y = value;
    }
    if let Some(value) = ctx.non_negative_float(name, "gap", style.gap.as_ref(), errors) {
        compiled.gap = value;
    }
    if let Some(id) = ctx.font_family(name, "font_family", style.font_family.as_ref(), errors) {
        compiled.font_family = Some(id);
    }
    if let Some(value) = ctx.positive_float(name, "font_size", style.font_size.as_ref(), errors) {
        compiled.font_size = value;
    }

    compiled
}

fn dfs_cycle(
    node: usize,
    edges: &[Vec<usize>],
    nodes: &[NodeDef],
    color: &mut [u8],
    stack: &mut Vec<usize>,
) -> Option<ThemeError> {
    color[node] = 1;
    stack.push(node);
    for &next in &edges[node] {
        match color[next] {
            0 => {
                if let Some(error) = dfs_cycle(next, edges, nodes, color, stack) {
                    return Some(error);
                }
            }
            1 => {
                let position = stack.iter().position(|&entry| entry == next).unwrap_or(0);
                let mut names: Vec<&str> = stack[position..]
                    .iter()
                    .map(|&index| nodes[index].name.as_str())
                    .collect();
                names.push(nodes[next].name.as_str());
                return Some(ThemeError::NodeCycle {
                    detail: format!("node cycle detected: {}", names.join(" -> ")),
                });
            }
            _ => {}
        }
    }
    stack.pop();
    color[node] = 2;
    None
}

fn longest_path_from_root(node: usize, edges: &[Vec<usize>], memo: &mut [Option<usize>]) -> usize {
    if let Some(value) = memo[node] {
        return value;
    }
    // Guard against pathological recursion in debug builds: the graph is already known acyclic.
    let mut best = 0usize;
    for &next in &edges[node] {
        let candidate = 1 + longest_path_from_root(next, edges, memo);
        if candidate > best {
            best = candidate;
        }
    }
    memo[node] = Some(best);
    best
}

fn compile_node_kind(node: &NodeDef, interner: &mut Interner) -> CompiledNodeKind {
    match &node.kind {
        NodeKindDef::Row => CompiledNodeKind::Row,
        NodeKindDef::Column => CompiledNodeKind::Column,
        NodeKindDef::Box => CompiledNodeKind::Box,
        NodeKindDef::Spacer => CompiledNodeKind::Spacer,
        NodeKindDef::WindowList => CompiledNodeKind::WindowList,
        NodeKindDef::Text(binding) => CompiledNodeKind::Text(match binding {
            TextBindingDef::Static(text) => TextBinding::Static(interner.intern(text)),
            TextBindingDef::Clock(format) => TextBinding::Clock(*format),
            TextBindingDef::VolumePercent => TextBinding::VolumePercent,
            TextBindingDef::MuteIcon => TextBinding::MuteIcon,
            TextBindingDef::BatteryPercent => TextBinding::BatteryPercent,
            TextBindingDef::BatteryState => TextBinding::BatteryState,
            TextBindingDef::NetworkLabel => TextBinding::NetworkLabel,
            TextBindingDef::ActiveWindowTitle => TextBinding::ActiveWindowTitle,
        }),
        NodeKindDef::Button { action, label } => CompiledNodeKind::Button {
            action: *action,
            label: label.as_deref().map(|text| interner.intern(text)),
        },
    }
}
