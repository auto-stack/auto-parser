use ace_syntax_runtime::cst::{FLAG_ERROR, FLAG_TRIVIA, NO_FIELD};
use ace_syntax_runtime::position::LineIndex;
use ace_syntax_runtime::program::{
    GrammarProgram, KIND_CALL, KIND_ERROR, KIND_MISSING, KIND_POSTFIX, RULE_KIND_BASE,
    TOKEN_KIND_BASE,
};
use auto_atom::{Atom as AtomDoc, AtomParser};
use auto_val::{Kid, Node as AtomNode, Value};
use serde::Serialize;

use crate::error::{CoreError, Diagnostic, Result};
use crate::session::ParserSession;

const HLQ_MAGIC: [u8; 4] = *b"HLQ1";
const HLQ_VERSION: u16 = 1;

/// Standard APE-compatible semantic highlight capture classes (`editor.syntax/v2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HighlightKind {
    Keyword,
    String,
    Number,
    Comment,
    Type,
    Function,
    Property,
    Operator,
    Punctuation,
    Constant,
    Variable,
    Error,
}

impl HighlightKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Keyword => "keyword",
            Self::String => "string",
            Self::Number => "number",
            Self::Comment => "comment",
            Self::Type => "type",
            Self::Function => "function",
            Self::Property => "property",
            Self::Operator => "operator",
            Self::Punctuation => "punctuation",
            Self::Constant => "constant",
            Self::Variable => "variable",
            Self::Error => "error",
        }
    }

    pub fn parse(raw: &str) -> std::result::Result<Self, String> {
        match raw {
            "keyword" => Ok(Self::Keyword),
            "string" => Ok(Self::String),
            "number" => Ok(Self::Number),
            "comment" => Ok(Self::Comment),
            "type" => Ok(Self::Type),
            "function" => Ok(Self::Function),
            "property" => Ok(Self::Property),
            "operator" => Ok(Self::Operator),
            "punctuation" => Ok(Self::Punctuation),
            "constant" => Ok(Self::Constant),
            "variable" => Ok(Self::Variable),
            "error" => Ok(Self::Error),
            other => Err(format!(
                "unknown highlight capture `{other}` (expected one of: keyword, string, number, comment, type, function, property, operator, punctuation, constant, variable, error)"
            )),
        }
    }

    pub fn to_u8(self) -> u8 {
        match self {
            Self::Keyword => 0,
            Self::String => 1,
            Self::Number => 2,
            Self::Comment => 3,
            Self::Type => 4,
            Self::Function => 5,
            Self::Property => 6,
            Self::Operator => 7,
            Self::Punctuation => 8,
            Self::Constant => 9,
            Self::Variable => 10,
            Self::Error => 11,
        }
    }

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Keyword),
            1 => Some(Self::String),
            2 => Some(Self::Number),
            3 => Some(Self::Comment),
            4 => Some(Self::Type),
            5 => Some(Self::Function),
            6 => Some(Self::Property),
            7 => Some(Self::Operator),
            8 => Some(Self::Punctuation),
            9 => Some(Self::Constant),
            10 => Some(Self::Variable),
            11 => Some(Self::Error),
            _ => None,
        }
    }

    pub(crate) fn ansi_prefix(self) -> &'static str {
        match self {
            Self::Keyword => "\x1b[35m",
            Self::String => "\x1b[32m",
            Self::Number => "\x1b[33m",
            Self::Comment => "\x1b[90m",
            Self::Type => "\x1b[36m",
            Self::Function => "\x1b[34m",
            Self::Property => "\x1b[94m",
            Self::Operator => "\x1b[93m",
            Self::Punctuation => "\x1b[37m",
            Self::Constant => "\x1b[91m",
            Self::Variable => "\x1b[39m",
            Self::Error => "\x1b[97;41m",
        }
    }
}

/// 1-based inclusive line viewport range (`start..end`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LineRange {
    pub start_line: u64,
    pub end_line: u64,
}

