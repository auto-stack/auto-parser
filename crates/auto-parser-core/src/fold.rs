use ace_syntax_runtime::cst::FLAG_TRIVIA;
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

const FLD_MAGIC: [u8; 4] = *b"FLD1";
const FLD_VERSION: u16 = 1;

/// Standard APE-compatible code folding categories (`editor.folding/v1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FoldKind {
    Region,
    Comment,
    Imports,
}

impl FoldKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Region => "region",
            Self::Comment => "comment",
            Self::Imports => "imports",
        }
    }

    pub fn parse(raw: &str) -> std::result::Result<Self, String> {
        match raw {
            "region" => Ok(Self::Region),
            "comment" => Ok(Self::Comment),
            "imports" => Ok(Self::Imports),
            other => Err(format!(
                "unknown fold kind `{other}` (expected `region`, `comment`, or `imports`)"
            )),
        }
    }

    pub fn to_u8(self) -> u8 {
        match self {
            Self::Region => 0,
            Self::Comment => 1,
            Self::Imports => 2,
        }
    }

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Region),
            1 => Some(Self::Comment),
            2 => Some(Self::Imports),
            _ => None,
        }
    }
}

/// Stable emitted fold region aligning with APE `editor.folding/v1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FoldRegion {
    pub start_line: u64,
    pub end_line: u64,
    pub start_byte: u64,
    pub end_byte: u64,
    pub kind: FoldKind,
    pub rule: String,
}

/// Target selector compiled from `folds.at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldMatcher {
    Rule(u32),
    Token(u32),
    Section(u32),
}

/// Single compiled fold rule bound to `GrammarProgram`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldRule {
    pub matcher: FoldMatcher,
    pub kind: FoldKind,
    pub min_lines: u32,
}

/// Validated binary-encodable fold query program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldProgram {
    pub rules: Vec<FoldRule>,
}

impl FoldProgram {
    /// Serializes into canonical deterministic `FLD1` v1 bytes.
    pub fn encode_canonical(&self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(10 + self.rules.len() * 10);
        out.extend_from_slice(&FLD_MAGIC);
        out.extend_from_slice(&FLD_VERSION.to_le_bytes());
        let count = u32::try_from(self.rules.len())
            .map_err(|_| CoreError::InvalidContainer("fold rule count overflow".into()))?;
        out.extend_from_slice(&count.to_le_bytes());

        for r in &self.rules {
            match r.matcher {
                FoldMatcher::Rule(id) => {
                    out.push(0);
                    out.extend_from_slice(&id.to_le_bytes());
                }
                FoldMatcher::Token(id) => {
                    out.push(1);
                    out.extend_from_slice(&id.to_le_bytes());
                }
                FoldMatcher::Section(id) => {
                    out.push(2);
                    out.extend_from_slice(&id.to_le_bytes());
                }
            }
            out.push(r.kind.to_u8());
            out.extend_from_slice(&r.min_lines.to_le_bytes());
        }
        Ok(out)
    }

