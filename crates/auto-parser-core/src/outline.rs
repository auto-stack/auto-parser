use std::collections::HashSet;

use ace_syntax_runtime::cst::{CstTree, FLAG_ERROR, FLAG_MISSING, FLAG_TRIVIA};
use ace_syntax_runtime::position::LineIndex;
use ace_syntax_runtime::program::{GrammarProgram, RULE_KIND_BASE};
use ace_syntax_runtime::snapshot::Snapshot;
use auto_atom::{Atom as AtomDoc, AtomParser};
use auto_val::{Kid, Node as AtomNode, Value};
use serde::Serialize;

use crate::error::{CoreError, Diagnostic, Result};
use crate::session::{OutlineEntry, ParserSession};

const OUT_MAGIC: [u8; 4] = *b"OUT1";
const OUT_VERSION: u16 = 1;

/// Standard symbol/section classification kinds for hierarchical CST outlines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OutlineKind {
    Module,
    Class,
    Struct,
    Interface,
    Enum,
    Function,
    Method,
    Field,
    Property,
    Variable,
    Section,
    Table,
    Tag,
    Key,
}

impl OutlineKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Module => "module",
            Self::Class => "class",
            Self::Struct => "struct",
            Self::Interface => "interface",
            Self::Enum => "enum",
            Self::Function => "function",
            Self::Method => "method",
            Self::Field => "field",
            Self::Property => "property",
            Self::Variable => "variable",
            Self::Section => "section",
            Self::Table => "table",
            Self::Tag => "tag",
            Self::Key => "key",
        }
    }

    pub fn parse(raw: &str) -> std::result::Result<Self, String> {
        match raw {
            "module" => Ok(Self::Module),
            "class" => Ok(Self::Class),
            "struct" => Ok(Self::Struct),
            "interface" => Ok(Self::Interface),
            "enum" => Ok(Self::Enum),
            "function" | "fn" => Ok(Self::Function),
            "method" => Ok(Self::Method),
            "field" => Ok(Self::Field),
            "property" => Ok(Self::Property),
            "variable" | "var" => Ok(Self::Variable),
            "section" => Ok(Self::Section),
            "table" => Ok(Self::Table),
            "tag" => Ok(Self::Tag),
            "key" => Ok(Self::Key),
            other => Err(format!("unknown outline kind `{other}`")),
        }
    }

    pub fn to_u8(self) -> u8 {
        match self {
            Self::Module => 0,
            Self::Class => 1,
            Self::Struct => 2,
            Self::Interface => 3,
            Self::Enum => 4,
            Self::Function => 5,
            Self::Method => 6,
            Self::Field => 7,
            Self::Property => 8,
            Self::Variable => 9,
            Self::Section => 10,
            Self::Table => 11,
            Self::Tag => 12,
            Self::Key => 13,
        }
    }

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Module),
            1 => Some(Self::Class),
            2 => Some(Self::Struct),
            3 => Some(Self::Interface),
            4 => Some(Self::Enum),
            5 => Some(Self::Function),
            6 => Some(Self::Method),
            7 => Some(Self::Field),
            8 => Some(Self::Property),
            9 => Some(Self::Variable),
            10 => Some(Self::Section),
            11 => Some(Self::Table),
            12 => Some(Self::Tag),
            13 => Some(Self::Key),
            _ => None,
        }
    }
}

/// How an outline entry builds hierarchy with subsequent nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutlineRuleMode {
    /// Nests entries strictly by CST ancestor containment.
    Symbol,
    /// Folds following sibling entries under this section until a shallower-or-equal section appears.
    Section,
}

/// Where the display label text for an outline rule is extracted from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameSelector {
    Field(u32),
    SelfText,
}

/// How heading/section nesting depth (`1..=6`) is determined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelSpec {
    Auto,
    Fixed(u8),
    PrefixChar(u8),
    CountDots,
}

/// Single compiled hierarchical outline rule bound to a `GrammarProgram`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutlineRule {
    pub mode: OutlineRuleMode,
    pub rule_id: u32,
    pub kind: OutlineKind,
    pub name: NameSelector,
    pub detail_field: Option<u32>,
    pub level: LevelSpec,
}