impl LineRange {
    /// Parses `<start>..<end>` where `1 <= start <= end`.
    pub fn parse(raw: &str) -> Result<Self> {
        let Some((lhs, rhs)) = raw.split_once("..") else {
            return Err(CoreError::InvalidInput(format!(
                "invalid `--lines` range `{raw}` (expected `<start>..<end>`)"
            )));
        };
        let start_line = lhs.trim().parse::<u64>().map_err(|e| {
            CoreError::InvalidInput(format!("invalid start line `{lhs}` in `--lines`: {e}"))
        })?;
        let end_line = rhs.trim().parse::<u64>().map_err(|e| {
            CoreError::InvalidInput(format!("invalid end line `{rhs}` in `--lines`: {e}"))
        })?;
        if start_line == 0 {
            return Err(CoreError::InvalidInput(
                "line numbers in `--lines` are 1-based (start must be >= 1)".into(),
            ));
        }
        if end_line < start_line {
            return Err(CoreError::InvalidInput(format!(
                "`--lines` end_line ({end_line}) < start_line ({start_line})"
            )));
        }
        Ok(Self {
            start_line,
            end_line,
        })
    }
}

/// Stable emitted highlight span aligning with APE `editor.syntax/v2`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HighlightSpan {
    pub start: u64,
    pub end: u64,
    pub line: u64,
    pub col: u64,
    pub end_line: u64,
    pub end_col: u64,
    pub capture: HighlightKind,
}

/// Segment inside a hierarchical `path(match: "a > b > c")` rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathStep {
    Rule(u32),
    Field(u32),
    Token(u32),
}

/// Target selector compiled from `highlights.at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HighlightMatcher {
    Token(u32),
    Rule(u32),
    Field { rule: Option<u32>, field: u32 },
    Path { steps: Vec<PathStep> },
}

/// Single compiled highlight rule bound to a concrete `GrammarProgram`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightRule {
    pub matcher: HighlightMatcher,
    pub capture: HighlightKind,
    pub priority: i32,
    pub order: u32,
}

/// Validated binary-encodable highlight query program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightProgram {
    pub rules: Vec<HighlightRule>,
}

impl HighlightProgram {
    /// Serializes into canonical deterministic `HLQ1` v1 bytes.
    pub fn encode_canonical(&self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(16 + self.rules.len() * 16);
        out.extend_from_slice(&HLQ_MAGIC);
        out.extend_from_slice(&HLQ_VERSION.to_le_bytes());
        let count = u32::try_from(self.rules.len())
            .map_err(|_| CoreError::InvalidContainer("highlight rule count overflow".into()))?;
        out.extend_from_slice(&count.to_le_bytes());

        for r in &self.rules {
            match &r.matcher {
                HighlightMatcher::Token(tid) => {
                    out.push(0);
                    out.extend_from_slice(&tid.to_le_bytes());
                }
                HighlightMatcher::Rule(rid) => {
                    out.push(1);
                    out.extend_from_slice(&rid.to_le_bytes());
                }
                HighlightMatcher::Field { rule, field } => {
                    out.push(2);
                    match rule {
                        Some(rid) => {
                            out.push(1);
                            out.extend_from_slice(&rid.to_le_bytes());
                        }
                        None => out.push(0),
                    }
                    out.extend_from_slice(&field.to_le_bytes());
                }
                HighlightMatcher::Path { steps } => {
                    out.push(3);
                    let slen = u32::try_from(steps.len()).map_err(|_| {
                        CoreError::InvalidContainer("highlight path length overflow".into())
                    })?;
                    out.extend_from_slice(&slen.to_le_bytes());
                    for step in steps {
                        match step {
                            PathStep::Rule(id) => {
                                out.push(0);
                                out.extend_from_slice(&id.to_le_bytes());
                            }
                            PathStep::Field(id) => {
                                out.push(1);
                                out.extend_from_slice(&id.to_le_bytes());
                            }
                            PathStep::Token(id) => {
                                out.push(2);
                                out.extend_from_slice(&id.to_le_bytes());
                            }
                        }
                    }
                }
            }
            out.push(r.capture.to_u8());
            out.extend_from_slice(&r.priority.to_le_bytes());
            out.extend_from_slice(&r.order.to_le_bytes());
        }
        Ok(out)
    }

