use std::collections::{BTreeMap, HashSet};

use ace_a2x_core::target::Family;
use ace_core::source::ast::{BinOp, TypeWord, UnaryOp};
use ace_core::source::SourceProfile;
use ace_syntax_runtime::program::{Atom, GrammarProgram, RULE_KIND_BASE, TOKEN_KIND_BASE};
use auto_atom::{Atom as AtomDoc, AtomParser};
use auto_val::{Kid, Node as AtomNode, Value};
use serde::Serialize;

use crate::error::{DialectDiagnostic, DialectError, Result};

/// Supported dialect profiles across Phase 3A and Phase 3B.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialectProfile {
    ScalarI32,
    Text,
    Record,
    TextRecord,
    Collections,
}

impl DialectProfile {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "scalar-i32" => Some(Self::ScalarI32),
            "text" => Some(Self::Text),
            "record" => Some(Self::Record),
            "text-record" => Some(Self::TextRecord),
            "collections" => Some(Self::Collections),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ScalarI32 => "scalar-i32",
            Self::Text => "text",
            Self::Record => "record",
            Self::TextRecord => "text-record",
            Self::Collections => "collections",
        }
    }

    pub fn source_profile(self) -> SourceProfile {
        match self {
            Self::ScalarI32 => SourceProfile::Scalar,
            Self::Text => SourceProfile::Text,
            Self::Record => SourceProfile::Record,
            Self::TextRecord => SourceProfile::TextRecord,
            Self::Collections => SourceProfile::Collections,
        }
    }

    pub fn a2x_family(self) -> Family {
        match self {
            Self::ScalarI32 => Family::Scalar,
            Self::Text | Self::Record | Self::TextRecord => Family::RecordText,
            Self::Collections => Family::Collections,
        }
    }

    pub fn allows_text(self) -> bool {
        matches!(self, Self::Text | Self::TextRecord | Self::Collections)
    }

    pub fn allows_records(self) -> bool {
        matches!(self, Self::Record | Self::TextRecord | Self::Collections)
    }

    pub fn allows_collections(self) -> bool {
        matches!(self, Self::Collections)
    }
}

/// Supported built-in value type targets inside `types.map`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialectType {
    Int,
    Bool,
    Str,
    StrOwned,
    Char,
}

impl DialectType {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "int" | "i32" => Some(Self::Int),
            "bool" => Some(Self::Bool),
            "str" => Some(Self::Str),
            "Str" => Some(Self::StrOwned),
            "char" => Some(Self::Char),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Int => "int",
            Self::Bool => "bool",
            Self::Str => "str",
            Self::StrOwned => "Str",
            Self::Char => "char",
        }
    }

    pub fn is_text_type(self) -> bool {
        matches!(self, Self::Str | Self::StrOwned | Self::Char)
    }

    pub fn to_type_word(self) -> TypeWord {
        match self {
            Self::Int => TypeWord::Int,
            Self::Bool => TypeWord::Bool,
            Self::Str => TypeWord::Str,
            Self::StrOwned => TypeWord::StrOwned,
            Self::Char => TypeWord::Char,
        }
    }
}

/// Binary / assignment operator target inside `binops`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialectBinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
    Assign,
}