/// Compiled, binary-encodable hierarchical outline query program (`OUT1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineProgram {
    pub rules: Vec<OutlineRule>,
}

/// Hierarchical outline node returned by `outline_tree_session`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OutlineNode {
    pub name: String,
    pub kind: OutlineKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub level: u8,
    pub start: u64,
    pub end: u64,
    pub line: u64,
    pub col: u64,
    pub end_line: u64,
    pub end_col: u64,
    pub syntax_ok: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<OutlineNode>,
}

impl OutlineProgram {
    /// Serializes into canonical deterministic `OUT1` v1 bytes.
    pub fn encode_canonical(&self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(10 + self.rules.len() * 16);
        out.extend_from_slice(&OUT_MAGIC);
        out.extend_from_slice(&OUT_VERSION.to_le_bytes());
        let count = u32::try_from(self.rules.len())
            .map_err(|_| CoreError::InvalidContainer("outline rule count overflow".into()))?;
        out.extend_from_slice(&count.to_le_bytes());

        for r in &self.rules {
            out.push(match r.mode {
                OutlineRuleMode::Symbol => 0,
                OutlineRuleMode::Section => 1,
            });
            out.extend_from_slice(&r.rule_id.to_le_bytes());
            out.push(r.kind.to_u8());
            match r.name {
                NameSelector::SelfText => out.push(0),
                NameSelector::Field(fid) => {
                    out.push(1);
                    out.extend_from_slice(&fid.to_le_bytes());
                }
            }
            match r.detail_field {
                None => out.push(0),
                Some(fid) => {
                    out.push(1);
                    out.extend_from_slice(&fid.to_le_bytes());
                }
            }
            match r.level {
                LevelSpec::Auto => out.push(0),
                LevelSpec::Fixed(n) => {
                    out.push(1);
                    out.push(n);
                }
                LevelSpec::PrefixChar(ch) => {
                    out.push(2);
                    out.push(ch);
                }
                LevelSpec::CountDots => out.push(3),
            }
        }
        Ok(out)
    }

