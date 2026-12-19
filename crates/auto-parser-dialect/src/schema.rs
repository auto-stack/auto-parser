use std::collections::{BTreeMap, HashSet};

use ace_a2x_core::target::Family;
use ace_core::source::ast::{BinOp, TypeWord, UnaryOp};
use ace_core::source::SourceProfile;
use ace_syntax_runtime::program::{Atom, GrammarProgram, RULE_KIND_BASE, TOKEN_KIND_BASE};
use auto_atom::{Atom as AtomDoc, AtomParser};
use auto_val::{Kid, Node as AtomNode, Value};
use serde::Serialize;

use crate::error::{DialectDiagnostic, DialectError, Result};

/// Supported dialect profiles across Phase 3A, 3B, and 4B.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialectProfile {
    ScalarI32,
    Text,
    Record,
    TextRecord,
    Collections,
    Auto,
}

impl DialectProfile {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "scalar-i32" => Some(Self::ScalarI32),
            "text" => Some(Self::Text),
            "record" => Some(Self::Record),
            "text-record" => Some(Self::TextRecord),
            "collections" => Some(Self::Collections),
            "auto" => Some(Self::Auto),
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
            Self::Auto => "auto",
        }
    }

    pub fn source_profile(self) -> SourceProfile {
        match self {
            Self::ScalarI32 => SourceProfile::Scalar,
            Self::Text => SourceProfile::Text,
            Self::Record => SourceProfile::Record,
            Self::TextRecord => SourceProfile::TextRecord,
            Self::Collections => SourceProfile::Collections,
            Self::Auto => SourceProfile::Auto,
        }
    }

    pub fn a2x_family(self) -> Family {
        match self {
            Self::ScalarI32 => Family::Scalar,
            Self::Text | Self::Record | Self::TextRecord => Family::RecordText,
            Self::Collections | Self::Auto => Family::Collections,
        }
    }

    pub fn allows_text(self) -> bool {
        matches!(
            self,
            Self::Text | Self::TextRecord | Self::Collections | Self::Auto
        )
    }

    pub fn allows_records(self) -> bool {
        matches!(
            self,
            Self::Record | Self::TextRecord | Self::Collections | Self::Auto
        )
    }

    pub fn allows_collections(self) -> bool {
        matches!(self, Self::Collections | Self::Auto)
    }

    pub fn allows_auto(self) -> bool {
        matches!(self, Self::Auto)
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
    // v2 / Auto wide numeric, float & void types
    I8,
    U8,
    U32,
    I64,
    U64,
    F32,
    F64,
    Void,
}

impl DialectType {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "int" | "i32" => Some(Self::Int),
            "bool" => Some(Self::Bool),
            "str" => Some(Self::Str),
            "Str" => Some(Self::StrOwned),
            "char" => Some(Self::Char),
            "i8" => Some(Self::I8),
            "u8" | "byte" => Some(Self::U8),
            "u32" | "uint" => Some(Self::U32),
            "i64" => Some(Self::I64),
            "u64" => Some(Self::U64),
            "f32" | "float" => Some(Self::F32),
            "f64" | "double" => Some(Self::F64),
            "void" => Some(Self::Void),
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
            Self::I8 => "i8",
            Self::U8 => "u8",
            Self::U32 => "u32",
            Self::I64 => "i64",
            Self::U64 => "u64",
            Self::F32 => "f32",
            Self::F64 => "f64",
            Self::Void => "void",
        }
    }

    pub fn is_text_type(self) -> bool {
        matches!(self, Self::Str | Self::StrOwned | Self::Char)
    }

    pub fn is_auto_only(self) -> bool {
        matches!(
            self,
            Self::I8
                | Self::U8
                | Self::U32
                | Self::I64
                | Self::U64
                | Self::F32
                | Self::F64
                | Self::Void
        )
    }

    pub fn to_type_word(self) -> TypeWord {
        match self {
            Self::Int => TypeWord::Int,
            Self::Bool => TypeWord::Bool,
            Self::Str => TypeWord::Str,
            Self::StrOwned => TypeWord::StrOwned,
            Self::Char => TypeWord::Char,
            Self::I8 => TypeWord::I8,
            Self::U8 => TypeWord::U8,
            Self::U32 => TypeWord::U32,
            Self::I64 => TypeWord::I64,
            Self::U64 => TypeWord::U64,
            Self::F32 => TypeWord::Float,
            Self::F64 => TypeWord::F64,
            Self::Void => TypeWord::Void,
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
    BitAnd,
    BitOr,
    BitXor,
    NullCoalesce,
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
            "bitand" => Some(Self::BitAnd),
            "bitor" => Some(Self::BitOr),
            "bitxor" => Some(Self::BitXor),
            "null-coalesce" => Some(Self::NullCoalesce),
            "assign" => Some(Self::Assign),
            _ => None,
        }
    }

    pub fn is_auto_only(self) -> bool {
        matches!(
            self,
            Self::BitAnd | Self::BitOr | Self::BitXor | Self::NullCoalesce
        )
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
            Self::BitAnd => Some(BinOp::BitAnd),
            Self::BitOr => Some(BinOp::BitOr),
            Self::BitXor => Some(BinOp::BitXor),
            Self::NullCoalesce => Some(BinOp::NullCoalesce),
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
    /// Optional postfix index access (`receiver[idx]`, v2 / Auto).
    pub index_rule: Option<u32>,
    pub index_field: Option<u32>,
    /// Optional postfix error propagation (`.?` / `.?(fallback)`, v2 / Auto).
    pub propagate_rule: Option<u32>,
    pub propagate_fallback_field: Option<u32>,
    /// Punctuation tokens inside call-args / args-list (`(`, `)`, `,`).
    pub arg_punct_tokens: HashSet<u32>,
}