impl DialectBinOp {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "add" => Some(Self::Add),
            "sub" => Some(Self::Sub),
            "mul" => Some(Self::Mul),
            "div" => Some(Self::Div),
            "rem" => Some(Self::Rem),
            "lt" => Some(Self::Lt),
            "le" => Some(Self::Le),
            "gt" => Some(Self::Gt),
            "ge" => Some(Self::Ge),
            "eq" => Some(Self::Eq),
            "ne" => Some(Self::Ne),
            "and" => Some(Self::And),
            "or" => Some(Self::Or),
            "assign" => Some(Self::Assign),
            _ => None,
        }
    }

    pub fn to_ast_binop(self) -> Option<BinOp> {
        match self {
            Self::Add => Some(BinOp::Add),
            Self::Sub => Some(BinOp::Sub),
            Self::Mul => Some(BinOp::Mul),
            Self::Div => Some(BinOp::Div),
            Self::Rem => Some(BinOp::Rem),
            Self::Lt => Some(BinOp::Lt),
            Self::Le => Some(BinOp::Le),
            Self::Gt => Some(BinOp::Gt),
            Self::Ge => Some(BinOp::Ge),
            Self::Eq => Some(BinOp::Eq),
            Self::Ne => Some(BinOp::Ne),
            Self::And => Some(BinOp::And),
            Self::Or => Some(BinOp::Or),
            Self::Assign => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FnMapping {
    pub rule_kind: u32,
    pub name_field: u32,
    pub params_field: u32,
    pub ret_type_rule: Option<u32>,
    pub ret_type_field: Option<u32>,
    pub body_field: u32,
}

#[derive(Debug, Clone)]
pub enum ParamItemSpec {
    Token { token_kind: u32 },
    Rule {
        rule_kind: u32,
        name_field: u32,
        type_rule: Option<u32>,
        type_field: Option<u32>,
    },
}

#[derive(Debug, Clone)]
pub struct ParamListMapping {
    pub rule_kind: u32,
    pub item: ParamItemSpec,
}

#[derive(Debug, Clone)]
pub struct LetMapping {
    pub rule_kind: u32,
    pub name_field: u32,
    pub init_field: u32,
    pub type_rule: Option<u32>,
    pub type_field: Option<u32>,
    pub kw_field: Option<u32>,
    pub mutable_token: Option<u32>,
    pub immutable_token: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct AssignMapping {
    pub rule_kind: u32,
    pub target_field: u32,
    pub value_field: u32,
}

#[derive(Debug, Clone)]
pub struct IfMapping {
    pub rule_kind: u32,
    pub cond_field: u32,
    pub then_field: u32,
    pub elif_rule: Option<u32>,
    pub elif_cond_field: Option<u32>,
    pub elif_body_field: Option<u32>,
    pub else_rule: Option<u32>,
    pub else_body_field: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct WhileMapping {
    pub rule_kind: u32,
    pub cond_field: u32,
    pub body_field: u32,
}

#[derive(Debug, Clone)]
pub struct ReturnMapping {
    pub rule_kind: u32,
    pub value_field: Option<u32>,
    /// Direct token kinds belonging to `return` syntax (keyword / line terminator).
    pub direct_tokens: HashSet<u32>,
}

#[derive(Debug, Clone)]
pub struct CallOrVarMapping {
    pub rule_kind: u32,
    pub ident_token: u32,
    pub call_rule: u32,
    pub args_rule: u32,
    pub arg_sep_rule: Option<u32>,
    /// Optional postfix member access (`receiver.member` / `receiver.method(args)`).
    pub member_rule: Option<u32>,
    pub member_token: Option<u32>,
    /// Punctuation tokens inside call-args / args-list (`(`, `)`, `,`).
    pub arg_punct_tokens: HashSet<u32>,
}

#[derive(Debug, Clone)]
pub struct RecordMapping {
    pub rule_kind: u32,
    pub name_field: u32,
    pub field_rule: u32,
    pub field_name: u32,
    pub field_type_rule: u32,
    pub field_type_field: u32,
}

#[derive(Debug, Clone)]
pub struct ListLitMapping {
    pub rule_kind: u32,
    pub items_rule: u32,
    pub item_sep_rule: Option<u32>,
    pub punct_tokens: HashSet<u32>,
}

#[derive(Debug, Clone)]
pub struct ForInMapping {
    pub rule_kind: u32,
    pub var_field: u32,
    pub iter_field: u32,
    pub body_field: u32,
}

#[derive(Debug, Clone)]
pub struct UnaryMapping {
    pub rule_kind: u32,
    pub op: UnaryOp,
    /// Operator token kind(s) directly referenced by this unary rule.
    pub op_tokens: HashSet<u32>,
}

#[derive(Debug, Clone, Copy)]
pub struct GroupMapping {
    pub open_token: u32,
    pub close_token: u32,
}

/// Summary returned by `auto-parser dialect check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DialectCheckSummary {
    pub grammar_name: String,
    pub grammar_id: String,
    pub dialect_version: u32,
    pub profile: String,
    pub entry: String,
    pub default_type: String,
    pub implicit_var_on_assign: bool,
    pub unwrap_count: usize,
    pub type_alias_count: usize,
    pub binop_count: usize,
    pub rule_count: usize,
}

/// Compiled, fail-closed `dialect-schema/1` program bound to a specific `GrammarProgram`.
#[derive(Debug, Clone)]
pub struct DialectProgram {
    pub version: u32,
    pub grammar_name: String,
    pub grammar_id: String,
    pub profile: String,
    pub profile_kind: DialectProfile,
    pub entry: String,
    pub default_type: DialectType,
    pub implicit_var_on_assign: bool,
    pub unwrap_rules: HashSet<u32>,
    pub type_aliases: BTreeMap<String, DialectType>,
    pub binops: BTreeMap<u32, DialectBinOp>,
    pub record_rule: Option<RecordMapping>,
    pub fn_rule: FnMapping,
    pub param_list_rule: Option<ParamListMapping>,
    pub block_rule: u32,
    pub block_skip_tokens: HashSet<u32>,
    pub top_skip_tokens: HashSet<u32>,
    pub let_rule: Option<LetMapping>,
    pub assign_rule: Option<AssignMapping>,
    pub if_rule: Option<IfMapping>,
    pub while_rule: Option<WhileMapping>,
    pub for_in_rule: Option<ForInMapping>,
    pub return_rule: ReturnMapping,
    pub expr_stmt_rule: Option<u32>,
    pub noop_rules: HashSet<u32>,
    pub int_lit_tokens: HashSet<u32>,
    pub str_lit_tokens: HashSet<u32>,
    pub bool_true_tokens: HashSet<u32>,
    pub bool_false_tokens: HashSet<u32>,
    pub list_lit_rule: Option<ListLitMapping>,
    pub unary_rules: BTreeMap<u32, UnaryMapping>,
    pub call_or_var_rules: BTreeMap<u32, CallOrVarMapping>,
    pub group: Option<GroupMapping>,
    pub rule_clause_count: usize,
}

impl DialectProgram {
    pub fn check_summary(&self) -> DialectCheckSummary {
        DialectCheckSummary {
            grammar_name: self.grammar_name.clone(),
            grammar_id: self.grammar_id.clone(),
            dialect_version: self.version,
            profile: self.profile.clone(),
            entry: self.entry.clone(),
            default_type: self.default_type.as_str().to_string(),
            implicit_var_on_assign: self.implicit_var_on_assign,
            unwrap_count: self.unwrap_rules.len(),
            type_alias_count: self.type_aliases.len(),
            binop_count: self.binops.len(),
            rule_count: self.rule_clause_count,
        }
    }
}

/// Compile and statically validate a `dialect.at` source against `grammar`.
pub fn compile_dialect(source: &str, grammar: &GrammarProgram) -> Result<DialectProgram> {
    let doc = AtomParser::parse(source).map_err(|e| {
        DialectError::Schema(vec![DialectDiagnostic::unspanned(
            "dialect.atom-parse",
            "schema",
            format!("failed to parse dialect Atom document: {e:?}"),
        )])
    })?;

    let root = first_root_node(&doc).ok_or_else(|| {
        DialectError::Schema(vec![DialectDiagnostic::unspanned(
            "dialect.missing-root",
            "schema",
            "expected root `dialect(...) { ... }` node",
        )])
    })?;

    let mut diags = Vec::new();
    if root.name.as_str() != "dialect" {
        diags.push(schema_diag(
            "dialect.bad-root",
            format!("expected root node `dialect`, got `{}`", root.name),
        ));
    }

    let version = match prop_int(root, "version") {
        Some(1) => 1u32,
        Some(other) => {
            diags.push(schema_diag(
                "dialect.unsupported-version",
                format!("unsupported dialect schema version `{other}` (expected 1)"),
            ));
            0u32
        }
        None => {
            diags.push(schema_diag(
                "dialect.missing-version",
                "missing required `version: 1` attribute on `dialect` root",
            ));
            0u32
        }
    };

    if let Some(declared_grammar) = prop_str(root, "grammar") {
        if declared_grammar != grammar.name {
            diags.push(schema_diag(
                "dialect.grammar-mismatch",
                format!(
                    "dialect targets grammar `{}`, but loaded grammar is `{}`",
                    declared_grammar, grammar.name
                ),
            ));
        }
    }

    let (profile, profile_kind) = match prop_str(root, "profile") {
        Some(p) => match DialectProfile::parse(&p) {
            Some(kind) => (p, kind),
            None => {
                diags.push(schema_diag(
                    "dialect.unsupported-profile",
                    format!(
                        "unsupported dialect profile `{p}` (expected `scalar-i32`, `text`, `record`, `text-record`, or `collections`)"
                    ),
                ));
                (p, DialectProfile::ScalarI32)
            }
        },
        None => {
            diags.push(schema_diag(
                "dialect.missing-profile",
                "missing required `profile` attribute on `dialect` root",
            ));
            (String::new(), DialectProfile::ScalarI32)
        }
    };

    let entry = prop_str(root, "entry").unwrap_or_else(|| "main".to_string());
    if entry.trim().is_empty() {
        diags.push(schema_diag(
            "dialect.invalid-entry",
            "`entry` attribute must not be empty",
        ));
    }

    let default_type = match prop_str(root, "default-type") {
        Some(raw) => match DialectType::parse(&raw) {
            Some(dt) => {
                if dt.is_text_type() && !profile_kind.allows_text() {
                    diags.push(schema_diag(
                        "dialect.type-outside-profile",
                        format!(
                            "`default-type: \"{raw}\"` is outside profile `{}`",
                            profile_kind.as_str()
                        ),
                    ));
                }
                dt
            }
            None => {
                diags.push(schema_diag(
                    "dialect.invalid-default-type",
                    format!("unsupported `default-type: \"{raw}\"`"),
                ));
                DialectType::Int
            }
        },
        None => DialectType::Int,
    };

    let implicit_var_on_assign = prop_bool(root, "implicit-var-on-assign").unwrap_or(false);

    let mut unwrap_rules = HashSet::new();
    let mut type_aliases = BTreeMap::new();
    // Seed canonical builtins unless explicitly overridden.
    type_aliases.insert("int".to_string(), DialectType::Int);
    type_aliases.insert("i32".to_string(), DialectType::Int);
    type_aliases.insert("bool".to_string(), DialectType::Bool);
    if profile_kind.allows_text() {
        type_aliases.insert("str".to_string(), DialectType::Str);
        type_aliases.insert("Str".to_string(), DialectType::StrOwned);
        type_aliases.insert("char".to_string(), DialectType::Char);
    }

    let mut binops: BTreeMap<u32, DialectBinOp> = BTreeMap::new();
    let mut record_rule: Option<RecordMapping> = None;
    let mut fn_rule: Option<FnMapping> = None;
    let mut param_list_rule: Option<ParamListMapping> = None;
    let mut block_rule: Option<u32> = None;
    let mut let_rule: Option<LetMapping> = None;
    let mut assign_rule: Option<AssignMapping> = None;
    let mut if_rule: Option<IfMapping> = None;
    let mut while_rule: Option<WhileMapping> = None;
    let mut for_in_rule: Option<ForInMapping> = None;
    let mut return_rule: Option<ReturnMapping> = None;
    let mut expr_stmt_rule: Option<u32> = None;
    let mut noop_rules = HashSet::new();
    let mut int_lit_tokens = HashSet::new();
    let mut str_lit_tokens = HashSet::new();
    let mut bool_true_tokens = HashSet::new();
    let mut bool_false_tokens = HashSet::new();
    let mut list_lit_rule: Option<ListLitMapping> = None;
    let mut unary_rules = BTreeMap::new();
    let mut call_or_var_rules = BTreeMap::new();
    let mut group: Option<GroupMapping> = None;
    let mut rule_clause_count = 0usize;

    for (_k, kid) in root.kids_iter() {
        let Kid::Node(section_box) = kid else {
            continue;
        };
        let section = section_box.as_ref();
        match section.name.as_str() {
            "unwrap" => parse_unwrap_section(section, grammar, &mut unwrap_rules, &mut diags),
            "types" => {
                parse_types_section(section, profile_kind, &mut type_aliases, &mut diags);
            }
            "binops" => parse_binops_section(section, grammar, &mut binops, &mut diags),
            "rules" => parse_rules_section(
                section,
                grammar,
                profile_kind,
                &mut record_rule,
                &mut fn_rule,
                &mut param_list_rule,
                &mut block_rule,
                &mut let_rule,
                &mut assign_rule,
                &mut if_rule,
                &mut while_rule,
                &mut for_in_rule,
                &mut return_rule,
                &mut expr_stmt_rule,
                &mut noop_rules,
                &mut int_lit_tokens,
                &mut str_lit_tokens,
                &mut bool_true_tokens,
                &mut bool_false_tokens,
                &mut list_lit_rule,
                &mut unary_rules,
                &mut call_or_var_rules,
                &mut group,
                &mut rule_clause_count,
                &mut diags,
            ),
            other => diags.push(schema_diag(
                "dialect.unknown-section",
                format!(
                    "unknown section `{other}` in `dialect` (expected `unwrap`, `types`, `binops`, or `rules`)"
                ),
            )),
        }
    }

    if fn_rule.is_none() {
        diags.push(schema_diag(
            "dialect.missing-fn",
            "missing required `fn(...)` mapping in `rules`",
        ));
    }
    if block_rule.is_none() {
        diags.push(schema_diag(
            "dialect.missing-block",
            "missing required `block(...)` mapping in `rules`",
        ));
    }
    if return_rule.is_none() {
        diags.push(schema_diag(
            "dialect.missing-return",
            "missing required `return(...)` mapping in `rules`",
        ));
    }

    if !diags.is_empty() {
        return Err(DialectError::Schema(diags));
    }

    let block_rule = block_rule.expect("checked above");
    let fn_rule = fn_rule.expect("checked above");
    let return_rule = return_rule.expect("checked above");

    let mut top_skip_tokens = collect_direct_rule_tokens(grammar, grammar.start);
    let mut block_skip_tokens = collect_direct_rule_tokens(grammar, block_rule - RULE_KIND_BASE);
    if let Some(ind) = &grammar.indent {
        for tid in [ind.newline, ind.indent, ind.dedent] {
            let k = grammar.token_kind(tid);
            top_skip_tokens.insert(k);
            block_skip_tokens.insert(k);
        }
    }
    for &tid in &grammar.newline.stmt_end {
        let k = grammar.token_kind(tid);
        top_skip_tokens.insert(k);
        block_skip_tokens.insert(k);
    }

    Ok(DialectProgram {
        version,
        grammar_name: grammar.name.clone(),
        grammar_id: grammar.grammar_id().to_string(),
        profile,
        profile_kind,
        entry,
        default_type,
        implicit_var_on_assign,
        unwrap_rules,
        type_aliases,
        binops,
        record_rule,
        fn_rule,
        param_list_rule,
        block_rule,
        block_skip_tokens,
        top_skip_tokens,
        let_rule,
        assign_rule,
        if_rule,
        while_rule,
        for_in_rule,
        return_rule,
        expr_stmt_rule,
        noop_rules,
        int_lit_tokens,
        str_lit_tokens,
        bool_true_tokens,
        bool_false_tokens,
        list_lit_rule,
        unary_rules,
        call_or_var_rules,
        group,
        rule_clause_count,
    })
}

fn parse_unwrap_section(
    section: &AtomNode,
    grammar: &GrammarProgram,
    out: &mut HashSet<u32>,
    diags: &mut Vec<DialectDiagnostic>,
) {
    if let Some(single) = prop_str(section, "rule") {
        if let Some(rk) = resolve_rule(grammar, &single, "unwrap.rule", diags) {
            out.insert(rk);
        }
    }
    for (_k, kid) in section.kids_iter() {
        let Kid::Node(child) = kid else {
            continue;
        };
        let child = child.as_ref();
        match child.name.as_str() {
            "rule" => {
                let Some(name) = prop_str_or_pos0(child, "of").or_else(|| prop_str(child, "name"))
                else {
                    diags.push(schema_diag(
                        "dialect.unwrap-missing-rule",
                        "expected `rule(of: \"<rule-name>\")` inside `unwrap`",
                    ));
                    continue;
                };
                if let Some(rk) = resolve_rule(grammar, &name, "unwrap.rule", diags) {
                    out.insert(rk);
                }
            }
            other => diags.push(schema_diag(
                "dialect.unknown-unwrap-entry",
                format!("unknown entry `{other}` in `unwrap` (expected `rule(of: \"...\")`)"),
            )),
        }
    }
}

fn parse_types_section(
    section: &AtomNode,
    profile_kind: DialectProfile,
    out: &mut BTreeMap<String, DialectType>,
    diags: &mut Vec<DialectDiagnostic>,
) {
    for (_k, kid) in section.kids_iter() {
        let Kid::Node(child) = kid else {
            continue;
        };
        let child = child.as_ref();
        if child.name.as_str() != "map" {
            diags.push(schema_diag(
                "dialect.unknown-types-entry",
                format!("unknown entry `{}` in `types` (expected `map`)", child.name),
            ));
            continue;
        }
        let Some(from) = prop_str(child, "from") else {
            diags.push(schema_diag(
                "dialect.types-missing-from",
                "`types.map` requires `from: \"...\"`",
            ));
            continue;
        };
        let Some(to_raw) = prop_str(child, "to") else {
            diags.push(schema_diag(
                "dialect.types-missing-to",
                "`types.map` requires `to: \"int\" | \"bool\" | \"str\" | \"Str\" | \"char\"`",
            ));
            continue;
        };
        match DialectType::parse(&to_raw) {
            Some(dt) => {
                if dt.is_text_type() && !profile_kind.allows_text() {
                    diags.push(schema_diag(
                        "dialect.type-outside-profile",
                        format!(
                            "type target `{to_raw}` in `types.map` is outside profile `{}`",
                            profile_kind.as_str()
                        ),
                    ));
                } else {
                    out.insert(from, dt);
                }
            }
            None => diags.push(schema_diag(
                "dialect.types-unknown-target",
                format!(
                    "unknown target type `{to_raw}` in `types.map` (expected `int`, `bool`, `str`, `Str`, or `char`)"
                ),
            )),
        }
    }
}

fn parse_binops_section(
    section: &AtomNode,
    grammar: &GrammarProgram,
    out: &mut BTreeMap<u32, DialectBinOp>,
    diags: &mut Vec<DialectDiagnostic>,
) {
    for (_k, kid) in section.kids_iter() {
        let Kid::Node(child) = kid else {
            continue;
        };
        let child = child.as_ref();
        if child.name.as_str() != "op" {
            diags.push(schema_diag(
                "dialect.unknown-binops-entry",
                format!("unknown entry `{}` in `binops` (expected `op`)", child.name),
            ));
            continue;
        }
        let Some(tok_name) = prop_str(child, "token") else {
            diags.push(schema_diag(
                "dialect.binops-missing-token",
                "`binops.op` requires `token: \"...\"`",
            ));
            continue;
        };
        let Some(to_raw) = prop_str(child, "to") else {
            diags.push(schema_diag(
                "dialect.binops-missing-to",
                "`binops.op` requires `to: \"...\"`",
            ));
            continue;
        };
        let tok_kind = resolve_token(grammar, &tok_name, "binops.op.token", diags);
        let op = DialectBinOp::parse(&to_raw);
        if op.is_none() {
            diags.push(schema_diag(
                "dialect.binops-unknown-op",
                format!("unknown operator target `{to_raw}` for token `{tok_name}`"),
            ));
        }
        if let (Some(tk), Some(op)) = (tok_kind, op) {
            if out.insert(tk, op).is_some() {
                diags.push(schema_diag(
                    "dialect.binops-duplicate-token",
                    format!("duplicate `binops.op` mapping for token `{tok_name}`"),
                ));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_rules_section(
    section: &AtomNode,
    grammar: &GrammarProgram,
    profile_kind: DialectProfile,
    record_rule: &mut Option<RecordMapping>,
    fn_rule: &mut Option<FnMapping>,
    param_list_rule: &mut Option<ParamListMapping>,
    block_rule: &mut Option<u32>,
    let_rule: &mut Option<LetMapping>,
    assign_rule: &mut Option<AssignMapping>,
    if_rule: &mut Option<IfMapping>,
    while_rule: &mut Option<WhileMapping>,
    for_in_rule: &mut Option<ForInMapping>,
    return_rule: &mut Option<ReturnMapping>,
    expr_stmt_rule: &mut Option<u32>,
    noop_rules: &mut HashSet<u32>,
    int_lit_tokens: &mut HashSet<u32>,
    str_lit_tokens: &mut HashSet<u32>,
    bool_true_tokens: &mut HashSet<u32>,
    bool_false_tokens: &mut HashSet<u32>,
    list_lit_rule: &mut Option<ListLitMapping>,
    unary_rules: &mut BTreeMap<u32, UnaryMapping>,
    call_or_var_rules: &mut BTreeMap<u32, CallOrVarMapping>,
    group: &mut Option<GroupMapping>,
    rule_clause_count: &mut usize,
    diags: &mut Vec<DialectDiagnostic>,
) {
    for (_k, kid) in section.kids_iter() {
        let Kid::Node(child) = kid else {
            continue;
        };
        let node = child.as_ref();
        *rule_clause_count += 1;
        match node.name.as_str() {
            "record" => {
                if !profile_kind.allows_records() {
                    diags.push(schema_diag(
                        "dialect.clause-outside-profile",
                        format!(
                            "`record(...)` clause is not allowed under profile `{}`",
                            profile_kind.as_str()
                        ),
                    ));
                    continue;
                }
                if record_rule.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-rule-clause",
                        "duplicate `record(...)` clause in `rules`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.record", grammar, diags);
                let nf = req_field(node, "name", "rules.record", grammar, diags);
                let fr = req_rule(node, "field-rule", "rules.record", grammar, diags);
                let fn_f = req_field(node, "field-name", "rules.record", grammar, diags);
                let ftr = req_rule(node, "field-type-rule", "rules.record", grammar, diags);
                let ftf = req_field(node, "field-type-field", "rules.record", grammar, diags);
                if let (
                    Some(rule_kind),
                    Some(name_field),
                    Some(field_rule),
                    Some(field_name),
                    Some(field_type_rule),
                    Some(field_type_field),
                ) = (rk, nf, fr, fn_f, ftr, ftf)
                {
                    *record_rule = Some(RecordMapping {
                        rule_kind,
                        name_field,
                        field_rule,
                        field_name,
                        field_type_rule,
                        field_type_field,
                    });
                }
            }
            "fn" => {
                if fn_rule.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-rule-clause",
                        "duplicate `fn(...)` clause in `rules`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.fn", grammar, diags);
                let name_f = req_field(node, "name", "rules.fn", grammar, diags);
                let params_f = req_field(node, "params", "rules.fn", grammar, diags);
                let body_f = req_field(node, "body", "rules.fn", grammar, diags);
                let ret_type_rule = opt_rule(node, "ret-type-rule", "rules.fn", grammar, diags);
                let ret_type_field = opt_field(node, "ret-type-field", "rules.fn", grammar, diags);
                if ret_type_rule.is_some() != ret_type_field.is_some() {
                    diags.push(schema_diag(
                        "dialect.fn-ret-type-pair",
                        "`rules.fn` must specify both `ret-type-rule` and `ret-type-field` together",
                    ));
                }
                if let (Some(rule_kind), Some(name_field), Some(params_field), Some(body_field)) =
                    (rk, name_f, params_f, body_f)
                {
                    *fn_rule = Some(FnMapping {
                        rule_kind,
                        name_field,
                        params_field,
                        ret_type_rule,
                        ret_type_field,
                        body_field,
                    });
                }
            }
            "param-list" => {
                if param_list_rule.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-rule-clause",
                        "duplicate `param-list(...)` clause in `rules`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.param-list", grammar, diags);
                let item_tok = opt_token(node, "item-token", "rules.param-list", grammar, diags);
                let item_rule = opt_rule(node, "item-rule", "rules.param-list", grammar, diags);
                let item_spec = match (item_tok, item_rule) {
                    (Some(tk), None) => Some(ParamItemSpec::Token { token_kind: tk }),
                    (None, Some(ir)) => {
                        let nf = req_field(node, "name", "rules.param-list", grammar, diags);
                        let tr = opt_rule(node, "type-rule", "rules.param-list", grammar, diags);
                        let tf = opt_field(node, "type-field", "rules.param-list", grammar, diags);
                        if tr.is_some() != tf.is_some() {
                            diags.push(schema_diag(
                                "dialect.param-type-pair",
                                "`rules.param-list` must specify both `type-rule` and `type-field` together",
                            ));
                        }
                        nf.map(|name_field| ParamItemSpec::Rule {
                            rule_kind: ir,
                            name_field,
                            type_rule: tr,
                            type_field: tf,
                        })
                    }
                    (Some(_), Some(_)) => {
                        diags.push(schema_diag(
                            "dialect.param-ambiguous",
                            "`rules.param-list` cannot set both `item-token` and `item-rule`",
                        ));
                        None
                    }
                    (None, None) => {
                        diags.push(schema_diag(
                            "dialect.param-missing-item",
                            "`rules.param-list` requires either `item-token` or `item-rule`",
                        ));
                        None
                    }
                };
                if let (Some(rule_kind), Some(item)) = (rk, item_spec) {
                    *param_list_rule = Some(ParamListMapping { rule_kind, item });
                }
            }
            "block" => {
                if block_rule.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-rule-clause",
                        "duplicate `block(...)` clause in `rules`",
                    ));
                    continue;
                }
                if let Some(rk) = req_rule(node, "rule", "rules.block", grammar, diags) {
                    *block_rule = Some(rk);
                }
            }
            "let" => {
                if let_rule.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-rule-clause",
                        "duplicate `let(...)` clause in `rules`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.let", grammar, diags);
                let name_f = req_field(node, "name", "rules.let", grammar, diags);
                let init_f = req_field(node, "init", "rules.let", grammar, diags);
                let type_rule = opt_rule(node, "type-rule", "rules.let", grammar, diags);
                let type_field = opt_field(node, "type-field", "rules.let", grammar, diags);
                if type_rule.is_some() != type_field.is_some() {
                    diags.push(schema_diag(
                        "dialect.let-type-pair",
                        "`rules.let` must specify both `type-rule` and `type-field` together",
                    ));
                }
                let kw_field = opt_field(node, "kw-field", "rules.let", grammar, diags);
                let mutable_token = opt_token(node, "mutable-token", "rules.let", grammar, diags);
                let immutable_token =
                    opt_token(node, "immutable-token", "rules.let", grammar, diags);
                if let (Some(rule_kind), Some(name_field), Some(init_field)) = (rk, name_f, init_f)
                {
                    *let_rule = Some(LetMapping {
                        rule_kind,
                        name_field,
                        init_field,
                        type_rule,
                        type_field,
                        kw_field,
                        mutable_token,
                        immutable_token,
                    });
                }
            }
            "assign" => {
                if assign_rule.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-rule-clause",
                        "duplicate `assign(...)` clause in `rules`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.assign", grammar, diags);
                let tf = req_field(node, "target", "rules.assign", grammar, diags);
                let vf = req_field(node, "value", "rules.assign", grammar, diags);
                if let (Some(rule_kind), Some(target_field), Some(value_field)) = (rk, tf, vf) {
                    *assign_rule = Some(AssignMapping {
                        rule_kind,
                        target_field,
                        value_field,
                    });
                }
            }
            "if" => {
                if if_rule.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-rule-clause",
                        "duplicate `if(...)` clause in `rules`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.if", grammar, diags);
                let cf = req_field(node, "cond", "rules.if", grammar, diags);
                let tf = req_field(node, "then", "rules.if", grammar, diags);
                let elif_rule = opt_rule(node, "elif-rule", "rules.if", grammar, diags);
                let elif_cond_field = opt_field(node, "elif-cond", "rules.if", grammar, diags);
                let elif_body_field = opt_field(node, "elif-body", "rules.if", grammar, diags);
                if elif_rule.is_some() && (elif_cond_field.is_none() || elif_body_field.is_none()) {
                    diags.push(schema_diag(
                        "dialect.if-elif-incomplete",
                        "`rules.if` with `elif-rule` requires `elif-cond` and `elif-body`",
                    ));
                }
                let else_rule = opt_rule(node, "else-rule", "rules.if", grammar, diags);
                let else_body_field = opt_field(node, "else-body", "rules.if", grammar, diags);
                if else_rule.is_some() && else_body_field.is_none() {
                    diags.push(schema_diag(
                        "dialect.if-else-incomplete",
                        "`rules.if` with `else-rule` requires `else-body`",
                    ));
                }
                if let (Some(rule_kind), Some(cond_field), Some(then_field)) = (rk, cf, tf) {
                    *if_rule = Some(IfMapping {
                        rule_kind,
                        cond_field,
                        then_field,
                        elif_rule,
                        elif_cond_field,
                        elif_body_field,
                        else_rule,
                        else_body_field,
                    });
                }
            }
            "while" => {
                if while_rule.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-rule-clause",
                        "duplicate `while(...)` clause in `rules`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.while", grammar, diags);
                let cf = req_field(node, "cond", "rules.while", grammar, diags);
                let bf = req_field(node, "body", "rules.while", grammar, diags);
                if let (Some(rule_kind), Some(cond_field), Some(body_field)) = (rk, cf, bf) {
                    *while_rule = Some(WhileMapping {
                        rule_kind,
                        cond_field,
                        body_field,
                    });
                }
            }
            "return" => {
                if return_rule.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-rule-clause",
                        "duplicate `return(...)` clause in `rules`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.return", grammar, diags);
                let value_field = opt_field(node, "value", "rules.return", grammar, diags);
                if let Some(rule_kind) = rk {
                    let direct_tokens = collect_direct_rule_tokens(
                        grammar,
                        (rule_kind - RULE_KIND_BASE) as u32,
                    );
                    *return_rule = Some(ReturnMapping {
                        rule_kind,
                        value_field,
                        direct_tokens,
                    });
                }
            }
            "expr-stmt" => {
                if expr_stmt_rule.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-rule-clause",
                        "duplicate `expr-stmt(...)` clause in `rules`",
                    ));
                    continue;
                }
                if let Some(rk) = req_rule(node, "rule", "rules.expr-stmt", grammar, diags) {
                    *expr_stmt_rule = Some(rk);
                }
            }
            "noop" => {
                if let Some(rk) = req_rule(node, "rule", "rules.noop", grammar, diags) {
                    noop_rules.insert(rk);
                }
            }
            "int-lit" => {
                if let Some(tk) = req_token(node, "token", "rules.int-lit", grammar, diags) {
                    int_lit_tokens.insert(tk);
                }
            }
            "bool-true" => {
                if let Some(tk) = req_token(node, "token", "rules.bool-true", grammar, diags) {
                    bool_true_tokens.insert(tk);
                }
            }
            "bool-false" => {
                if let Some(tk) = req_token(node, "token", "rules.bool-false", grammar, diags) {
                    bool_false_tokens.insert(tk);
                }
            }
            "unary" => {
                let rk = req_rule(node, "rule", "rules.unary", grammar, diags);
                let op_opt = match prop_str(node, "op") {
                    Some(raw) if raw == "neg" => Some(UnaryOp::Neg),
                    Some(raw) if raw == "not" => Some(UnaryOp::Not),
                    Some(other) => {
                        diags.push(schema_diag(
                            "dialect.unary-unknown-op",
                            format!("unknown unary op `{other}` (expected `neg` or `not`)"),
                        ));
                        None
                    }
                    None => {
                        diags.push(schema_diag(
                            "dialect.unary-missing-op",
                            "`rules.unary` requires `op: \"neg\" | \"not\"`",
                        ));
                        None
                    }
                };
                if let (Some(rule_kind), Some(op)) = (rk, op_opt) {
                    let op_tokens =
                        collect_direct_rule_tokens(grammar, (rule_kind - RULE_KIND_BASE) as u32);
                    if unary_rules
                        .insert(
                            rule_kind,
                            UnaryMapping {
                                rule_kind,
                                op,
                                op_tokens,
                            },
                        )
                        .is_some()
                    {
                        diags.push(schema_diag(
                            "dialect.duplicate-unary",
                            "duplicate `unary(...)` mapping for the same rule",
                        ));
                    }
                }
            }
            "call-or-var" => {
                let rk = req_rule(node, "rule", "rules.call-or-var", grammar, diags);
                let ident_tok =
                    req_token(node, "ident-token", "rules.call-or-var", grammar, diags);
                let call_r = req_rule(node, "call-rule", "rules.call-or-var", grammar, diags);
                let args_r = req_rule(node, "args-rule", "rules.call-or-var", grammar, diags);
                let arg_sep_r =
                    opt_rule(node, "arg-sep-rule", "rules.call-or-var", grammar, diags);
                let member_rule =
                    opt_rule(node, "member-rule", "rules.call-or-var", grammar, diags);
                let member_token =
                    opt_token(node, "member-token", "rules.call-or-var", grammar, diags);
                if member_rule.is_some() != member_token.is_some() {
                    diags.push(schema_diag(
                        "dialect.call-or-var-member-pair",
                        "`rules.call-or-var` must specify both `member-rule` and `member-token` together",
                    ));
                }
                if (member_rule.is_some() || member_token.is_some())
                    && !profile_kind.allows_text()
                    && !profile_kind.allows_records()
                {
                    diags.push(schema_diag(
                        "dialect.clause-outside-profile",
                        format!(
                            "`member-rule` in `call-or-var` is not allowed under profile `{}`",
                            profile_kind.as_str()
                        ),
                    ));
                }
                if let (Some(rule_kind), Some(ident_token), Some(call_rule), Some(args_rule)) =
                    (rk, ident_tok, call_r, args_r)
                {
                    let arg_punct_tokens =
                        collect_list_tokens(grammar, call_rule, args_rule, arg_sep_r);
                    if call_or_var_rules
                        .insert(
                            rule_kind,
                            CallOrVarMapping {
                                rule_kind,
                                ident_token,
                                call_rule,
                                args_rule,
                                arg_sep_rule: arg_sep_r,
                                member_rule,
                                member_token,
                                arg_punct_tokens,
                            },
                        )
                        .is_some()
                    {
                        diags.push(schema_diag(
                            "dialect.duplicate-call-or-var",
                            "duplicate `call-or-var(...)` mapping for the same rule",
                        ));
                    }
                }
            }
            "str-lit" => {
                if !profile_kind.allows_text() {
                    diags.push(schema_diag(
                        "dialect.clause-outside-profile",
                        format!(
                            "`str-lit(...)` clause is not allowed under profile `{}`",
                            profile_kind.as_str()
                        ),
                    ));
                    continue;
                }
                if let Some(tk) = req_token(node, "token", "rules.str-lit", grammar, diags) {
                    str_lit_tokens.insert(tk);
                }
            }
            "list-lit" => {
                if !profile_kind.allows_collections() {
                    diags.push(schema_diag(
                        "dialect.clause-outside-profile",
                        format!(
                            "`list-lit(...)` clause is not allowed under profile `{}`",
                            profile_kind.as_str()
                        ),
                    ));
                    continue;
                }
                if list_lit_rule.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-rule-clause",
                        "duplicate `list-lit(...)` clause in `rules`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.list-lit", grammar, diags);
                let items_r = req_rule(node, "items-rule", "rules.list-lit", grammar, diags);
                let sep_r = opt_rule(node, "item-sep-rule", "rules.list-lit", grammar, diags);
                if let (Some(rule_kind), Some(items_rule)) = (rk, items_r) {
                    let punct_tokens = collect_list_tokens(grammar, rule_kind, items_rule, sep_r);
                    *list_lit_rule = Some(ListLitMapping {
                        rule_kind,
                        items_rule,
                        item_sep_rule: sep_r,
                        punct_tokens,
                    });
                }
            }
            "for-in" => {
                if !profile_kind.allows_collections() {
                    diags.push(schema_diag(
                        "dialect.clause-outside-profile",
                        format!(
                            "`for-in(...)` clause is not allowed under profile `{}`",
                            profile_kind.as_str()
                        ),
                    ));
                    continue;
                }
                if for_in_rule.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-rule-clause",
                        "duplicate `for-in(...)` clause in `rules`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.for-in", grammar, diags);
                let vf = req_field(node, "var", "rules.for-in", grammar, diags);
                let itf = req_field(node, "iter", "rules.for-in", grammar, diags);
                let bf = req_field(node, "body", "rules.for-in", grammar, diags);
                if let (Some(rule_kind), Some(var_field), Some(iter_field), Some(body_field)) =
                    (rk, vf, itf, bf)
                {
                    *for_in_rule = Some(ForInMapping {
                        rule_kind,
                        var_field,
                        iter_field,
                        body_field,
                    });
                }
            }
            "group" => {
                if group.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-rule-clause",
                        "duplicate `group(...)` clause in `rules`",
                    ));
                    continue;
                }
                let open_tok = req_token(node, "open-token", "rules.group", grammar, diags);
                let close_tok = req_token(node, "close-token", "rules.group", grammar, diags);
                if let (Some(open_token), Some(close_token)) = (open_tok, close_tok) {
                    *group = Some(GroupMapping {
                        open_token,
                        close_token,
                    });
                }
            }
            other => diags.push(schema_diag(
                "dialect.unknown-rule-clause",
                format!("unknown clause `{other}` inside `rules`"),
            )),
        }
    }
}