    /// Decodes canonical `HLQ1` bytes and verifies every ID against `program`.
    pub fn decode_canonical(bytes: &[u8], program: &GrammarProgram) -> Result<Self> {
        if bytes.len() < 10 {
            return Err(CoreError::InvalidContainer(
                "truncated highlight payload".into(),
            ));
        }
        if bytes[..4] != HLQ_MAGIC {
            return Err(CoreError::InvalidContainer(
                "invalid highlight payload magic (expected `HLQ1`)".into(),
            ));
        }
        let ver = u16::from_le_bytes([bytes[4], bytes[5]]);
        if ver != HLQ_VERSION {
            return Err(CoreError::InvalidContainer(format!(
                "unsupported highlight payload version {ver}"
            )));
        }
        let count = u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]) as usize;
        let mut cur = ByteCursor::new(&bytes[10..]);
        let mut rules = Vec::with_capacity(count.min(4096));

        for _ in 0..count {
            let tag = cur.read_u8()?;
            let matcher = match tag {
                0 => {
                    let tid = cur.read_u32()?;
                    if (tid as usize) >= program.tokens.len() {
                        return Err(CoreError::InvalidContainer(format!(
                            "highlight payload token id {tid} out of bounds"
                        )));
                    }
                    HighlightMatcher::Token(tid)
                }
                1 => {
                    let rid = cur.read_u32()?;
                    if (rid as usize) >= program.rules.len() {
                        return Err(CoreError::InvalidContainer(format!(
                            "highlight payload rule id {rid} out of bounds"
                        )));
                    }
                    HighlightMatcher::Rule(rid)
                }
                2 => {
                    let has_rule = cur.read_u8()?;
                    let rule = match has_rule {
                        0 => None,
                        1 => {
                            let rid = cur.read_u32()?;
                            if (rid as usize) >= program.rules.len() {
                                return Err(CoreError::InvalidContainer(format!(
                                    "highlight payload rule id {rid} out of bounds"
                                )));
                            }
                            Some(rid)
                        }
                        other => {
                            return Err(CoreError::InvalidContainer(format!(
                                "invalid highlight field tag {other}"
                            )));
                        }
                    };
                    let field = cur.read_u32()?;
                    if (field as usize) >= program.field_names.len() {
                        return Err(CoreError::InvalidContainer(format!(
                            "highlight payload field id {field} out of bounds"
                        )));
                    }
                    HighlightMatcher::Field { rule, field }
                }
                3 => {
                    let slen = cur.read_u32()? as usize;
                    if slen == 0 {
                        return Err(CoreError::InvalidContainer(
                            "empty path in highlight payload".into(),
                        ));
                    }
                    let mut steps = Vec::with_capacity(slen.min(64));
                    for _ in 0..slen {
                        let stag = cur.read_u8()?;
                        let sid = cur.read_u32()?;
                        let step = match stag {
                            0 => {
                                if (sid as usize) >= program.rules.len() {
                                    return Err(CoreError::InvalidContainer(format!(
                                        "highlight path rule id {sid} out of bounds"
                                    )));
                                }
                                PathStep::Rule(sid)
                            }
                            1 => {
                                if (sid as usize) >= program.field_names.len() {
                                    return Err(CoreError::InvalidContainer(format!(
                                        "highlight path field id {sid} out of bounds"
                                    )));
                                }
                                PathStep::Field(sid)
                            }
                            2 => {
                                if (sid as usize) >= program.tokens.len() {
                                    return Err(CoreError::InvalidContainer(format!(
                                        "highlight path token id {sid} out of bounds"
                                    )));
                                }
                                PathStep::Token(sid)
                            }
                            other => {
                                return Err(CoreError::InvalidContainer(format!(
                                    "invalid highlight path step tag {other}"
                                )));
                            }
                        };
                        steps.push(step);
                    }
                    HighlightMatcher::Path { steps }
                }
                other => {
                    return Err(CoreError::InvalidContainer(format!(
                        "invalid highlight matcher tag {other}"
                    )));
                }
            };
            let cap_raw = cur.read_u8()?;
            let capture = HighlightKind::from_u8(cap_raw).ok_or_else(|| {
                CoreError::InvalidContainer(format!("invalid highlight capture tag {cap_raw}"))
            })?;
            let priority = cur.read_u32()? as i32;
            let order = cur.read_u32()?;
            rules.push(HighlightRule {
                matcher,
                capture,
                priority,
                order,
            });
        }
        if !cur.is_empty() {
            return Err(CoreError::InvalidContainer(
                "unexpected trailing bytes in highlight payload".into(),
            ));
        }
        Ok(Self { rules })
    }
}

