use std::fmt::Write as _;

use ace_syntax_runtime::cst::{
    CstTree, FLAG_ERROR, FLAG_MISSING, FLAG_TRIVIA, NO_FIELD,
};
use ace_syntax_runtime::position::LineIndex;
use ace_syntax_runtime::program::{
    GrammarProgram, KIND_CALL, KIND_ERROR, KIND_MISSING, KIND_POSTFIX, RULE_KIND_BASE,
    TOKEN_KIND_BASE,
};
use ace_syntax_runtime::snapshot::Snapshot;
use serde::Serialize;

use crate::error::{CoreError, Diagnostic, Result};
use crate::session::{IncrementalStats, ParserSession};

/// Supported CLI CST rendering formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Sexpr,
    Json,
    Tree,
}

impl OutputFormat {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw {
            "sexpr" => Ok(Self::Sexpr),
            "json" => Ok(Self::Json),
            "tree" => Ok(Self::Tree),
            other => Err(CoreError::InvalidInput(format!(
                "unsupported output format `{other}` (expected `sexpr`, `json`, or `tree`)"
            ))),
        }
    }
}

/// Options controlling how a parsed CST is rendered.
#[derive(Debug, Clone, Copy)]
pub struct RenderOptions {
    pub format: OutputFormat,
    pub include_trivia: bool,
    pub lossless_verified: bool,
}

#[derive(Serialize)]
struct JsonParseDocument {
    grammar: String,
    grammar_id: String,
    revision: u32,
    bytes: u64,
    lossless_verified: bool,
    error_count: usize,
    diagnostics: Vec<Diagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    incremental: Option<IncrementalStats>,
    tree: JsonNode,
}

#[derive(Serialize)]
struct JsonNode {
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    field: Option<String>,
    start: u64,
    end: u64,
    line: u64,
    col: u64,
    end_line: u64,
    end_col: u64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    missing: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    error: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    trivia: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    children: Vec<JsonNode>,
}

/// Safely resolves a CST node's `kind` into a readable token/rule/synthetic name.
pub fn safe_kind_name(program: &GrammarProgram, kind: u32) -> String {
    match kind {
        KIND_ERROR => "ERROR".to_string(),
        KIND_MISSING => "MISSING".to_string(),
        KIND_CALL => "CALL".to_string(),
        KIND_POSTFIX => "POSTFIX".to_string(),
        k if (TOKEN_KIND_BASE..RULE_KIND_BASE).contains(&k) => {
            let idx = (k - TOKEN_KIND_BASE) as usize;
            program
                .tokens
                .get(idx)
                .map(|t| t.name.clone())
                .unwrap_or_else(|| format!("TOKEN({idx})"))
        }
        k if k >= RULE_KIND_BASE => {
            let idx = (k - RULE_KIND_BASE) as usize;
            program
                .rules
                .get(idx)
                .map(|r| r.name.clone())
                .unwrap_or_else(|| format!("RULE({idx})"))
        }
        k => format!("KIND({k})"),
    }
}

/// Renders the session's current CST in `opts.format`.
pub fn render_parse_output(
    session: &ParserSession,
    opts: RenderOptions,
    incremental: Option<IncrementalStats>,
) -> Result<String> {
    match opts.format {
        OutputFormat::Sexpr => render_sexpr(
            session.program(),
            &session.output().tree,
            session.snapshot(),
            opts.include_trivia,
        ),
        OutputFormat::Tree => render_tree(
            session.program(),
            &session.output().tree,
            session.snapshot(),
            opts.include_trivia,
        ),
        OutputFormat::Json => {
            let root = build_json_tree(
                session.program(),
                &session.output().tree,
                session.snapshot(),
                opts.include_trivia,
            )?;
            let diags = session.diagnostics();
            let doc = JsonParseDocument {
                grammar: session.program().name.clone(),
                grammar_id: session.program().grammar_id().as_str().to_string(),
                revision: session.snapshot().revision(),
                bytes: session.snapshot().len(),
                lossless_verified: opts.lossless_verified,
                error_count: diags.len(),
                diagnostics: diags,
                incremental,
                tree: root,
            };
            serde_json::to_string_pretty(&doc)
                .map_err(|e| CoreError::Runtime(format!("JSON serialization failed: {e}")))
        }
    }
}