    /// Decodes canonical `FLD1` bytes and verifies every ID against `program`.
    pub fn decode_canonical(bytes: &[u8], program: &GrammarProgram) -> Result<Self> {
        if bytes.len() < 10 {
            return Err(CoreError::InvalidContainer("truncated fold payload".into()));
        }
        if bytes[..4] != FLD_MAGIC {
            return Err(CoreError::InvalidContainer(
                "invalid fold payload magic (expected `FLD1`)".into(),
            ));
        }
        let ver = u16::from_le_bytes([bytes[4], bytes[5]]);
        if ver != FLD_VERSION {
            return Err(CoreError::InvalidContainer(format!(
                "unsupported fold payload version {ver}"
            )));
        }
        let count = u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]) as usize;
        if bytes.len() != 10 + count * 10 {
            return Err(CoreError::InvalidContainer(
                "invalid fold payload length".into(),
            ));
        }

        let mut rules = Vec::with_capacity(count);
        let mut pos = 10usize;
        for _ in 0..count {
            let tag = bytes[pos];
            let id = u32::from_le_bytes([
                bytes[pos + 1],
                bytes[pos + 2],
                bytes[pos + 3],
                bytes[pos + 4],
            ]);
            let kind_raw = bytes[pos + 5];
            let min_lines = u32::from_le_bytes([
                bytes[pos + 6],
                bytes[pos + 7],
                bytes[pos + 8],
                bytes[pos + 9],
            ]);
            pos += 10;

            let matcher = match tag {
                0 => {
                    if (id as usize) >= program.rules.len() {
                        return Err(CoreError::InvalidContainer(format!(
                            "fold payload rule id {id} out of bounds"
                        )));
                    }
                    FoldMatcher::Rule(id)
                }
                1 => {
                    if (id as usize) >= program.tokens.len() {
                        return Err(CoreError::InvalidContainer(format!(
                            "fold payload token id {id} out of bounds"
                        )));
                    }
                    FoldMatcher::Token(id)
                }
                2 => {
                    if (id as usize) >= program.rules.len() {
                        return Err(CoreError::InvalidContainer(format!(
                            "fold payload section rule id {id} out of bounds"
                        )));
                    }
                    FoldMatcher::Section(id)
                }
                other => {
                    return Err(CoreError::InvalidContainer(format!(
                        "invalid fold matcher tag {other}"
                    )));
                }
            };
            let kind = FoldKind::from_u8(kind_raw).ok_or_else(|| {
                CoreError::InvalidContainer(format!("invalid fold kind tag {kind_raw}"))
            })?;
            if min_lines < 2 {
                return Err(CoreError::InvalidContainer(format!(
                    "fold payload min_lines {min_lines} < 2"
                )));
            }
            rules.push(FoldRule {
                matcher,
                kind,
                min_lines,
            });
        }
        Ok(Self { rules })
    }
}