fn collect_list_tokens(
    grammar: &GrammarProgram,
    outer_rule: u32,
    items_rule: u32,
    sep_rule: Option<u32>,
) -> HashSet<u32> {
    let mut tokens = collect_direct_rule_tokens(grammar, outer_rule - RULE_KIND_BASE);
    tokens.extend(collect_direct_rule_tokens(grammar, items_rule - RULE_KIND_BASE));
    if let Some(sr) = sep_rule {
        tokens.extend(collect_direct_rule_tokens(grammar, sr - RULE_KIND_BASE));
    }
    tokens
}

fn collect_direct_rule_tokens(grammar: &GrammarProgram, rule_idx: u32) -> HashSet<u32> {
    let mut out = HashSet::new();
    if let Some(rule) = grammar.rules.get(rule_idx as usize) {
        for alt in &rule.alts {
            for step in &alt.steps {
                if let Atom::Tok(tid) | Atom::TokAdjacent(tid) = step.atom {
                    out.insert(grammar.token_kind(tid));
                }
            }
        }
    }
    out
}

fn resolve_rule(
    grammar: &GrammarProgram,
    name: &str,
    ctx: &str,
    diags: &mut Vec<DialectDiagnostic>,
) -> Option<u32> {
    if let Some(idx) = grammar.rules.iter().position(|r| r.name == name) {
        Some(RULE_KIND_BASE + idx as u32)
    } else {
        diags.push(schema_diag(
            "dialect.unknown-rule",
            format!("{ctx}: unknown grammar rule `{name}` in `{}`", grammar.name),
        ));
        None
    }
}