    /// Decodes canonical `OUT1` bytes and validates every rule/field ID against `program`.
    pub fn decode_canonical(bytes: &[u8], program: &GrammarProgram) -> Result<Self> {
        if bytes.len() < 10 {
            return Err(CoreError::InvalidContainer("truncated outline payload".into()));
        }
        if bytes[..4] != OUT_MAGIC {
            return Err(CoreError::InvalidContainer(
                "invalid outline payload magic (expected `OUT1`)".into(),
            ));
        }
        let ver = u16::from_le_bytes([bytes[4], bytes[5]]);
        if ver != OUT_VERSION {
            return Err(CoreError::InvalidContainer(format!(
                "unsupported outline payload version {ver} (expected {OUT_VERSION})"
            )));
        }
        let count = u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]) as usize;
        let mut cursor = 10usize;
        let read_u8 = |c: &mut usize| -> Result<u8> {
            let b = *bytes.get(*c).ok_or_else(|| {
                CoreError::InvalidContainer("unexpected EOF in outline payload".into())
            })?;
            *c += 1;
            Ok(b)
        };
        let read_u32 = |c: &mut usize| -> Result<u32> {
            let slice = bytes.get(*c..*c + 4).ok_or_else(|| {
                CoreError::InvalidContainer("unexpected EOF in outline payload".into())
            })?;
            *c += 4;
            Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
        };

        let mut rules = Vec::with_capacity(count.min(256));
        for idx in 0..count {
            let mode = match read_u8(&mut cursor)? {
                0 => OutlineRuleMode::Symbol,
                1 => OutlineRuleMode::Section,
                other => {
                    return Err(CoreError::InvalidContainer(format!(
                        "invalid outline rule mode `{other}` at rule #{idx}"
                    )));
                }
            };
            let rule_id = read_u32(&mut cursor)?;
            if rule_id as usize >= program.rules.len() {
                return Err(CoreError::InvalidContainer(format!(
                    "outline rule #{idx}: out-of-range rule id {rule_id}"
                )));
            }
            let kind_raw = read_u8(&mut cursor)?;
            let kind = OutlineKind::from_u8(kind_raw).ok_or_else(|| {
                CoreError::InvalidContainer(format!(
                    "outline rule #{idx}: invalid kind tag {kind_raw}"
                ))
            })?;
            let name = match read_u8(&mut cursor)? {
                0 => NameSelector::SelfText,
                1 => {
                    let fid = read_u32(&mut cursor)?;
                    if fid as usize >= program.field_names.len() {
                        return Err(CoreError::InvalidContainer(format!(
                            "outline rule #{idx}: out-of-range name field id {fid}"
                        )));
                    }
                    NameSelector::Field(fid)
                }
                other => {
                    return Err(CoreError::InvalidContainer(format!(
                        "outline rule #{idx}: invalid name selector tag {other}"
                    )));
                }
            };
            let detail_field = match read_u8(&mut cursor)? {
                0 => None,
                1 => {
                    let fid = read_u32(&mut cursor)?;
                    if fid as usize >= program.field_names.len() {
                        return Err(CoreError::InvalidContainer(format!(
                            "outline rule #{idx}: out-of-range detail field id {fid}"
                        )));
                    }
                    Some(fid)
                }
                other => {
                    return Err(CoreError::InvalidContainer(format!(
                        "outline rule #{idx}: invalid detail tag {other}"
                    )));
                }
            };
            let level = match read_u8(&mut cursor)? {
                0 => LevelSpec::Auto,
                1 => {
                    let n = read_u8(&mut cursor)?;
                    if !(1..=6).contains(&n) {
                        return Err(CoreError::InvalidContainer(format!(
                            "outline rule #{idx}: invalid fixed level {n}"
                        )));
                    }
                    LevelSpec::Fixed(n)
                }
                2 => LevelSpec::PrefixChar(read_u8(&mut cursor)?),
                3 => LevelSpec::CountDots,
                other => {
                    return Err(CoreError::InvalidContainer(format!(
                        "outline rule #{idx}: invalid level spec tag {other}"
                    )));
                }
            };
            rules.push(OutlineRule {
                mode,
                rule_id,
                kind,
                name,
                detail_field,
                level,
            });
        }

        if cursor != bytes.len() {
            return Err(CoreError::InvalidContainer(format!(
                "trailing {} bytes in outline payload",
                bytes.len() - cursor
            )));
        }

        Ok(Self { rules })
    }
}