fn resolve_field(program: &GrammarProgram, field_id: u32) -> Option<String> {
    if field_id == NO_FIELD {
        None
    } else {
        program.field_names.get(field_id as usize).cloned()
    }
}

fn filtered_children(
    tree: &CstTree,
    node_id: u32,
    include_trivia: bool,
) -> Vec<(u32, u32)> {
    let mut children = Vec::new();
    tree.for_each_child(node_id, |child, field| {
        let is_trivia = tree.node(child).flags & FLAG_TRIVIA != 0;
        if include_trivia || !is_trivia {
            children.push((child, field));
        }
    });
    children
}

fn render_sexpr(
    program: &GrammarProgram,
    tree: &CstTree,
    snap: &Snapshot,
    include_trivia: bool,
) -> Result<String> {
    enum Event {
        Enter {
            id: u32,
            field: u32,
            depth: usize,
        },
        Close,
    }

    let mut out = String::new();
    let mut stack = vec![Event::Enter {
        id: tree.root,
        field: NO_FIELD,
        depth: 0,
    }];

    while let Some(ev) = stack.pop() {
        match ev {
            Event::Close => out.push(')'),
            Event::Enter { id, field, depth } => {
                if depth > 0 {
                    out.push('\n');
                    for _ in 0..depth {
                        out.push_str("  ");
                    }
                }
                if let Some(fname) = resolve_field(program, field) {
                    let _ = write!(&mut out, "{fname}: ");
                }
                let nd = tree.node(id);
                let (s, e) = tree.abs_range(id);
                let kind = safe_kind_name(program, nd.kind);
                let children = filtered_children(tree, id, include_trivia);

                let _ = write!(&mut out, "({kind}");
                if nd.flags & FLAG_MISSING != 0 {
                    out.push_str(" MISSING");
                }
                if nd.flags & FLAG_ERROR != 0 {
                    out.push_str(" ERROR");
                }
                if nd.flags & FLAG_TRIVIA != 0 {
                    out.push_str(" TRIVIA");
                }
                let _ = write!(&mut out, " [{s}..{e}]");

                if children.is_empty() {
                    if tree.child_count(id) == 0 && e > s {
                        let snippet = snap.read_str(s, e)?;
                        let escaped = escape_preview(&snippet, 48);
                        let _ = write!(&mut out, " \"{escaped}\"");
                    }
                    out.push(')');
                } else {
                    stack.push(Event::Close);
                    for &(child, cfield) in children.iter().rev() {
                        stack.push(Event::Enter {
                            id: child,
                            field: cfield,
                            depth: depth + 1,
                        });
                    }
                }
            }
        }
    }
    Ok(out)
}

fn render_tree(
    program: &GrammarProgram,
    tree: &CstTree,
    snap: &Snapshot,
    include_trivia: bool,
) -> Result<String> {
    let index = LineIndex::build(snap);
    let mut out = String::new();
    let mut stack: Vec<(u32, u32, usize)> = vec![(tree.root, NO_FIELD, 0)];

    while let Some((id, field, depth)) = stack.pop() {
        if !out.is_empty() {
            out.push('\n');
        }
        for _ in 0..depth {
            out.push_str("  ");
        }
        if let Some(fname) = resolve_field(program, field) {
            let _ = write!(&mut out, "{fname}: ");
        }
        let nd = tree.node(id);
        let (s, e) = tree.abs_range(id);
        let (l1, c1) = index.line_col_utf8(snap, s);
        let (l2, c2) = index.line_col_utf8(snap, e);
        let kind = safe_kind_name(program, nd.kind);
        let _ = write!(&mut out, "{kind} [{s}..{e}] ({l1}:{c1}-{l2}:{c2})");

        if nd.flags & FLAG_MISSING != 0 {
            out.push_str(" [MISSING]");
        }
        if nd.flags & FLAG_ERROR != 0 {
            out.push_str(" [ERROR]");
        }
        if nd.flags & FLAG_TRIVIA != 0 {
            out.push_str(" [TRIVIA]");
        }
        if tree.child_count(id) == 0 && e > s {
            let snippet = snap.read_str(s, e)?;
            let escaped = escape_preview(&snippet, 48);
            let _ = write!(&mut out, " = \"{escaped}\"");
        }

        let children = filtered_children(tree, id, include_trivia);
        for &(child, cfield) in children.iter().rev() {
            stack.push((child, cfield, depth + 1));
        }
    }
    Ok(out)
}