/// Compiles and statically validates a `highlights.at` Atom document against `program`.
pub fn compile_highlights(source: &str, program: &GrammarProgram) -> Result<HighlightProgram> {
    let atom = AtomParser::parse(source).map_err(|e| CoreError::Compile {
        diags: vec![compile_diag("<document>", format!("atom parse error: {e:?}"))],
    })?;
    let AtomDoc::Node(root) = atom else {
        return Err(CoreError::Compile {
            diags: vec![compile_diag(
                "<document>",
                "highlights document must be a `highlights(...)` node".into(),
            )],
        });
    };

    let mut diags = Vec::new();
    if root.name.as_str() != "highlights" {
        diags.push(compile_diag(
            "<document>",
            format!("root node must be `highlights`, found `{}`", root.name),
        ));
        return Err(CoreError::Compile { diags });
    }
    if let Some(ver) = prop_int(&root, "version") {
        if ver != 1 {
            diags.push(compile_diag(
                "highlights.version",
                format!("unsupported highlights schema version {ver} (expected 1)"),
            ));
        }
    }

    let mut rules = Vec::new();
    for (idx, (_k, kid)) in root.kids_iter().enumerate() {
        let Kid::Node(node) = kid else {
            continue;
        };
        let node = node.as_ref();
        let entry_name = node.name.as_str();
        let node_path = format!("highlights.{entry_name}[{idx}]");

        let capture = match prop_str(node, "capture") {
            Some(c) => match HighlightKind::parse(&c) {
                Ok(kind) => Some(kind),
                Err(msg) => {
                    diags.push(compile_diag(&node_path, msg));
                    None
                }
            },
            None => {
                diags.push(compile_diag(
                    &node_path,
                    "missing required `capture` attribute".into(),
                ));
                None
            }
        };
        let priority = prop_int(node, "priority").unwrap_or(0) as i32;

        let matcher = match entry_name {
            "token" => match prop_str(node, "of") {
                Some(tname) => match token_id(program, &tname) {
                    Some(tid) => Some(HighlightMatcher::Token(tid)),
                    None => {
                        diags.push(compile_diag(
                            &node_path,
                            format!("unknown token `{tname}` in grammar `{}`", program.name),
                        ));
                        None
                    }
                },
                None => {
                    diags.push(compile_diag(
                        &node_path,
                        "`token(...)` requires `of: \"<token>\"`".into(),
                    ));
                    None
                }
            },
            "rule" => match prop_str(node, "of") {
                Some(rname) => match rule_id(program, &rname) {
                    Some(rid) => Some(HighlightMatcher::Rule(rid)),
                    None => {
                        diags.push(compile_diag(
                            &node_path,
                            format!("unknown rule `{rname}` in grammar `{}`", program.name),
                        ));
                        None
                    }
                },
                None => {
                    diags.push(compile_diag(
                        &node_path,
                        "`rule(...)` requires `of: \"<rule>\"`".into(),
                    ));
                    None
                }
            },
            "field" => {
                let rule_opt = match prop_str(node, "rule") {
                    Some(rname) => match rule_id(program, &rname) {
                        Some(rid) => Some(Some(rid)),
                        None => {
                            diags.push(compile_diag(
                                &node_path,
                                format!("unknown rule `{rname}` in `field(...)`"),
                            ));
                            None
                        }
                    },
                    None => Some(None),
                };
                let field_opt = match prop_str(node, "of") {
                    Some(fname) => {
                        let clean = fname.strip_prefix('@').unwrap_or(&fname);
                        match program.field_id(clean) {
                            Some(fid) => Some(fid),
                            None => {
                                diags.push(compile_diag(
                                    &node_path,
                                    format!("unknown field `{fname}` in grammar `{}`", program.name),
                                ));
                                None
                            }
                        }
                    }
                    None => {
                        diags.push(compile_diag(
                            &node_path,
                            "`field(...)` requires `of: \"<field>\"`".into(),
                        ));
                        None
                    }
                };
                match (rule_opt, field_opt) {
                    (Some(rule), Some(field)) => Some(HighlightMatcher::Field { rule, field }),
                    _ => None,
                }
            }
            "path" => match prop_str(node, "match").or_else(|| prop_str(node, "of")) {
                Some(raw_path) => compile_path_expr(&raw_path, program, &node_path, &mut diags),
                None => {
                    diags.push(compile_diag(
                        &node_path,
                        "`path(...)` requires `match: \"a > b\"`".into(),
                    ));
                    None
                }
            },
            other => {
                diags.push(compile_diag(
                    &node_path,
                    format!("unknown highlights entry `{other}` (expected `token`, `rule`, `field`, or `path`)"),
                ));
                None
            }
        };

        if let (Some(matcher), Some(capture)) = (matcher, capture) {
            rules.push(HighlightRule {
                matcher,
                capture,
                priority,
                order: idx as u32,
            });
        }
    }

    if !diags.is_empty() {
        return Err(CoreError::Compile { diags });
    }
    Ok(HighlightProgram { rules })
}