/// Compiles an Atom `outline.at` document against `program`, validating all symbols/sections/fields.
pub fn compile_outline(source: &str, program: &GrammarProgram) -> Result<OutlineProgram> {
    let doc = AtomParser::parse(source).map_err(|e| CoreError::Compile {
        diags: vec![Diagnostic {
            severity: "compile-error",
            message: format!("atom parse error: {e:?}"),
            path: Some("outline".into()),
            start: None,
            end: None,
            line: None,
            col: None,
        }],
    })?;

    let root = first_root_node(&doc).ok_or_else(|| CoreError::Compile {
        diags: vec![Diagnostic {
            severity: "compile-error",
            message: "expected root `outline(...) { ... }` node".into(),
            path: Some("outline".into()),
            start: None,
            end: None,
            line: None,
            col: None,
        }],
    })?;

    let mut diags = Vec::new();
    if root.name.as_str() != "outline" {
        diags.push(diag(
            "outline",
            format!("expected root node `outline`, got `{}`", root.name),
        ));
    }

    if let Some(ver) = prop_int(root, "version") {
        if ver != 1 {
            diags.push(diag(
                "outline.version",
                format!("unsupported outline schema version `{ver}` (expected 1)"),
            ));
        }
    }

    let mut rules = Vec::new();
    let mut seen_rules = HashSet::new();

    for (idx, (_k, kid)) in root.kids_iter().enumerate() {
        let Kid::Node(child) = kid else {
            continue;
        };
        let child = child.as_ref();
        let entry_name = child.name.as_str();
        let path = format!("outline.{entry_name}[{idx}]");

        let mode = match entry_name {
            "symbol" => OutlineRuleMode::Symbol,
            "section" => OutlineRuleMode::Section,
            other => {
                diags.push(diag(
                    &path,
                    format!("unknown outline entry `{other}` (expected `symbol` or `section`)"),
                ));
                continue;
            }
        };

        let Some(rule_name) = prop_str(child, "rule").or_else(|| prop_str(child, "of")) else {
            diags.push(diag(&path, "missing required `rule` attribute".into()));
            continue;
        };
        let Some(rule_id) = program
            .rules
            .iter()
            .position(|r| r.name == rule_name)
            .map(|i| i as u32)
        else {
            diags.push(diag(
                &path,
                format!("unknown rule `{rule_name}` in grammar `{}`", program.name),
            ));
            continue;
        };
        if !seen_rules.insert(rule_id) {
            diags.push(diag(
                &path,
                format!("duplicate outline rule for `{rule_name}`"),
            ));
            continue;
        }

        let default_kind = match mode {
            OutlineRuleMode::Symbol => OutlineKind::Function,
            OutlineRuleMode::Section => OutlineKind::Section,
        };
        let kind = match prop_str(child, "kind") {
            Some(raw) => match OutlineKind::parse(&raw) {
                Ok(k) => k,
                Err(msg) => {
                    diags.push(diag(&path, msg));
                    default_kind
                }
            },
            None => default_kind,
        };

        let name = if let Some(raw_name) = prop_str(child, "name") {
            if raw_name == "self" {
                NameSelector::SelfText
            } else {
                let field_name = raw_name.strip_prefix('@').unwrap_or(&raw_name);
                match program.field_id(field_name) {
                    Some(fid) => NameSelector::Field(fid),
                    None => {
                        diags.push(diag(
                            &path,
                            format!(
                                "unknown field `{field_name}` in grammar `{}`",
                                program.name
                            ),
                        ));
                        NameSelector::SelfText
                    }
                }
            }
        } else if let Some(fid) = program.field_id("name") {
            NameSelector::Field(fid)
        } else {
            diags.push(diag(
                &path,
                "missing `name` selector (`@<field>` or `self`)".into(),
            ));
            NameSelector::SelfText
        };

        let detail_field = if let Some(raw_detail) = prop_str(child, "detail") {
            let field_name = raw_detail.strip_prefix('@').unwrap_or(&raw_detail);
            match program.field_id(field_name) {
                Some(fid) => Some(fid),
                None => {
                    diags.push(diag(
                        &path,
                        format!(
                            "unknown detail field `{field_name}` in grammar `{}`",
                            program.name
                        ),
                    ));
                    None
                }
            }
        } else {
            None
        };

        let fixed_level = prop_int(child, "level");
        let prefix_spec = prop_str(child, "level-prefix");
        let dots_spec = prop_bool(child, "level-dots").unwrap_or(false);
        let spec_count = usize::from(fixed_level.is_some())
            + usize::from(prefix_spec.is_some())
            + usize::from(dots_spec);
        let level = if spec_count > 1 {
            diags.push(diag(
                &path,
                "only one of `level`, `level-prefix`, or `level-dots` may be set".into(),
            ));
            LevelSpec::Auto
        } else if let Some(n) = fixed_level {
            if !(1..=6).contains(&n) {
                diags.push(diag(
                    &path,
                    format!("`level` must be within 1..=6 (got {n})"),
                ));
                LevelSpec::Auto
            } else {
                LevelSpec::Fixed(n as u8)
            }
        } else if let Some(prefix) = prefix_spec {
            match prefix.as_bytes() {
                [ch] if ch.is_ascii() => LevelSpec::PrefixChar(*ch),
                _ => {
                    diags.push(diag(
                        &path,
                        "`level-prefix` must be a single ASCII character".into(),
                    ));
                    LevelSpec::Auto
                }
            }
        } else if dots_spec {
            LevelSpec::CountDots
        } else {
            LevelSpec::Auto
        };

        rules.push(OutlineRule {
            mode,
            rule_id,
            kind,
            name,
            detail_field,
            level,
        });
    }

    if rules.is_empty() && diags.is_empty() {
        diags.push(diag(
            "outline",
            "expected at least one `symbol(...)` or `section(...)` rule".into(),
        ));
    }

    if !diags.is_empty() {
        return Err(CoreError::Compile { diags });
    }

    Ok(OutlineProgram { rules })
}