#[derive(Debug, Clone)]
pub struct EnumMapping {
    pub rule_kind: u32,
    pub name_field: u32,
    pub arm_rule: u32,
    pub arm_name_field: u32,
    pub arm_payload_rule: Option<u32>,
    pub arm_payload_field: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct ConstMapping {
    pub rule_kind: u32,
    pub name_field: u32,
    pub value_field: u32,
    pub type_rule: Option<u32>,
    pub type_field: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct IsMatchMapping {
    pub rule_kind: u32,
    pub scrutinee_field: u32,
    pub arm_rule: u32,
    pub arm_pat_field: u32,
    pub arm_qual_field: Option<u32>,
    pub arm_bind_field: Option<u32>,
    pub arm_body_field: u32,
    pub else_token: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct ClosureMapping {
    pub rule_kind: u32,
    pub params_field: u32,
    pub ret_type_rule: Option<u32>,
    pub ret_type_field: Option<u32>,
    pub body_field: u32,
}

#[derive(Debug, Clone)]
pub struct IndexAssignMapping {
    pub rule_kind: u32,
    pub base_field: u32,
    pub index_field: u32,
    pub value_field: u32,
}

#[derive(Debug, Clone)]
pub struct TryMapping {
    pub rule_kind: u32,
    pub body_field: u32,
    pub catch_rule: Option<u32>,
    pub catch_var_field: Option<u32>,
    pub catch_body_field: Option<u32>,
    pub finally_rule: Option<u32>,
    pub finally_body_field: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct DomainRowSpec {
    pub rule_kind: u32,
    pub role: String,
    pub name_field: Option<u32>,
    pub spelling_field: Option<u32>,
    pub aux_field: Option<u32>,
    pub type_rule: Option<u32>,
    pub type_field: Option<u32>,
    pub value_field: Option<u32>,
    pub params_field: Option<u32>,
    pub ret_type_rule: Option<u32>,
    pub ret_type_field: Option<u32>,
    pub body_field: Option<u32>,
}

#[derive(Debug, Clone)]
pub enum DomainTemplateOp {
    StateRecord { from_role: String, suffix: String },
    HandlerFn { from_role: String, prefix: String },
    EvalFn { from_role: String, prefix: String },
}

#[derive(Debug, Clone)]
pub enum DomainDesugarSpec {
    Template {
        rule_kind: u32,
        ops: Vec<DomainTemplateOp>,
    },
    CteAbc {
        rule_kind: u32,
        plugin: String,
        entry: String,
        max_steps: u64,
    },
}

#[derive(Debug, Clone)]
pub struct DomainMapping {
    pub id: String,
    pub hidden_prefix: String,
    pub rows: Vec<DomainRowSpec>,
    pub desugars: Vec<DomainDesugarSpec>,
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

/// Kind of top-level incremental unit declaration (`dialect-schema/2` `units` section).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DialectUnitKind {
    Fn,
    Record,
    Enum,
    Const,
    Domain,
}

impl DialectUnitKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "fn" => Some(Self::Fn),
            "record" | "type" => Some(Self::Record),
            "enum" => Some(Self::Enum),
            "const" => Some(Self::Const),
            "domain" => Some(Self::Domain),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fn => "fn",
            Self::Record => "record",
            Self::Enum => "enum",
            Self::Const => "const",
            Self::Domain => "domain",
        }
    }
}

/// Host `pilot-decls` specification for AOT generation of `auto-lang` declaration projectors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PilotFileModeSpec {
    pub rule_name: String,
    pub rule_kind: u32,
    pub mode_field_name: String,
    pub mode_field: u32,
    pub slot_rule_name: Option<String>,
    pub slot_rule_kind: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PilotRetiredDeclSpec {
    pub rule_name: String,
    pub rule_kind: u32,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PilotExternTypeSpec {
    pub rule_name: String,
    pub rule_kind: u32,
    pub kw_field_name: String,
    pub kw_field: u32,
    pub name_field_name: String,
    pub name_field: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PilotUseForeignSpec {
    pub rule_name: String,
    pub rule_kind: u32,
    pub kw_field_name: String,
    pub kw_field: u32,
    pub lang_field_name: String,
    pub lang_field: u32,
    pub provider_field_name: String,
    pub provider_field: u32,
    pub allowed_langs: Vec<String>,
    pub strip_angle_brackets: bool,
    pub err_code: String,
    pub err_template: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PilotUsePySpec {
    pub rule_name: String,
    pub rule_kind: u32,
    pub kw_field_name: String,
    pub kw_field: u32,
    pub lang_field_name: String,
    pub lang_field: u32,
    pub mod_head_field_name: String,
    pub mod_head_field: u32,
    pub mod_tail_rule_name: String,
    pub mod_tail_rule_kind: u32,
    pub mod_seg_field_name: String,
    pub mod_seg_field: u32,
    pub member_head_field_name: String,
    pub member_head_field: u32,
    pub member_tail_rule_name: String,
    pub member_tail_rule_kind: u32,
    pub member_field_name: String,
    pub member_field: u32,
    pub member_name_fields: Vec<String>,
    pub member_name_field_ids: Vec<u32>,
    pub err_code: String,
    pub err_template: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PilotDeclsMapping {
    pub file_mode: Option<PilotFileModeSpec>,
    pub retired_decls: Vec<PilotRetiredDeclSpec>,
    pub extern_type: Option<PilotExternTypeSpec>,
    pub use_foreigns: Vec<PilotUseForeignSpec>,
    pub use_py: Option<PilotUsePySpec>,
}

/// Wave 1 `use-decl` mapping (module import declaration).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseDeclMapping {
    pub rule: u32,
    pub rule_name: String,
    pub path_field: Option<u32>,
    pub alias_field: Option<u32>,
    pub items_rule: Option<u32>,
    pub wildcard_token: Option<u32>,
}

/// Wave 1 `type-alias` mapping (`type Name = Target`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeAliasMapping {
    pub rule: u32,
    pub rule_name: String,
    pub name_field: u32,
    pub type_rule: Option<u32>,
    pub type_field: Option<u32>,
}

/// Wave 1 `spec-decl` mapping (`spec Name { ... }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecDeclMapping {
    pub rule: u32,
    pub rule_name: String,
    pub name_field: u32,
    pub method_rule: Option<u32>,
}

/// Wave 1 `ext-decl` mapping (`ext Target (as Spec)? { ... }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtDeclMapping {
    pub rule: u32,
    pub rule_name: String,
    pub target_field: Option<u32>,
    pub target_rule: Option<u32>,
    pub spec_field: Option<u32>,
    pub method_rule: Option<u32>,
}

/// Wave 1 `decl-attr` mapping (`@attr(...)` attached to declarations).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclAttrMapping {
    pub rule: u32,
    pub rule_name: String,
    pub name_field: Option<u32>,
    pub arg_rule: Option<u32>,
    pub targets: Vec<String>,
}

/// Optional container for Wave 1 core declaration mappings (`wave1-decls { ... }`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Wave1DeclsMapping {
    pub use_decl: Option<UseDeclMapping>,
    pub type_alias: Option<TypeAliasMapping>,
    pub spec_decl: Option<SpecDeclMapping>,
    pub ext_decl: Option<ExtDeclMapping>,
    pub decl_attr: Option<DeclAttrMapping>,
}

impl Wave1DeclsMapping {
    pub fn count(&self) -> usize {
        self.use_decl.is_some() as usize
            + self.type_alias.is_some() as usize
            + self.spec_decl.is_some() as usize
            + self.ext_decl.is_some() as usize
            + self.decl_attr.is_some() as usize
    }
}

/// Declarative first-diagnostic rule (`diag-rules { diag(...) }`) with stable 1-based ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagRuleSpec {
    pub id: u32,
    pub on_rule: Option<u32>,
    pub on_token: Option<u32>,
    pub missing_field: Option<u32>,
    pub stage: String,
    pub code: String,
    pub message: String,
}

/// Incremental unit boundary specification declared under `units { unit(...) }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitDeclSpec {
    pub rule_kind: u32,
    pub kind: DialectUnitKind,
    pub name_field: u32,
    pub sig_fields: Vec<u32>,
    pub body_field: Option<u32>,
}

fn is_zero(v: &usize) -> bool {
    *v == 0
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain_id: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unit_count: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub wave1_decl_count: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub diag_rule_count: usize,
}