fn resolve_token(
    grammar: &GrammarProgram,
    name: &str,
    ctx: &str,
    diags: &mut Vec<DialectDiagnostic>,
) -> Option<u32> {
    if let Some(idx) = grammar.tokens.iter().position(|t| t.name == name) {
        Some(TOKEN_KIND_BASE + idx as u32)
    } else {
        diags.push(schema_diag(
            "dialect.unknown-token",
            format!(
                "{ctx}: unknown grammar token `{name}` in `{}`",
                grammar.name
            ),
        ));
        None
    }
}

fn resolve_field(
    grammar: &GrammarProgram,
    name: &str,
    ctx: &str,
    diags: &mut Vec<DialectDiagnostic>,
) -> Option<u32> {
    if let Some(fid) = grammar.field_id(name) {
        Some(fid)
    } else {
        diags.push(schema_diag(
            "dialect.unknown-field",
            format!(
                "{ctx}: unknown grammar field `{name}` in `{}`",
                grammar.name
            ),
        ));
        None
    }
}

fn req_rule(
    node: &AtomNode,
    key: &str,
    ctx: &str,
    grammar: &GrammarProgram,
    diags: &mut Vec<DialectDiagnostic>,
) -> Option<u32> {
    let Some(name) = prop_str(node, key) else {
        diags.push(schema_diag(
            "dialect.missing-prop",
            format!("{ctx}: missing required property `{key}`"),
        ));
        return None;
    };
    resolve_rule(grammar, &name, &format!("{ctx}.{key}"), diags)
}