/// Extracts hierarchical outline tree nodes from an active `ParserSession`.
///
/// When `outline` is `Some`, uses CST ancestor containment and `section` level folding.
/// When `outline` is `None`, converts flat `session.outline()` entries to level-1 nodes.
pub fn outline_tree_session(
    session: &ParserSession,
    outline: Option<&OutlineProgram>,
) -> Result<Vec<OutlineNode>> {
    if let Some(out_prog) = outline {
        return extract_outline_tree(
            session.program(),
            &session.output().tree,
            session.snapshot(),
            out_prog,
        );
    }

    let flat = session.outline()?;
    Ok(flat
        .into_iter()
        .map(|entry| OutlineNode {
            name: entry.name,
            kind: OutlineKind::Function,
            detail: entry.params_text.filter(|s| !s.is_empty()),
            level: 1,
            start: entry.start,
            end: entry.end,
            line: entry.line,
            col: entry.col,
            end_line: entry.end_line,
            end_col: entry.end_col,
            syntax_ok: entry.syntax_ok,
            children: Vec::new(),
        })
        .collect())
}

/// Extracts hierarchical outline nodes from a parsed `CstTree` using `OutlineProgram`.
pub fn extract_outline_tree(
    program: &GrammarProgram,
    tree: &CstTree,
    snap: &Snapshot,
    outline: &OutlineProgram,
) -> Result<Vec<OutlineNode>> {
    struct ScopeFrame {
        container: Option<OutlineNode>,
        base_level: u8,
        sections: Vec<OutlineNode>,
        finished: Vec<OutlineNode>,
    }

    impl ScopeFrame {
        fn flush_sections(&mut self, min_level: u8) {
            while let Some(top) = self.sections.last() {
                if top.level >= min_level {
                    let popped = self.sections.pop().unwrap();
                    if let Some(prev) = self.sections.last_mut() {
                        prev.children.push(popped);
                    } else {
                        self.finished.push(popped);
                    }
                } else {
                    break;
                }
            }
        }

        fn push_symbol_or_section(&mut self, mut node: OutlineNode, is_section: bool) {
            if is_section {
                self.flush_sections(node.level);
                self.sections.push(node);
            } else {
                // Keep nested symbol level coherent if parent was a folded section.
                if let Some(sec) = self.sections.last_mut() {
                    if node.level <= sec.level {
                        node.level = sec.level.saturating_add(1).clamp(1, 6);
                    }
                    sec.children.push(node);
                } else {
                    self.finished.push(node);
                }
            }
        }
    }

    let mut rule_lookup = vec![None; program.rules.len()];
    for (ri, rule) in outline.rules.iter().enumerate() {
        if (rule.rule_id as usize) < rule_lookup.len() {
            rule_lookup[rule.rule_id as usize] = Some(ri);
        }
    }

    let index = LineIndex::build(snap);
    let mut scopes = vec![ScopeFrame {
        container: None,
        base_level: 0,
        sections: Vec::new(),
        finished: Vec::new(),
    }];

    enum WalkStep {
        Enter(u32),
        Exit { opens_scope: bool },
    }
    let mut dfs = vec![WalkStep::Enter(tree.root)];

    while let Some(step) = dfs.pop() {
        match step {
            WalkStep::Enter(nid) => {
                let nd = tree.node(nid);
                let matched_rule = if nd.kind >= RULE_KIND_BASE {
                    let rid = (nd.kind - RULE_KIND_BASE) as usize;
                    rule_lookup
                        .get(rid)
                        .and_then(|opt| *opt)
                        .map(|ri| &outline.rules[ri])
                } else {
                    None
                };

                let mut opens_scope = false;

                if let Some(rule) = matched_rule {
                    if let Some((sem_s, sem_e)) = semantic_byte_range(tree, nid) {
                        let raw_full = read_trimmed(snap, sem_s, sem_e)?;
                        let (raw_name, _name_span) = match rule.name {
                            NameSelector::SelfText => (raw_full.clone(), Some((sem_s, sem_e))),
                            NameSelector::Field(fid) => {
                                if let Some(field_nid) =
                                    find_field_descendant(tree, nid, fid, &rule_lookup)
                                {
                                    if let Some((fs, fe)) = semantic_byte_range(tree, field_nid) {
                                        (read_trimmed(snap, fs, fe)?, Some((fs, fe)))
                                    } else {
                                        (String::new(), None)
                                    }
                                } else {
                                    (String::new(), None)
                                }
                            }
                        };

                        if !raw_name.is_empty() {
                            let detail = match rule.detail_field {
                                Some(dfid) => {
                                    find_field_descendant(tree, nid, dfid, &rule_lookup).and_then(
                                        |dn| {
                                            semantic_byte_range(tree, dn)
                                                .and_then(|(ds, de)| read_trimmed(snap, ds, de).ok())
                                                .filter(|s| !s.is_empty())
                                        },
                                    )
                                }
                                None => None,
                            };

                            let parent_level = {
                                let cur = scopes.last().unwrap();
                                cur.sections
                                    .last()
                                    .map(|s| s.level)
                                    .unwrap_or(cur.base_level)
                            };
                            let (level, display_name) = compute_level_and_name(
                                rule.level,
                                raw_name,
                                &raw_full,
                                parent_level,
                            );

                            if !display_name.is_empty() {
                                let (line, col) = index.line_col_utf8(snap, sem_s);
                                let (end_line, end_col) = index.line_col_utf8(snap, sem_e);
                                let syntax_ok = !subtree_has_error(tree, nid);
                                let built = OutlineNode {
                                    name: display_name,
                                    kind: rule.kind,
                                    detail,
                                    level,
                                    start: sem_s,
                                    end: sem_e,
                                    line,
                                    col,
                                    end_line,
                                    end_col,
                                    syntax_ok,
                                    children: Vec::new(),
                                };
                                if rule.mode == OutlineRuleMode::Section {
                                    scopes.last_mut().unwrap().push_symbol_or_section(built, true);
                                } else {
                                    opens_scope = true;
                                    scopes.push(ScopeFrame {
                                        container: Some(built),
                                        base_level: level,
                                        sections: Vec::new(),
                                        finished: Vec::new(),
                                    });
                                }
                            }
                        }
                    }
                }

                dfs.push(WalkStep::Exit { opens_scope });
                let kids = tree.children(nid);
                for &child_id in kids.iter().rev() {
                    dfs.push(WalkStep::Enter(child_id));
                }
            }
            WalkStep::Exit { opens_scope } => {
                if opens_scope {
                    let mut frame = scopes.pop().unwrap();
                    frame.flush_sections(0);
                    let mut node = frame.container.unwrap();
                    node.children = frame.finished;
                    scopes.last_mut().unwrap().push_symbol_or_section(node, false);
                }
            }
        }
    }

    let mut root_scope = scopes.pop().unwrap();
    root_scope.flush_sections(0);
    Ok(root_scope.finished)
}