/// Compiles and statically validates a `folds.at` Atom document against `program`.
pub fn compile_folds(source: &str, program: &GrammarProgram) -> Result<FoldProgram> {
    let atom = AtomParser::parse(source).map_err(|e| CoreError::Compile {
        diags: vec![compile_diag("<document>", format!("atom parse error: {e:?}"))],
    })?;
    let AtomDoc::Node(root) = atom else {
        return Err(CoreError::Compile {
            diags: vec![compile_diag(
                "<document>",
                "folds document must be a `folds(...)` node".into(),
            )],
        });
    };

    let mut diags = Vec::new();
    if root.name.as_str() != "folds" {
        diags.push(compile_diag(
            "<document>",
            format!("root node must be `folds`, found `{}`", root.name),
        ));
        return Err(CoreError::Compile { diags });
    }
    if let Some(ver) = prop_int(&root, "version") {
        if ver != 1 {
            diags.push(compile_diag(
                "folds.version",
                format!("unsupported folds schema version {ver} (expected 1)"),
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
        let node_path = format!("folds.{entry_name}[{idx}]");

        let kind = match prop_str(node, "kind") {
            Some(k) => match FoldKind::parse(&k) {
                Ok(parsed) => Some(parsed),
                Err(msg) => {
                    diags.push(compile_diag(&node_path, msg));
                    None
                }
            },
            None => Some(if entry_name == "token" {
                FoldKind::Comment
            } else {
                FoldKind::Region
            }),
        };

        let min_lines = match prop_int(node, "min-lines") {
            Some(v) if v < 2 => {
                diags.push(compile_diag(
                    &node_path,
                    format!("`min-lines` must be >= 2, found {v}"),
                ));
                None
            }
            Some(v) => Some(v as u32),
            None => Some(2),
        };

        let matcher = match entry_name {
            "rule" => match prop_str(node, "of") {
                Some(rname) => match rule_id(program, &rname) {
                    Some(rid) => Some(FoldMatcher::Rule(rid)),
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
            "token" => match prop_str(node, "of") {
                Some(tname) => match token_id(program, &tname) {
                    Some(tid) => Some(FoldMatcher::Token(tid)),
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
            "section" => match prop_str(node, "of") {
                Some(rname) => match rule_id(program, &rname) {
                    Some(rid) => Some(FoldMatcher::Section(rid)),
                    None => {
                        diags.push(compile_diag(
                            &node_path,
                            format!("unknown section rule `{rname}` in grammar `{}`", program.name),
                        ));
                        None
                    }
                },
                None => {
                    diags.push(compile_diag(
                        &node_path,
                        "`section(...)` requires `of: \"<rule>\"`".into(),
                    ));
                    None
                }
            },
            other => {
                diags.push(compile_diag(
                    &node_path,
                    format!("unknown folds entry `{other}` (expected `rule`, `token`, or `section`)"),
                ));
                None
            }
        };

        if let (Some(matcher), Some(kind), Some(min_lines)) = (matcher, kind, min_lines) {
            rules.push(FoldRule {
                matcher,
                kind,
                min_lines,
            });
        }
    }

    if !diags.is_empty() {
        return Err(CoreError::Compile { diags });
    }
    Ok(FoldProgram { rules })
}

/// Computes multiline fold regions for `session` using `folds`.
pub fn fold_session(session: &ParserSession, folds: &FoldProgram) -> Result<Vec<FoldRegion>> {
    let tree = &session.output().tree;
    let snap = session.snapshot();
    let program = session.program();
    let index = LineIndex::build(snap);
    let mut regions = Vec::new();

    // 1. Node-level `Rule` & `Token` fold matching via explicit-stack DFS.
    let mut stack = vec![tree.root];
    while let Some(id) = stack.pop() {
        let nd = tree.node(id);
        let (s, e) = tree.abs_range(id);
        if e > s {
            for r in &folds.rules {
                let matched_name = match r.matcher {
                    FoldMatcher::Rule(rid) if rule_id_from_kind(nd.kind) == Some(rid) => {
                        Some(program.rule_name(rid).to_string())
                    }
                    FoldMatcher::Token(tid) if token_id_from_kind(program, nd.kind) == Some(tid) => {
                        Some(program.token_name(tid).to_string())
                    }
                    _ => None,
                };
                if let Some(rule_name) = matched_name {
                    let (start_line, _) = index.line_col_utf8(snap, s);
                    let end_anchor = e.saturating_sub(1).max(s);
                    let (end_line, _) = index.line_col_utf8(snap, end_anchor);
                    if end_line > start_line
                        && (end_line - start_line + 1) >= r.min_lines as u64
                    {
                        regions.push(FoldRegion {
                            start_line,
                            end_line,
                            start_byte: s,
                            end_byte: e,
                            kind: r.kind,
                            rule: rule_name,
                        });
                    }
                }
            }
        }
        let children = tree.children(id);
        for &c in children.iter().rev() {
            stack.push(c);
        }
    }

    // 2. Section-level fold computation over top-level items (e.g. TOML `[section]`).
    let section_rules: Vec<FoldRule> = folds
        .rules
        .iter()
        .copied()
        .filter(|r| matches!(r.matcher, FoldMatcher::Section(_)))
        .collect();
    if !section_rules.is_empty() {
        let top_items: Vec<u32> = tree
            .children(tree.root)
            .into_iter()
            .filter(|&c| tree.node(c).flags & FLAG_TRIVIA == 0)
            .collect();

        let match_section = |node_id: u32| -> Option<FoldRule> {
            let mut candidates = vec![node_id];
            candidates.extend(tree.children(node_id));
            for cand in candidates {
                let Some(rid) = rule_id_from_kind(tree.node(cand).kind) else {
                    continue;
                };
                if let Some(&rule) = section_rules
                    .iter()
                    .find(|r| matches!(r.matcher, FoldMatcher::Section(target) if target == rid))
                {
                    return Some(rule);
                }
            }
            None
        };

        let mut i = 0usize;
        while i < top_items.len() {
            let Some(sec_rule) = match_section(top_items[i]) else {
                i += 1;
                continue;
            };
            let mut end_idx = i;
            let mut j = i + 1;
            while j < top_items.len() {
                if match_section(top_items[j]).is_some() {
                    break;
                }
                end_idx = j;
                j += 1;
            }
            let (s, _) = tree.abs_range(top_items[i]);
            let (_, e) = tree.abs_range(top_items[end_idx]);
            if e > s {
                let (start_line, _) = index.line_col_utf8(snap, s);
                let end_anchor = e.saturating_sub(1).max(s);
                let (end_line, _) = index.line_col_utf8(snap, end_anchor);
                if end_line > start_line
                    && (end_line - start_line + 1) >= sec_rule.min_lines as u64
                {
                    let rule_name = match sec_rule.matcher {
                        FoldMatcher::Section(rid) => program.rule_name(rid).to_string(),
                        _ => unreachable!(),
                    };
                    regions.push(FoldRegion {
                        start_line,
                        end_line,
                        start_byte: s,
                        end_byte: e,
                        kind: sec_rule.kind,
                        rule: rule_name,
                    });
                }
            }
            i = j;
        }
    }

    regions.sort_by(|a, b| {
        a.start_line
            .cmp(&b.start_line)
            .then_with(|| b.end_line.cmp(&a.end_line))
            .then_with(|| a.rule.cmp(&b.rule))
    });
    regions.dedup_by(|a, b| a.start_line == b.start_line && a.end_line == b.end_line);
    Ok(regions)
}

fn token_id_from_kind(program: &GrammarProgram, kind: u32) -> Option<u32> {
    if (TOKEN_KIND_BASE..RULE_KIND_BASE).contains(&kind) {
        let tid = kind - TOKEN_KIND_BASE;
        if (tid as usize) < program.tokens.len() {
            return Some(tid);
        }
    }
    None
}

fn rule_id_from_kind(kind: u32) -> Option<u32> {
    if kind >= RULE_KIND_BASE
        && !matches!(kind, KIND_ERROR | KIND_MISSING | KIND_CALL | KIND_POSTFIX)
    {
        Some(kind - RULE_KIND_BASE)
    } else {
        None
    }
}

fn token_id(program: &GrammarProgram, name: &str) -> Option<u32> {
    program
        .tokens
        .iter()
        .position(|t| t.name == name)
        .map(|i| i as u32)
}

fn rule_id(program: &GrammarProgram, name: &str) -> Option<u32> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile_grammar;
    use crate::scaffold::starter_grammar_source;
    use crate::session::TextEditSpec;

    #[test]
    fn folds_compile_roundtrip_and_negative_validation() {
        let prog = compile_grammar(&starter_grammar_source("demo"), None).expect("compile");
        let fld_src = r#"
folds(version: 1) {
    rule(of: "block", kind: "region", min-lines: 2)
    token(of: "block-comment", kind: "comment", min-lines: 2)
}
"#;
        let compiled = compile_folds(fld_src, &prog).expect("compile folds");
        let bytes = compiled.encode_canonical().expect("encode folds");
        let decoded = FoldProgram::decode_canonical(&bytes, &prog).expect("decode folds");
        assert_eq!(compiled, decoded);

        let bad_cases = [
            r#"folds { rule(of: "missing_rule") }"#,
            r#"folds { token(of: "missing_token") }"#,
            r#"folds { rule(of: "block", kind: "bogus") }"#,
            r#"folds { rule(of: "block", min-lines: 1) }"#,
        ];
        for bad in bad_cases {
            let err = compile_folds(bad, &prog).expect_err("must reject invalid fold rule");
            let diags = err.diagnostics();
            assert!(!diags.is_empty());
            assert!(diags[0].path.as_deref().is_some_and(|p| !p.is_empty()));
        }
    }

    #[test]
    fn folds_extract_multiline_regions_and_match_after_edit() {
        let prog = compile_grammar(&starter_grammar_source("demo"), None).expect("compile");
        let folds = compile_folds(
            r#"
folds(version: 1) {
    rule(of: "fn-decl", kind: "region", min-lines: 2)
    token(of: "block-comment", kind: "comment", min-lines: 2)
}
"#,
            &prog,
        )
        .expect("compile folds");

        let src = "/* header\ncomment */\nfn a(x) {\n  let v = x + 1;\n}\nfn b() {\n  let u = 2;\n}\n";
        let mut session = ParserSession::new(prog.clone(), src).expect("parse");
        let got = fold_session(&session, &folds).expect("fold");
        assert_eq!(got.len(), 3);
        assert_eq!((got[0].start_line, got[0].end_line, got[0].kind), (1, 2, FoldKind::Comment));
        assert_eq!((got[1].start_line, got[1].end_line, got[1].kind), (3, 5, FoldKind::Region));
        assert_eq!((got[2].start_line, got[2].end_line, got[2].kind), (6, 8, FoldKind::Region));

        let pos = src.find("1;").expect("needle") as u64;
        session
            .apply_edits_verified(&[TextEditSpec {
                start: pos,
                end: pos + 1,
                insert: "9".to_string(),
            }])
            .expect("edit");
        let edited_text = session.source_text().expect("text");
        let inc_folds = fold_session(&session, &folds).expect("inc fold");
        let fresh = ParserSession::new(prog, &edited_text).expect("fresh");
        let fresh_folds = fold_session(&fresh, &folds).expect("fresh fold");
        assert_eq!(inc_folds, fresh_folds);
    }
}