fn build_json_tree(
    program: &GrammarProgram,
    tree: &CstTree,
    snap: &Snapshot,
    include_trivia: bool,
) -> Result<JsonNode> {
    let index = LineIndex::build(snap);

    enum Frame {
        Enter { id: u32, field: u32 },
        Exit { parent_idx: Option<usize> },
    }

    struct Pending {
        node: JsonNode,
    }

    let mut stack = vec![Frame::Enter {
        id: tree.root,
        field: NO_FIELD,
    }];
    let mut completed_root: Option<JsonNode> = None;
    let mut open_nodes: Vec<Pending> = Vec::new();

    while let Some(frame) = stack.pop() {
        match frame {
            Frame::Enter { id, field } => {
                let nd = tree.node(id);
                let (s, e) = tree.abs_range(id);
                let (line, col) = index.line_col_utf8(snap, s);
                let (end_line, end_col) = index.line_col_utf8(snap, e);
                let children_refs = filtered_children(tree, id, include_trivia);
                let text = if tree.child_count(id) == 0 {
                    Some(snap.read_str(s, e)?)
                } else {
                    None
                };
                let jnode = JsonNode {
                    kind: safe_kind_name(program, nd.kind),
                    field: resolve_field(program, field),
                    start: s,
                    end: e,
                    line,
                    col,
                    end_line,
                    end_col,
                    missing: nd.flags & FLAG_MISSING != 0,
                    error: nd.flags & FLAG_ERROR != 0,
                    trivia: nd.flags & FLAG_TRIVIA != 0,
                    text,
                    children: Vec::with_capacity(children_refs.len()),
                };
                let parent_idx = open_nodes.len().checked_sub(1);
                open_nodes.push(Pending { node: jnode });
                stack.push(Frame::Exit { parent_idx });
                for &(child, cfield) in children_refs.iter().rev() {
                    stack.push(Frame::Enter {
                        id: child,
                        field: cfield,
                    });
                }
            }
            Frame::Exit { parent_idx } => {
                let finished = open_nodes
                    .pop()
                    .expect("balanced Enter/Exit frames")
                    .node;
                if let Some(pidx) = parent_idx {
                    open_nodes[pidx].node.children.push(finished);
                } else {
                    completed_root = Some(finished);
                }
            }
        }
    }

    completed_root.ok_or_else(|| CoreError::Runtime("empty CST root".into()))
}

fn escape_preview(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (count, ch) in text.chars().enumerate() {
        if count >= max_chars {
            out.push_str("...");
            break;
        }
        match ch {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile_grammar;
    use crate::scaffold::{starter_grammar_source, starter_sample_source};

    #[test]
    fn renders_all_formats_and_toggles_trivia() {
        let prog = compile_grammar(&starter_grammar_source("demo"), None).expect("compile");
        let session = ParserSession::new(prog, &starter_sample_source()).expect("parse");

        let sexpr_no_triv = render_parse_output(
            &session,
            RenderOptions {
                format: OutputFormat::Sexpr,
                include_trivia: false,
                lossless_verified: true,
            },
            None,
        )
        .expect("sexpr");
        let sexpr_with_triv = render_parse_output(
            &session,
            RenderOptions {
                format: OutputFormat::Sexpr,
                include_trivia: true,
                lossless_verified: true,
            },
            None,
        )
        .expect("sexpr trivia");
        assert!(sexpr_with_triv.contains("TRIVIA"));
        assert!(!sexpr_no_triv.contains("TRIVIA"));

        let json_out = render_parse_output(
            &session,
            RenderOptions {
                format: OutputFormat::Json,
                include_trivia: false,
                lossless_verified: true,
            },
            None,
        )
        .expect("json");
        let v: serde_json::Value = serde_json::from_str(&json_out).expect("valid json");
        assert_eq!(v["lossless_verified"], true);
        assert_eq!(v["error_count"], 0);

        let tree_out = render_parse_output(
            &session,
            RenderOptions {
                format: OutputFormat::Tree,
                include_trivia: false,
                lossless_verified: false,
            },
            None,
        )
        .expect("tree");
        assert!(
            tree_out.contains("program [") && tree_out.contains("fn-decl ["),
            "unexpected tree output:\n{tree_out}"
        );
    }
}