/// Renders an outline tree into deterministic 2-space indented lines for CLI and corpus comparisons.
pub fn render_outline_tree_text(nodes: &[OutlineNode]) -> String {
    let mut out = String::new();
    let mut stack: Vec<(usize, &OutlineNode)> = Vec::new();
    for node in nodes.iter().rev() {
        stack.push((0, node));
    }
    while let Some((depth, node)) = stack.pop() {
        for _ in 0..depth {
            out.push_str("  ");
        }
        out.push_str(node.kind.as_str());
        out.push(' ');
        out.push_str(&node.name);
        if let Some(detail) = &node.detail {
            if !detail.is_empty() {
                out.push('(');
                out.push_str(detail);
                out.push(')');
            }
        }
        out.push('\n');
        for child in node.children.iter().rev() {
            stack.push((depth + 1, child));
        }
    }
    out
}

/// Flattens a hierarchical outline tree in pre-order into `OutlineEntry` items.
pub fn flatten_outline_tree(nodes: &[OutlineNode]) -> Vec<OutlineEntry> {
    let mut out = Vec::new();
    let mut stack: Vec<&OutlineNode> = Vec::new();
    for node in nodes.iter().rev() {
        stack.push(node);
    }
    while let Some(node) = stack.pop() {
        out.push(OutlineEntry {
            name: node.name.clone(),
            params_text: node.detail.clone(),
            start: node.start,
            end: node.end,
            line: node.line,
            col: node.col,
            end_line: node.end_line,
            end_col: node.end_col,
            syntax_ok: node.syntax_ok,
        });
        for child in node.children.iter().rev() {
            stack.push(child);
        }
    }
    out
}