fn compile_path_expr(
    raw: &str,
    program: &GrammarProgram,
    node_path: &str,
    diags: &mut Vec<Diagnostic>,
) -> Option<HighlightMatcher> {
    let parts: Vec<&str> = raw.split('>').map(str::trim).collect();
    if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
        diags.push(compile_diag(
            node_path,
            format!("invalid highlight path `{raw}`"),
        ));
        return None;
    }
    let mut steps = Vec::with_capacity(parts.len());
    for (i, seg) in parts.iter().enumerate() {
        let is_last = i + 1 == parts.len();
        if let Some(fname) = seg.strip_prefix('@') {
            match program.field_id(fname) {
                Some(fid) => steps.push(PathStep::Field(fid)),
                None => {
                    diags.push(compile_diag(
                        node_path,
                        format!("unknown field `@{fname}` in path `{raw}`"),
                    ));
                    return None;
                }
            }
            continue;
        }
        if let Some(rid) = rule_id(program, seg) {
            steps.push(PathStep::Rule(rid));
        } else if let Some(fid) = program.field_id(seg) {
            steps.push(PathStep::Field(fid));
        } else if is_last {
            if let Some(tid) = token_id(program, seg) {
                steps.push(PathStep::Token(tid));
            } else {
                diags.push(compile_diag(
                    node_path,
                    format!("unknown rule, field, or token `{seg}` in path `{raw}`"),
                ));
                return None;
            }
        } else if token_id(program, seg).is_some() {
            diags.push(compile_diag(
                node_path,
                format!("token `{seg}` can only appear as the final target segment of path `{raw}`"),
            ));
            return None;
        } else {
            diags.push(compile_diag(
                node_path,
                format!("unknown rule or field `{seg}` in path `{raw}`"),
            ));
            return None;
        }
    }
    Some(HighlightMatcher::Path { steps })
}

/// Computes ascending, non-overlapping highlight spans (optionally scoped to `lines`).
pub fn highlight_session(
    session: &ParserSession,
    hl: &HighlightProgram,
    lines: Option<LineRange>,
) -> Result<Vec<HighlightSpan>> {
    highlight_tree_with_program(
        session.program(),
        &session.output().tree,
        session.snapshot(),
        hl,
        lines,
    )
}

pub(crate) fn highlight_tree_with_program(
    program: &GrammarProgram,
    tree: &ace_syntax_runtime::cst::CstTree,
    snap: &ace_syntax_runtime::snapshot::Snapshot,
    hl: &HighlightProgram,
    lines: Option<LineRange>,
) -> Result<Vec<HighlightSpan>> {
    let index = LineIndex::build(snap);
    let total_lines = index.line_count();

    let viewport = match lines {
        Some(r) => {
            if r.start_line > total_lines {
                return Ok(Vec::new());
            }
            let vp_start = index.offset_of_utf8(r.start_line, 1);
            let vp_end = if r.end_line >= total_lines {
                snap.len()
            } else {
                index.offset_of_utf8(r.end_line + 1, 1)
            };
            Some((vp_start, vp_end, r))
        }
        None => None,
    };

    enum Frame {
        Enter { id: u32, field: u32 },
        Exit { pushed: bool },
    }

    let mut stack = vec![Frame::Enter {
        id: tree.root,
        field: NO_FIELD,
    }];
    let mut ancestors: Vec<AncestorRef> = Vec::new();
    let mut spans = Vec::new();

    while let Some(frame) = stack.pop() {
        match frame {
            Frame::Exit { pushed } => {
                if pushed {
                    ancestors.pop();
                }
            }
            Frame::Enter { id, field } => {
                let (s, e) = tree.abs_range(id);
                if id != tree.root && e > s {
                    if let Some((vp_start, vp_end, _)) = viewport {
                        if e <= vp_start || s >= vp_end {
                            continue;
                        }
                    }
                }
                let nd = tree.node(id);
                let edge_field = (field != NO_FIELD).then_some(field);
                let is_leaf = tree.child_count(id) == 0;

                if is_leaf {
                    if e > s {
                        if let Some(capture) = resolve_leaf_capture_raw(
                            program,
                            hl,
                            nd.kind,
                            nd.flags,
                            edge_field,
                            &ancestors,
                        ) {
                            let (line, col) = index.line_col_utf8(snap, s);
                            let end_anchor = e.saturating_sub(1).max(s);
                            let (end_line, _) = index.line_col_utf8(snap, end_anchor);
                            let (_, end_col) = index.line_col_utf8(snap, e);
                            let in_view = match lines {
                                Some(r) => end_line >= r.start_line && line <= r.end_line,
                                None => true,
                            };
                            if in_view {
                                spans.push(HighlightSpan {
                                    start: s,
                                    end: e,
                                    line,
                                    col,
                                    end_line,
                                    end_col,
                                    capture,
                                });
                            }
                        }
                    }
                } else {
                    let rule_opt = rule_id_from_kind(nd.kind);
                    let pushed = rule_opt.is_some() || edge_field.is_some();
                    if pushed {
                        ancestors.push(AncestorRef {
                            rule: rule_opt,
                            field: edge_field,
                        });
                    }
                    stack.push(Frame::Exit { pushed });
                    let children = tree.children(id);
                    let fields = tree.child_fields(id);
                    for (&c, &f) in children.iter().zip(fields.iter()).rev() {
                        stack.push(Frame::Enter { id: c, field: f });
                    }
                }
            }
        }
    }

    spans.sort_by_key(|sp| (sp.start, sp.end));
    Ok(spans)
}