/// Compiled, fail-closed `dialect-schema/1` or `dialect-schema/2` program bound to a `GrammarProgram`.
#[derive(Debug, Clone)]
pub struct DialectProgram {
    pub version: u32,
    pub grammar_name: String,
    pub grammar_id: String,
    pub profile: String,
    pub profile_kind: DialectProfile,
    pub overlay: bool,
    pub entry: String,
    pub default_type: DialectType,
    pub implicit_var_on_assign: bool,
    pub unwrap_rules: HashSet<u32>,
    pub type_aliases: BTreeMap<String, DialectType>,
    pub binops: BTreeMap<u32, DialectBinOp>,
    pub record_rule: Option<RecordMapping>,
    pub enum_rule: Option<EnumMapping>,
    pub const_rule: Option<ConstMapping>,
    pub fn_rule: Option<FnMapping>,
    pub param_list_rule: Option<ParamListMapping>,
    pub block_rule: Option<u32>,
    pub block_skip_tokens: HashSet<u32>,
    pub top_skip_tokens: HashSet<u32>,
    pub let_rule: Option<LetMapping>,
    pub assign_rule: Option<AssignMapping>,
    pub index_assign_rule: Option<IndexAssignMapping>,
    pub if_rule: Option<IfMapping>,
    pub while_rule: Option<WhileMapping>,
    pub for_in_rule: Option<ForInMapping>,
    pub is_match_rule: Option<IsMatchMapping>,
    pub try_rule: Option<TryMapping>,
    pub closure_rule: Option<ClosureMapping>,
    pub return_rule: Option<ReturnMapping>,
    pub expr_stmt_rule: Option<u32>,
    pub noop_rules: HashSet<u32>,
    pub int_lit_tokens: HashSet<u32>,
    pub float_lit_tokens: HashSet<u32>,
    pub str_lit_tokens: HashSet<u32>,
    pub bool_true_tokens: HashSet<u32>,
    pub bool_false_tokens: HashSet<u32>,
    pub list_lit_rule: Option<ListLitMapping>,
    pub unary_rules: BTreeMap<u32, UnaryMapping>,
    pub call_or_var_rules: BTreeMap<u32, CallOrVarMapping>,
    pub group: Option<GroupMapping>,
    pub domain: Option<DomainMapping>,
    pub units: Vec<UnitDeclSpec>,
    pub pilot_decls: Option<PilotDeclsMapping>,
    pub wave1_decls: Option<Wave1DeclsMapping>,
    pub diag_rules: Vec<DiagRuleSpec>,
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
            domain_id: self.domain.as_ref().map(|d| d.id.clone()),
            unit_count: self.units.len(),
            wave1_decl_count: self.wave1_decls.as_ref().map_or(0, Wave1DeclsMapping::count),
            diag_rule_count: self.diag_rules.len(),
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
        Some(2) => 2u32,
        Some(other) => {
            diags.push(schema_diag(
                "dialect.unsupported-version",
                format!("unsupported dialect schema version `{other}` (expected 1 or 2)"),
            ));
            0u32
        }
        None => {
            diags.push(schema_diag(
                "dialect.missing-version",
                "missing required `version: 1` or `version: 2` attribute on `dialect` root",
            ));
            0u32
        }
    };

    let overlay = prop_bool(root, "overlay").unwrap_or(false);
    if overlay && version < 2 {
        diags.push(schema_diag(
            "dialect.requires-v2",
            "`overlay: true` requires `dialect(version: 2, ...)`",
        ));
    }

    if let Some(declared_grammar) = prop_str(root, "grammar") {
        let matches = declared_grammar == grammar.name
            || (overlay && grammar.name.starts_with(&format!("{declared_grammar}+")));
        if !matches {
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
            Some(kind) => {
                if kind == DialectProfile::Auto && version < 2 {
                    diags.push(schema_diag(
                        "dialect.requires-v2",
                        "`profile: \"auto\"` requires `dialect(version: 2, ...)`",
                    ));
                }
                (p, kind)
            }
            None => {
                diags.push(schema_diag(
                    "dialect.unsupported-profile",
                    format!(
                        "unsupported dialect profile `{p}` (expected `scalar-i32`, `text`, `record`, `text-record`, `collections`, or `auto`)"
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
                if dt.is_auto_only() && !profile_kind.allows_auto() {
                    diags.push(schema_diag(
                        "dialect.type-outside-profile",
                        format!(
                            "`default-type: \"{raw}\"` requires `profile: \"auto\"`"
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
    if profile_kind.allows_auto() {
        type_aliases.insert("i8".to_string(), DialectType::I8);
        type_aliases.insert("u8".to_string(), DialectType::U8);
        type_aliases.insert("byte".to_string(), DialectType::U8);
        type_aliases.insert("u32".to_string(), DialectType::U32);
        type_aliases.insert("uint".to_string(), DialectType::U32);
        type_aliases.insert("i64".to_string(), DialectType::I64);
        type_aliases.insert("u64".to_string(), DialectType::U64);
        type_aliases.insert("f32".to_string(), DialectType::F32);
        type_aliases.insert("float".to_string(), DialectType::F32);
        type_aliases.insert("f64".to_string(), DialectType::F64);
        type_aliases.insert("double".to_string(), DialectType::F64);
        type_aliases.insert("void".to_string(), DialectType::Void);
    }

    let mut binops: BTreeMap<u32, DialectBinOp> = BTreeMap::new();
    let mut record_rule: Option<RecordMapping> = None;
    let mut enum_rule: Option<EnumMapping> = None;
    let mut const_rule: Option<ConstMapping> = None;
    let mut fn_rule: Option<FnMapping> = None;
    let mut param_list_rule: Option<ParamListMapping> = None;
    let mut block_rule: Option<u32> = None;
    let mut let_rule: Option<LetMapping> = None;
    let mut assign_rule: Option<AssignMapping> = None;
    let mut index_assign_rule: Option<IndexAssignMapping> = None;
    let mut if_rule: Option<IfMapping> = None;
    let mut while_rule: Option<WhileMapping> = None;
    let mut for_in_rule: Option<ForInMapping> = None;
    let mut is_match_rule: Option<IsMatchMapping> = None;
    let mut try_rule: Option<TryMapping> = None;
    let mut closure_rule: Option<ClosureMapping> = None;
    let mut return_rule: Option<ReturnMapping> = None;
    let mut expr_stmt_rule: Option<u32> = None;
    let mut noop_rules = HashSet::new();
    let mut int_lit_tokens = HashSet::new();
    let mut float_lit_tokens = HashSet::new();
    let mut str_lit_tokens = HashSet::new();
    let mut bool_true_tokens = HashSet::new();
    let mut bool_false_tokens = HashSet::new();
    let mut list_lit_rule: Option<ListLitMapping> = None;
    let mut unary_rules = BTreeMap::new();
    let mut call_or_var_rules = BTreeMap::new();
    let mut group: Option<GroupMapping> = None;
    let mut domain: Option<DomainMapping> = None;
    let mut units: Vec<UnitDeclSpec> = Vec::new();
    let mut pilot_decls: Option<PilotDeclsMapping> = None;
    let mut wave1_decls: Option<Wave1DeclsMapping> = None;
    let mut diag_rules: Vec<DiagRuleSpec> = Vec::new();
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
            "binops" => {
                parse_binops_section(section, grammar, profile_kind, &mut binops, &mut diags);
            }
            "domain" => {
                if version < 2 {
                    diags.push(schema_diag(
                        "dialect.requires-v2",
                        "`domain` section requires `dialect(version: 2, ...)`",
                    ));
                } else if domain.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-section",
                        "duplicate `domain` section",
                    ));
                } else {
                    domain = parse_domain_section(section, grammar, &mut diags);
                }
            }
            "units" => {
                if version < 2 {
                    diags.push(schema_diag(
                        "dialect.requires-v2",
                        "`units` section requires `dialect(version: 2, ...)`",
                    ));
                } else {
                    parse_units_section(section, grammar, &mut units, &mut diags);
                }
            }
            "pilot-decls" => {
                if version < 2 {
                    diags.push(schema_diag(
                        "dialect.requires-v2",
                        "`pilot-decls` section requires `dialect(version: 2, ...)`",
                    ));
                } else if pilot_decls.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-section",
                        "duplicate `pilot-decls` section",
                    ));
                } else {
                    pilot_decls = parse_pilot_decls_section(section, grammar, &mut diags);
                }
            }
            "wave1-decls" => {
                if version < 2 {
                    diags.push(schema_diag(
                        "dialect.requires-v2",
                        "`wave1-decls` section requires `dialect(version: 2, ...)`",
                    ));
                } else if wave1_decls.is_some() {
                    diags.push(schema_diag(
                        "dialect.duplicate-section",
                        "duplicate `wave1-decls` section",
                    ));
                } else {
                    wave1_decls = parse_wave1_decls_section(section, grammar, &mut diags);
                }
            }
            "diag-rules" => {
                if version < 2 {
                    diags.push(schema_diag(
                        "dialect.requires-v2",
                        "`diag-rules` section requires `dialect(version: 2, ...)`",
                    ));
                } else {
                    parse_diag_rules_section(section, grammar, &mut diag_rules, &mut diags);
                }
            }
            "rules" => parse_rules_section(
                section,
                grammar,
                profile_kind,
                version,
                &mut record_rule,
                &mut enum_rule,
                &mut const_rule,
                &mut fn_rule,
                &mut param_list_rule,
                &mut block_rule,
                &mut let_rule,
                &mut assign_rule,
                &mut index_assign_rule,
                &mut if_rule,
                &mut while_rule,
                &mut for_in_rule,
                &mut is_match_rule,
                &mut try_rule,
                &mut closure_rule,
                &mut return_rule,
                &mut expr_stmt_rule,
                &mut noop_rules,
                &mut int_lit_tokens,
                &mut float_lit_tokens,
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
                    "unknown section `{other}` in `dialect` (expected `unwrap`, `types`, `binops`, `rules`, `domain`, `units`, `pilot-decls`, `wave1-decls`, or `diag-rules`)"
                ),
            )),
        }
    }

    let is_domain_only = domain.is_some() && fn_rule.is_none();
    let is_pilot_only = pilot_decls.is_some() && fn_rule.is_none();
    let is_wave1_only = wave1_decls.is_some() && fn_rule.is_none();
    let is_diag_only = !diag_rules.is_empty() && fn_rule.is_none();
    if !is_domain_only && !is_pilot_only && !is_wave1_only && !is_diag_only {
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
    }

    if !diags.is_empty() {
        return Err(DialectError::Schema(diags));
    }

    let mut top_skip_tokens = collect_direct_rule_tokens(grammar, grammar.start);
    let mut block_skip_tokens = if let Some(br) = block_rule {
        collect_direct_rule_tokens(grammar, br - RULE_KIND_BASE)
    } else {
        HashSet::new()
    };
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
        overlay,
        entry,
        default_type,
        implicit_var_on_assign,
        unwrap_rules,
        type_aliases,
        binops,
        record_rule,
        enum_rule,
        const_rule,
        fn_rule,
        param_list_rule,
        block_rule,
        block_skip_tokens,
        top_skip_tokens,
        let_rule,
        assign_rule,
        index_assign_rule,
        if_rule,
        while_rule,
        for_in_rule,
        is_match_rule,
        try_rule,
        closure_rule,
        return_rule,
        expr_stmt_rule,
        noop_rules,
        int_lit_tokens,
        float_lit_tokens,
        str_lit_tokens,
        bool_true_tokens,
        bool_false_tokens,
        list_lit_rule,
        unary_rules,
        call_or_var_rules,
        group,
        domain,
        units,
        pilot_decls,
        wave1_decls,
        diag_rules,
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
                } else if dt.is_auto_only() && !profile_kind.allows_auto() {
                    diags.push(schema_diag(
                        "dialect.type-outside-profile",
                        format!(
                            "type target `{to_raw}` in `types.map` requires `profile: \"auto\"`"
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
    profile_kind: DialectProfile,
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
        } else if op.is_some_and(|o| o.is_auto_only()) && !profile_kind.allows_auto() {
            diags.push(schema_diag(
                "dialect.op-outside-profile",
                format!("operator `{to_raw}` requires `profile: \"auto\"`"),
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

fn parse_domain_section(
    section: &AtomNode,
    grammar: &GrammarProgram,
    diags: &mut Vec<DialectDiagnostic>,
) -> Option<DomainMapping> {
    let id = prop_str(section, "id").unwrap_or_default();
    if id.trim().is_empty() {
        diags.push(schema_diag(
            "dialect.domain-missing-id",
            "`domain` section requires non-empty `id: \"...\"`",
        ));
    }
    let hidden_prefix =
        prop_str(section, "hidden-prefix").unwrap_or_else(|| "__dom_".to_string());
    let mut rows = Vec::new();
    let mut desugars = Vec::new();

    for (_k, kid) in section.kids_iter() {
        let Kid::Node(child_box) = kid else {
            continue;
        };
        let child = child_box.as_ref();
        match child.name.as_str() {
            "structure" => {
                for (_k2, k2) in child.kids_iter() {
                    let Kid::Node(rn_box) = k2 else {
                        continue;
                    };
                    let rn = rn_box.as_ref();
                    if rn.name.as_str() != "row" {
                        diags.push(schema_diag(
                            "dialect.domain-unknown-structure-entry",
                            format!("unknown entry `{}` in `domain.structure` (expected `row`)", rn.name),
                        ));
                        continue;
                    }
                    let rk = req_rule(rn, "rule", "domain.structure.row", grammar, diags);
                    let role = prop_str(rn, "role").unwrap_or_default();
                    if role.trim().is_empty() {
                        diags.push(schema_diag(
                            "dialect.domain-missing-role",
                            "`domain.structure.row` requires non-empty `role`",
                        ));
                    }
                    let name_field = opt_field(rn, "name", "domain.structure.row", grammar, diags);
                    let spelling_field =
                        opt_field(rn, "spelling", "domain.structure.row", grammar, diags);
                    let aux_field = opt_field(rn, "aux", "domain.structure.row", grammar, diags);
                    let type_rule =
                        opt_rule(rn, "type-rule", "domain.structure.row", grammar, diags);
                    let type_field =
                        opt_field(rn, "type-field", "domain.structure.row", grammar, diags);
                    let value_field = opt_field(rn, "value", "domain.structure.row", grammar, diags);
                    let params_field =
                        opt_field(rn, "params", "domain.structure.row", grammar, diags);
                    let ret_type_rule =
                        opt_rule(rn, "ret-rule", "domain.structure.row", grammar, diags);
                    let ret_type_field =
                        opt_field(rn, "ret-field", "domain.structure.row", grammar, diags);
                    let body_field = opt_field(rn, "body", "domain.structure.row", grammar, diags);
                    if let Some(rule_kind) = rk {
                        rows.push(DomainRowSpec {
                            rule_kind,
                            role,
                            name_field,
                            spelling_field,
                            aux_field,
                            type_rule,
                            type_field,
                            value_field,
                            params_field,
                            ret_type_rule,
                            ret_type_field,
                            body_field,
                        });
                    }
                }
            }
            "desugar" => {
                let mode = prop_str(child, "mode").unwrap_or_default();
                let rk = req_rule(child, "rule", "domain.desugar", grammar, diags);
                match mode.as_str() {
                    "template" => {
                        let mut ops = Vec::new();
                        for (_k2, k2) in child.kids_iter() {
                            let Kid::Node(op_box) = k2 else {
                                continue;
                            };
                            let op = op_box.as_ref();
                            match op.name.as_str() {
                                "state-record" => {
                                    let from_role = prop_str(op, "from-role")
                                        .unwrap_or_else(|| "field".to_string());
                                    let suffix = prop_str(op, "suffix")
                                        .unwrap_or_else(|| "State".to_string());
                                    ops.push(DomainTemplateOp::StateRecord { from_role, suffix });
                                }
                                "handler-fn" => {
                                    let from_role = prop_str(op, "from-role")
                                        .unwrap_or_else(|| "handler".to_string());
                                    let prefix = prop_str(op, "prefix")
                                        .unwrap_or_else(|| "on_".to_string());
                                    ops.push(DomainTemplateOp::HandlerFn { from_role, prefix });
                                }
                                "eval-fn" => {
                                    let from_role = prop_str(op, "from-role")
                                        .unwrap_or_else(|| "widget".to_string());
                                    let prefix = prop_str(op, "prefix")
                                        .unwrap_or_else(|| format!("{hidden_prefix}eval_"));
                                    ops.push(DomainTemplateOp::EvalFn { from_role, prefix });
                                }
                                other => diags.push(schema_diag(
                                    "dialect.domain-unknown-template-op",
                                    format!("unknown template op `{other}` in `domain.desugar`"),
                                )),
                            }
                        }
                        if let Some(rule_kind) = rk {
                            desugars.push(DomainDesugarSpec::Template { rule_kind, ops });
                        }
                    }
                    "cte-abc" => {
                        let plugin = prop_str(child, "plugin").unwrap_or_default();
                        if plugin.trim().is_empty() {
                            diags.push(schema_diag(
                                "dialect.domain-missing-plugin",
                                "`domain.desugar(mode: \"cte-abc\")` requires `plugin: \"<file.abc>\"`",
                            ));
                        }
                        let entry = prop_str(child, "entry")
                            .unwrap_or_else(|| "lower_dialect".to_string());
                        let max_steps = prop_int(child, "max-steps")
                            .filter(|&v| v > 0)
                            .unwrap_or(100_000) as u64;
                        if let Some(rule_kind) = rk {
                            desugars.push(DomainDesugarSpec::CteAbc {
                                rule_kind,
                                plugin,
                                entry,
                                max_steps,
                            });
                        }
                    }
                    other => diags.push(schema_diag(
                        "dialect.domain-unknown-mode",
                        format!(
                            "unknown `domain.desugar` mode `{other}` (expected `template` or `cte-abc`)"
                        ),
                    )),
                }
            }
            other => diags.push(schema_diag(
                "dialect.domain-unknown-section",
                format!(
                    "unknown section `{other}` in `domain` (expected `structure` or `desugar`)"
                ),
            )),
        }
    }

    Some(DomainMapping {
        id,
        hidden_prefix,
        rows,
        desugars,
    })
}

#[allow(clippy::too_many_arguments)]
fn parse_rules_section(
    section: &AtomNode,
    grammar: &GrammarProgram,
    profile_kind: DialectProfile,
    version: u32,
    record_rule: &mut Option<RecordMapping>,
    enum_rule: &mut Option<EnumMapping>,
    const_rule: &mut Option<ConstMapping>,
    fn_rule: &mut Option<FnMapping>,
    param_list_rule: &mut Option<ParamListMapping>,
    block_rule: &mut Option<u32>,
    let_rule: &mut Option<LetMapping>,
    assign_rule: &mut Option<AssignMapping>,
    index_assign_rule: &mut Option<IndexAssignMapping>,
    if_rule: &mut Option<IfMapping>,
    while_rule: &mut Option<WhileMapping>,
    for_in_rule: &mut Option<ForInMapping>,
    is_match_rule: &mut Option<IsMatchMapping>,
    try_rule: &mut Option<TryMapping>,
    closure_rule: &mut Option<ClosureMapping>,
    return_rule: &mut Option<ReturnMapping>,
    expr_stmt_rule: &mut Option<u32>,
    noop_rules: &mut HashSet<u32>,
    int_lit_tokens: &mut HashSet<u32>,
    float_lit_tokens: &mut HashSet<u32>,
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
                let index_rule = opt_rule(node, "index-rule", "rules.call-or-var", grammar, diags);
                let index_field =
                    opt_field(node, "index-field", "rules.call-or-var", grammar, diags);
                let propagate_rule =
                    opt_rule(node, "propagate-rule", "rules.call-or-var", grammar, diags);
                let propagate_fallback_field = opt_field(
                    node,
                    "propagate-fallback-field",
                    "rules.call-or-var",
                    grammar,
                    diags,
                );
                if (index_rule.is_some() || propagate_rule.is_some()) && !profile_kind.allows_auto()
                {
                    diags.push(schema_diag(
                        "dialect.clause-outside-profile",
                        "`index-rule` / `propagate-rule` in `call-or-var` require `profile: \"auto\"`",
                    ));
                }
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
                                index_rule,
                                index_field,
                                propagate_rule,
                                propagate_fallback_field,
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
            "float-lit" => {
                if version < 2 || !profile_kind.allows_auto() {
                    diags.push(schema_diag(
                        "dialect.clause-outside-profile",
                        "`float-lit(...)` requires `version: 2` and `profile: \"auto\"`",
                    ));
                    continue;
                }
                if let Some(tk) = req_token(node, "token", "rules.float-lit", grammar, diags) {
                    float_lit_tokens.insert(tk);
                }
            }
            "enum" => {
                if version < 2 || !profile_kind.allows_auto() {
                    diags.push(schema_diag(
                        "dialect.clause-outside-profile",
                        "`enum(...)` requires `version: 2` and `profile: \"auto\"`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.enum", grammar, diags);
                let nf = req_field(node, "name", "rules.enum", grammar, diags);
                let ar = req_rule(node, "arm-rule", "rules.enum", grammar, diags);
                let anf = req_field(node, "arm-name", "rules.enum", grammar, diags);
                let apr = opt_rule(node, "arm-payload-rule", "rules.enum", grammar, diags);
                let apf = opt_field(node, "arm-payload-field", "rules.enum", grammar, diags);
                if let (Some(rule_kind), Some(name_field), Some(arm_rule), Some(arm_name_field)) =
                    (rk, nf, ar, anf)
                {
                    *enum_rule = Some(EnumMapping {
                        rule_kind,
                        name_field,
                        arm_rule,
                        arm_name_field,
                        arm_payload_rule: apr,
                        arm_payload_field: apf,
                    });
                }
            }
            "const-decl" => {
                if version < 2 || !profile_kind.allows_auto() {
                    diags.push(schema_diag(
                        "dialect.clause-outside-profile",
                        "`const-decl(...)` requires `version: 2` and `profile: \"auto\"`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.const-decl", grammar, diags);
                let nf = req_field(node, "name", "rules.const-decl", grammar, diags);
                let vf = req_field(node, "value", "rules.const-decl", grammar, diags);
                let tr = opt_rule(node, "type-rule", "rules.const-decl", grammar, diags);
                let tf = opt_field(node, "type-field", "rules.const-decl", grammar, diags);
                if let (Some(rule_kind), Some(name_field), Some(value_field)) = (rk, nf, vf) {
                    *const_rule = Some(ConstMapping {
                        rule_kind,
                        name_field,
                        value_field,
                        type_rule: tr,
                        type_field: tf,
                    });
                }
            }
            "is-match" => {
                if version < 2 || !profile_kind.allows_auto() {
                    diags.push(schema_diag(
                        "dialect.clause-outside-profile",
                        "`is-match(...)` requires `version: 2` and `profile: \"auto\"`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.is-match", grammar, diags);
                let sf = req_field(node, "scrutinee", "rules.is-match", grammar, diags);
                let ar = req_rule(node, "arm-rule", "rules.is-match", grammar, diags);
                let apf = req_field(node, "arm-pat", "rules.is-match", grammar, diags);
                let aqf = opt_field(node, "arm-qual", "rules.is-match", grammar, diags);
                let abf = opt_field(node, "arm-bind", "rules.is-match", grammar, diags);
                let abody = req_field(node, "arm-body", "rules.is-match", grammar, diags);
                let et = opt_token(node, "else-token", "rules.is-match", grammar, diags);
                if let (
                    Some(rule_kind),
                    Some(scrutinee_field),
                    Some(arm_rule),
                    Some(arm_pat_field),
                    Some(arm_body_field),
                ) = (rk, sf, ar, apf, abody)
                {
                    *is_match_rule = Some(IsMatchMapping {
                        rule_kind,
                        scrutinee_field,
                        arm_rule,
                        arm_pat_field,
                        arm_qual_field: aqf,
                        arm_bind_field: abf,
                        arm_body_field,
                        else_token: et,
                    });
                }
            }
            "closure" => {
                if version < 2 || !profile_kind.allows_auto() {
                    diags.push(schema_diag(
                        "dialect.clause-outside-profile",
                        "`closure(...)` requires `version: 2` and `profile: \"auto\"`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.closure", grammar, diags);
                let pf = req_field(node, "params", "rules.closure", grammar, diags);
                let rtr = opt_rule(node, "ret-type-rule", "rules.closure", grammar, diags);
                let rtf = opt_field(node, "ret-type-field", "rules.closure", grammar, diags);
                let bf = req_field(node, "body", "rules.closure", grammar, diags);
                if let (Some(rule_kind), Some(params_field), Some(body_field)) = (rk, pf, bf) {
                    *closure_rule = Some(ClosureMapping {
                        rule_kind,
                        params_field,
                        ret_type_rule: rtr,
                        ret_type_field: rtf,
                        body_field,
                    });
                }
            }
            "index-assign" => {
                if version < 2 || !profile_kind.allows_auto() {
                    diags.push(schema_diag(
                        "dialect.clause-outside-profile",
                        "`index-assign(...)` requires `version: 2` and `profile: \"auto\"`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.index-assign", grammar, diags);
                let bf = req_field(node, "base", "rules.index-assign", grammar, diags);
                let ix = req_field(node, "index", "rules.index-assign", grammar, diags);
                let vf = req_field(node, "value", "rules.index-assign", grammar, diags);
                if let (Some(rule_kind), Some(base_field), Some(index_field), Some(value_field)) =
                    (rk, bf, ix, vf)
                {
                    *index_assign_rule = Some(IndexAssignMapping {
                        rule_kind,
                        base_field,
                        index_field,
                        value_field,
                    });
                }
            }
            "try-stmt" => {
                if version < 2 || !profile_kind.allows_auto() {
                    diags.push(schema_diag(
                        "dialect.clause-outside-profile",
                        "`try-stmt(...)` requires `version: 2` and `profile: \"auto\"`",
                    ));
                    continue;
                }
                let rk = req_rule(node, "rule", "rules.try-stmt", grammar, diags);
                let bf = req_field(node, "body", "rules.try-stmt", grammar, diags);
                let cr = opt_rule(node, "catch-rule", "rules.try-stmt", grammar, diags);
                let cvf = opt_field(node, "catch-var", "rules.try-stmt", grammar, diags);
                let cbf = opt_field(node, "catch-body", "rules.try-stmt", grammar, diags);
                let fr = opt_rule(node, "finally-rule", "rules.try-stmt", grammar, diags);
                let fbf = opt_field(node, "finally-body", "rules.try-stmt", grammar, diags);
                if let (Some(rule_kind), Some(body_field)) = (rk, bf) {
                    *try_rule = Some(TryMapping {
                        rule_kind,
                        body_field,
                        catch_rule: cr,
                        catch_var_field: cvf,
                        catch_body_field: cbf,
                        finally_rule: fr,
                        finally_body_field: fbf,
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

fn parse_pilot_decls_section(
    section: &AtomNode,
    grammar: &GrammarProgram,
    diags: &mut Vec<DialectDiagnostic>,
) -> Option<PilotDeclsMapping> {
    let mut out = PilotDeclsMapping::default();
    let mut count = 0usize;

    for (_k, kid) in section.kids_iter() {
        let Kid::Node(node_box) = kid else {
            continue;
        };
        let node = node_box.as_ref();
        count += 1;
        match node.name.as_str() {
            "file-mode" => {
                if out.file_mode.is_some() {
                    diags.push(schema_diag(
                        "dialect.pilot-duplicate",
                        "duplicate `file-mode` entry in `pilot-decls`",
                    ));
                    continue;
                }
                let rule_name = prop_str(node, "rule").unwrap_or_default();
                let mode_field_name = prop_str(node, "mode-field").unwrap_or_default();
                let slot_rule_name = prop_str(node, "slot-rule");
                let rule_kind = req_rule(node, "rule", "pilot-decls.file-mode", grammar, diags);
                let mode_field =
                    req_field(node, "mode-field", "pilot-decls.file-mode", grammar, diags);
                let slot_rule_kind = slot_rule_name
                    .as_deref()
                    .and_then(|s| resolve_rule(grammar, s, "pilot-decls.file-mode.slot-rule", diags));
                if let (Some(rule_kind), Some(mode_field)) = (rule_kind, mode_field) {
                    out.file_mode = Some(PilotFileModeSpec {
                        rule_name,
                        rule_kind,
                        mode_field_name,
                        mode_field,
                        slot_rule_name,
                        slot_rule_kind,
                    });
                }
            }
            "retired-decl" => {
                let rule_name = prop_str(node, "rule").unwrap_or_default();
                let rule_kind =
                    req_rule(node, "rule", "pilot-decls.retired-decl", grammar, diags);
                let code = prop_str(node, "code").unwrap_or_default();
                let message = prop_str(node, "message").unwrap_or_default();
                if code.is_empty() {
                    diags.push(schema_diag(
                        "dialect.missing-prop",
                        "pilot-decls.retired-decl: missing required property `code`",
                    ));
                }
                if message.is_empty() {
                    diags.push(schema_diag(
                        "dialect.missing-prop",
                        "pilot-decls.retired-decl: missing required property `message`",
                    ));
                }
                if let (Some(rule_kind), false, false) =
                    (rule_kind, code.is_empty(), message.is_empty())
                {
                    out.retired_decls.push(PilotRetiredDeclSpec {
                        rule_name,
                        rule_kind,
                        code,
                        message,
                    });
                }
            }
            "extern-type" => {
                if out.extern_type.is_some() {
                    diags.push(schema_diag(
                        "dialect.pilot-duplicate",
                        "duplicate `extern-type` entry in `pilot-decls`",
                    ));
                    continue;
                }
                let rule_name = prop_str(node, "rule").unwrap_or_default();
                let kw_field_name = prop_str(node, "kw-field").unwrap_or_default();
                let name_field_name = prop_str(node, "name-field").unwrap_or_default();
                let rule_kind =
                    req_rule(node, "rule", "pilot-decls.extern-type", grammar, diags);
                let kw_field =
                    req_field(node, "kw-field", "pilot-decls.extern-type", grammar, diags);
                let name_field =
                    req_field(node, "name-field", "pilot-decls.extern-type", grammar, diags);
                if let (Some(rule_kind), Some(kw_field), Some(name_field)) =
                    (rule_kind, kw_field, name_field)
                {
                    out.extern_type = Some(PilotExternTypeSpec {
                        rule_name,
                        rule_kind,
                        kw_field_name,
                        kw_field,
                        name_field_name,
                        name_field,
                    });
                }
            }
            "use-foreign" => {
                let rule_name = prop_str(node, "rule").unwrap_or_default();
                let kw_field_name = prop_str(node, "kw-field").unwrap_or_default();
                let lang_field_name = prop_str(node, "lang-field").unwrap_or_default();
                let provider_field_name = prop_str(node, "provider-field").unwrap_or_default();
                let rule_kind =
                    req_rule(node, "rule", "pilot-decls.use-foreign", grammar, diags);
                let kw_field =
                    req_field(node, "kw-field", "pilot-decls.use-foreign", grammar, diags);
                let lang_field =
                    req_field(node, "lang-field", "pilot-decls.use-foreign", grammar, diags);
                let provider_field = req_field(
                    node,
                    "provider-field",
                    "pilot-decls.use-foreign",
                    grammar,
                    diags,
                );
                let allowed_langs = prop_str_list(node, "allowed-langs");
                if allowed_langs.is_empty() {
                    diags.push(schema_diag(
                        "dialect.missing-prop",
                        "pilot-decls.use-foreign: `allowed-langs` must be non-empty",
                    ));
                }
                let strip_angle_brackets = prop_bool(node, "strip-angle-brackets").unwrap_or(false);
                let err_code = prop_str(node, "err-code").unwrap_or_default();
                let err_template = prop_str(node, "err-template").unwrap_or_default();
                if err_code.is_empty() || err_template.is_empty() {
                    diags.push(schema_diag(
                        "dialect.missing-prop",
                        "pilot-decls.use-foreign: requires `err-code` and `err-template`",
                    ));
                }
                if let (Some(rule_kind), Some(kw_field), Some(lang_field), Some(provider_field)) =
                    (rule_kind, kw_field, lang_field, provider_field)
                {
                    if !allowed_langs.is_empty() && !err_code.is_empty() && !err_template.is_empty()
                    {
                        out.use_foreigns.push(PilotUseForeignSpec {
                            rule_name,
                            rule_kind,
                            kw_field_name,
                            kw_field,
                            lang_field_name,
                            lang_field,
                            provider_field_name,
                            provider_field,
                            allowed_langs,
                            strip_angle_brackets,
                            err_code,
                            err_template,
                        });
                    }
                }
            }
            "use-py" => {
                if out.use_py.is_some() {
                    diags.push(schema_diag(
                        "dialect.pilot-duplicate",
                        "duplicate `use-py` entry in `pilot-decls`",
                    ));
                    continue;
                }
                let rule_name = prop_str(node, "rule").unwrap_or_default();
                let kw_field_name = prop_str(node, "kw-field").unwrap_or_default();
                let lang_field_name = prop_str(node, "lang-field").unwrap_or_default();
                let mod_head_field_name = prop_str(node, "mod-head-field").unwrap_or_default();
                let mod_tail_rule_name = prop_str(node, "mod-tail-rule").unwrap_or_default();
                let mod_seg_field_name = prop_str(node, "mod-seg-field").unwrap_or_default();
                let member_head_field_name = prop_str(node, "member-head-field").unwrap_or_default();
                let member_tail_rule_name = prop_str(node, "member-tail-rule").unwrap_or_default();
                let member_field_name = prop_str(node, "member-field").unwrap_or_default();
                let member_name_fields = prop_str_list(node, "member-name-fields");
                let err_code = prop_str(node, "err-code").unwrap_or_default();
                let err_template = prop_str(node, "err-template").unwrap_or_default();

                let rule_kind = req_rule(node, "rule", "pilot-decls.use-py", grammar, diags);
                let kw_field = req_field(node, "kw-field", "pilot-decls.use-py", grammar, diags);
                let lang_field =
                    req_field(node, "lang-field", "pilot-decls.use-py", grammar, diags);
                let mod_head_field =
                    req_field(node, "mod-head-field", "pilot-decls.use-py", grammar, diags);
                let mod_tail_rule_kind =
                    req_rule(node, "mod-tail-rule", "pilot-decls.use-py", grammar, diags);
                let mod_seg_field =
                    req_field(node, "mod-seg-field", "pilot-decls.use-py", grammar, diags);
                let member_head_field = req_field(
                    node,
                    "member-head-field",
                    "pilot-decls.use-py",
                    grammar,
                    diags,
                );
                let member_tail_rule_kind = req_rule(
                    node,
                    "member-tail-rule",
                    "pilot-decls.use-py",
                    grammar,
                    diags,
                );
                let member_field =
                    req_field(node, "member-field", "pilot-decls.use-py", grammar, diags);
                let mut member_name_field_ids = Vec::new();
                for f in &member_name_fields {
                    if let Some(id) =
                        resolve_field(grammar, f, "pilot-decls.use-py.member-name-fields", diags)
                    {
                        member_name_field_ids.push(id);
                    }
                }
                if member_name_fields.is_empty() {
                    diags.push(schema_diag(
                        "dialect.missing-prop",
                        "pilot-decls.use-py: `member-name-fields` must be non-empty",
                    ));
                }
                if err_code.is_empty() || err_template.is_empty() {
                    diags.push(schema_diag(
                        "dialect.missing-prop",
                        "pilot-decls.use-py: requires `err-code` and `err-template`",
                    ));
                }
                if let (
                    Some(rule_kind),
                    Some(kw_field),
                    Some(lang_field),
                    Some(mod_head_field),
                    Some(mod_tail_rule_kind),
                    Some(mod_seg_field),
                    Some(member_head_field),
                    Some(member_tail_rule_kind),
                    Some(member_field),
                ) = (
                    rule_kind,
                    kw_field,
                    lang_field,
                    mod_head_field,
                    mod_tail_rule_kind,
                    mod_seg_field,
                    member_head_field,
                    member_tail_rule_kind,
                    member_field,
                ) {
                    if !member_name_field_ids.is_empty()
                        && member_name_field_ids.len() == member_name_fields.len()
                        && !err_code.is_empty()
                        && !err_template.is_empty()
                    {
                        out.use_py = Some(PilotUsePySpec {
                            rule_name,
                            rule_kind,
                            kw_field_name,
                            kw_field,
                            lang_field_name,
                            lang_field,
                            mod_head_field_name,
                            mod_head_field,
                            mod_tail_rule_name,
                            mod_tail_rule_kind,
                            mod_seg_field_name,
                            mod_seg_field,
                            member_head_field_name,
                            member_head_field,
                            member_tail_rule_name,
                            member_tail_rule_kind,
                            member_field_name,
                            member_field,
                            member_name_fields,
                            member_name_field_ids,
                            err_code,
                            err_template,
                        });
                    }
                }
            }
            other => diags.push(schema_diag(
                "dialect.pilot-unknown-entry",
                format!(
                    "unknown entry `{other}` in `pilot-decls` (expected `file-mode`, `retired-decl`, `extern-type`, `use-foreign`, or `use-py`)"
                ),
            )),
        }
    }

    if count == 0 {
        diags.push(schema_diag(
            "dialect.pilot-empty",
            "`pilot-decls` section must contain at least one declaration rule",
        ));
        return None;
    }

    Some(out)
}

fn parse_wave1_decls_section(
    section: &AtomNode,
    grammar: &GrammarProgram,
    diags: &mut Vec<DialectDiagnostic>,
) -> Option<Wave1DeclsMapping> {
    let mut out = Wave1DeclsMapping::default();
    let mut count = 0usize;

    for (_k, kid) in section.kids_iter() {
        let Kid::Node(node_box) = kid else {
            continue;
        };
        let node = node_box.as_ref();
        count += 1;
        match node.name.as_str() {
            "use-decl" => {
                if out.use_decl.is_some() {
                    diags.push(schema_diag(
                        "dialect.wave1-duplicate",
                        "duplicate `use-decl` entry in `wave1-decls`",
                    ));
                    continue;
                }
                let rule_name = prop_str(node, "rule").unwrap_or_default();
                let rule = req_rule(node, "rule", "wave1-decls.use-decl", grammar, diags);
                let path_field = opt_field(node, "path", "wave1-decls.use-decl", grammar, diags);
                let alias_field = opt_field(node, "alias", "wave1-decls.use-decl", grammar, diags);
                let items_rule = opt_rule(node, "items-rule", "wave1-decls.use-decl", grammar, diags);
                let wildcard_token =
                    opt_token(node, "wildcard-token", "wave1-decls.use-decl", grammar, diags);
                if let Some(rule) = rule {
                    out.use_decl = Some(UseDeclMapping {
                        rule,
                        rule_name,
                        path_field,
                        alias_field,
                        items_rule,
                        wildcard_token,
                    });
                }
            }
            "type-alias" => {
                if out.type_alias.is_some() {
                    diags.push(schema_diag(
                        "dialect.wave1-duplicate",
                        "duplicate `type-alias` entry in `wave1-decls`",
                    ));
                    continue;
                }
                let rule_name = prop_str(node, "rule").unwrap_or_default();
                let rule = req_rule(node, "rule", "wave1-decls.type-alias", grammar, diags);
                let name_field = req_field(node, "name", "wave1-decls.type-alias", grammar, diags);
                let type_rule = opt_rule(node, "type-rule", "wave1-decls.type-alias", grammar, diags);
                let type_field =
                    opt_field(node, "type-field", "wave1-decls.type-alias", grammar, diags);
                if let (Some(rule), Some(name_field)) = (rule, name_field) {
                    out.type_alias = Some(TypeAliasMapping {
                        rule,
                        rule_name,
                        name_field,
                        type_rule,
                        type_field,
                    });
                }
            }
            "spec-decl" => {
                if out.spec_decl.is_some() {
                    diags.push(schema_diag(
                        "dialect.wave1-duplicate",
                        "duplicate `spec-decl` entry in `wave1-decls`",
                    ));
                    continue;
                }
                let rule_name = prop_str(node, "rule").unwrap_or_default();
                let rule = req_rule(node, "rule", "wave1-decls.spec-decl", grammar, diags);
                let name_field = req_field(node, "name", "wave1-decls.spec-decl", grammar, diags);
                let method_rule =
                    opt_rule(node, "method-rule", "wave1-decls.spec-decl", grammar, diags);
                if let (Some(rule), Some(name_field)) = (rule, name_field) {
                    out.spec_decl = Some(SpecDeclMapping {
                        rule,
                        rule_name,
                        name_field,
                        method_rule,
                    });
                }
            }
            "ext-decl" => {
                if out.ext_decl.is_some() {
                    diags.push(schema_diag(
                        "dialect.wave1-duplicate",
                        "duplicate `ext-decl` entry in `wave1-decls`",
                    ));
                    continue;
                }
                let rule_name = prop_str(node, "rule").unwrap_or_default();
                let rule = req_rule(node, "rule", "wave1-decls.ext-decl", grammar, diags);
                let target_field = opt_field(node, "target", "wave1-decls.ext-decl", grammar, diags);
                let target_rule =
                    opt_rule(node, "target-rule", "wave1-decls.ext-decl", grammar, diags);
                let spec_field = opt_field(node, "spec", "wave1-decls.ext-decl", grammar, diags);
                let method_rule =
                    opt_rule(node, "method-rule", "wave1-decls.ext-decl", grammar, diags);
                if let Some(rule) = rule {
                    out.ext_decl = Some(ExtDeclMapping {
                        rule,
                        rule_name,
                        target_field,
                        target_rule,
                        spec_field,
                        method_rule,
                    });
                }
            }
            "decl-attr" => {
                if out.decl_attr.is_some() {
                    diags.push(schema_diag(
                        "dialect.wave1-duplicate",
                        "duplicate `decl-attr` entry in `wave1-decls`",
                    ));
                    continue;
                }
                let rule_name = prop_str(node, "rule").unwrap_or_default();
                let rule = req_rule(node, "rule", "wave1-decls.decl-attr", grammar, diags);
                let name_field = opt_field(node, "name", "wave1-decls.decl-attr", grammar, diags);
                let arg_rule = opt_rule(node, "arg-rule", "wave1-decls.decl-attr", grammar, diags);
                let targets = prop_str_list(node, "targets");
                if let Some(rule) = rule {
                    out.decl_attr = Some(DeclAttrMapping {
                        rule,
                        rule_name,
                        name_field,
                        arg_rule,
                        targets,
                    });
                }
            }
            other => diags.push(schema_diag(
                "dialect.wave1-unknown-entry",
                format!(
                    "unknown entry `{other}` in `wave1-decls` (expected `use-decl`, `type-alias`, `spec-decl`, `ext-decl`, or `decl-attr`)"
                ),
            )),
        }
    }

    if count == 0 {
        diags.push(schema_diag(
            "dialect.wave1-empty",
            "`wave1-decls` section must contain at least one declaration rule",
        ));
        return None;
    }
    Some(out)
}

fn parse_diag_rules_section(
    section: &AtomNode,
    grammar: &GrammarProgram,
    out: &mut Vec<DiagRuleSpec>,
    diags: &mut Vec<DialectDiagnostic>,
) {
    let mut seen_codes: HashSet<String> = out.iter().map(|d| d.code.clone()).collect();
    for (_k, kid) in section.kids_iter() {
        let Kid::Node(node_box) = kid else {
            continue;
        };
        let node = node_box.as_ref();
        if node.name.as_str() != "diag" {
            diags.push(schema_diag(
                "dialect.diag-unknown-entry",
                format!("unknown entry `{}` in `diag-rules` section (expected `diag`)", node.name),
            ));
            continue;
        }
        let on_rule = opt_rule(node, "on-rule", "diag-rules.diag", grammar, diags);
        let on_token = opt_token(node, "on-token", "diag-rules.diag", grammar, diags);
        let missing_field =
            opt_field(node, "missing-field", "diag-rules.diag", grammar, diags);
        if on_rule.is_none() && on_token.is_none() && missing_field.is_none() {
            // Only emit missing-target if none of those props were provided at all.
            if prop_str(node, "on-rule").is_none()
                && prop_str(node, "on-token").is_none()
                && prop_str(node, "missing-field").is_none()
            {
                diags.push(schema_diag(
                    "dialect.diag-missing-target",
                    "`diag-rules.diag` requires at least one of `on-rule`, `on-token`, or `missing-field`",
                ));
            }
            continue;
        }
        let stage = prop_str(node, "stage").unwrap_or_default();
        let code = prop_str(node, "code").unwrap_or_default();
        let message = prop_str(node, "message").unwrap_or_default();
        if stage.trim().is_empty() {
            diags.push(schema_diag(
                "dialect.diag-empty-stage",
                "`diag-rules.diag` requires non-empty `stage`",
            ));
            continue;
        }
        if code.trim().is_empty() {
            diags.push(schema_diag(
                "dialect.diag-empty-code",
                "`diag-rules.diag` requires non-empty `code`",
            ));
            continue;
        }
        if message.trim().is_empty() {
            diags.push(schema_diag(
                "dialect.diag-empty-message",
                "`diag-rules.diag` requires non-empty `message`",
            ));
            continue;
        }
        if !seen_codes.insert(code.clone()) {
            diags.push(schema_diag(
                "dialect.diag-duplicate-code",
                format!("duplicate diagnostic code `{code}` in `diag-rules`"),
            ));
            continue;
        }
        let id = (out.len() as u32) + 1;
        out.push(DiagRuleSpec {
            id,
            on_rule,
            on_token,
            missing_field,
            stage,
            code,
            message,
        });
    }
}

fn parse_units_section(
    section: &AtomNode,
    grammar: &GrammarProgram,
    out: &mut Vec<UnitDeclSpec>,
    diags: &mut Vec<DialectDiagnostic>,
) {
    let mut seen_rules: HashSet<u32> = out.iter().map(|u| u.rule_kind).collect();
    for (_k, kid) in section.kids_iter() {
        let Kid::Node(node_box) = kid else {
            continue;
        };
        let node = node_box.as_ref();
        if node.name.as_str() != "unit" {
            diags.push(schema_diag(
                "dialect.units-unknown-entry",
                format!("unknown entry `{}` in `units` section (expected `unit`)", node.name),
            ));
            continue;
        }
        let rk = req_rule(node, "rule", "units.unit", grammar, diags);
        let kind_raw = prop_str(node, "kind").unwrap_or_default();
        let kind = match DialectUnitKind::parse(&kind_raw) {
            Some(k) => Some(k),
            None => {
                diags.push(schema_diag(
                    "dialect.units-unknown-kind",
                    format!(
                        "unknown unit kind `{kind_raw}` in `units.unit` (expected fn|record|enum|const|domain)"
                    ),
                ));
                None
            }
        };
        let name_field = req_field(node, "name", "units.unit", grammar, diags);
        let mut sig_fields = Vec::new();
        for s in prop_str_list(node, "sig") {
            if let Some(fid) = resolve_field(grammar, &s, "units.unit.sig", diags) {
                sig_fields.push(fid);
            }
        }
        let body_field = opt_field(node, "body", "units.unit", grammar, diags);
        if let Some(rule_kind) = rk {
            if !seen_rules.insert(rule_kind) {
                diags.push(schema_diag(
                    "dialect.duplicate-unit-rule",
                    format!("duplicate `unit` declaration for rule `{}`", prop_str(node, "rule").unwrap_or_default()),
                ));
                continue;
            }
            if let (Some(kind), Some(name_field)) = (kind, name_field) {
                out.push(UnitDeclSpec {
                    rule_kind,
                    kind,
                    name_field,
                    sig_fields,
                    body_field,
                });
            }
        }
    }
}

fn prop_str_list(node: &AtomNode, key: &str) -> Vec<String> {
    match node.get_prop(key) {
        Value::Array(items) => items
            .iter()
            .filter_map(|v| match v {
                Value::Str(s) => Some(s.to_string()),
                _ => None,
            })
            .collect(),
        Value::Str(s) => vec![s.to_string()],
        _ => Vec::new(),
    }
}

fn prop_bool(node: &AtomNode, key: &str) -> Option<bool> {
    match node.get_prop(key) {
        Value::Bool(b) => Some(b),
        _ => None,
    }
}