fn opt_rule(
    node: &AtomNode,
    key: &str,
    ctx: &str,
    grammar: &GrammarProgram,
    diags: &mut Vec<DialectDiagnostic>,
) -> Option<u32> {
    prop_str(node, key).and_then(|name| resolve_rule(grammar, &name, &format!("{ctx}.{key}"), diags))
}

fn req_token(
    node: &AtomNode,
    key: &str,
    ctx: &str,
    grammar: &GrammarProgram,
    diags: &mut Vec<DialectDiagnostic>,
) -> Option<u32> {
    let Some(name) = prop_str(node, key) else {
        diags.push(schema_diag(
            "dialect.missing-prop",
            format!("{ctx}: missing required property `{key}`"),
        ));
        return None;
    };
    resolve_token(grammar, &name, &format!("{ctx}.{key}"), diags)
}

fn opt_token(
    node: &AtomNode,
    key: &str,
    ctx: &str,
    grammar: &GrammarProgram,
    diags: &mut Vec<DialectDiagnostic>,
) -> Option<u32> {
    prop_str(node, key)
        .and_then(|name| resolve_token(grammar, &name, &format!("{ctx}.{key}"), diags))
}

fn req_field(
    node: &AtomNode,
    key: &str,
    ctx: &str,
    grammar: &GrammarProgram,
    diags: &mut Vec<DialectDiagnostic>,
) -> Option<u32> {
    let Some(name) = prop_str(node, key) else {
        diags.push(schema_diag(
            "dialect.missing-prop",
            format!("{ctx}: missing required property `{key}`"),
        ));
        return None;
    };
    resolve_field(grammar, &name, &format!("{ctx}.{key}"), diags)
}

fn opt_field(
    node: &AtomNode,
    key: &str,
    ctx: &str,
    grammar: &GrammarProgram,
    diags: &mut Vec<DialectDiagnostic>,
) -> Option<u32> {
    prop_str(node, key)
        .and_then(|name| resolve_field(grammar, &name, &format!("{ctx}.{key}"), diags))
}

fn schema_diag(code: &str, message: impl Into<String>) -> DialectDiagnostic {
    DialectDiagnostic::unspanned(code, "schema", message)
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

fn prop_str_or_pos0(node: &AtomNode, key: &str) -> Option<String> {
    prop_str(node, key).or_else(|| {
        node.args_iter().next().and_then(|(_, v)| match v {
            Value::Str(s) => Some(s.to_string()),
            _ => None,
        })
    })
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