fn compute_level_and_name(
    spec: LevelSpec,
    raw_name: String,
    raw_full: &str,
    parent_level: u8,
) -> (u8, String) {
    match spec {
        LevelSpec::Auto => (parent_level.saturating_add(1).clamp(1, 6), raw_name),
        LevelSpec::Fixed(n) => (n.clamp(1, 6), raw_name),
        LevelSpec::PrefixChar(ch) => {
            let trimmed_full = raw_full.trim_start();
            let count = trimmed_full.bytes().take_while(|&b| b == ch).count();
            let lvl = count.max(1).min(6) as u8;
            let stripped = raw_name
                .trim_start()
                .trim_start_matches(char::from(ch))
                .trim()
                .to_string();
            (lvl, stripped)
        }
        LevelSpec::CountDots => {
            let segs = raw_name
                .split('.')
                .filter(|s| !s.trim().is_empty())
                .count();
            let lvl = segs.max(1).min(6) as u8;
            (lvl, raw_name)
        }
    }
}

fn semantic_byte_range(tree: &CstTree, root: u32) -> Option<(u64, u64)> {
    let mut min_s: Option<u64> = None;
    let mut max_e: Option<u64> = None;
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if tree.child_count(id) == 0 {
            let nd = tree.node(id);
            if (nd.flags & (FLAG_TRIVIA | FLAG_MISSING)) == 0 && nd.len > 0 {
                let (s, e) = tree.abs_range(id);
                min_s = Some(min_s.map_or(s, |m| m.min(s)));
                max_e = Some(max_e.map_or(e, |m| m.max(e)));
            }
        } else {
            let kids = tree.children(id);
            for &c in kids.iter().rev() {
                stack.push(c);
            }
        }
    }
    min_s.zip(max_e)
}

fn find_field_descendant(
    tree: &CstTree,
    root: u32,
    field_id: u32,
    rule_lookup: &[Option<usize>],
) -> Option<u32> {
    if let Some(direct) = tree.field_child(root, field_id) {
        return Some(direct);
    }
    let mut stack: Vec<u32> = Vec::new();
    let root_kids = tree.children(root);
    for &c in root_kids.iter().rev() {
        stack.push(c);
    }
    while let Some(id) = stack.pop() {
        let nd = tree.node(id);
        if nd.kind >= RULE_KIND_BASE {
            let rid = (nd.kind - RULE_KIND_BASE) as usize;
            if rule_lookup.get(rid).and_then(|o| *o).is_some() {
                continue;
            }
        }
        if let Some(hit) = tree.field_child(id, field_id) {
            return Some(hit);
        }
        let kids = tree.children(id);
        for &c in kids.iter().rev() {
            stack.push(c);
        }
    }
    None
}

fn subtree_has_error(tree: &CstTree, root: u32) -> bool {
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        let nd = tree.node(id);
        if (nd.flags & (FLAG_ERROR | FLAG_MISSING)) != 0 {
            return true;
        }
        for &c in tree.children(id).iter().rev() {
            stack.push(c);
        }
    }
    false
}