#[derive(Clone, Copy)]
struct AncestorRef {
    rule: Option<u32>,
    field: Option<u32>,
}

fn resolve_leaf_capture_raw(
    program: &GrammarProgram,
    hl: &HighlightProgram,
    kind: u32,
    flags: u8,
    edge_field: Option<u32>,
    ancestors: &[AncestorRef],
) -> Option<HighlightKind> {
    let tok_opt = token_id_from_kind(program, kind);
    let mut best: Option<((i32, i32, u32), HighlightKind)> = None;

    if (flags & FLAG_ERROR != 0 || kind == KIND_ERROR) && (flags & FLAG_TRIVIA == 0) {
        best = Some(((-1, 0, 0), HighlightKind::Error));
    }

    for r in &hl.rules {
        let specificity = match &r.matcher {
            HighlightMatcher::Token(tid) => {
                if tok_opt == Some(*tid) {
                    Some(10i32)
                } else {
                    None
                }
            }
            HighlightMatcher::Rule(rid) => ancestors
                .iter()
                .rposition(|a| a.rule == Some(*rid))
                .map(|depth| 20 + depth as i32),
            HighlightMatcher::Field { rule, field } => {
                if edge_field == Some(*field) {
                    match rule {
                        None => Some(30 + ancestors.len() as i32),
                        Some(want_rule) => {
                            if ancestors.last().and_then(|a| a.rule) == Some(*want_rule) {
                                Some(45 + ancestors.len() as i32)
                            } else {
                                None
                            }
                        }
                    }
                } else {
                    let mut hit = None;
                    for idx in (0..ancestors.len()).rev() {
                        if ancestors[idx].field == Some(*field) {
                            let ok = match rule {
                                None => true,
                                Some(want_rule) => idx > 0 && ancestors[idx - 1].rule == Some(*want_rule),
                            };
                            if ok {
                                hit = Some(if rule.is_some() { 45 } else { 30 } + idx as i32);
                                break;
                            }
                        }
                    }
                    hit
                }
            }
            HighlightMatcher::Path { steps } => {
                if path_matches(steps, tok_opt, edge_field, ancestors) {
                    Some(60 + (steps.len() as i32) * 5 + ancestors.len() as i32)
                } else {
                    None
                }
            }
        };

        if let Some(spec) = specificity {
            let key = (r.priority, spec, r.order);
            if best.is_none_or(|(best_key, _)| key > best_key) {
                best = Some((key, r.capture));
            }
        }
    }

    best.map(|(_, cap)| cap)
}

fn path_matches(
    steps: &[PathStep],
    tok_opt: Option<u32>,
    leaf_field: Option<u32>,
    ancestors: &[AncestorRef],
) -> bool {
    if steps.is_empty() {
        return false;
    }
    let last = *steps.last().unwrap();
    let prefix = &steps[..steps.len() - 1];

    // Check matching starting from the leaf upward OR from an enclosing ancestor node downward.
    match last {
        PathStep::Token(tid) => {
            if tok_opt != Some(tid) {
                return false;
            }
            match_ancestors_prefix(prefix, ancestors)
        }
        PathStep::Field(fid) => {
            if leaf_field == Some(fid) && match_ancestors_prefix(prefix, ancestors) {
                return true;
            }
            for idx in (0..ancestors.len()).rev() {
                if ancestors[idx].field == Some(fid)
                    && match_ancestors_prefix(prefix, &ancestors[..idx])
                {
                    return true;
                }
            }
            false
        }
        PathStep::Rule(rid) => {
            for idx in (0..ancestors.len()).rev() {
                if ancestors[idx].rule == Some(rid)
                    && match_ancestors_prefix(prefix, &ancestors[..idx])
                {
                    return true;
                }
            }
            false
        }
    }
}

fn match_ancestors_prefix(prefix: &[PathStep], ancestors: &[AncestorRef]) -> bool {
    if prefix.is_empty() {
        return true;
    }
    let mut ai = ancestors.len();
    for step in prefix.iter().rev() {
        let mut found = false;
        while ai > 0 {
            ai -= 1;
            let a = ancestors[ai];
            let hit = match *step {
                PathStep::Rule(rid) => a.rule == Some(rid),
                PathStep::Field(fid) => a.field == Some(fid),
                PathStep::Token(_) => false,
            };
            if hit {
                found = true;
                break;
            }
        }
        if !found {
            return false;
        }
    }
    true
}

/// Renders source text (or requested line viewport) with ANSI color escapes from `spans`.
pub fn render_ansi_highlights(
    source: &str,
    spans: &[HighlightSpan],
    lines: Option<LineRange>,
) -> String {
    let bytes = source.as_bytes();
    let (view_start, view_end) = match lines {
        Some(r) => line_range_byte_bounds(bytes, r),
        None => (0, bytes.len()),
    };

    let mut out = String::with_capacity(view_end.saturating_sub(view_start) + spans.len() * 12);
    let mut cursor = view_start;
    for sp in spans {
        let s = (sp.start as usize).max(view_start);
        let e = (sp.end as usize).min(view_end);
        if e <= s || s < cursor {
            continue;
        }
        if s > cursor {
            out.push_str(&String::from_utf8_lossy(&bytes[cursor..s]));
        }
        out.push_str(sp.capture.ansi_prefix());
        out.push_str(&String::from_utf8_lossy(&bytes[s..e]));
        out.push_str("\x1b[0m");
        cursor = e;
    }
    if cursor < view_end {
        out.push_str(&String::from_utf8_lossy(&bytes[cursor..view_end]));
    }
    out
}

pub(crate) fn line_range_byte_bounds(bytes: &[u8], range: LineRange) -> (usize, usize) {
    let mut line = 1u64;
    let mut start = if range.start_line == 1 { 0 } else { bytes.len() };
    let mut end = bytes.len();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            if line == range.end_line {
                end = idx + 1;
                break;
            }
            line += 1;
            if line == range.start_line && start == bytes.len() {
                start = idx + 1;
            }
        }
    }
    (start, end.max(start))
}

pub(crate) fn token_id_from_kind(program: &GrammarProgram, kind: u32) -> Option<u32> {
    if (TOKEN_KIND_BASE..RULE_KIND_BASE).contains(&kind) {
        let tid = kind - TOKEN_KIND_BASE;
        if (tid as usize) < program.tokens.len() {
            return Some(tid);
        }
    }
    None
}

pub(crate) fn rule_id_from_kind(kind: u32) -> Option<u32> {
    if kind >= RULE_KIND_BASE
        && !matches!(kind, KIND_ERROR | KIND_MISSING | KIND_CALL | KIND_POSTFIX)
    {
        Some(kind - RULE_KIND_BASE)
    } else {
        None
    }
}

pub(crate) fn token_id(program: &GrammarProgram, name: &str) -> Option<u32> {
    program
        .tokens
        .iter()
        .position(|t| t.name == name)
        .map(|i| i as u32)
}

pub(crate) fn rule_id(program: &GrammarProgram, name: &str) -> Option<u32> {
    program
        .rules
        .iter()
        .position(|r| r.name == name)
        .map(|i| i as u32)
}

fn prop_str(node: &AtomNode, key: &str) -> Option<String> {
    match node.get_prop_of(key) {
        Value::Str(s) => Some(s.to_string()),
        _ => None,
    }
}

fn prop_int(node: &AtomNode, key: &str) -> Option<i64> {
    match node.get_prop_of(key) {
        Value::Int(i) => Some(i as i64),
        Value::Double(d) => Some(d as i64),
        _ => None,
    }
}

fn compile_diag(path: &str, message: String) -> Diagnostic {
    Diagnostic {
        severity: "compile-error",
        message,
        path: Some(path.to_string()),
        start: None,
        end: None,
        line: None,
        col: None,
    }
}