fn read_trimmed(snap: &Snapshot, start: u64, end: u64) -> Result<String> {
    let bytes = snap.read_bytes(start, end)?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

fn first_root_node(doc: &AtomDoc) -> Option<&AtomNode> {
    match doc {
        AtomDoc::Node(n) => Some(n),
        _ => None,
    }
}

fn prop_str(node: &AtomNode, key: &str) -> Option<String> {
    match node.get_prop(key) {
        Value::Str(s) => Some(s.to_string()),
        _ => None,
    }
}

fn prop_int(node: &AtomNode, key: &str) -> Option<i64> {
    match node.get_prop(key) {
        Value::Int(i) => Some(i as i64),
        Value::Uint(u) => Some(u as i64),
        _ => None,
    }
}

fn prop_bool(node: &AtomNode, key: &str) -> Option<bool> {
    match node.get_prop(key) {
        Value::Bool(b) => Some(b),
        _ => None,
    }
}

fn diag(path: &str, message: String) -> Diagnostic {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile_grammar;
    use crate::session::ParserSession;

    #[test]
    fn outline_codec_roundtrip_and_negative_controls() {
        let g = compile_grammar(
            r#"
grammar(name: "oo", revision: 1, newline: false) {
    tokens {
        ws(trivia: true) { charset: " \t\r\n" }
        kw-class { literal: "class" }
        kw-fn { literal: "fn" }
        lbrace { literal: "{" }
        rbrace { literal: "}" }
        lparen { literal: "(" }
        rparen { literal: ")" }
        ident { charset: "a-zA-Z_", cont: "a-zA-Z0-9_" }
    }
    rules {
        program { many { ref(of: "item") } }
        item {
            alt { ref(of: "class-decl") }
            alt { ref(of: "fn-decl") }
        }
        class-decl {
            tok(of: "kw-class")
            tok(of: "ident", field: "name")
            tok(of: "lbrace")
            many { ref(of: "item") }
            tok(of: "rbrace")
        }
        fn-decl {
            tok(of: "kw-fn")
            tok(of: "ident", field: "name")
            tok(of: "lparen")
            opt { tok(of: "ident", field: "params") }
            tok(of: "rparen")
            tok(of: "lbrace")
            many { ref(of: "fn-decl") }
            tok(of: "rbrace")
        }
    }
}
"#,
            None,
        )
        .unwrap();

        let outline_src = r#"
outline(version: 1) {
    symbol(rule: "class-decl", kind: "class", name: "@name")
    symbol(rule: "fn-decl", kind: "function", name: "@name", detail: "@params")
}
"#;
        let compiled = compile_outline(outline_src, &g).unwrap();
        let bytes = compiled.encode_canonical().unwrap();
        let decoded = OutlineProgram::decode_canonical(&bytes, &g).unwrap();
        assert_eq!(compiled, decoded);

        let src = "class User { fn greet(name) { fn inner() {} } }";
        let session = ParserSession::new(g.clone(), src).unwrap();
        let tree = outline_tree_session(&session, Some(&compiled)).unwrap();
        assert_eq!(
            render_outline_tree_text(&tree),
            "class User\n  function greet(name)\n    function inner\n"
        );

        assert!(compile_outline(r#"outline(version: 9) { symbol(rule: "fn-decl", name: "@name") }"#, &g).is_err());
        assert!(compile_outline(r#"outline(version: 1) { symbol(rule: "missing", name: "@name") }"#, &g).is_err());
        assert!(compile_outline(r#"outline(version: 1) { symbol(rule: "fn-decl", kind: "bogus", name: "@name") }"#, &g).is_err());
        assert!(compile_outline(r#"outline(version: 1) { symbol(rule: "fn-decl", name: "@nope") }"#, &g).is_err());
    }

    #[test]
    fn outline_section_level_folding() {
        let g = compile_grammar(
            r###"
grammar(name: "sec", revision: 1, newline: false) {
    tokens {
        ws(trivia: true) { charset: " \t\r\n" }
        h2 { line-comment: "## " }
        h1 { line-comment: "# " }
        kw-key { literal: "key" }
        ident { charset: "a-zA-Z_", cont: "a-zA-Z0-9_" }
    }
    rules {
        program { many { ref(of: "entry") } }
        entry {
            alt { ref(of: "heading") }
            alt { ref(of: "kv") }
        }
        heading {
            alt { tok(of: "h2", field: "name") }
            alt { tok(of: "h1", field: "name") }
        }
        kv {
            tok(of: "kw-key")
            tok(of: "ident", field: "name")
        }
    }
}
"###,
            None,
        )
        .unwrap();

        let out_prog = compile_outline(
            r###"
outline(version: 1) {
    section(rule: "heading", kind: "section", name: "@name", level-prefix: "#")
    symbol(rule: "kv", kind: "key", name: "@name")
}
"###,
            &g,
        )
        .unwrap();

        let src = "# One\nkey a\n## Sub\nkey b\n# Two\nkey c\n";
        let session = ParserSession::new(g, src).unwrap();
        let tree = outline_tree_session(&session, Some(&out_prog)).unwrap();
        assert_eq!(
            render_outline_tree_text(&tree),
            "section One\n  key a\n  section Sub\n    key b\nsection Two\n  key c\n"
        );
    }
}