struct ByteCursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> ByteCursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }
    fn is_empty(&self) -> bool {
        self.pos >= self.buf.len()
    }
    fn read_u8(&mut self) -> Result<u8> {
        if self.pos >= self.buf.len() {
            return Err(CoreError::InvalidContainer(
                "truncated query byte stream".into(),
            ));
        }
        let b = self.buf[self.pos];
        self.pos += 1;
        Ok(b)
    }
    fn read_u32(&mut self) -> Result<u32> {
        if self.pos + 4 > self.buf.len() {
            return Err(CoreError::InvalidContainer(
                "truncated query u32 value".into(),
            ));
        }
        let v = u32::from_le_bytes([
            self.buf[self.pos],
            self.buf[self.pos + 1],
            self.buf[self.pos + 2],
            self.buf[self.pos + 3],
        ]);
        self.pos += 4;
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile_grammar;
    use crate::scaffold::starter_grammar_source;
    use crate::session::TextEditSpec;

    #[test]
    fn highlights_compile_roundtrip_and_negative_validation() {
        let prog = compile_grammar(&starter_grammar_source("demo"), None).expect("compile");
        let hl_src = r#"
highlights(version: 1) {
    token(of: "fn", capture: "keyword")
    token(of: "let", capture: "keyword")
    token(of: "number", capture: "number")
    token(of: "line-comment", capture: "comment")
    field(of: "name", rule: "fn-decl", capture: "function")
    path(match: "let-decl > @name", capture: "variable")
}
"#;
        let compiled = compile_highlights(hl_src, &prog).expect("compile highlights");
        let bytes = compiled.encode_canonical().expect("encode highlights");
        let decoded = HighlightProgram::decode_canonical(&bytes, &prog).expect("decode highlights");
        assert_eq!(compiled, decoded);

        let bad_cases = [
            r#"highlights { token(of: "nope", capture: "keyword") }"#,
            r#"highlights { rule(of: "nope", capture: "keyword") }"#,
            r#"highlights { field(of: "nope", capture: "variable") }"#,
            r#"highlights { token(of: "fn", capture: "invalid_capture") }"#,
        ];
        for bad in bad_cases {
            let err = compile_highlights(bad, &prog).expect_err("must reject invalid highlight");
            let diags = err.diagnostics();
            assert!(!diags.is_empty());
            assert!(diags[0].path.as_deref().is_some_and(|p| !p.is_empty()));
        }
    }

    #[test]
    fn highlights_viewport_and_incremental_match_full_doc() {
        let prog = compile_grammar(&starter_grammar_source("demo"), None).expect("compile");
        let hl = compile_highlights(
            r#"
highlights(version: 1) {
    token(of: "fn", capture: "keyword")
    token(of: "let", capture: "keyword")
    token(of: "ident", capture: "variable")
    token(of: "number", capture: "number")
    token(of: "line-comment", capture: "comment")
    field(of: "name", rule: "fn-decl", capture: "function")
}
"#,
            &prog,
        )
        .expect("compile");

        let mut src = String::new();
        for i in 0..80 {
            src.push_str(&format!("// fn {i}\nfn fn_{i}(x) {{ let a = x + {i}; }}\n"));
        }
        let mut session = ParserSession::new(prog.clone(), &src).expect("parse");

        let full = highlight_session(&session, &hl, None).expect("full");
        let range = LineRange::parse("25..60").expect("range");
        let sliced = highlight_session(&session, &hl, Some(range)).expect("sliced");
        let filtered_full: Vec<HighlightSpan> = full
            .iter()
            .filter(|s| s.end_line >= 25 && s.line <= 60)
            .cloned()
            .collect();
        assert!(!sliced.is_empty());
        assert_eq!(sliced, filtered_full);

        // Incremental edit == fresh highlights.
        let edit_pos = src.find("fn_40").expect("needle") as u64;
        session
            .apply_edits_verified(&[TextEditSpec {
                start: edit_pos,
                end: edit_pos + 5,
                insert: "fn_99".to_string(),
            }])
            .expect("edit");
        let edited_text = session.source_text().expect("source text");
        let inc_hl = highlight_session(&session, &hl, None).expect("inc hl");
        let fresh_session = ParserSession::new(prog, &edited_text).expect("fresh");
        let fresh_hl = highlight_session(&fresh_session, &hl, None).expect("fresh hl");
        assert_eq!(inc_hl, fresh_hl);
    }
}
