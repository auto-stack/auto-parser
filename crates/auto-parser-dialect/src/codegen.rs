use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use ace_av_core::abc_verify::LoadedModule;
use ace_av_core::av::execute_entry_text;
use ace_av_core::contract::{ExecOutcome, Value, TEXT_STR_ENTRY_CAPABILITY};
use ace_av_core::{decode_abc, encode_abc, verify_abc, verify_mir, CancelFlag, ExecLimits};
use ace_core::source::adapter::{compile_program_parts, RUNTIME_TEXT_CAPABILITY};
use ace_core::source::parse_program_with;
use ace_core::source::SourceProfile;
use ace_core::verify::verify_auto_language;
use ace_syntax_runtime::cst::{FLAG_ERROR, FLAG_MISSING, FLAG_TRIVIA};
use ace_syntax_runtime::program::{GrammarProgram, RULE_KIND_BASE, TOKEN_KIND_BASE};
use auto_atom::{Atom as AtomDoc, AtomParser};
use auto_val::{Kid, Node as AtomNode, Value as AtomValue};
use auto_parser_core::{compile_grammar, compile_grammar_with_overlays, ParserSession};
use serde::Serialize;

use crate::error::{DialectDiagnostic, DialectError, Result};
use crate::project::project_cst_to_ast;
use crate::schema::{
    compile_dialect, AssignMapping, ClosureMapping, ConstMapping, DiagRuleSpec, DialectBinOp,
    DialectProgram, DialectType, EnumMapping, FnMapping, ForInMapping, GroupMapping, IfMapping,
    IndexAssignMapping, IsMatchMapping, LetMapping, ParamItemSpec, ParamListMapping,
    PilotDeclsMapping, RecordMapping, TryMapping, Wave1DeclsMapping, WhileMapping,
};

pub const GENERATOR_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Target language for `auto-parser codegen`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodegenLang {
    Rust,
    Auto,
}

impl CodegenLang {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "rust" | "rs" => Some(Self::Rust),
            "auto" | "at" => Some(Self::Auto),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Auto => "auto",
        }
    }
}

/// Target shape for `--lang rust`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RustCodegenTarget {
    #[default]
    Default,
    HostCrate,
}

impl RustCodegenTarget {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "default" => Some(Self::Default),
            "host-crate" | "host" => Some(Self::HostCrate),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::HostCrate => "host-crate",
        }
    }
}

/// Emission mode for `--lang auto`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AutoCodegenMode {
    #[default]
    WireParity,
    AstStructs,
}

impl AutoCodegenMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "wire-parity" | "wire" => Some(Self::WireParity),
            "ast" | "ast-structs" => Some(Self::AstStructs),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::WireParity => "wire-parity",
            Self::AstStructs => "ast",
        }
    }
}

/// Additional codegen options introduced in PLAN-016 (default preserves PLAN-014 output exactly).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodegenOptions {
    pub rust_target: RustCodegenTarget,
    pub ast_crate: String,
    pub emit_shadow_diff: bool,
    pub auto_mode: AutoCodegenMode,
}

impl Default for CodegenOptions {
    fn default() -> Self {
        Self {
            rust_target: RustCodegenTarget::Default,
            ast_crate: "ace_core::source::ast".to_string(),
            emit_shadow_diff: false,
            auto_mode: AutoCodegenMode::WireParity,
        }
    }
}

impl CodegenOptions {
    pub fn is_default_options(&self) -> bool {
        self.rust_target == RustCodegenTarget::Default
            && self.ast_crate == "ace_core::source::ast"
            && !self.emit_shadow_diff
            && self.auto_mode == AutoCodegenMode::WireParity
    }
}

/// Summary of a codegen or `--check` invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodegenReport {
    pub grammar_name: String,
    pub grammar_id: String,
    pub source_hash: String,
    pub lang: String,
    pub output_path: String,
    pub bytes: usize,
    pub checked: bool,
    pub mode: String,
}

/// Per-module summary emitted by `codegen-bundle`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BundleModuleReport {
    pub name: String,
    pub lang: String,
    pub mode: String,
    pub out: String,
    pub source_hash: String,
    pub bytes: usize,
}

/// Summary returned by `codegen_bundle_from_manifest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BundleCodegenReport {
    pub manifest_path: String,
    pub out_dir: String,
    pub checked: bool,
    pub module_count: usize,
    pub lock_path: String,
    pub modules: Vec<BundleModuleReport>,
}

/// Canonical deterministic intermediate representation consumed by both
/// `--lang rust` and `--lang auto` emitters.
#[derive(Debug, Clone)]
pub struct CodegenIr {
    pub grammar_name: String,
    pub grammar_id: String,
    pub source_hash: String,
    pub generator_version: String,
    pub profile: String,
    pub allows_records: bool,
    pub allows_collections: bool,
    pub allows_auto: bool,
    pub default_type: DialectType,
    pub implicit_var_on_assign: bool,
    pub rule_names: BTreeMap<u32, String>,
    pub token_names: BTreeMap<u32, String>,
    pub field_names: BTreeMap<u32, String>,
    pub unwrap_rules: Vec<u32>,
    pub top_skip_tokens: Vec<u32>,
    pub block_skip_tokens: Vec<u32>,
    pub noop_rules: Vec<u32>,
    pub type_aliases: BTreeMap<String, DialectType>,
    pub binops: BTreeMap<u32, DialectBinOp>,
    pub unary_rules: BTreeMap<u32, UnaryIr>,
    pub call_or_var_rules: BTreeMap<u32, CallOrVarIr>,
    pub int_lit_tokens: Vec<u32>,
    pub float_lit_tokens: Vec<u32>,
    pub str_lit_tokens: Vec<u32>,
    pub bool_true_tokens: Vec<u32>,
    pub bool_false_tokens: Vec<u32>,
    pub record_rule: Option<RecordMapping>,
    pub enum_rule: Option<EnumMapping>,
    pub const_rule: Option<ConstMapping>,
    pub fn_rule: Option<FnMapping>,
    pub param_list_rule: Option<ParamListMapping>,
    pub block_rule: Option<u32>,
    pub let_rule: Option<LetMapping>,
    pub assign_rule: Option<AssignMapping>,
    pub index_assign_rule: Option<IndexAssignMapping>,
    pub if_rule: Option<IfMapping>,
    pub while_rule: Option<WhileMapping>,
    pub for_in_rule: Option<ForInMapping>,
    pub is_match_rule: Option<IsMatchMapping>,
    pub try_rule: Option<TryMapping>,
    pub closure_rule: Option<ClosureMapping>,
    pub return_rule: Option<ReturnIr>,
    pub expr_stmt_rule: Option<u32>,
    pub list_lit_rule: Option<ListLitIr>,
    pub group: Option<GroupMapping>,
    pub pilot_decls: Option<PilotDeclsMapping>,
    pub wave1_decls: Option<Wave1DeclsMapping>,
    pub diag_rules: Vec<DiagRuleSpec>,
    pub stmt_rule_kinds: Vec<u32>,
    pub expr_rule_kinds: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct UnaryIr {
    pub rule_kind: u32,
    pub op: ace_core::source::ast::UnaryOp,
    pub op_tokens: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct CallOrVarIr {
    pub rule_kind: u32,
    pub ident_token: u32,
    pub call_rule: u32,
    pub args_rule: u32,
    pub arg_sep_rule: Option<u32>,
    pub member_rule: Option<u32>,
    pub member_token: Option<u32>,
    pub index_rule: Option<u32>,
    pub index_field: Option<u32>,
    pub propagate_rule: Option<u32>,
    pub propagate_fallback_field: Option<u32>,
    pub arg_punct_tokens: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct ReturnIr {
    pub rule_kind: u32,
    pub value_field: Option<u32>,
    pub direct_tokens: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct ListLitIr {
    pub rule_kind: u32,
    pub items_rule: u32,
    pub item_sep_rule: Option<u32>,
    pub punct_tokens: Vec<u32>,
}

/// Canonical parity summary comparing the generated Auto wire projector against Rust.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WireParitySummary {
    pub checksum: i32,
    pub error_code: i32,
    pub error_start: i32,
    pub error_end: i32,
}

impl CodegenIr {
    pub fn build(
        grammar: &GrammarProgram,
        dialect: &DialectProgram,
        source_hash: String,
    ) -> Result<Self> {
        let is_full = dialect.fn_rule.is_some();
        let is_pilot = dialect.pilot_decls.is_some();
        let is_wave1 = dialect.wave1_decls.is_some();
        let is_diag_only = !dialect.diag_rules.is_empty();
        if !is_full && !is_pilot && !is_wave1 && !is_diag_only {
            return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "codegen.unsupported-dialect",
                "codegen",
                "domain-only dialects without `fn`, `pilot-decls`, `wave1-decls`, or `diag-rules` mappings cannot be AOT-generated yet",
            )]));
        }
        if dialect.domain.is_some() {
            return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "codegen.unsupported-domain-desugar",
                "codegen",
                "dialects with dynamic `domain` CTE/template desugaring are not supported in static AOT codegen",
            )]));
        }
        if is_full {
            if dialect.block_rule.is_none() || dialect.return_rule.is_none() {
                return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
                    "codegen.missing-core-rule",
                    "codegen",
                    "full dialect AOT codegen requires `fn`, `block`, and `return` mappings",
                )]));
            }
        }

        let mut rule_names = BTreeMap::new();
        for (idx, r) in grammar.rules.iter().enumerate() {
            rule_names.insert(RULE_KIND_BASE + idx as u32, r.name.clone());
        }
        let mut token_names = BTreeMap::new();
        for (idx, t) in grammar.tokens.iter().enumerate() {
            token_names.insert(TOKEN_KIND_BASE + idx as u32, t.name.clone());
        }
        let mut field_names = BTreeMap::new();
        for (idx, f) in grammar.field_names.iter().enumerate() {
            field_names.insert(idx as u32, f.clone());
        }

        let sorted_vec = |s: &std::collections::HashSet<u32>| -> Vec<u32> {
            let mut v: Vec<u32> = s.iter().copied().collect();
            v.sort_unstable();
            v
        };

        let unary_rules = dialect
            .unary_rules
            .iter()
            .map(|(&k, u)| {
                (
                    k,
                    UnaryIr {
                        rule_kind: u.rule_kind,
                        op: u.op,
                        op_tokens: sorted_vec(&u.op_tokens),
                    },
                )
            })
            .collect();

        let call_or_var_rules = dialect
            .call_or_var_rules
            .iter()
            .map(|(&k, c)| {
                (
                    k,
                    CallOrVarIr {
                        rule_kind: c.rule_kind,
                        ident_token: c.ident_token,
                        call_rule: c.call_rule,
                        args_rule: c.args_rule,
                        arg_sep_rule: c.arg_sep_rule,
                        member_rule: c.member_rule,
                        member_token: c.member_token,
                        index_rule: c.index_rule,
                        index_field: c.index_field,
                        propagate_rule: c.propagate_rule,
                        propagate_fallback_field: c.propagate_fallback_field,
                        arg_punct_tokens: sorted_vec(&c.arg_punct_tokens),
                    },
                )
            })
            .collect();

        let return_rule = dialect.return_rule.as_ref().map(|r| ReturnIr {
            rule_kind: r.rule_kind,
            value_field: r.value_field,
            direct_tokens: sorted_vec(&r.direct_tokens),
        });

        let list_lit_rule = dialect.list_lit_rule.as_ref().map(|l| ListLitIr {
            rule_kind: l.rule_kind,
            items_rule: l.items_rule,
            item_sep_rule: l.item_sep_rule,
            punct_tokens: sorted_vec(&l.punct_tokens),
        });

        let mut stmt_set = std::collections::HashSet::new();
        if let Some(m) = &dialect.let_rule { stmt_set.insert(m.rule_kind); }
        if let Some(m) = &dialect.assign_rule { stmt_set.insert(m.rule_kind); }
        if let Some(m) = &dialect.index_assign_rule { stmt_set.insert(m.rule_kind); }
        if let Some(m) = &dialect.if_rule { stmt_set.insert(m.rule_kind); }
        if let Some(m) = &dialect.while_rule { stmt_set.insert(m.rule_kind); }
        if let Some(m) = &dialect.for_in_rule { stmt_set.insert(m.rule_kind); }
        if let Some(m) = &dialect.is_match_rule { stmt_set.insert(m.rule_kind); }
        if let Some(m) = &dialect.try_rule { stmt_set.insert(m.rule_kind); }
        if let Some(r) = &dialect.return_rule { stmt_set.insert(r.rule_kind); }
        if let Some(r) = dialect.expr_stmt_rule { stmt_set.insert(r); }

        let mut expr_set = std::collections::HashSet::new();
        for &k in dialect.unary_rules.keys() { expr_set.insert(k); }
        for &k in dialect.call_or_var_rules.keys() { expr_set.insert(k); }
        if let Some(m) = &dialect.list_lit_rule { expr_set.insert(m.rule_kind); }
        if let Some(m) = &dialect.closure_rule { expr_set.insert(m.rule_kind); }
        for &k in &dialect.int_lit_tokens { expr_set.insert(k); }
        for &k in &dialect.float_lit_tokens { expr_set.insert(k); }
        for &k in &dialect.str_lit_tokens { expr_set.insert(k); }
        for &k in &dialect.bool_true_tokens { expr_set.insert(k); }
        for &k in &dialect.bool_false_tokens { expr_set.insert(k); }

        Ok(Self {
            grammar_name: grammar.name.clone(),
            grammar_id: grammar.grammar_id().to_string(),
            source_hash,
            generator_version: GENERATOR_VERSION.to_string(),
            profile: dialect.profile_kind.as_str().to_string(),
            allows_records: dialect.profile_kind.allows_records(),
            allows_collections: dialect.profile_kind.allows_collections(),
            allows_auto: dialect.profile_kind.allows_auto(),
            default_type: dialect.default_type,
            implicit_var_on_assign: dialect.implicit_var_on_assign,
            rule_names,
            token_names,
            field_names,
            unwrap_rules: sorted_vec(&dialect.unwrap_rules),
            top_skip_tokens: sorted_vec(&dialect.top_skip_tokens),
            block_skip_tokens: sorted_vec(&dialect.block_skip_tokens),
            noop_rules: sorted_vec(&dialect.noop_rules),
            type_aliases: dialect.type_aliases.clone(),
            binops: dialect.binops.clone(),
            unary_rules,
            call_or_var_rules,
            int_lit_tokens: sorted_vec(&dialect.int_lit_tokens),
            float_lit_tokens: sorted_vec(&dialect.float_lit_tokens),
            str_lit_tokens: sorted_vec(&dialect.str_lit_tokens),
            bool_true_tokens: sorted_vec(&dialect.bool_true_tokens),
            bool_false_tokens: sorted_vec(&dialect.bool_false_tokens),
            record_rule: dialect.record_rule.clone(),
            enum_rule: dialect.enum_rule.clone(),
            const_rule: dialect.const_rule.clone(),
            fn_rule: dialect.fn_rule.clone(),
            param_list_rule: dialect.param_list_rule.clone(),
            block_rule: dialect.block_rule,
            let_rule: dialect.let_rule.clone(),
            assign_rule: dialect.assign_rule.clone(),
            index_assign_rule: dialect.index_assign_rule.clone(),
            if_rule: dialect.if_rule.clone(),
            while_rule: dialect.while_rule.clone(),
            for_in_rule: dialect.for_in_rule.clone(),
            is_match_rule: dialect.is_match_rule.clone(),
            try_rule: dialect.try_rule.clone(),
            closure_rule: dialect.closure_rule.clone(),
            return_rule,
            expr_stmt_rule: dialect.expr_stmt_rule,
            list_lit_rule,
            group: dialect.group,
            pilot_decls: dialect.pilot_decls.clone(),
            wave1_decls: dialect.wave1_decls.clone(),
            diag_rules: dialect.diag_rules.clone(),
            stmt_rule_kinds: sorted_vec(&stmt_set),
            expr_rule_kinds: sorted_vec(&expr_set),
        })
    }

    pub fn mode_name(&self) -> &'static str {
        if self.pilot_decls.is_some() {
            "pilot-decls"
        } else if self.fn_rule.is_some() {
            "full-dialect"
        } else if self.wave1_decls.is_some() {
            "wave1-decls"
        } else {
            "diag-rules"
        }
    }
}

/// Compute a deterministic BLAKE3 digest over grammar identity, dialect bytes,
/// ordered overlay bytes, and target language. Never reads timestamps or paths.
pub fn compute_codegen_source_hash(
    grammar_id: &str,
    dialect_bytes: &[u8],
    overlay_bytes: &[&[u8]],
    lang: CodegenLang,
) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"auto-parser-codegen-v1\0");
    hasher.update(GENERATOR_VERSION.as_bytes());
    hasher.update(b"\0");
    hasher.update(lang.as_str().as_bytes());
    hasher.update(b"\0");
    hasher.update(grammar_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(&(dialect_bytes.len() as u64).to_le_bytes());
    hasher.update(dialect_bytes);
    hasher.update(&(overlay_bytes.len() as u64).to_le_bytes());
    for ov in overlay_bytes {
        hasher.update(&(ov.len() as u64).to_le_bytes());
        hasher.update(ov);
    }
    hasher.finalize().to_hex().to_string()
}

/// Compute a deterministic BLAKE3 digest including PLAN-016 `CodegenOptions`.
/// When `options.is_default_options()` is true, returns the exact same hash as
/// [`compute_codegen_source_hash`] for full PLAN-014 backward compatibility.
pub fn compute_codegen_source_hash_with_options(
    grammar_id: &str,
    dialect_bytes: &[u8],
    overlay_bytes: &[&[u8]],
    lang: CodegenLang,
    options: &CodegenOptions,
) -> String {
    if options.is_default_options() {
        return compute_codegen_source_hash(grammar_id, dialect_bytes, overlay_bytes, lang);
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"auto-parser-codegen-v2\0");
    hasher.update(GENERATOR_VERSION.as_bytes());
    hasher.update(b"\0");
    hasher.update(lang.as_str().as_bytes());
    hasher.update(b"\0");
    hasher.update(options.rust_target.as_str().as_bytes());
    hasher.update(b"\0");
    hasher.update(options.ast_crate.as_bytes());
    hasher.update(b"\0");
    hasher.update(&[u8::from(options.emit_shadow_diff)]);
    hasher.update(options.auto_mode.as_str().as_bytes());
    hasher.update(b"\0");
    hasher.update(grammar_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(&(dialect_bytes.len() as u64).to_le_bytes());
    hasher.update(dialect_bytes);
    hasher.update(&(overlay_bytes.len() as u64).to_le_bytes());
    for ov in overlay_bytes {
        hasher.update(&(ov.len() as u64).to_le_bytes());
        hasher.update(ov);
    }
    hasher.finalize().to_hex().to_string()
}

/// Generate source bytes from files, supporting `--check` (compare without modifying)
/// and atomic write (never corrupting existing valid output on error).
pub fn codegen_from_files(
    grammar_path: &Path,
    overlay_paths: &[PathBuf],
    profile: Option<&str>,
    dialect_path: &Path,
    lang: CodegenLang,
    output_path: &Path,
    check_only: bool,
) -> Result<CodegenReport> {
    codegen_from_files_with_options(
        grammar_path,
        overlay_paths,
        profile,
        dialect_path,
        lang,
        output_path,
        check_only,
        &CodegenOptions::default(),
    )
}

/// Render codegen output bytes in memory without touching disk.
fn render_codegen_in_memory(
    grammar_path: &Path,
    overlay_paths: &[PathBuf],
    profile: Option<&str>,
    dialect_path: &Path,
    lang: CodegenLang,
    options: &CodegenOptions,
) -> Result<(CodegenIr, String)> {
    let grammar_src = fs::read_to_string(grammar_path)
        .map_err(|e| DialectError::io(grammar_path.display().to_string(), e))?;
    let mut overlay_srcs = Vec::with_capacity(overlay_paths.len());
    for op in overlay_paths {
        overlay_srcs.push(
            fs::read_to_string(op).map_err(|e| DialectError::io(op.display().to_string(), e))?,
        );
    }
    let dialect_src = fs::read_to_string(dialect_path)
        .map_err(|e| DialectError::io(dialect_path.display().to_string(), e))?;

    let grammar = if overlay_srcs.is_empty() {
        compile_grammar(&grammar_src, profile).map_err(DialectError::from)?
    } else {
        let ov_refs: Vec<&str> = overlay_srcs.iter().map(String::as_str).collect();
        let (prog, _) = compile_grammar_with_overlays(&grammar_src, profile, &ov_refs)
            .map_err(DialectError::from)?;
        prog
    };
    let dialect = compile_dialect(&dialect_src, &grammar)?;
    let ov_bytes: Vec<&[u8]> = overlay_srcs.iter().map(|s| s.as_bytes()).collect();
    let source_hash = compute_codegen_source_hash_with_options(
        &grammar.grammar_id().to_string(),
        dialect_src.as_bytes(),
        &ov_bytes,
        lang,
        options,
    );
    let ir = CodegenIr::build(&grammar, &dialect, source_hash)?;
    let rendered = match lang {
        CodegenLang::Rust => emit_rust_with_options(&ir, options)?,
        CodegenLang::Auto => emit_auto_with_options(&ir, options)?,
    };
    Ok((ir, rendered))
}

/// Generate source bytes from files with explicit `CodegenOptions`.
#[allow(clippy::too_many_arguments)]
pub fn codegen_from_files_with_options(
    grammar_path: &Path,
    overlay_paths: &[PathBuf],
    profile: Option<&str>,
    dialect_path: &Path,
    lang: CodegenLang,
    output_path: &Path,
    check_only: bool,
    options: &CodegenOptions,
) -> Result<CodegenReport> {
    let (ir, rendered) = render_codegen_in_memory(
        grammar_path,
        overlay_paths,
        profile,
        dialect_path,
        lang,
        options,
    )?;
    let rendered_bytes = rendered.as_bytes();

    if check_only {
        let existing = fs::read(output_path)
            .map_err(|e| DialectError::io(output_path.display().to_string(), e))?;
        if existing != rendered_bytes {
            return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "codegen.drift-detected",
                "codegen",
                format!(
                    "generated file `{}` is out of date (expected {} bytes, found {} bytes, source_hash={})",
                    output_path.display(),
                    rendered_bytes.len(),
                    existing.len(),
                    ir.source_hash
                ),
            )]));
        }
    } else {
        write_atomic(output_path, rendered_bytes)?;
    }

    Ok(CodegenReport {
        grammar_name: ir.grammar_name.clone(),
        grammar_id: ir.grammar_id.clone(),
        source_hash: ir.source_hash.clone(),
        lang: lang.as_str().to_string(),
        output_path: output_path.display().to_string(),
        bytes: rendered_bytes.len(),
        checked: check_only,
        mode: effective_mode_name(&ir, lang, options).to_string(),
    })
}

fn effective_mode_name(ir: &CodegenIr, lang: CodegenLang, options: &CodegenOptions) -> &'static str {
    match lang {
        CodegenLang::Rust => match options.rust_target {
            RustCodegenTarget::Default => ir.mode_name(),
            RustCodegenTarget::HostCrate => {
                if ir.pilot_decls.is_some() {
                    "pilot-decls-host-crate"
                } else if ir.fn_rule.is_some() {
                    "host-crate"
                } else if ir.wave1_decls.is_some() {
                    "host-crate-wave1"
                } else if !ir.diag_rules.is_empty() {
                    "host-crate-diag-rules"
                } else {
                    "pilot-decls"
                }
            }
        },
        CodegenLang::Auto => match options.auto_mode {
            AutoCodegenMode::WireParity => ir.mode_name(),
            AutoCodegenMode::AstStructs => "auto-ast-structs",
        },
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| DialectError::io(parent.display().to_string(), e))?;
        }
    }
    let tmp_name = format!(
        ".{}.tmp-{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("codegen"),
        std::process::id()
    );
    let tmp_path = path.with_file_name(tmp_name);
    fs::write(&tmp_path, bytes)
        .map_err(|e| DialectError::io(tmp_path.display().to_string(), e))?;
    if path.exists() {
        // On Windows `rename` can fail if destination exists; remove only after temp write succeeded.
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp_path, path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        DialectError::io(path.display().to_string(), e)
    })?;
    Ok(())
}

// ============================================================================
// Rust Emitter (`--lang rust`)
// ============================================================================

pub fn emit_rust(ir: &CodegenIr) -> Result<String> {
    emit_rust_with_options(ir, &CodegenOptions::default())
}

pub fn emit_rust_with_options(ir: &CodegenIr, options: &CodegenOptions) -> Result<String> {
    match options.rust_target {
        RustCodegenTarget::Default => {
            if let Some(pilot) = &ir.pilot_decls {
                emit_rust_pilot_decls(ir, pilot, options)
            } else if ir.fn_rule.is_some() {
                emit_rust_full_dialect(ir)
            } else {
                emit_rust_host_crate(ir, options)
            }
        }
        RustCodegenTarget::HostCrate => {
            if let Some(pilot) = &ir.pilot_decls {
                emit_rust_pilot_decls(ir, pilot, options)
            } else {
                emit_rust_host_crate(ir, options)
            }
        }
    }
}

/// Emit a self-contained Rust module with zero dependencies on the parser generator crates.
/// Only imports `ace_syntax_runtime`, `<ast_crate>`, and `Span`.
pub fn emit_rust_host_crate(ir: &CodegenIr, options: &CodegenOptions) -> Result<String> {
    let ast_crate = options.ast_crate.trim();
    if ast_crate.is_empty() {
        return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
            "codegen.empty-ast-crate",
            "codegen",
            "`--ast-crate` must not be empty",
        )]));
    }
    let span_import = if ast_crate == "ace_core::source::ast" {
        "ace_core::atom_text::Span".to_string()
    } else {
        format!("{ast_crate}::Span")
    };

    if ir.fn_rule.is_none() {
        return emit_rust_wave1_only_host(ir, ast_crate, &span_import, options.emit_shadow_diff);
    }

    // Reuse the exact iterative engine from `emit_rust_full_dialect` and adapt its outer
    // imports, diagnostic type, and public entry point for zero-dep host crate consumption.
    let mut base = emit_rust_full_dialect(ir)?;
    let old_header = concat!(
        "// mode: full-dialect\n"
    );
    base = base.replacen(old_header, "// mode: host-crate\n", 1);

    let old_imports = concat!(
        "use std::collections::HashSet;\n",
        "use ace_core::atom_text::Span;\n",
        "use ace_core::source::ast::*;\n",
        "use ace_syntax_runtime::cst::{CstTree, FLAG_ERROR, FLAG_MISSING, FLAG_TRIVIA, NO_FIELD};\n",
        "use ace_syntax_runtime::position::LineIndex;\n",
        "use ace_syntax_runtime::program::{GrammarProgram, KIND_CALL, KIND_ERROR, KIND_MISSING, KIND_POSTFIX, RULE_KIND_BASE, TOKEN_KIND_BASE};\n",
        "use ace_syntax_runtime::snapshot::Snapshot;\n",
        "use auto_parser_core::ParserSession;\n",
        "use auto_parser_dialect::{DialectDiagnostic, DialectError, Result};\n",
    );
    let new_imports = format!(
        "use std::collections::HashSet;\n\
         use {span_import};\n\
         use {ast_crate}::*;\n\
         use ace_syntax_runtime::cst::{{CstTree, FLAG_ERROR, FLAG_MISSING, FLAG_TRIVIA, NO_FIELD}};\n\
         use ace_syntax_runtime::position::LineIndex;\n\
         use ace_syntax_runtime::program::{{GrammarProgram, KIND_CALL, KIND_ERROR, KIND_MISSING, KIND_POSTFIX, RULE_KIND_BASE, TOKEN_KIND_BASE}};\n\
         use ace_syntax_runtime::snapshot::Snapshot;\n"
    );
    if !base.contains(old_imports) {
        return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
            "codegen.internal-template-mismatch",
            "codegen",
            "failed to adapt generated imports for host-crate target",
        )]));
    }
    base = base.replacen(old_imports, &new_imports, 1);

    // Strip the outer `project_cst_to_ast(session: &ParserSession, ...)` wrapper and replace
    // with the host-crate `project_cst(source, grammar, tree, snap) -> Result<Program, HostDiag>`.
    let entry_marker = "pub fn project_cst_to_ast(session: &ParserSession, source: &str) -> Result<Program> {";
    let Some(entry_pos) = base.find(entry_marker) else {
        return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
            "codegen.internal-template-mismatch",
            "codegen",
            "failed to locate entry point for host-crate target",
        )]));
    };
    base.truncate(entry_pos);
    base = base.replace(
        "fn diag_node(&self, code: &str, nid: u32, message: impl Into<String>) -> DialectDiagnostic {",
        "fn diag_node(&self, code: &'static str, nid: u32, message: impl Into<String>) -> HostDiag {",
    );
    base = base.replace("DialectDiagnostic", "HostDiag");

    emit_host_diag_and_wave1_section(&mut base, ir);

    // Emit host-crate public entry point returning the first deterministic 4-tuple HostDiag.
    let _ = writeln!(base);
    let _ = writeln!(
        base,
        "pub fn project_cst(source: &str, grammar: &GrammarProgram, tree: &CstTree, snap: &Snapshot) -> std::result::Result<Program, HostDiag> {{"
    );
    let _ = writeln!(base, "    let index = LineIndex::build(snap);");
    let _ = writeln!(base, "    if !tree.diags.is_empty() || tree.has_error_nodes() {{");
    let _ = writeln!(base, "        if let Some(d) = match_first_diag_rule(tree) {{ return Err(d); }}");
    let _ = writeln!(base, "        if let Some(sd) = tree.diags.first() {{");
    let _ = writeln!(base, "            return Err(HostDiag::spanned(\"dialect.syntax-parse\", \"syntax\", sd.message.clone(), snap, &index, sd.start, sd.end));");
    let _ = writeln!(base, "        }}");
    let _ = writeln!(base, "        return Err(HostDiag::unspanned(\"dialect.syntax-error-node\", \"syntax\", \"CST contains recovered ERROR/MISSING nodes\"));");
    let _ = writeln!(base, "    }}");
    let _ = writeln!(base, "    let mut top_nodes = Vec::new();");
    let _ = writeln!(base, "    for raw_child in tree.children(tree.root) {{");
    let _ = writeln!(base, "        let nd = tree.node(raw_child);");
    let _ = writeln!(base, "        if nd.flags & (FLAG_TRIVIA | FLAG_ERROR | FLAG_MISSING) != 0 {{ continue; }}");
    let _ = writeln!(base, "        top_nodes.push(raw_child);");
    let _ = writeln!(base, "    }}");
    let _ = writeln!(base, "    let mut ctx = CstView {{ grammar, tree, snap, source, index: &index, declared_records: HashSet::new() }};");
    let _ = writeln!(base, "    let mut declared_records = HashSet::new();");
    if let Some(rm) = &ir.record_rule {
        let _ = writeln!(base, "    for &raw_child in &top_nodes {{");
        let _ = writeln!(base, "        let child = ctx.unwrap_transparent(raw_child);");
        let _ = writeln!(base, "        if tree.kind(child) == {} {{", rm.rule_kind);
        let _ = writeln!(base, "            if let Ok(name) = ctx.find_ident_in_field(child, {}, \"record.name\") {{ declared_records.insert(name.name); }}", rm.name_field);
        let _ = writeln!(base, "        }}");
        let _ = writeln!(base, "    }}");
    }
    if let Some(em) = &ir.enum_rule {
        let _ = writeln!(base, "    for &raw_child in &top_nodes {{");
        let _ = writeln!(base, "        let child = ctx.unwrap_transparent(raw_child);");
        let _ = writeln!(base, "        if tree.kind(child) == {} {{", em.rule_kind);
        let _ = writeln!(base, "            if let Ok(name) = ctx.find_ident_in_field(child, {}, \"enum.name\") {{ declared_records.insert(name.name); }}", em.name_field);
        let _ = writeln!(base, "        }}");
        let _ = writeln!(base, "    }}");
    }
    let _ = writeln!(base, "    ctx.declared_records = declared_records;");
    let _ = writeln!(base, "    let mut items = Vec::new();");
    let _ = writeln!(base, "    for raw_child in top_nodes {{");
    let _ = writeln!(base, "        let child = ctx.unwrap_transparent(raw_child);");
    let _ = writeln!(base, "        let kind = tree.kind(child);");
    let _ = writeln!(base, "        if ctx.is_token(kind) && is_top_skip_token(kind) {{ continue; }}");
    let _ = writeln!(base, "        match kind {{");
    if let Some(fm) = &ir.fn_rule {
        let _ = writeln!(base, "            {} => items.push(Item::Fn(ctx.project_fn(child)?)),", fm.rule_kind);
    }
    if let Some(rm) = &ir.record_rule {
        let _ = writeln!(base, "            {} => items.push(Item::Type(ctx.project_record(child)?)),", rm.rule_kind);
    }
    if let Some(em) = &ir.enum_rule {
        let _ = writeln!(base, "            {} => items.push(Item::Enum(ctx.project_enum(child)?)),", em.rule_kind);
    }
    if let Some(cm) = &ir.const_rule {
        let _ = writeln!(base, "            {} => items.push(Item::Const(ctx.project_const(child)?)),", cm.rule_kind);
    }
    let _ = writeln!(
        base,
        "            _ => return Err(ctx.diag_node(\"dialect.unsupported-top-level\", child, format!(\"top-level construct `{{}}` is not mapped in `{{}}` profile\", ctx.kind_name(kind), PROFILE_NAME))),"
    );
    let _ = writeln!(base, "        }}");
    let _ = writeln!(base, "    }}");
    let _ = writeln!(base, "    Ok(Program {{ items }})");
    let _ = writeln!(base, "}}");

    if options.emit_shadow_diff {
        emit_shadow_diff_helpers(&mut base, true);
    }

    Ok(base)
}

fn emit_rust_wave1_only_host(
    ir: &CodegenIr,
    ast_crate: &str,
    span_import: &str,
    emit_shadow_diff: bool,
) -> Result<String> {
    let mode = if ir.wave1_decls.is_some() {
        "host-crate-wave1"
    } else {
        "host-crate-diag-rules"
    };
    let mut o = String::with_capacity(8192);
    let _ = writeln!(o, "// @generated by auto-parser codegen (v{})", ir.generator_version);
    let _ = writeln!(o, "// mode: {mode}");
    let _ = writeln!(o, "// grammar: {}", ir.grammar_name);
    let _ = writeln!(o, "// grammar_id: {}", ir.grammar_id);
    let _ = writeln!(o, "// source_hash: {}", ir.source_hash);
    let _ = writeln!(o, "// profile: {}", ir.profile);
    let _ = writeln!(o, "// DO NOT EDIT BY HAND");
    let _ = writeln!(o);
    let _ = writeln!(o, "#![allow(dead_code, unused_imports, unused_variables, unused_mut, clippy::all)]");
    let _ = writeln!(o);
    let _ = writeln!(o, "use {span_import};");
    if emit_shadow_diff {
        let _ = writeln!(o, "use {ast_crate}::Program;");
    }
    let _ = writeln!(o, "use ace_syntax_runtime::cst::{{CstTree, FLAG_ERROR, FLAG_MISSING}};");
    let _ = writeln!(o, "use ace_syntax_runtime::position::LineIndex;");
    let _ = writeln!(o, "use ace_syntax_runtime::snapshot::Snapshot;");
    let _ = writeln!(o);
    let _ = writeln!(o, "pub const GENERATOR_VERSION: &str = {};", rs_str(&ir.generator_version));
    let _ = writeln!(o, "pub const GRAMMAR_ID: &str = {};", rs_str(&ir.grammar_id));
    let _ = writeln!(o, "pub const SOURCE_HASH: &str = {};", rs_str(&ir.source_hash));
    let _ = writeln!(o, "pub const PROFILE_NAME: &str = {};", rs_str(&ir.profile));
    let _ = writeln!(o);
    let _ = writeln!(o, "#[inline]");
    let _ = writeln!(o, "fn is_top_skip_token(kind: u32) -> bool {{");
    emit_u32_match_bool(&mut o, "kind", &ir.top_skip_tokens);
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    emit_host_diag_and_wave1_section(&mut o, ir);

    if emit_shadow_diff {
        emit_shadow_diff_helpers(&mut o, true);
    }
    Ok(o)
}

fn emit_host_diag_and_wave1_section(o: &mut String, ir: &CodegenIr) {
    let _ = writeln!(o);
    let _ = writeln!(o, "#[derive(Debug, Clone, PartialEq, Eq)]");
    let _ = writeln!(o, "pub struct HostDiag {{");
    let _ = writeln!(o, "    pub stage: &'static str,");
    let _ = writeln!(o, "    pub code: &'static str,");
    let _ = writeln!(o, "    pub span: Span,");
    let _ = writeln!(o, "    pub message: String,");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);
    let _ = writeln!(o, "impl HostDiag {{");
    let _ = writeln!(o, "    pub fn spanned(code: &'static str, stage: &'static str, message: impl Into<String>, _snap: &Snapshot, _index: &LineIndex, start: u64, end: u64) -> Self {{");
    let _ = writeln!(o, "        Self {{ stage, code, span: Span {{ start: start as usize, end: end as usize }}, message: message.into() }}");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "    pub fn unspanned(code: &'static str, stage: &'static str, message: impl Into<String>) -> Self {{");
    let _ = writeln!(o, "        Self {{ stage, code, span: Span {{ start: 0, end: 0 }}, message: message.into() }}");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let _ = writeln!(o, "#[derive(Debug, Clone, Copy, PartialEq, Eq)]");
    let _ = writeln!(o, "pub struct HostDiagRule {{");
    let _ = writeln!(o, "    pub id: u32,");
    let _ = writeln!(o, "    pub on_rule: Option<u32>,");
    let _ = writeln!(o, "    pub on_token: Option<u32>,");
    let _ = writeln!(o, "    pub missing_field: Option<u32>,");
    let _ = writeln!(o, "    pub stage: &'static str,");
    let _ = writeln!(o, "    pub code: &'static str,");
    let _ = writeln!(o, "    pub message: &'static str,");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let _ = writeln!(o, "pub const HOST_DIAG_RULES: &[HostDiagRule] = &[");
    for dr in &ir.diag_rules {
        let _ = writeln!(
            o,
            "    HostDiagRule {{ id: {}, on_rule: {:?}, on_token: {:?}, missing_field: {:?}, stage: {}, code: {}, message: {} }},",
            dr.id,
            dr.on_rule,
            dr.on_token,
            dr.missing_field,
            rs_str(&dr.stage),
            rs_str(&dr.code),
            rs_str(&dr.message)
        );
    }
    let _ = writeln!(o, "];");
    let _ = writeln!(o);

    let _ = writeln!(o, "pub fn match_first_diag_rule(tree: &CstTree) -> Option<HostDiag> {{");
    let _ = writeln!(o, "    if HOST_DIAG_RULES.is_empty() {{ return None; }}");
    let _ = writeln!(o, "    let mut stack = vec![tree.root];");
    let _ = writeln!(o, "    while let Some(nid) = stack.pop() {{");
    let _ = writeln!(o, "        let nd = tree.node(nid);");
    let _ = writeln!(o, "        if nd.flags & (FLAG_ERROR | FLAG_MISSING) != 0 {{");
    let _ = writeln!(o, "            let (s, e) = tree.abs_range(nid);");
    let _ = writeln!(o, "            for r in HOST_DIAG_RULES {{");
    let _ = writeln!(o, "                let hit = r.on_rule == Some(nd.kind) || r.on_token == Some(nd.kind);");
    let _ = writeln!(o, "                if hit {{");
    let _ = writeln!(o, "                    return Some(HostDiag {{ stage: r.stage, code: r.code, span: Span {{ start: s as usize, end: e as usize }}, message: r.message.to_string() }});");
    let _ = writeln!(o, "                }}");
    let _ = writeln!(o, "            }}");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        let mut kids = Vec::new();");
    let _ = writeln!(o, "        tree.for_each_child(nid, |c, f| {{ kids.push((c, f)); }});");
    let _ = writeln!(o, "        for &(c, f) in &kids {{");
    let _ = writeln!(o, "            let cnd = tree.node(c);");
    let _ = writeln!(o, "            if cnd.flags & FLAG_MISSING != 0 {{");
    let _ = writeln!(o, "                let (s, e) = tree.abs_range(c);");
    let _ = writeln!(o, "                for r in HOST_DIAG_RULES {{");
    let _ = writeln!(o, "                    if r.missing_field == Some(f) {{");
    let _ = writeln!(o, "                        return Some(HostDiag {{ stage: r.stage, code: r.code, span: Span {{ start: s as usize, end: e as usize }}, message: r.message.to_string() }});");
    let _ = writeln!(o, "                    }}");
    let _ = writeln!(o, "                }}");
    let _ = writeln!(o, "            }}");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        for &(c, _) in kids.iter().rev() {{ stack.push(c); }}");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "    None");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    // Wave 1 declaration kind constants and classifier
    if let Some(w1) = &ir.wave1_decls {
        if let Some(m) = &w1.use_decl {
            let _ = writeln!(o, "pub const WAVE1_RULE_USE_DECL: u32 = {};", m.rule);
        }
        if let Some(m) = &w1.type_alias {
            let _ = writeln!(o, "pub const WAVE1_RULE_TYPE_ALIAS: u32 = {};", m.rule);
        }
        if let Some(m) = &w1.spec_decl {
            let _ = writeln!(o, "pub const WAVE1_RULE_SPEC_DECL: u32 = {};", m.rule);
        }
        if let Some(m) = &w1.ext_decl {
            let _ = writeln!(o, "pub const WAVE1_RULE_EXT_DECL: u32 = {};", m.rule);
        }
        if let Some(m) = &w1.decl_attr {
            let _ = writeln!(o, "pub const WAVE1_RULE_DECL_ATTR: u32 = {};", m.rule);
        }
    }
    let _ = writeln!(o, "#[derive(Debug, Clone, Copy, PartialEq, Eq)]");
    let _ = writeln!(o, "pub enum HostDeclKind {{");
    let _ = writeln!(o, "    Fn, Record, Enum, Const, UseDecl, TypeAlias, SpecDecl, ExtDecl, DeclAttr, Skip, Unknown,");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);
    let _ = writeln!(o, "pub fn classify_decl_kind(kind: u32) -> HostDeclKind {{");
    let _ = writeln!(o, "    match kind {{");
    if let Some(fm) = &ir.fn_rule {
        let _ = writeln!(o, "        {} => HostDeclKind::Fn,", fm.rule_kind);
    }
    if let Some(rm) = &ir.record_rule {
        let _ = writeln!(o, "        {} => HostDeclKind::Record,", rm.rule_kind);
    }
    if let Some(em) = &ir.enum_rule {
        let _ = writeln!(o, "        {} => HostDeclKind::Enum,", em.rule_kind);
    }
    if let Some(cm) = &ir.const_rule {
        let _ = writeln!(o, "        {} => HostDeclKind::Const,", cm.rule_kind);
    }
    if let Some(w1) = &ir.wave1_decls {
        if let Some(m) = &w1.use_decl {
            let _ = writeln!(o, "        {} => HostDeclKind::UseDecl,", m.rule);
        }
        if let Some(m) = &w1.type_alias {
            let _ = writeln!(o, "        {} => HostDeclKind::TypeAlias,", m.rule);
        }
        if let Some(m) = &w1.spec_decl {
            let _ = writeln!(o, "        {} => HostDeclKind::SpecDecl,", m.rule);
        }
        if let Some(m) = &w1.ext_decl {
            let _ = writeln!(o, "        {} => HostDeclKind::ExtDecl,", m.rule);
        }
        if let Some(m) = &w1.decl_attr {
            let _ = writeln!(o, "        {} => HostDeclKind::DeclAttr,", m.rule);
        }
    }
    let _ = writeln!(o, "        k if is_top_skip_token(k) => HostDeclKind::Skip,");
    let _ = writeln!(o, "        _ => HostDeclKind::Unknown,");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "}}");
}

fn emit_shadow_diff_helpers(o: &mut String, include_programs: bool) {
    let _ = writeln!(o);
    let _ = writeln!(o, "#[derive(Debug, Clone, PartialEq, Eq)]");
    let _ = writeln!(o, "pub struct ShadowDiffMismatch {{");
    let _ = writeln!(o, "    pub field: &'static str,");
    let _ = writeln!(o, "    pub expected: String,");
    let _ = writeln!(o, "    pub actual: String,");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);
    if include_programs {
        let _ = writeln!(o, "pub fn compare_shadow_programs(handwritten: &Program, generated: &Program) -> std::result::Result<(), ShadowDiffMismatch> {{");
        let _ = writeln!(o, "    if handwritten.items.len() != generated.items.len() {{");
        let _ = writeln!(o, "        return Err(ShadowDiffMismatch {{ field: \"program.items.len\", expected: handwritten.items.len().to_string(), actual: generated.items.len().to_string() }});");
        let _ = writeln!(o, "    }}");
        let _ = writeln!(o, "    for (idx, (h, g)) in handwritten.items.iter().zip(generated.items.iter()).enumerate() {{");
        let _ = writeln!(o, "        let hs = format!(\"{{h:?}}\");");
        let _ = writeln!(o, "        let gs = format!(\"{{g:?}}\");");
        let _ = writeln!(o, "        if hs != gs {{");
        let _ = writeln!(o, "            return Err(ShadowDiffMismatch {{ field: \"program.item\", expected: format!(\"#[{{idx}}] {{hs}}\"), actual: format!(\"#[{{idx}}] {{gs}}\") }});");
        let _ = writeln!(o, "        }}");
        let _ = writeln!(o, "    }}");
        let _ = writeln!(o, "    Ok(())");
        let _ = writeln!(o, "}}");
        let _ = writeln!(o);
    }
    let _ = writeln!(o, "pub fn compare_shadow_diags(handwritten: Option<(&str, &str, Span, &str)>, generated: Option<&HostDiag>) -> std::result::Result<(), ShadowDiffMismatch> {{");
    let _ = writeln!(o, "    match (handwritten, generated) {{");
    let _ = writeln!(o, "        (None, None) => Ok(()),");
    let _ = writeln!(o, "        (Some((hs, hc, hsp, hm)), Some(g)) => {{");
    let _ = writeln!(o, "            if hs != g.stage {{ return Err(ShadowDiffMismatch {{ field: \"diag.stage\", expected: hs.to_string(), actual: g.stage.to_string() }}); }}");
    let _ = writeln!(o, "            if hc != g.code {{ return Err(ShadowDiffMismatch {{ field: \"diag.code\", expected: hc.to_string(), actual: g.code.to_string() }}); }}");
    let _ = writeln!(o, "            if hsp != g.span {{ return Err(ShadowDiffMismatch {{ field: \"diag.span\", expected: format!(\"{{}}..{{}}\", hsp.start, hsp.end), actual: format!(\"{{}}..{{}}\", g.span.start, g.span.end) }}); }}");
    let _ = writeln!(o, "            if hm != g.message.as_str() {{ return Err(ShadowDiffMismatch {{ field: \"diag.message\", expected: hm.to_string(), actual: g.message.clone() }}); }}");
    let _ = writeln!(o, "            Ok(())");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        (Some((hs, hc, hsp, hm)), None) => Err(ShadowDiffMismatch {{ field: \"diag.presence\", expected: format!(\"{{hs}}:{{hc}}@{{}}..{{}}:{{hm}}\", hsp.start, hsp.end), actual: \"None\".to_string() }}),");
    let _ = writeln!(o, "        (None, Some(g)) => Err(ShadowDiffMismatch {{ field: \"diag.presence\", expected: \"None\".to_string(), actual: format!(\"{{}}:{{}}@{{}}..{{}}:{{}}\", g.stage, g.code, g.span.start, g.span.end, g.message) }}),");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "}}");
}

fn emit_rust_pilot_decls(
    ir: &CodegenIr,
    pilot: &PilotDeclsMapping,
    options: &CodegenOptions,
) -> Result<String> {
    let is_host_crate = options.rust_target == RustCodegenTarget::HostCrate;
    let ast_crate = options.ast_crate.trim();
    if is_host_crate && ast_crate.is_empty() {
        return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
            "codegen.empty-ast-crate",
            "codegen",
            "`--ast-crate` must not be empty",
        )]));
    }
    let mut o = String::with_capacity(8192);
    let _ = writeln!(o, "// @generated by auto-parser codegen (v{})", ir.generator_version);
    if is_host_crate {
        let _ = writeln!(o, "// mode: pilot-decls-host-crate");
    } else {
        let _ = writeln!(o, "// mode: pilot-decls");
    }
    let _ = writeln!(o, "// grammar: {}", ir.grammar_name);
    let _ = writeln!(o, "// grammar_id: {}", ir.grammar_id);
    let _ = writeln!(o, "// source_hash: {}", ir.source_hash);
    let _ = writeln!(o, "// DO NOT EDIT BY HAND");
    let _ = writeln!(o);
    let _ = writeln!(o, "use ace_syntax_runtime::cst::{{CstTree, FLAG_TRIVIA}};");
    let _ = writeln!(o, "use ace_syntax_runtime::program::{{GrammarProgram, RULE_KIND_BASE}};");
    if is_host_crate {
        let _ = writeln!(
            o,
            "use {ast_crate}::{{Diagnostic, ExternTypeItem, Ident, Item, Span, Stage, UsePyItem, UseRsItem}};"
        );
    } else {
        let _ = writeln!(o, "use crate::atom_text::{{Diagnostic, Span, Stage}};");
        let _ = writeln!(o, "use crate::source::ast::{{ExternTypeItem, Ident, Item, UsePyItem, UseRsItem}};");
    }
    let _ = writeln!(o);
    let _ = writeln!(o, "pub const PILOT_GENERATOR_VERSION: &str = {};", rs_str(&ir.generator_version));
    let _ = writeln!(o, "pub const PILOT_GRAMMAR_ID: &str = {};", rs_str(&ir.grammar_id));
    let _ = writeln!(o, "pub const PILOT_SOURCE_HASH: &str = {};", rs_str(&ir.source_hash));
    let _ = writeln!(o);

    // Emit PilotDispatch struct
    let _ = writeln!(o, "#[derive(Clone, Copy, Debug)]");
    let _ = writeln!(o, "pub struct PilotDispatch {{");
    let _ = writeln!(o, "    pub static_hit: bool,");
    if pilot.file_mode.is_some() {
        let _ = writeln!(o, "    pub file_mode_rule: Option<u32>,");
        let _ = writeln!(o, "    pub file_mode_slot: Option<u32>,");
        let _ = writeln!(o, "    pub file_mode_field: Option<u32>,");
    }
    for (i, _) in pilot.retired_decls.iter().enumerate() {
        let _ = writeln!(o, "    pub retired_{i}_rule: Option<u32>,");
    }
    if pilot.extern_type.is_some() {
        let _ = writeln!(o, "    pub extern_type_rule: Option<u32>,");
        let _ = writeln!(o, "    pub extern_type_kw_field: Option<u32>,");
        let _ = writeln!(o, "    pub extern_type_name_field: Option<u32>,");
    }
    for (i, _) in pilot.use_foreigns.iter().enumerate() {
        let _ = writeln!(o, "    pub use_foreign_{i}_rule: Option<u32>,");
        let _ = writeln!(o, "    pub use_foreign_{i}_kw_field: Option<u32>,");
        let _ = writeln!(o, "    pub use_foreign_{i}_lang_field: Option<u32>,");
        let _ = writeln!(o, "    pub use_foreign_{i}_provider_field: Option<u32>,");
    }
    if let Some(up) = &pilot.use_py {
        let _ = writeln!(o, "    pub use_py_rule: Option<u32>,");
        let _ = writeln!(o, "    pub use_py_kw_field: Option<u32>,");
        let _ = writeln!(o, "    pub use_py_lang_field: Option<u32>,");
        let _ = writeln!(o, "    pub use_py_mod_head_field: Option<u32>,");
        let _ = writeln!(o, "    pub use_py_mod_tail_rule: Option<u32>,");
        let _ = writeln!(o, "    pub use_py_mod_seg_field: Option<u32>,");
        let _ = writeln!(o, "    pub use_py_member_head_field: Option<u32>,");
        let _ = writeln!(o, "    pub use_py_member_tail_rule: Option<u32>,");
        let _ = writeln!(o, "    pub use_py_member_field: Option<u32>,");
        let _ = writeln!(
            o,
            "    pub use_py_member_name_fields: [Option<u32>; {}],",
            up.member_name_field_ids.len()
        );
    }
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    // Emit impl PilotDispatch
    let _ = writeln!(o, "impl PilotDispatch {{");
    let _ = writeln!(o, "    pub const STATIC: Self = Self {{");
    let _ = writeln!(o, "        static_hit: true,");
    if let Some(fm) = &pilot.file_mode {
        let _ = writeln!(o, "        file_mode_rule: Some({}),", fm.rule_kind);
        match fm.slot_rule_kind {
            Some(sk) => {
                let _ = writeln!(o, "        file_mode_slot: Some({sk}),");
            }
            None => {
                let _ = writeln!(o, "        file_mode_slot: None,");
            }
        }
        let _ = writeln!(o, "        file_mode_field: Some({}),", fm.mode_field);
    }
    for (i, rd) in pilot.retired_decls.iter().enumerate() {
        let _ = writeln!(o, "        retired_{i}_rule: Some({}),", rd.rule_kind);
    }
    if let Some(et) = &pilot.extern_type {
        let _ = writeln!(o, "        extern_type_rule: Some({}),", et.rule_kind);
        let _ = writeln!(o, "        extern_type_kw_field: Some({}),", et.kw_field);
        let _ = writeln!(o, "        extern_type_name_field: Some({}),", et.name_field);
    }
    for (i, uf) in pilot.use_foreigns.iter().enumerate() {
        let _ = writeln!(o, "        use_foreign_{i}_rule: Some({}),", uf.rule_kind);
        let _ = writeln!(o, "        use_foreign_{i}_kw_field: Some({}),", uf.kw_field);
        let _ = writeln!(o, "        use_foreign_{i}_lang_field: Some({}),", uf.lang_field);
        let _ = writeln!(o, "        use_foreign_{i}_provider_field: Some({}),", uf.provider_field);
    }
    if let Some(up) = &pilot.use_py {
        let _ = writeln!(o, "        use_py_rule: Some({}),", up.rule_kind);
        let _ = writeln!(o, "        use_py_kw_field: Some({}),", up.kw_field);
        let _ = writeln!(o, "        use_py_lang_field: Some({}),", up.lang_field);
        let _ = writeln!(o, "        use_py_mod_head_field: Some({}),", up.mod_head_field);
        let _ = writeln!(o, "        use_py_mod_tail_rule: Some({}),", up.mod_tail_rule_kind);
        let _ = writeln!(o, "        use_py_mod_seg_field: Some({}),", up.mod_seg_field);
        let _ = writeln!(o, "        use_py_member_head_field: Some({}),", up.member_head_field);
        let _ = writeln!(o, "        use_py_member_tail_rule: Some({}),", up.member_tail_rule_kind);
        let _ = writeln!(o, "        use_py_member_field: Some({}),", up.member_field);
        let vals: Vec<String> = up
            .member_name_field_ids
            .iter()
            .map(|id| format!("Some({id})"))
            .collect();
        let _ = writeln!(o, "        use_py_member_name_fields: [{}],", vals.join(", "));
    }
    let _ = writeln!(o, "    }};");
    let _ = writeln!(o);

    let _ = writeln!(o, "    #[inline]");
    let _ = writeln!(o, "    pub fn for_program(p: &GrammarProgram) -> Self {{");
    let _ = writeln!(o, "        if p.identity.grammar_id.0 == PILOT_GRAMMAR_ID {{");
    let _ = writeln!(o, "            return Self::STATIC;");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        let rk = |name: &str| p.rules.iter().position(|r| r.name == name).map(|i| RULE_KIND_BASE + i as u32);");
    let _ = writeln!(o, "        Self {{");
    let _ = writeln!(o, "            static_hit: false,");
    if let Some(fm) = &pilot.file_mode {
        let _ = writeln!(o, "            file_mode_rule: rk({}),", rs_str(&fm.rule_name));
        match &fm.slot_rule_name {
            Some(sn) => {
                let _ = writeln!(o, "            file_mode_slot: rk({}),", rs_str(sn));
            }
            None => {
                let _ = writeln!(o, "            file_mode_slot: None,");
            }
        }
        let _ = writeln!(o, "            file_mode_field: p.field_id({}),", rs_str(&fm.mode_field_name));
    }
    for (i, rd) in pilot.retired_decls.iter().enumerate() {
        let _ = writeln!(o, "            retired_{i}_rule: rk({}),", rs_str(&rd.rule_name));
    }
    if let Some(et) = &pilot.extern_type {
        let _ = writeln!(o, "            extern_type_rule: rk({}),", rs_str(&et.rule_name));
        let _ = writeln!(o, "            extern_type_kw_field: p.field_id({}),", rs_str(&et.kw_field_name));
        let _ = writeln!(o, "            extern_type_name_field: p.field_id({}),", rs_str(&et.name_field_name));
    }
    for (i, uf) in pilot.use_foreigns.iter().enumerate() {
        let _ = writeln!(o, "            use_foreign_{i}_rule: rk({}),", rs_str(&uf.rule_name));
        let _ = writeln!(o, "            use_foreign_{i}_kw_field: p.field_id({}),", rs_str(&uf.kw_field_name));
        let _ = writeln!(o, "            use_foreign_{i}_lang_field: p.field_id({}),", rs_str(&uf.lang_field_name));
        let _ = writeln!(o, "            use_foreign_{i}_provider_field: p.field_id({}),", rs_str(&uf.provider_field_name));
    }
    if let Some(up) = &pilot.use_py {
        let _ = writeln!(o, "            use_py_rule: rk({}),", rs_str(&up.rule_name));
        let _ = writeln!(o, "            use_py_kw_field: p.field_id({}),", rs_str(&up.kw_field_name));
        let _ = writeln!(o, "            use_py_lang_field: p.field_id({}),", rs_str(&up.lang_field_name));
        let _ = writeln!(o, "            use_py_mod_head_field: p.field_id({}),", rs_str(&up.mod_head_field_name));
        let _ = writeln!(o, "            use_py_mod_tail_rule: rk({}),", rs_str(&up.mod_tail_rule_name));
        let _ = writeln!(o, "            use_py_mod_seg_field: p.field_id({}),", rs_str(&up.mod_seg_field_name));
        let _ = writeln!(o, "            use_py_member_head_field: p.field_id({}),", rs_str(&up.member_head_field_name));
        let _ = writeln!(o, "            use_py_member_tail_rule: rk({}),", rs_str(&up.member_tail_rule_name));
        let _ = writeln!(o, "            use_py_member_field: p.field_id({}),", rs_str(&up.member_field_name));
        let vals: Vec<String> = up
            .member_name_fields
            .iter()
            .map(|f| format!("p.field_id({})", rs_str(f)))
            .collect();
        let _ = writeln!(o, "            use_py_member_name_fields: [{}],", vals.join(", "));
    }
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o);

    // unwrap_slot
    let _ = writeln!(o, "    #[inline]");
    let _ = writeln!(o, "    pub fn unwrap_slot(&self, tree: &CstTree, node: u32) -> u32 {{");
    if pilot.file_mode.is_some() {
        let _ = writeln!(o, "        if self.file_mode_slot == Some(tree.kind(node)) {{");
        let _ = writeln!(o, "            return tree.children(node).into_iter().find(|&c| tree.node(c).flags & FLAG_TRIVIA == 0).unwrap_or(node);");
        let _ = writeln!(o, "        }}");
    }
    let _ = writeln!(o, "        node");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o);

    // is_file_mode
    let _ = writeln!(o, "    #[inline]");
    let _ = writeln!(o, "    pub fn is_file_mode(&self, kind: u32) -> bool {{");
    if pilot.file_mode.is_some() {
        let _ = writeln!(o, "        self.file_mode_rule == Some(kind)");
    } else {
        let _ = writeln!(o, "        false");
    }
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o);

    // is_decl_item
    let _ = writeln!(o, "    #[inline]");
    let _ = writeln!(o, "    pub fn is_decl_item(&self, kind: u32) -> bool {{");
    let mut decl_checks = Vec::new();
    if pilot.extern_type.is_some() {
        decl_checks.push("self.extern_type_rule == Some(kind)".to_string());
    }
    for (i, _) in pilot.use_foreigns.iter().enumerate() {
        decl_checks.push(format!("self.use_foreign_{i}_rule == Some(kind)"));
    }
    if pilot.use_py.is_some() {
        decl_checks.push("self.use_py_rule == Some(kind)".to_string());
    }
    if decl_checks.is_empty() {
        let _ = writeln!(o, "        false");
    } else {
        let _ = writeln!(o, "        {}", decl_checks.join(" || "));
    }
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o);

    // project_file_mode_field
    if pilot.file_mode.is_some() {
        let _ = writeln!(o, "    #[inline]");
        let _ = writeln!(o, "    pub fn file_mode_child(&self, tree: &CstTree, node: u32) -> Option<u32> {{");
        let _ = writeln!(o, "        self.file_mode_field.and_then(|f| tree.field_child(node, f))");
        let _ = writeln!(o, "    }}");
        let _ = writeln!(o);
    }

    // try_project_retired
    let _ = writeln!(o, "    pub fn try_project_retired(");
    let _ = writeln!(o, "        &self,");
    let _ = writeln!(o, "        kind: u32,");
    let _ = writeln!(o, "        span: Span,");
    let _ = writeln!(o, "    ) -> Option<Diagnostic> {{");
    for (i, rd) in pilot.retired_decls.iter().enumerate() {
        let _ = writeln!(o, "        if self.retired_{i}_rule == Some(kind) {{");
        let _ = writeln!(
            o,
            "            return Some(Diagnostic::new(Stage::Text, {}, {}, span));",
            rs_str(&rd.code),
            rs_str(&rd.message)
        );
        let _ = writeln!(o, "        }}");
    }
    let _ = writeln!(o, "        None");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o);

    // try_project_decl
    let _ = writeln!(o, "    pub fn try_project_decl(");
    let _ = writeln!(o, "        &self,");
    let _ = writeln!(o, "        tree: &CstTree,");
    let _ = writeln!(o, "        node: u32,");
    let _ = writeln!(o, "        spelling: &dyn Fn(u32) -> String,");
    let _ = writeln!(o, "        span_of: &dyn Fn(u32) -> Span,");
    let _ = writeln!(o, "        ident_checked: &mut dyn FnMut(u32) -> Ident,");
    let _ = writeln!(o, "    ) -> Option<Result<Item, (Span, Diagnostic)>> {{");
    let _ = writeln!(o, "        let kind = tree.kind(node);");

    for (i, uf) in pilot.use_foreigns.iter().enumerate() {
        let _ = writeln!(o, "        if self.use_foreign_{i}_rule == Some(kind) {{");
        let _ = writeln!(
            o,
            "            let lang_leaf = self.use_foreign_{i}_lang_field.and_then(|f| tree.field_child(node, f)).expect(\"use-foreign lang leaf\");"
        );
        let _ = writeln!(o, "            let lang = spelling(lang_leaf);");
        let _ = writeln!(
            o,
            "            let kw_leaf = self.use_foreign_{i}_kw_field.and_then(|f| tree.field_child(node, f)).expect(\"use-foreign kw leaf\");"
        );
        let allowed: Vec<String> = uf.allowed_langs.iter().map(|s| rs_str(s)).collect();
        let _ = writeln!(o, "            if ![{}].contains(&lang.as_str()) {{", allowed.join(", "));
        let _ = writeln!(o, "                let span = span_of(lang_leaf);");
        let _ = writeln!(
            o,
            "                let msg = {}.replace(\"{{lang}}\", &lang);",
            rs_str(&uf.err_template)
        );
        let _ = writeln!(
            o,
            "                return Some(Err((span, Diagnostic::new(Stage::Text, {}, msg, span))));",
            rs_str(&uf.err_code)
        );
        let _ = writeln!(o, "            }}");
        let _ = writeln!(
            o,
            "            let provider_leaf = self.use_foreign_{i}_provider_field.and_then(|f| tree.field_child(node, f)).expect(\"use-foreign provider leaf\");"
        );
        let _ = writeln!(o, "            let kw_span = span_of(kw_leaf);");
        if uf.strip_angle_brackets {
            let _ = writeln!(o, "            let text = spelling(provider_leaf);");
            let _ = writeln!(o, "            let provider = if text.starts_with('<') {{");
            let _ = writeln!(
                o,
                "                Ident {{ name: text.trim_start_matches('<').trim_end_matches('>').trim().to_string(), span: span_of(provider_leaf) }}"
            );
            let _ = writeln!(o, "            }} else {{ ident_checked(provider_leaf) }};");
        } else {
            let _ = writeln!(o, "            let provider = ident_checked(provider_leaf);");
        }
        let _ = writeln!(o, "            let span = Span {{ start: kw_span.start, end: provider.span.end }};");
        let _ = writeln!(o, "            return Some(Ok(Item::UseRs(UseRsItem {{ lang, provider, span }})));");
        let _ = writeln!(o, "        }}");
    }

    if let Some(up) = &pilot.use_py {
        let _ = writeln!(o, "        if self.use_py_rule == Some(kind) {{");
        let _ = writeln!(
            o,
            "            let lang_leaf = self.use_py_lang_field.and_then(|f| tree.field_child(node, f)).expect(\"use.py lang leaf\");"
        );
        let _ = writeln!(o, "            let lang = spelling(lang_leaf);");
        let _ = writeln!(
            o,
            "            let kw_leaf = self.use_py_kw_field.and_then(|f| tree.field_child(node, f)).expect(\"use.py kw leaf\");"
        );
        let _ = writeln!(o, "            if lang != \"py\" {{");
        let _ = writeln!(o, "                let span = span_of(lang_leaf);");
        let _ = writeln!(
            o,
            "                let msg = {}.replace(\"{{lang}}\", &lang);",
            rs_str(&up.err_template)
        );
        let _ = writeln!(
            o,
            "                return Some(Err((span, Diagnostic::new(Stage::Text, {}, msg, span))));",
            rs_str(&up.err_code)
        );
        let _ = writeln!(o, "            }}");
        let _ = writeln!(
            o,
            "            let head_leaf = self.use_py_mod_head_field.and_then(|f| tree.field_child(node, f)).expect(\"use.py module head\");"
        );
        let _ = writeln!(o, "            let mut module = vec![ident_checked(head_leaf)];");
        let _ = writeln!(o, "            let member_leaf_of = |n: u32| -> u32 {{");
        let _ = writeln!(o, "                for f in self.use_py_member_name_fields {{");
        let _ = writeln!(o, "                    if let Some(fid) = f {{");
        let _ = writeln!(o, "                        if let Some(hit) = tree.field_child(n, fid) {{ return hit; }}");
        let _ = writeln!(o, "                    }}");
        let _ = writeln!(o, "                }}");
        let _ = writeln!(o, "                panic!(\"use.py member name leaf\");");
        let _ = writeln!(o, "            }};");
        let _ = writeln!(
            o,
            "            let member_head_leaf = self.use_py_member_head_field.and_then(|f| tree.field_child(node, f)).expect(\"use.py member head\");"
        );
        let _ = writeln!(o, "            let head_leaf_n = member_leaf_of(member_head_leaf);");
        let _ = writeln!(
            o,
            "            let mut members = vec![Ident {{ name: spelling(head_leaf_n), span: span_of(head_leaf_n) }}];"
        );
        let _ = writeln!(o, "            let mut last_end = span_of(member_head_leaf).end;");
        let _ = writeln!(o, "            for c in tree.children(node) {{");
        let _ = writeln!(o, "                let ck = tree.kind(c);");
        let _ = writeln!(o, "                if self.use_py_mod_tail_rule == Some(ck) {{");
        let _ = writeln!(
            o,
            "                    let seg = self.use_py_mod_seg_field.and_then(|f| tree.field_child(c, f)).expect(\"use.py module segment\");"
        );
        let _ = writeln!(o, "                    module.push(ident_checked(seg));");
        let _ = writeln!(o, "                }} else if self.use_py_member_tail_rule == Some(ck) {{");
        let _ = writeln!(
            o,
            "                    let m = self.use_py_member_field.and_then(|f| tree.field_child(c, f)).expect(\"use.py member\");"
        );
        let _ = writeln!(o, "                    let leaf_n = member_leaf_of(m);");
        let _ = writeln!(o, "                    let id = Ident {{ name: spelling(leaf_n), span: span_of(leaf_n) }};");
        let _ = writeln!(o, "                    last_end = id.span.end;");
        let _ = writeln!(o, "                    members.push(id);");
        let _ = writeln!(o, "                }}");
        let _ = writeln!(o, "            }}");
        let _ = writeln!(o, "            let kw_span = span_of(kw_leaf);");
        let _ = writeln!(o, "            let span = Span {{ start: kw_span.start, end: last_end }};");
        let _ = writeln!(o, "            return Some(Ok(Item::UsePy(UsePyItem {{ module, members, span }})));");
        let _ = writeln!(o, "        }}");
    }

    if pilot.extern_type.is_some() {
        let _ = writeln!(o, "        if self.extern_type_rule == Some(kind) {{");
        let _ = writeln!(
            o,
            "            if let (Some(kw_leaf), Some(name_leaf)) = (self.extern_type_kw_field.and_then(|f| tree.field_child(node, f)), self.extern_type_name_field.and_then(|f| tree.field_child(node, f))) {{"
        );
        let _ = writeln!(o, "                let kw_span = span_of(kw_leaf);");
        let _ = writeln!(o, "                let name = ident_checked(name_leaf);");
        let _ = writeln!(o, "                let span = Span {{ start: kw_span.start, end: name.span.end }};");
        let _ = writeln!(o, "                return Some(Ok(Item::ExternType(ExternTypeItem {{ name, span }})));");
        let _ = writeln!(o, "            }}");
        let _ = writeln!(o, "            return Some(Err((Span {{ start: 0, end: 0 }}, Diagnostic::new(Stage::Text, \"source.syntax\", \"malformed extern type declaration\", span_of(node)))));");
        let _ = writeln!(o, "        }}");
    }

    let _ = writeln!(o, "        None");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "}}");
    Ok(o)
}

fn emit_rust_full_dialect(ir: &CodegenIr) -> Result<String> {
    let mut o = String::with_capacity(24576);
    let _ = writeln!(o, "// @generated by auto-parser codegen (v{})", ir.generator_version);
    let _ = writeln!(o, "// mode: full-dialect");
    let _ = writeln!(o, "// grammar: {}", ir.grammar_name);
    let _ = writeln!(o, "// grammar_id: {}", ir.grammar_id);
    let _ = writeln!(o, "// source_hash: {}", ir.source_hash);
    let _ = writeln!(o, "// profile: {}", ir.profile);
    let _ = writeln!(o, "// DO NOT EDIT BY HAND");
    let _ = writeln!(o);
    let _ = writeln!(o, "#![allow(dead_code, unused_imports, unused_variables, unused_mut, clippy::all)]");
    let _ = writeln!(o);
    let _ = writeln!(o, "use std::collections::HashSet;");
    let _ = writeln!(o, "use ace_core::atom_text::Span;");
    let _ = writeln!(o, "use ace_core::source::ast::*;");
    let _ = writeln!(o, "use ace_syntax_runtime::cst::{{CstTree, FLAG_ERROR, FLAG_MISSING, FLAG_TRIVIA, NO_FIELD}};");
    let _ = writeln!(o, "use ace_syntax_runtime::position::LineIndex;");
    let _ = writeln!(o, "use ace_syntax_runtime::program::{{GrammarProgram, KIND_CALL, KIND_ERROR, KIND_MISSING, KIND_POSTFIX, RULE_KIND_BASE, TOKEN_KIND_BASE}};");
    let _ = writeln!(o, "use ace_syntax_runtime::snapshot::Snapshot;");
    let _ = writeln!(o, "use auto_parser_core::ParserSession;");
    let _ = writeln!(o, "use auto_parser_dialect::{{DialectDiagnostic, DialectError, Result}};");
    let _ = writeln!(o);
    let _ = writeln!(o, "pub const GENERATOR_VERSION: &str = {};", rs_str(&ir.generator_version));
    let _ = writeln!(o, "pub const GRAMMAR_ID: &str = {};", rs_str(&ir.grammar_id));
    let _ = writeln!(o, "pub const SOURCE_HASH: &str = {};", rs_str(&ir.source_hash));
    let _ = writeln!(o, "pub const PROFILE_NAME: &str = {};", rs_str(&ir.profile));
    let _ = writeln!(o, "const PROJECTION_NODE_BUDGET: usize = 1 << 22;");
    let _ = writeln!(o, "const ALLOWS_RECORDS: bool = {};", ir.allows_records);
    let _ = writeln!(o, "const ALLOWS_COLLECTIONS: bool = {};", ir.allows_collections);
    let _ = writeln!(o, "const ALLOWS_AUTO: bool = {};", ir.allows_auto);
    let _ = writeln!(o, "const IMPLICIT_VAR_ON_ASSIGN: bool = {};", ir.implicit_var_on_assign);
    let _ = writeln!(o, "const DEFAULT_TYPE_WORD: TypeWord = {};", rs_type_word(ir.default_type));
    let _ = writeln!(o);

    // Emit static const IDs for every rule, token, and field (sorted deterministically)
    let mut used_idents = BTreeSet::new();
    for (&k, name) in &ir.rule_names {
        let sym = make_const_ident("RULE_", name, k, &mut used_idents);
        let _ = writeln!(o, "pub const {sym}: u32 = {k}; // rule `{name}`");
    }
    for (&k, name) in &ir.token_names {
        let sym = make_const_ident("TOK_", name, k, &mut used_idents);
        let _ = writeln!(o, "pub const {sym}: u32 = {k}; // token `{name}`");
    }
    for (&f, name) in &ir.field_names {
        let sym = make_const_ident("FIELD_", name, f, &mut used_idents);
        let _ = writeln!(o, "pub const {sym}: u32 = {f}; // field `{name}`");
    }
    let _ = writeln!(o);

    // Static match dispatchers
    let _ = writeln!(o, "#[inline]");
    let _ = writeln!(o, "fn is_unwrap_rule(kind: u32) -> bool {{");
    emit_u32_match_bool(&mut o, "kind", &ir.unwrap_rules);
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let _ = writeln!(o, "#[inline]");
    let _ = writeln!(o, "fn is_top_skip_token(kind: u32) -> bool {{");
    emit_u32_match_bool(&mut o, "kind", &ir.top_skip_tokens);
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let _ = writeln!(o, "#[inline]");
    let _ = writeln!(o, "fn is_block_skip_token(kind: u32) -> bool {{");
    emit_u32_match_bool(&mut o, "kind", &ir.block_skip_tokens);
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let _ = writeln!(o, "#[inline]");
    let _ = writeln!(o, "fn is_noop_rule(kind: u32) -> bool {{");
    emit_u32_match_bool(&mut o, "kind", &ir.noop_rules);
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let _ = writeln!(o, "#[inline]");
    let _ = writeln!(o, "fn lookup_binop(kind: u32) -> Option<i32> {{");
    if ir.binops.is_empty() {
        let _ = writeln!(o, "    let _ = kind; None");
    } else {
        let _ = writeln!(o, "    match kind {{");
        for (&k, bop) in &ir.binops {
            let code = binop_code(*bop);
            let _ = writeln!(o, "        {k} => Some({code}), // {:?}", bop);
        }
        let _ = writeln!(o, "        _ => None,");
        let _ = writeln!(o, "    }}");
    }
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let _ = writeln!(o, "#[inline]");
    let _ = writeln!(o, "fn binop_from_code(code: i32) -> Option<BinOp> {{");
    let _ = writeln!(o, "    match code {{");
    for (op, code) in BINOP_CODES {
        if let Some(ast_op) = op.to_ast_binop() {
            let _ = writeln!(o, "        {code} => Some({}),", rs_binop(ast_op));
        }
    }
    let _ = writeln!(o, "        _ => None,");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let _ = writeln!(o, "#[inline]");
    let _ = writeln!(o, "fn lookup_type_alias(name: &str) -> Option<TypeWord> {{");
    let _ = writeln!(o, "    match name {{");
    for (k, v) in &ir.type_aliases {
        let _ = writeln!(o, "        {} => Some({}),", rs_str(k), rs_type_word(*v));
    }
    let _ = writeln!(o, "        _ => None,");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let _ = writeln!(o, "#[inline]");
    let _ = writeln!(o, "fn is_int_lit_token(kind: u32) -> bool {{");
    emit_u32_match_bool(&mut o, "kind", &ir.int_lit_tokens);
    let _ = writeln!(o, "}}");
    let _ = writeln!(o, "#[inline]");
    let _ = writeln!(o, "fn is_float_lit_token(kind: u32) -> bool {{");
    emit_u32_match_bool(&mut o, "kind", &ir.float_lit_tokens);
    let _ = writeln!(o, "}}");
    let _ = writeln!(o, "#[inline]");
    let _ = writeln!(o, "fn is_str_lit_token(kind: u32) -> bool {{");
    emit_u32_match_bool(&mut o, "kind", &ir.str_lit_tokens);
    let _ = writeln!(o, "}}");
    let _ = writeln!(o, "#[inline]");
    let _ = writeln!(o, "fn is_bool_true_token(kind: u32) -> bool {{");
    emit_u32_match_bool(&mut o, "kind", &ir.bool_true_tokens);
    let _ = writeln!(o, "}}");
    let _ = writeln!(o, "#[inline]");
    let _ = writeln!(o, "fn is_bool_false_token(kind: u32) -> bool {{");
    emit_u32_match_bool(&mut o, "kind", &ir.bool_false_tokens);
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    // Zero-allocation CST view
    let _ = writeln!(o, "struct CstView<'a> {{");
    let _ = writeln!(o, "    grammar: &'a GrammarProgram,");
    let _ = writeln!(o, "    tree: &'a CstTree,");
    let _ = writeln!(o, "    snap: &'a Snapshot,");
    let _ = writeln!(o, "    source: &'a str,");
    let _ = writeln!(o, "    index: &'a LineIndex,");
    let _ = writeln!(o, "    declared_records: HashSet<String>,");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let _ = writeln!(o, "impl<'a> CstView<'a> {{");
    let _ = writeln!(o, "    #[inline]");
    let _ = writeln!(o, "    fn is_token(&self, kind: u32) -> bool {{ (TOKEN_KIND_BASE..RULE_KIND_BASE).contains(&kind) }}");
    let _ = writeln!(o, "    fn kind_name(&self, kind: u32) -> String {{");
    let _ = writeln!(o, "        match kind {{");
    let _ = writeln!(o, "            KIND_ERROR => \"ERROR\".to_string(),");
    let _ = writeln!(o, "            KIND_MISSING => \"MISSING\".to_string(),");
    let _ = writeln!(o, "            KIND_CALL => \"CALL\".to_string(),");
    let _ = writeln!(o, "            KIND_POSTFIX => \"POSTFIX\".to_string(),");
    let _ = writeln!(o, "            k if (TOKEN_KIND_BASE..RULE_KIND_BASE).contains(&k) => {{");
    let _ = writeln!(o, "                let idx = (k - TOKEN_KIND_BASE) as usize;");
    let _ = writeln!(o, "                self.grammar.tokens.get(idx).map(|t| t.name.clone()).unwrap_or_else(|| format!(\"TOKEN({{idx}})\"))");
    let _ = writeln!(o, "            }}");
    let _ = writeln!(o, "            k if k >= RULE_KIND_BASE => {{");
    let _ = writeln!(o, "                let idx = (k - RULE_KIND_BASE) as usize;");
    let _ = writeln!(o, "                self.grammar.rules.get(idx).map(|r| r.name.clone()).unwrap_or_else(|| format!(\"RULE({{idx}})\"))");
    let _ = writeln!(o, "            }}");
    let _ = writeln!(o, "            k => format!(\"KIND({{k}})\"),");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "    #[inline]");
    let _ = writeln!(o, "    fn node_span(&self, nid: u32) -> Span {{ let (s, e) = self.tree.abs_range(nid); Span {{ start: s as usize, end: e as usize }} }}");
    let _ = writeln!(o, "    #[inline]");
    let _ = writeln!(o, "    fn node_text(&self, nid: u32) -> &str {{ let (s, e) = self.tree.abs_range(nid); let len = self.source.len(); &self.source[(s as usize).min(len)..(e as usize).min(len)] }}");
    let _ = writeln!(o, "    fn diag_node(&self, code: &str, nid: u32, message: impl Into<String>) -> DialectDiagnostic {{");
    let _ = writeln!(o, "        let (s, e) = self.tree.abs_range(nid);");
    let _ = writeln!(o, "        DialectDiagnostic::spanned(code, \"project\", message, self.snap, self.index, s, e)");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "    fn non_trivia_children(&self, nid: u32) -> Vec<u32> {{");
    let _ = writeln!(o, "        let mut out = Vec::new();");
    let _ = writeln!(o, "        self.tree.for_each_child(nid, |c, _| {{");
    let _ = writeln!(o, "            let nd = self.tree.node(c);");
    let _ = writeln!(o, "            if nd.flags & (FLAG_TRIVIA | FLAG_ERROR | FLAG_MISSING) == 0 {{ out.push(c); }}");
    let _ = writeln!(o, "        }});");
    let _ = writeln!(o, "        out");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "    fn unwrap_transparent(&self, mut nid: u32) -> u32 {{");
    let _ = writeln!(o, "        loop {{");
    let _ = writeln!(o, "            let kind = self.tree.kind(nid);");
    let _ = writeln!(o, "            if !is_unwrap_rule(kind) {{ break; }}");
    let _ = writeln!(o, "            let kids = self.non_trivia_children(nid);");
    let _ = writeln!(o, "            if kids.len() == 1 {{ nid = kids[0]; continue; }}");
    if let Some(grp) = ir.group {
        let _ = writeln!(
            o,
            "            if kids.len() == 3 && self.tree.kind(kids[0]) == {} && self.tree.kind(kids[2]) == {} {{ nid = kids[1]; continue; }}",
            grp.open_token, grp.close_token
        );
    }
    let _ = writeln!(o, "            break;");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        nid");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "    fn field_child(&self, nid: u32, field_id: u32) -> Option<u32> {{");
    let _ = writeln!(o, "        if field_id == NO_FIELD {{ return None; }}");
    let _ = writeln!(o, "        let mut hit = None;");
    let _ = writeln!(o, "        self.tree.for_each_child(nid, |c, f| {{");
    let _ = writeln!(o, "            if f == field_id && hit.is_none() && self.tree.node(c).flags & FLAG_TRIVIA == 0 {{ hit = Some(c); }}");
    let _ = writeln!(o, "        }});");
    let _ = writeln!(o, "        hit");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "    fn find_ident_in_field(&self, parent: u32, field_id: u32, ctx: &str) -> std::result::Result<Ident, DialectDiagnostic> {{");
    let _ = writeln!(o, "        let child = self.field_child(parent, field_id).ok_or_else(|| self.diag_node(\"dialect.missing-field\", parent, format!(\"missing expected field `{{ctx}}` on `{{}}`\", self.kind_name(self.tree.kind(parent)))))?;");
    let _ = writeln!(o, "        let un = self.unwrap_transparent(child);");
    let _ = writeln!(o, "        let text = self.node_text(un).trim().to_string();");
    let _ = writeln!(o, "        if text.is_empty() {{ return Err(self.diag_node(\"dialect.empty-ident\", un, format!(\"empty identifier in `{{ctx}}`\"))); }}");
    let _ = writeln!(o, "        Ok(Ident {{ name: text, span: self.node_span(un) }})");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "    fn find_first_token_kind(&self, root: u32) -> Option<u32> {{");
    let _ = writeln!(o, "        let mut stack = vec![root];");
    let _ = writeln!(o, "        while let Some(id) = stack.pop() {{");
    let _ = writeln!(o, "            let nd = self.tree.node(id);");
    let _ = writeln!(o, "            if nd.flags & FLAG_TRIVIA != 0 {{ continue; }}");
    let _ = writeln!(o, "            if self.is_token(nd.kind) && self.tree.child_count(id) == 0 {{ return Some(nd.kind); }}");
    let _ = writeln!(o, "            for &c in self.non_trivia_children(id).iter().rev() {{ stack.push(c); }}");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        None");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "    fn map_type_ident(&self, ident: &Ident) -> std::result::Result<TypeAnn, DialectDiagnostic> {{");
    let _ = writeln!(o, "        if let Some(tw) = lookup_type_alias(&ident.name) {{ return Ok(TypeAnn {{ kind: TypeRef::Builtin(tw), span: ident.span }}); }}");
    let _ = writeln!(o, "        if ALLOWS_RECORDS && self.declared_records.contains(&ident.name) {{ return Ok(TypeAnn {{ kind: TypeRef::Record(ident.clone()), span: ident.span }}); }}");
    let _ = writeln!(o, "        Err(DialectDiagnostic::spanned(\"dialect.unknown-type\", \"project\", format!(\"type `{{}}` is not mapped under `{{}}` profile\", ident.name, PROFILE_NAME), self.snap, self.index, ident.span.start as u64, ident.span.end as u64))");
    let _ = writeln!(o, "    }}");

    // parse_auto_type_text & extract_type_ann_child
    o.push_str(RUST_TYPE_AND_LIT_HELPERS);

    // project_params
    emit_rust_project_params(&mut o, ir);

    // project_record
    if let Some(rm) = &ir.record_rule {
        let _ = writeln!(o, "    fn project_record(&self, nid: u32) -> std::result::Result<TypeItem, DialectDiagnostic> {{");
        let _ = writeln!(o, "        let name = self.find_ident_in_field(nid, {}, \"record.name\")?;", rm.name_field);
        let _ = writeln!(o, "        let mut fields = Vec::new();");
        let _ = writeln!(o, "        for raw_child in self.non_trivia_children(nid) {{");
        let _ = writeln!(o, "            let child = self.unwrap_transparent(raw_child);");
        let _ = writeln!(o, "            if self.tree.kind(child) != {} {{ continue; }}", rm.field_rule);
        let _ = writeln!(o, "            let fname = self.find_ident_in_field(child, {}, \"field.name\")?;", rm.field_name);
        let _ = writeln!(o, "            let fty = self.extract_type_ann_child(child, Some({}), Some({}))?.ok_or_else(|| self.diag_node(\"dialect.missing-field-type\", child, format!(\"record field `{{}}` missing type annotation\", fname.name)))?;", rm.field_type_rule, rm.field_type_field);
        let _ = writeln!(o, "            fields.push(FieldDecl {{ name: fname, ty: fty, readonly: false, span: self.node_span(child) }});");
        let _ = writeln!(o, "        }}");
        let _ = writeln!(o, "        Ok(TypeItem {{ name, type_params: Vec::new(), instance: None, conforms: Vec::new(), spec_memberships: Vec::new(), fields, methods: Vec::new(), span: self.node_span(nid) }})");
        let _ = writeln!(o, "    }}");
    }

    // project_enum
    if let Some(em) = &ir.enum_rule {
        let _ = writeln!(o, "    fn project_enum(&self, nid: u32) -> std::result::Result<EnumItem, DialectDiagnostic> {{");
        let _ = writeln!(o, "        let name = self.find_ident_in_field(nid, {}, \"enum.name\")?;", em.name_field);
        let _ = writeln!(o, "        let mut arms = Vec::new();");
        let _ = writeln!(o, "        for raw in self.non_trivia_children(nid) {{");
        let _ = writeln!(o, "            let child = self.unwrap_transparent(raw);");
        let _ = writeln!(o, "            if self.tree.kind(child) != {} {{ continue; }}", em.arm_rule);
        let _ = writeln!(o, "            let arm_name = self.find_ident_in_field(child, {}, \"enum.arm-name\")?;", em.arm_name_field);
        let _ = writeln!(o, "            let payload = self.extract_type_ann_child(child, {:?}, {:?})?;", em.arm_payload_rule, em.arm_payload_field);
        let _ = writeln!(o, "            arms.push(EnumArm {{ name: arm_name, payload, fields: Vec::new(), disc: None, span: self.node_span(child) }});");
        let _ = writeln!(o, "        }}");
        let _ = writeln!(o, "        Ok(EnumItem {{ name, type_params: Vec::new(), instance: None, spec_witnesses: false, arms, methods: Vec::new(), span: self.node_span(nid) }})");
        let _ = writeln!(o, "    }}");
    }

    // project_const
    if let Some(cm) = &ir.const_rule {
        let _ = writeln!(o, "    fn project_const(&self, nid: u32) -> std::result::Result<ConstItem, DialectDiagnostic> {{");
        let _ = writeln!(o, "        let name = self.find_ident_in_field(nid, {}, \"const.name\")?;", cm.name_field);
        let _ = writeln!(o, "        let ty = self.extract_type_ann_child(nid, {:?}, {:?})?.unwrap_or(TypeAnn {{ kind: TypeRef::Builtin(DEFAULT_TYPE_WORD), span: name.span }});", cm.type_rule, cm.type_field);
        let _ = writeln!(o, "        let val_nid = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-const-value\", nid, \"`const` missing value\"))?;", cm.value_field);
        let _ = writeln!(o, "        let value = self.project_expr(val_nid)?;");
        let _ = writeln!(o, "        Ok(ConstItem {{ name, ty, value, span: self.node_span(nid) }})");
        let _ = writeln!(o, "    }}");
    }

    // project_fn
    if let Some(fm) = &ir.fn_rule {
        let br = ir.block_rule.expect("validated");
        let _ = writeln!(o, "    fn project_fn(&self, nid: u32) -> std::result::Result<FnItem, DialectDiagnostic> {{");
        let _ = writeln!(o, "        let name = self.find_ident_in_field(nid, {}, \"fn.name\")?;", fm.name_field);
        let _ = writeln!(o, "        let params = match self.field_child(nid, {}) {{ Some(pn) => self.project_params(pn)?, None => Vec::new() }};", fm.params_field);
        let _ = writeln!(o, "        let ret = match self.extract_type_ann_child(nid, {:?}, {:?})? {{ Some(ty) => ty, None => TypeAnn {{ kind: TypeRef::Builtin(DEFAULT_TYPE_WORD), span: name.span }} }};", fm.ret_type_rule, fm.ret_type_field);
        let _ = writeln!(o, "        let body_node = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-fn-body\", nid, \"function is missing `body`\"))?;", fm.body_field);
        let _ = writeln!(o, "        let body_node = self.unwrap_transparent(body_node);");
        let _ = writeln!(o, "        if self.tree.kind(body_node) != {br} {{ return Err(self.diag_node(\"dialect.invalid-fn-body\", body_node, format!(\"expected block rule `{{}}`, found `{{}}`\", self.kind_name({br}), self.kind_name(self.tree.kind(body_node))))); }}");
        let _ = writeln!(o, "        let mut scopes: Vec<HashSet<String>> = vec![params.iter().map(|p| p.name.name.clone()).collect()];");
        let _ = writeln!(o, "        let body = self.project_block(body_node, &mut scopes)?;");
        let _ = writeln!(o, "        Ok(FnItem {{ name, type_params: Vec::new(), params, ret, body, span: self.node_span(nid), receiver: Receiver::Free, owner: None, script: false, proto: false, test_attribute: None }})");
        let _ = writeln!(o, "    }}");
    }

    // Iterative project_expr & project_block + helpers
    emit_rust_iterative_engine(&mut o, ir);

    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    // Public entry point
    let _ = writeln!(o, "pub fn project_cst_to_ast(session: &ParserSession, source: &str) -> Result<Program> {{");
    let _ = writeln!(o, "    let grammar = session.program();");
    let _ = writeln!(o, "    let tree = &session.output().tree;");
    let _ = writeln!(o, "    let snap = session.snapshot();");
    let _ = writeln!(o, "    let index = LineIndex::build(snap);");
    let _ = writeln!(o, "    if !session.output().lex_diags.is_empty() || !tree.diags.is_empty() || tree.has_error_nodes() {{");
    let _ = writeln!(o, "        let mut diags = Vec::new();");
    let _ = writeln!(o, "        for ld in &session.output().lex_diags {{");
    let _ = writeln!(o, "            diags.push(DialectDiagnostic::spanned(\"dialect.syntax-lex\", \"syntax\", ld.message.clone(), snap, &index, ld.start, ld.end));");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        for sd in &tree.diags {{");
    let _ = writeln!(o, "            diags.push(DialectDiagnostic::spanned(\"dialect.syntax-parse\", \"syntax\", sd.message.clone(), snap, &index, sd.start, sd.end));");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        if diags.is_empty() {{");
    let _ = writeln!(o, "            diags.push(DialectDiagnostic::unspanned(\"dialect.syntax-error-node\", \"syntax\", \"CST contains recovered ERROR/MISSING nodes\"));");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        return Err(DialectError::Syntax(diags));");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "    let mut top_nodes = Vec::new();");
    let _ = writeln!(o, "    for raw_child in tree.children(tree.root) {{");
    let _ = writeln!(o, "        let nd = tree.node(raw_child);");
    let _ = writeln!(o, "        if nd.flags & (FLAG_TRIVIA | FLAG_ERROR | FLAG_MISSING) != 0 {{ continue; }}");
    let _ = writeln!(o, "        top_nodes.push(raw_child);");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "    let mut ctx = CstView {{ grammar, tree, snap, source, index: &index, declared_records: HashSet::new() }};");
    let _ = writeln!(o, "    let mut declared_records = HashSet::new();");
    if let Some(rm) = &ir.record_rule {
        let _ = writeln!(o, "    for &raw_child in &top_nodes {{");
        let _ = writeln!(o, "        let child = ctx.unwrap_transparent(raw_child);");
        let _ = writeln!(o, "        if tree.kind(child) == {} {{", rm.rule_kind);
        let _ = writeln!(o, "            if let Ok(name) = ctx.find_ident_in_field(child, {}, \"record.name\") {{ declared_records.insert(name.name); }}", rm.name_field);
        let _ = writeln!(o, "        }}");
        let _ = writeln!(o, "    }}");
    }
    if let Some(em) = &ir.enum_rule {
        let _ = writeln!(o, "    for &raw_child in &top_nodes {{");
        let _ = writeln!(o, "        let child = ctx.unwrap_transparent(raw_child);");
        let _ = writeln!(o, "        if tree.kind(child) == {} {{", em.rule_kind);
        let _ = writeln!(o, "            if let Ok(name) = ctx.find_ident_in_field(child, {}, \"enum.name\") {{ declared_records.insert(name.name); }}", em.name_field);
        let _ = writeln!(o, "        }}");
        let _ = writeln!(o, "    }}");
    }
    let _ = writeln!(o, "    ctx.declared_records = declared_records;");
    let _ = writeln!(o, "    let mut items = Vec::new();");
    let _ = writeln!(o, "    let mut diags = Vec::new();");
    let _ = writeln!(o, "    for raw_child in top_nodes {{");
    let _ = writeln!(o, "        let child = ctx.unwrap_transparent(raw_child);");
    let _ = writeln!(o, "        let kind = tree.kind(child);");
    let _ = writeln!(o, "        if ctx.is_token(kind) && is_top_skip_token(kind) {{ continue; }}");
    let _ = writeln!(o, "        match kind {{");
    if let Some(fm) = &ir.fn_rule {
        let _ = writeln!(o, "            {} => match ctx.project_fn(child) {{ Ok(f) => items.push(Item::Fn(f)), Err(d) => diags.push(d) }},", fm.rule_kind);
    }
    if let Some(rm) = &ir.record_rule {
        let _ = writeln!(o, "            {} => match ctx.project_record(child) {{ Ok(t) => items.push(Item::Type(t)), Err(d) => diags.push(d) }},", rm.rule_kind);
    }
    if let Some(em) = &ir.enum_rule {
        let _ = writeln!(o, "            {} => match ctx.project_enum(child) {{ Ok(e) => items.push(Item::Enum(e)), Err(d) => diags.push(d) }},", em.rule_kind);
    }
    if let Some(cm) = &ir.const_rule {
        let _ = writeln!(o, "            {} => match ctx.project_const(child) {{ Ok(c) => items.push(Item::Const(c)), Err(d) => diags.push(d) }},", cm.rule_kind);
    }
    let _ = writeln!(o, "            _ => diags.push(ctx.diag_node(\"dialect.unsupported-top-level\", child, format!(\"top-level construct `{{}}` is not mapped in `{{}}` profile\", ctx.kind_name(kind), PROFILE_NAME))),");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "    if !diags.is_empty() {{ return Err(DialectError::Project(diags)); }}");
    let _ = writeln!(o, "    Ok(Program {{ items }})");
    let _ = writeln!(o, "}}");

    Ok(o)
}

fn emit_rust_project_params(o: &mut String, ir: &CodegenIr) {
    let _ = writeln!(o, "    fn project_params(&self, pnode: u32) -> std::result::Result<Vec<Param>, DialectDiagnostic> {{");
    let Some(pl) = &ir.param_list_rule else {
        let _ = writeln!(o, "        Err(self.diag_node(\"dialect.missing-param-list-mapping\", pnode, \"parameters are present in CST, but `rules.param-list` is not configured\"))");
        let _ = writeln!(o, "    }}");
        return;
    };
    let _ = writeln!(o, "        let root = self.unwrap_transparent(pnode);");
    let _ = writeln!(o, "        let mut params = Vec::new();");
    let _ = writeln!(o, "        let mut stack = vec![root];");
    let _ = writeln!(o, "        while let Some(cur) = stack.pop() {{");
    let _ = writeln!(o, "            let k = self.tree.kind(cur);");
    match &pl.item {
        ParamItemSpec::Token { token_kind } => {
            let _ = writeln!(o, "            if k == {token_kind} && self.tree.child_count(cur) == 0 {{");
            let _ = writeln!(o, "                let span = self.node_span(cur);");
            let _ = writeln!(o, "                let name = Ident {{ name: self.node_text(cur).trim().to_string(), span }};");
            let _ = writeln!(o, "                params.push(Param {{ name, ty: TypeAnn {{ kind: TypeRef::Builtin(DEFAULT_TYPE_WORD), span }}, mode: ParamMode::Default, default: None, span }});");
            let _ = writeln!(o, "            }} else if k >= RULE_KIND_BASE {{");
            let _ = writeln!(o, "                for &c in self.non_trivia_children(cur).iter().rev() {{ stack.push(c); }}");
            let _ = writeln!(o, "            }}");
        }
        ParamItemSpec::Rule {
            rule_kind,
            name_field,
            type_rule,
            type_field,
        } => {
            let _ = writeln!(o, "            if k == {rule_kind} {{");
            let _ = writeln!(o, "                let name = self.find_ident_in_field(cur, {name_field}, \"param.name\")?;");
            let _ = writeln!(o, "                let ty = match self.extract_type_ann_child(cur, {type_rule:?}, {type_field:?})? {{ Some(t) => t, None => TypeAnn {{ kind: TypeRef::Builtin(DEFAULT_TYPE_WORD), span: name.span }} }};");
            let _ = writeln!(o, "                params.push(Param {{ name, ty, mode: ParamMode::Default, default: None, span: self.node_span(cur) }});");
            let _ = writeln!(o, "            }} else if k >= RULE_KIND_BASE {{");
            let _ = writeln!(o, "                for &c in self.non_trivia_children(cur).iter().rev() {{ stack.push(c); }}");
            let _ = writeln!(o, "            }}");
        }
    }
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        Ok(params)");
    let _ = writeln!(o, "    }}");
}

fn emit_rust_iterative_engine(o: &mut String, ir: &CodegenIr) {
    // Emit extract_assign_target, extract_member_ident, collect_separated_nids
    let _ = writeln!(o, "    fn extract_assign_target(&self, lhs: &Expr, lhs_nid: u32) -> std::result::Result<AssignTarget, DialectDiagnostic> {{");
    let _ = writeln!(o, "        let mut rev_path = Vec::new();");
    let _ = writeln!(o, "        let mut cur = lhs;");
    let _ = writeln!(o, "        loop {{");
    let _ = writeln!(o, "            match &cur.kind {{");
    let _ = writeln!(o, "                ExprKind::Var(ident) => {{ rev_path.reverse(); return Ok(AssignTarget {{ base: ident.clone(), path: rev_path }}); }}");
    let _ = writeln!(o, "                ExprKind::Field {{ base, name }} if ALLOWS_RECORDS => {{ rev_path.push(name.clone()); cur = base; }}");
    let _ = writeln!(o, "                _ => return Err(self.diag_node(\"dialect.invalid-assign-target\", lhs_nid, format!(\"invalid assignment target under `{{}}` profile\", PROFILE_NAME))),");
    let _ = writeln!(o, "            }}");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "    fn extract_member_ident(&self, member_nid: u32, member_token: u32) -> std::result::Result<Ident, DialectDiagnostic> {{");
    let _ = writeln!(o, "        let mut stack = vec![member_nid];");
    let _ = writeln!(o, "        while let Some(cur) = stack.pop() {{");
    let _ = writeln!(o, "            if self.tree.kind(cur) == member_token && self.tree.child_count(cur) == 0 {{");
    let _ = writeln!(o, "                return Ok(Ident {{ name: self.node_text(cur).trim().to_string(), span: self.node_span(cur) }});");
    let _ = writeln!(o, "            }}");
    let _ = writeln!(o, "            for &c in self.non_trivia_children(cur).iter().rev() {{ stack.push(c); }}");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        Err(self.diag_node(\"dialect.missing-member-ident\", member_nid, \"member access missing identifier token\"))");
    let _ = writeln!(o, "    }}");
    let _ = writeln!(o, "    fn collect_separated_nids(&self, container_nid: u32, items_rule: u32, sep_rule: Option<u32>, punct_tokens: &[u32]) -> Vec<u32> {{");
    let _ = writeln!(o, "        let Some(items_nid) = self.non_trivia_children(container_nid).into_iter().find(|&c| self.tree.kind(c) == items_rule) else {{ return Vec::new(); }};");
    let _ = writeln!(o, "        let mut out = Vec::new();");
    let _ = writeln!(o, "        let mut stack = Vec::new();");
    let _ = writeln!(o, "        for c in self.non_trivia_children(items_nid).into_iter().rev() {{ stack.push(c); }}");
    let _ = writeln!(o, "        while let Some(cur) = stack.pop() {{");
    let _ = writeln!(o, "            let ck = self.tree.kind(cur);");
    let _ = writeln!(o, "            if self.is_token(ck) && punct_tokens.contains(&ck) {{ continue; }}");
    let _ = writeln!(o, "            if Some(ck) == sep_rule {{");
    let _ = writeln!(o, "                for c in self.non_trivia_children(cur).into_iter().rev() {{ stack.push(c); }}");
    let _ = writeln!(o, "                continue;");
    let _ = writeln!(o, "            }}");
    let _ = writeln!(o, "            out.push(cur);");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        out");
    let _ = writeln!(o, "    }}");

    // Iterative project_expr with explicit frame stack (zero thread-stack recursion for unary/group/binary/list/postfix chains)
    let _ = writeln!(o, "    fn project_expr(&self, root_nid: u32) -> std::result::Result<Expr, DialectDiagnostic> {{");
    let _ = writeln!(o, "        enum EFrame {{");
    let _ = writeln!(o, "            Enter(u32),");
    let _ = writeln!(o, "            FinishBinary {{ op: BinOp, span: Span }},");
    let _ = writeln!(o, "            FinishUnary {{ op: UnaryOp, span: Span }},");
    let _ = writeln!(o, "            FinishArray {{ count: usize, span: Span }},");
    let _ = writeln!(o, "            FinishPostfix {{ head: Ident, full_span: Span, ops: Vec<PostOp> }},");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        enum PostOp {{");
    let _ = writeln!(o, "            Field {{ member: Ident, span: Span }},");
    let _ = writeln!(o, "            MethodCall {{ member: Ident, arg_count: usize, span: Span }},");
    let _ = writeln!(o, "            Call {{ arg_count: usize, span: Span }},");
    let _ = writeln!(o, "            Index {{ span: Span }},");
    let _ = writeln!(o, "            Propagate {{ span: Span }},");
    let _ = writeln!(o, "            UnwrapOr {{ span: Span }},");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        let mut frames = vec![EFrame::Enter(root_nid)];");
    let _ = writeln!(o, "        let mut vals: Vec<Expr> = Vec::new();");
    let _ = writeln!(o, "        let mut steps: usize = 0;");
    let _ = writeln!(o, "        while let Some(frame) = frames.pop() {{");
    let _ = writeln!(o, "            steps += 1;");
    let _ = writeln!(o, "            if steps > PROJECTION_NODE_BUDGET {{");
    let _ = writeln!(o, "                return Err(self.diag_node(\"dialect.projection-budget-exceeded\", root_nid, \"expression projection exceeded node budget\"));");
    let _ = writeln!(o, "            }}");
    let _ = writeln!(o, "            match frame {{");
    let _ = writeln!(o, "                EFrame::FinishBinary {{ op, span }} => {{");
    let _ = writeln!(o, "                    let rhs = vals.pop().expect(\"rhs\");");
    let _ = writeln!(o, "                    let lhs = vals.pop().expect(\"lhs\");");
    let _ = writeln!(o, "                    vals.push(Expr {{ kind: ExprKind::Binary {{ op, lhs: Box::new(lhs), rhs: Box::new(rhs) }}, span }});");
    let _ = writeln!(o, "                }}");
    let _ = writeln!(o, "                EFrame::FinishUnary {{ op, span }} => {{");
    let _ = writeln!(o, "                    let operand = vals.pop().expect(\"operand\");");
    let _ = writeln!(o, "                    vals.push(Expr {{ kind: ExprKind::Unary {{ op, operand: Box::new(operand) }}, span }});");
    let _ = writeln!(o, "                }}");
    let _ = writeln!(o, "                EFrame::FinishArray {{ count, span }} => {{");
    let _ = writeln!(o, "                    let start = vals.len() - count;");
    let _ = writeln!(o, "                    let elems = vals.split_off(start);");
    let _ = writeln!(o, "                    vals.push(Expr {{ kind: ExprKind::ArrayLit(elems), span }});");
    let _ = writeln!(o, "                }}");
    let _ = writeln!(o, "                EFrame::FinishPostfix {{ head, full_span, ops }} => {{");
    let _ = writeln!(o, "                    let mut total_exprs = 0usize;");
    let _ = writeln!(o, "                    for op in &ops {{");
    let _ = writeln!(o, "                        match op {{");
    let _ = writeln!(o, "                            PostOp::MethodCall {{ arg_count, .. }} | PostOp::Call {{ arg_count, .. }} => total_exprs += *arg_count,");
    let _ = writeln!(o, "                            PostOp::Index {{ .. }} | PostOp::UnwrapOr {{ .. }} => total_exprs += 1,");
    let _ = writeln!(o, "                            PostOp::Field {{ .. }} | PostOp::Propagate {{ .. }} => {{}}");
    let _ = writeln!(o, "                        }}");
    let _ = writeln!(o, "                    }}");
    let _ = writeln!(o, "                    let mut pool = vals.split_off(vals.len() - total_exprs).into_iter();");
    let _ = writeln!(o, "                    let head_span = head.span;");
    let _ = writeln!(o, "                    let mut expr = Expr {{ kind: ExprKind::Var(head), span: head_span }};");
    let _ = writeln!(o, "                    for op in ops {{");
    let _ = writeln!(o, "                        match op {{");
    let _ = writeln!(o, "                            PostOp::Field {{ member, span }} => {{ let sp = expr.span.join(span); expr = Expr {{ kind: ExprKind::Field {{ base: Box::new(expr), name: member }}, span: sp }}; }}");
    let _ = writeln!(o, "                            PostOp::MethodCall {{ member, arg_count, span }} => {{ let args = (0..arg_count).map(|_| Arg::Pos(pool.next().expect(\"arg\"))).collect(); let sp = expr.span.join(span); expr = Expr {{ kind: ExprKind::MethodCall {{ recv: Box::new(expr), name: member, args, instance: None }}, span: sp }}; }}");
    let _ = writeln!(o, "                            PostOp::Index {{ span }} => {{ let index = pool.next().expect(\"idx\"); let sp = expr.span.join(span); expr = Expr {{ kind: ExprKind::Index {{ base: Box::new(expr), index: Box::new(index) }}, span: sp }}; }}");
    let _ = writeln!(o, "                            PostOp::Propagate {{ span }} => {{ let sp = expr.span.join(span); expr = Expr {{ kind: ExprKind::Propagate {{ inner: Box::new(expr) }}, span: sp }}; }}");
    let _ = writeln!(o, "                            PostOp::UnwrapOr {{ span }} => {{ let fallback = pool.next().expect(\"fb\"); let sp = expr.span.join(span); expr = Expr {{ kind: ExprKind::UnwrapOr {{ inner: Box::new(expr), fallback: Box::new(fallback) }}, span: sp }}; }}");
    let _ = writeln!(o, "                            PostOp::Call {{ arg_count, span }} => {{");
    let _ = writeln!(o, "                                let args = (0..arg_count).map(|_| Arg::Pos(pool.next().expect(\"arg\"))).collect();");
    let _ = writeln!(o, "                                if let ExprKind::Var(ref callee) = expr.kind {{ let sp = callee.span.join(span); expr = Expr {{ kind: ExprKind::Call {{ callee: callee.clone(), args }}, span: sp }}; }}");
    let _ = writeln!(o, "                                else {{ let sp = expr.span.join(span); expr = Expr {{ kind: ExprKind::CallValue {{ callee: Box::new(expr), args }}, span: sp }}; }}");
    let _ = writeln!(o, "                            }}");
    let _ = writeln!(o, "                        }}");
    let _ = writeln!(o, "                    }}");
    let _ = writeln!(o, "                    expr.span = full_span;");
    let _ = writeln!(o, "                    vals.push(expr);");
    let _ = writeln!(o, "                }}");
    let _ = writeln!(o, "                EFrame::Enter(raw_nid) => {{");
    let _ = writeln!(o, "                    let nid = self.unwrap_transparent(raw_nid);");
    let _ = writeln!(o, "                    let kind = self.tree.kind(nid);");
    let _ = writeln!(o, "                    let span = self.node_span(nid);");
    let _ = writeln!(o, "                    let kids = self.non_trivia_children(nid);");
    // 1. binop
    let _ = writeln!(o, "                    if !kids.is_empty() {{");
    let _ = writeln!(o, "                        if let Some(bcode) = lookup_binop(kind) {{");
    let _ = writeln!(o, "                            if kids.len() != 3 {{ return Err(self.diag_node(\"dialect.malformed-binop\", nid, format!(\"expected 3 children in Pratt binop `{{}}`, found {{}}\", self.kind_name(kind), kids.len()))); }}");
    let _ = writeln!(o, "                            let Some(ast_op) = binop_from_code(bcode) else {{ return Err(self.diag_node(\"dialect.assign-in-expr\", nid, \"assignment operator `=` cannot be used inside an expression\")); }};");
    let _ = writeln!(o, "                            frames.push(EFrame::FinishBinary {{ op: ast_op, span }});");
    let _ = writeln!(o, "                            frames.push(EFrame::Enter(kids[2]));");
    let _ = writeln!(o, "                            frames.push(EFrame::Enter(kids[0]));");
    let _ = writeln!(o, "                            continue;");
    let _ = writeln!(o, "                        }}");
    let _ = writeln!(o, "                    }}");
    // 2. group
    if let Some(grp) = ir.group {
        let _ = writeln!(o, "                    if kids.len() == 3 && self.tree.kind(kids[0]) == {} && self.tree.kind(kids[2]) == {} {{ frames.push(EFrame::Enter(kids[1])); continue; }}", grp.open_token, grp.close_token);
    }
    // 3. unary
    if !ir.unary_rules.is_empty() {
        let _ = writeln!(o, "                    match kind {{");
        for (&rk, um) in &ir.unary_rules {
            let tok_arr: Vec<String> = um.op_tokens.iter().map(|t| t.to_string()).collect();
            let op_expr = rs_unary(um.op);
            let _ = writeln!(o, "                        {rk} => {{");
            let _ = writeln!(o, "                            let ops: &[u32] = &[{}];", tok_arr.join(", "));
            let _ = writeln!(o, "                            let op_nid = kids.iter().copied().find(|&c| {{ let ck = self.tree.kind(c); !(self.is_token(ck) && ops.contains(&ck)) }}).ok_or_else(|| self.diag_node(\"dialect.missing-unary-operand\", nid, \"unary expression missing operand\"))?;");
            if um.op == ace_core::source::ast::UnaryOp::Neg {
                let _ = writeln!(o, "                            let unwrapped_op = self.unwrap_transparent(op_nid);");
                let _ = writeln!(o, "                            if is_int_lit_token(self.tree.kind(unwrapped_op)) && self.node_text(unwrapped_op).trim() == \"2147483648\" {{ vals.push(Expr {{ kind: ExprKind::IntLit(i32::MIN), span }}); continue; }}");
            }
            let _ = writeln!(o, "                            frames.push(EFrame::FinishUnary {{ op: {op_expr}, span }});");
            let _ = writeln!(o, "                            frames.push(EFrame::Enter(op_nid));");
            let _ = writeln!(o, "                            continue;");
            let _ = writeln!(o, "                        }}");
        }
        let _ = writeln!(o, "                        _ => {{}}");
        let _ = writeln!(o, "                    }}");
    }
    // 4. list literal
    if let Some(lm) = &ir.list_lit_rule {
        let ptoks: Vec<String> = lm.punct_tokens.iter().map(|t| t.to_string()).collect();
        let _ = writeln!(o, "                    if kind == {} {{", lm.rule_kind);
        let _ = writeln!(o, "                        let elem_nids = self.collect_separated_nids(nid, {}, {:?}, &[{}]);", lm.items_rule, lm.item_sep_rule, ptoks.join(", "));
        let _ = writeln!(o, "                        frames.push(EFrame::FinishArray {{ count: elem_nids.len(), span }});");
        let _ = writeln!(o, "                        for en in elem_nids.into_iter().rev() {{ frames.push(EFrame::Enter(en)); }}");
        let _ = writeln!(o, "                        continue;");
        let _ = writeln!(o, "                    }}");
    }
    // 4b. closure
    if let Some(clm) = &ir.closure_rule {
        let _ = writeln!(o, "                    if kind == {} {{", clm.rule_kind);
        let _ = writeln!(o, "                        let params = match self.field_child(nid, {}) {{ Some(pn) => self.project_params(pn)?, None => Vec::new() }};", clm.params_field);
        let _ = writeln!(o, "                        let result = self.extract_type_ann_child(nid, {:?}, {:?})?;", clm.ret_type_rule, clm.ret_type_field);
        let _ = writeln!(o, "                        let body_nid = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-closure-body\", nid, \"closure missing body\"))?;", clm.body_field);
        let _ = writeln!(o, "                        let body_un = self.unwrap_transparent(body_nid);");
        let br = ir.block_rule.expect("validated");
        let _ = writeln!(o, "                        let body = if self.tree.kind(body_un) == {br} {{ let mut scopes = vec![params.iter().map(|p| p.name.name.clone()).collect()]; ClosureBody::Block(self.project_block(body_un, &mut scopes)?) }} else {{ ClosureBody::Expr(self.project_expr(body_un)?) }};");
        let _ = writeln!(o, "                        vals.push(Expr {{ kind: ExprKind::Closure {{ move_capture: false, params, result, body: Box::new(body) }}, span }});");
        let _ = writeln!(o, "                        continue;");
        let _ = writeln!(o, "                    }}");
    }
    // 4c. is match expr
    if let Some(mm) = &ir.is_match_rule {
        let _ = writeln!(o, "                    if kind == {} {{ let mut scopes = Vec::new(); let (scrutinee, arms) = self.project_is_match(nid, &mut scopes)?; vals.push(Expr {{ kind: ExprKind::IsExpr {{ scrutinee: Box::new(scrutinee), arms }}, span }}); continue; }}", mm.rule_kind);
    }
    // 5. call_or_var
    if !ir.call_or_var_rules.is_empty() {
        let _ = writeln!(o, "                    match kind {{");
        for (&rk, cvm) in &ir.call_or_var_rules {
            let ptoks: Vec<String> = cvm.arg_punct_tokens.iter().map(|t| t.to_string()).collect();
            let _ = writeln!(o, "                        {rk} => {{");
            let _ = writeln!(o, "                            let ident_nid = kids.iter().copied().find(|&c| self.tree.kind(c) == {}).ok_or_else(|| self.diag_node(\"dialect.missing-callee-ident\", nid, \"expected identifier inside call/variable node\"))?;", cvm.ident_token);
            let _ = writeln!(o, "                            let head = Ident {{ name: self.node_text(ident_nid).trim().to_string(), span: self.node_span(ident_nid) }};");
            let _ = writeln!(o, "                            let rest: Vec<u32> = kids.into_iter().filter(|&c| c != ident_nid).map(|c| self.unwrap_transparent(c)).collect();");
            let _ = writeln!(o, "                            if rest.is_empty() {{ vals.push(Expr {{ kind: ExprKind::Var(head), span }}); continue; }}");
            let _ = writeln!(o, "                            let punct: &[u32] = &[{}];", ptoks.join(", "));
            let _ = writeln!(o, "                            let mut ops: Vec<PostOp> = Vec::new();");
            let _ = writeln!(o, "                            let mut child_exprs: Vec<u32> = Vec::new();");
            let _ = writeln!(o, "                            let mut i = 0usize;");
            let _ = writeln!(o, "                            while i < rest.len() {{");
            let _ = writeln!(o, "                                let cur = rest[i];");
            let _ = writeln!(o, "                                let ck = self.tree.kind(cur);");
            if let (Some(mr), Some(mt)) = (cvm.member_rule, cvm.member_token) {
                let _ = writeln!(o, "                                if ck == {mr} {{");
                let _ = writeln!(o, "                                    let member = self.extract_member_ident(cur, {mt})?;");
                let _ = writeln!(o, "                                    if let Some(&next) = rest.get(i + 1) {{");
                let _ = writeln!(o, "                                        if self.tree.kind(next) == {} {{", cvm.call_rule);
                let _ = writeln!(o, "                                            let anids = self.collect_separated_nids(next, {}, {:?}, punct);", cvm.args_rule, cvm.arg_sep_rule);
                let _ = writeln!(o, "                                            let ac = anids.len(); child_exprs.extend(anids);");
                let _ = writeln!(o, "                                            ops.push(PostOp::MethodCall {{ member, arg_count: ac, span: self.node_span(next) }});");
                let _ = writeln!(o, "                                            i += 2; continue;");
                let _ = writeln!(o, "                                        }}");
                let _ = writeln!(o, "                                    }}");
                let _ = writeln!(o, "                                    ops.push(PostOp::Field {{ member, span: self.node_span(cur) }}); i += 1; continue;");
                let _ = writeln!(o, "                                }}");
            }
            if let Some(irule) = cvm.index_rule {
                let _ = writeln!(o, "                                if ck == {irule} {{");
                let _ = writeln!(o, "                                    let idx_nid = {:?}.and_then(|f| self.field_child(cur, f)).or_else(|| self.non_trivia_children(cur).into_iter().find(|&c| !self.is_token(self.tree.kind(c)))).ok_or_else(|| self.diag_node(\"dialect.missing-index-expr\", cur, \"index suffix missing index expression\"))?;", cvm.index_field);
                let _ = writeln!(o, "                                    child_exprs.push(idx_nid); ops.push(PostOp::Index {{ span: self.node_span(cur) }}); i += 1; continue;");
                let _ = writeln!(o, "                                }}");
            }
            if let Some(prule) = cvm.propagate_rule {
                let _ = writeln!(o, "                                if ck == {prule} {{");
                let _ = writeln!(o, "                                    if let Some(fb_nid) = {:?}.and_then(|f| self.field_child(cur, f).or_else(|| self.non_trivia_children(cur).into_iter().find_map(|sub| self.field_child(self.unwrap_transparent(sub), f)))) {{", cvm.propagate_fallback_field);
                let _ = writeln!(o, "                                        child_exprs.push(fb_nid); ops.push(PostOp::UnwrapOr {{ span: self.node_span(cur) }});");
                let _ = writeln!(o, "                                    }} else {{ ops.push(PostOp::Propagate {{ span: self.node_span(cur) }}); }}");
                let _ = writeln!(o, "                                    i += 1; continue;");
                let _ = writeln!(o, "                                }}");
            }
            let _ = writeln!(o, "                                if ck == {} {{", cvm.call_rule);
            let _ = writeln!(o, "                                    if i == 0 || ALLOWS_AUTO {{");
            let _ = writeln!(o, "                                        let anids = self.collect_separated_nids(cur, {}, {:?}, punct);", cvm.args_rule, cvm.arg_sep_rule);
            let _ = writeln!(o, "                                        let ac = anids.len(); child_exprs.extend(anids);");
            let _ = writeln!(o, "                                        ops.push(PostOp::Call {{ arg_count: ac, span: self.node_span(cur) }}); i += 1; continue;");
            let _ = writeln!(o, "                                    }}");
            let _ = writeln!(o, "                                }}");
            let _ = writeln!(o, "                                return Err(self.diag_node(\"dialect.unsupported-postfix\", cur, format!(\"postfix operation `{{}}` is not supported in `{{}}`\", self.kind_name(ck), PROFILE_NAME)));");
            let _ = writeln!(o, "                            }}");
            let _ = writeln!(o, "                            frames.push(EFrame::FinishPostfix {{ head, full_span: span, ops }});");
            let _ = writeln!(o, "                            for cn in child_exprs.into_iter().rev() {{ frames.push(EFrame::Enter(cn)); }}");
            let _ = writeln!(o, "                            continue;");
            let _ = writeln!(o, "                        }}");
        }
        let _ = writeln!(o, "                        _ => {{}}");
        let _ = writeln!(o, "                    }}");
    }
    // 6. literals
    let _ = writeln!(o, "                    if is_float_lit_token(kind) {{");
    let _ = writeln!(o, "                        let raw = self.node_text(nid).trim();");
    let _ = writeln!(o, "                        if raw.contains('.') || raw.ends_with(\"f32\") || raw.ends_with(\"f64\") || !is_int_lit_token(kind) {{");
    let _ = writeln!(o, "                            vals.push(self.parse_float_lit(raw, nid, span)?); continue;");
    let _ = writeln!(o, "                        }}");
    let _ = writeln!(o, "                    }}");
    let _ = writeln!(o, "                    if is_int_lit_token(kind) {{");
    let _ = writeln!(o, "                        let raw = self.node_text(nid).trim();");
    let _ = writeln!(o, "                        if ALLOWS_AUTO {{ if let Some(typed) = self.try_parse_typed_int_lit(raw, nid, span)? {{ vals.push(typed); continue; }} }}");
    let _ = writeln!(o, "                        let val = raw.parse::<i32>().map_err(|_| self.diag_node(\"dialect.invalid-int-literal\", nid, format!(\"literal `{{raw}}` is not a valid signed 32-bit integer in `{{}}`\", PROFILE_NAME)))?;");
    let _ = writeln!(o, "                        vals.push(Expr {{ kind: ExprKind::IntLit(val), span }}); continue;");
    let _ = writeln!(o, "                    }}");
    let _ = writeln!(o, "                    if is_str_lit_token(kind) {{");
    let _ = writeln!(o, "                        let decoded = self.decode_string_literal(self.node_text(nid), nid)?;");
    let _ = writeln!(o, "                        vals.push(Expr {{ kind: ExprKind::StrLit(decoded), span }}); continue;");
    let _ = writeln!(o, "                    }}");
    let _ = writeln!(o, "                    if is_bool_true_token(kind) {{ vals.push(Expr {{ kind: ExprKind::BoolLit(true), span }}); continue; }}");
    let _ = writeln!(o, "                    if is_bool_false_token(kind) {{ vals.push(Expr {{ kind: ExprKind::BoolLit(false), span }}); continue; }}");
    let _ = writeln!(o, "                    return Err(self.diag_node(\"dialect.unsupported-expr\", nid, format!(\"expression `{{}}` is not supported in `{{}}` dialect\", self.kind_name(kind), PROFILE_NAME)));");
    let _ = writeln!(o, "                }}");
    let _ = writeln!(o, "            }}");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        Ok(vals.pop().expect(\"expr result\"))");
    let _ = writeln!(o, "    }}");

    // Iterative project_block & project_stmt
    emit_rust_iterative_block(o, ir);

    // is_match helper
    if let Some(mm) = &ir.is_match_rule {
        let _ = writeln!(o, "    fn project_is_match(&self, nid: u32, scopes: &mut Vec<HashSet<String>>) -> std::result::Result<(Expr, Vec<AggMatchArm>), DialectDiagnostic> {{");
        let _ = writeln!(o, "        let scrut_nid = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-is-scrutinee\", nid, \"`is` missing scrutinee\"))?;", mm.scrutinee_field);
        let _ = writeln!(o, "        let scrutinee = self.project_expr(scrut_nid)?;");
        let _ = writeln!(o, "        let mut arms = Vec::new();");
        let _ = writeln!(o, "        for raw in self.non_trivia_children(nid) {{");
        let _ = writeln!(o, "            let mut child = self.unwrap_transparent(raw);");
        let _ = writeln!(o, "            if self.tree.kind(child) != {} {{ continue; }}", mm.arm_rule);
        let _ = writeln!(o, "            if self.field_child(child, {}).is_none() {{", mm.arm_pat_field);
        let _ = writeln!(o, "                if let Some(inner) = self.non_trivia_children(child).into_iter().find(|&c| self.field_child(self.unwrap_transparent(c), {}).is_some()) {{ child = self.unwrap_transparent(inner); }}", mm.arm_pat_field);
        let _ = writeln!(o, "            }}");
        let _ = writeln!(o, "            let pat_nid = self.field_child(child, {}).ok_or_else(|| self.diag_node(\"dialect.missing-is-pat\", child, \"`is` arm missing pattern\"))?;", mm.arm_pat_field);
        let _ = writeln!(o, "            let pat_un = self.unwrap_transparent(pat_nid);");
        let _ = writeln!(o, "            let pat_kind = self.tree.kind(pat_un);");
        let _ = writeln!(o, "            let pat_text = self.node_text(pat_un).trim();");
        let _ = writeln!(o, "            let mut bindings = Vec::new();");
        let _ = writeln!(o, "            let pat = if Some(pat_kind) == {:?} || pat_text == \"else\" || pat_text == \"_\" {{ MatchPattern::Else }}", mm.else_token);
        let _ = writeln!(o, "            else if is_int_lit_token(pat_kind) {{ MatchPattern::IntLit(pat_text.parse::<i32>().map_err(|_| self.diag_node(\"dialect.invalid-is-int\", pat_un, format!(\"invalid int pattern `{{pat_text}}`\")))?) }}");
        let _ = writeln!(o, "            else if is_bool_true_token(pat_kind) {{ MatchPattern::BoolLit(true) }}");
        let _ = writeln!(o, "            else if is_bool_false_token(pat_kind) {{ MatchPattern::BoolLit(false) }}");
        let _ = writeln!(o, "            else if is_str_lit_token(pat_kind) {{ MatchPattern::StrLit(self.decode_string_literal(pat_text, pat_un)?) }}");
        let _ = writeln!(o, "            else {{");
        let _ = writeln!(o, "                let find_nested = |field: u32, label: &str| -> Option<Ident> {{");
        let _ = writeln!(o, "                    if let Ok(id) = self.find_ident_in_field(child, field, label) {{ return Some(id); }}");
        let _ = writeln!(o, "                    for sub in self.non_trivia_children(child) {{ if let Ok(id) = self.find_ident_in_field(self.unwrap_transparent(sub), field, label) {{ return Some(id); }} }}");
        let _ = writeln!(o, "                    None");
        let _ = writeln!(o, "                }};");
        let _ = writeln!(o, "                let second = {:?}.and_then(|f| find_nested(f, \"is.arm.qual\"));", mm.arm_qual_field);
        let _ = writeln!(o, "                let first = Ident {{ name: pat_text.to_string(), span: self.node_span(pat_un) }};");
        let _ = writeln!(o, "                let (qual, name) = match second {{ Some(ai) => (Some(first), ai), None => (None, first) }};");
        let _ = writeln!(o, "                if let Some(bf) = {:?} {{ if let Some(b) = find_nested(bf, \"is.arm.bind\") {{ bindings.push(b); }} }}", mm.arm_bind_field);
        let _ = writeln!(o, "                MatchPattern::Variant {{ qual, name, bindings: bindings.clone() }}");
        let _ = writeln!(o, "            }};");
        let _ = writeln!(o, "            let body_nid = self.field_child(child, {}).ok_or_else(|| self.diag_node(\"dialect.missing-is-body\", child, \"`is` arm missing body\"))?;", mm.arm_body_field);
        let _ = writeln!(o, "            let body_un = self.unwrap_transparent(body_nid);");
        let _ = writeln!(o, "            let mut arm_scope = HashSet::new(); for b in &bindings {{ arm_scope.insert(b.name.clone()); }}");
        let _ = writeln!(o, "            scopes.push(arm_scope);");
        let br = ir.block_rule.expect("validated");
        let _ = writeln!(o, "            let body_res = if self.tree.kind(body_un) == {br} {{ self.project_block(body_un, scopes).map(AggArmBody::Block) }} else {{ self.project_expr(body_un).map(AggArmBody::Expr) }};");
        let _ = writeln!(o, "            scopes.pop();");
        let _ = writeln!(o, "            arms.push(AggMatchArm {{ pat, body: body_res?, guard: None, span: self.node_span(child) }});");
        let _ = writeln!(o, "        }}");
        let _ = writeln!(o, "        Ok((scrutinee, arms))");
        let _ = writeln!(o, "    }}");
    }
}

fn emit_rust_iterative_block(o: &mut String, ir: &CodegenIr) {
    let br = ir.block_rule.expect("validated");
    // Explicit iterative frame machine for nested blocks/if/while/for-in/try
    let _ = writeln!(o, "    fn project_block(&self, root_block: u32, scopes: &mut Vec<HashSet<String>>) -> std::result::Result<Block, DialectDiagnostic> {{");
    let _ = writeln!(o, "        enum BFrame {{");
    let _ = writeln!(o, "            EnterBlock {{ nid: u32, push_scope: Option<String> }},");
    let _ = writeln!(o, "            FinishBlock {{ span: Span, stmt_count: usize }},");
    let _ = writeln!(o, "            EnterStmt(u32),");
    let _ = writeln!(o, "            FinishIf {{ cond: Expr, span: Span, elif_conds: Vec<(Expr, Span)>, has_else: bool }},");
    let _ = writeln!(o, "            FinishWhile {{ cond: Expr, span: Span }},");
    let _ = writeln!(o, "            FinishForIn {{ var: Ident, iter: Expr, span: Span }},");
    let _ = writeln!(o, "            FinishTry {{ span: Span, has_catch: bool, catch_bind: Option<Ident>, catch_span: Span, has_finally: bool }},");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        let mut frames: Vec<BFrame> = vec![BFrame::EnterBlock {{ nid: root_block, push_scope: None }}];");
    let _ = writeln!(o, "        let mut stmts_stack: Vec<Stmt> = Vec::new();");
    let _ = writeln!(o, "        let mut blocks_stack: Vec<Block> = Vec::new();");
    let _ = writeln!(o, "        let mut steps: usize = 0;");
    let _ = writeln!(o, "        while let Some(frame) = frames.pop() {{");
    let _ = writeln!(o, "            steps += 1;");
    let _ = writeln!(o, "            if steps > PROJECTION_NODE_BUDGET {{");
    let _ = writeln!(o, "                return Err(self.diag_node(\"dialect.projection-budget-exceeded\", root_block, \"block projection exceeded node budget\"));");
    let _ = writeln!(o, "            }}");
    let _ = writeln!(o, "            match frame {{");
    let _ = writeln!(o, "                BFrame::EnterBlock {{ nid, push_scope }} => {{");
    let _ = writeln!(o, "                    let b = self.unwrap_transparent(nid);");
    let _ = writeln!(o, "                    if self.tree.kind(b) != {br} {{ return Err(self.diag_node(\"dialect.expected-block\", b, format!(\"expected block `{{}}` but found `{{}}`\", self.kind_name({br}), self.kind_name(self.tree.kind(b))))); }}");
    let _ = writeln!(o, "                    let mut sc = HashSet::new();");
    let _ = writeln!(o, "                    if let Some(s) = push_scope {{ sc.insert(s); }}");
    let _ = writeln!(o, "                    scopes.push(sc);");
    let _ = writeln!(o, "                    let mut children = Vec::new();");
    let _ = writeln!(o, "                    for raw_c in self.non_trivia_children(b) {{");
    let _ = writeln!(o, "                        let c = self.unwrap_transparent(raw_c);");
    let _ = writeln!(o, "                        let ck = self.tree.kind(c);");
    let _ = writeln!(o, "                        if self.is_token(ck) && is_block_skip_token(ck) {{ continue; }}");
    let _ = writeln!(o, "                        if is_noop_rule(ck) {{ continue; }}");
    let _ = writeln!(o, "                        children.push(c);");
    let _ = writeln!(o, "                    }}");
    let _ = writeln!(o, "                    frames.push(BFrame::FinishBlock {{ span: self.node_span(b), stmt_count: children.len() }});");
    let _ = writeln!(o, "                    for c in children.into_iter().rev() {{ frames.push(BFrame::EnterStmt(c)); }}");
    let _ = writeln!(o, "                }}");
    let _ = writeln!(o, "                BFrame::FinishBlock {{ span, stmt_count }} => {{");
    let _ = writeln!(o, "                    scopes.pop();");
    let _ = writeln!(o, "                    let start = stmts_stack.len() - stmt_count;");
    let _ = writeln!(o, "                    let stmts = stmts_stack.split_off(start);");
    let _ = writeln!(o, "                    blocks_stack.push(Block {{ stmts, span }});");
    let _ = writeln!(o, "                }}");
    let _ = writeln!(o, "                BFrame::FinishIf {{ cond, span, elif_conds, has_else }} => {{");
    let _ = writeln!(o, "                    let mut els = if has_else {{ Some(blocks_stack.pop().expect(\"else\")) }} else {{ None }};");
    let _ = writeln!(o, "                    for (econd, espan) in elif_conds.into_iter().rev() {{");
    let _ = writeln!(o, "                        let ebody = blocks_stack.pop().expect(\"elif\");");
    let _ = writeln!(o, "                        let nested = Stmt::If {{ cond: econd, then: ebody, els, span: espan }};");
    let _ = writeln!(o, "                        els = Some(Block {{ stmts: vec![nested], span: espan }});");
    let _ = writeln!(o, "                    }}");
    let _ = writeln!(o, "                    let then = blocks_stack.pop().expect(\"then\");");
    let _ = writeln!(o, "                    stmts_stack.push(Stmt::If {{ cond, then, els, span }});");
    let _ = writeln!(o, "                }}");
    let _ = writeln!(o, "                BFrame::FinishWhile {{ cond, span }} => {{");
    let _ = writeln!(o, "                    let body = blocks_stack.pop().expect(\"while\");");
    let _ = writeln!(o, "                    stmts_stack.push(Stmt::While {{ cond, body, span }});");
    let _ = writeln!(o, "                }}");
    let _ = writeln!(o, "                BFrame::FinishForIn {{ var, iter, span }} => {{");
    let _ = writeln!(o, "                    let body = blocks_stack.pop().expect(\"for-in\");");
    let _ = writeln!(o, "                    stmts_stack.push(Stmt::ForIn {{ var, value: None, iter, body, span }});");
    let _ = writeln!(o, "                }}");
    let _ = writeln!(o, "                BFrame::FinishTry {{ span, has_catch, catch_bind, catch_span, has_finally }} => {{");
    let _ = writeln!(o, "                    let finally = if has_finally {{ Some(blocks_stack.pop().expect(\"finally\")) }} else {{ None }};");
    let _ = writeln!(o, "                    let catch = if has_catch {{ Some(CatchClause {{ bind: catch_bind, body: blocks_stack.pop().expect(\"catch\"), span: catch_span }}) }} else {{ None }};");
    let _ = writeln!(o, "                    let body = blocks_stack.pop().expect(\"try\");");
    let _ = writeln!(o, "                    stmts_stack.push(Stmt::Try {{ body, catch, finally, span }});");
    let _ = writeln!(o, "                }}");
    let _ = writeln!(o, "                BFrame::EnterStmt(raw_nid) => {{");
    let _ = writeln!(o, "                    let nid = self.unwrap_transparent(raw_nid);");
    let _ = writeln!(o, "                    let kind = self.tree.kind(nid);");
    let _ = writeln!(o, "                    let span = self.node_span(nid);");
    if let Some(lm) = &ir.let_rule {
        let _ = writeln!(o, "                    if kind == {} {{", lm.rule_kind);
        let _ = writeln!(o, "                        let name = self.find_ident_in_field(nid, {}, \"let.name\")?;", lm.name_field);
        let _ = writeln!(o, "                        let ann = self.extract_type_ann_child(nid, {:?}, {:?})?;", lm.type_rule, lm.type_field);
        let _ = writeln!(o, "                        let mutable = match {:?} {{", lm.kw_field);
        let _ = writeln!(o, "                            Some(kf) => match self.field_child(nid, kf) {{");
        let _ = writeln!(o, "                                Some(kw_nid) => {{");
        let _ = writeln!(o, "                                    let kw_tok = self.find_first_token_kind(kw_nid);");
        let _ = writeln!(o, "                                    if kw_tok.is_some() && kw_tok == {:?} {{ true }}", lm.mutable_token);
        let _ = writeln!(o, "                                    else if kw_tok.is_some() && kw_tok == {:?} {{ false }}", lm.immutable_token);
        let _ = writeln!(o, "                                    else if {:?}.is_some() || {:?}.is_some() {{ return Err(self.diag_node(\"dialect.unknown-let-kw\", kw_nid, \"unrecognized variable binding keyword\")); }}", lm.mutable_token, lm.immutable_token);
        let _ = writeln!(o, "                                    else {{ false }}");
        let _ = writeln!(o, "                                }}");
        let _ = writeln!(o, "                                None => false,");
        let _ = writeln!(o, "                            }},");
        let _ = writeln!(o, "                            None => false,");
        let _ = writeln!(o, "                        }};");
        let _ = writeln!(o, "                        let init_nid = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-let-init\", nid, \"variable binding missing initializer\"))?;", lm.init_field);
        let _ = writeln!(o, "                        let value = self.project_expr(init_nid)?;");
        let _ = writeln!(o, "                        if let Some(top) = scopes.last_mut() {{ top.insert(name.name.clone()); }}");
        let _ = writeln!(o, "                        stmts_stack.push(Stmt::Let {{ kw: name.span, name, ann, mutable, value, span }}); continue;");
        let _ = writeln!(o, "                    }}");
    }
    if let Some(am) = &ir.assign_rule {
        let _ = writeln!(o, "                    if kind == {} {{", am.rule_kind);
        let _ = writeln!(o, "                        let target = self.find_ident_in_field(nid, {}, \"assign.target\")?;", am.target_field);
        let _ = writeln!(o, "                        let val_nid = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-assign-value\", nid, \"assignment missing value\"))?;", am.value_field);
        let _ = writeln!(o, "                        let value = self.project_expr(val_nid)?;");
        let _ = writeln!(o, "                        let exists = scopes.iter().any(|s| s.contains(&target.name));");
        let _ = writeln!(o, "                        if IMPLICIT_VAR_ON_ASSIGN && !exists {{");
        let _ = writeln!(o, "                            if let Some(top) = scopes.last_mut() {{ top.insert(target.name.clone()); }}");
        let _ = writeln!(o, "                            stmts_stack.push(Stmt::Let {{ kw: target.span, name: target, ann: None, mutable: true, value, span }}); continue;");
        let _ = writeln!(o, "                        }}");
        let _ = writeln!(o, "                        stmts_stack.push(Stmt::Assign {{ target: AssignTarget {{ base: target, path: Vec::new() }}, value, span }}); continue;");
        let _ = writeln!(o, "                    }}");
    }
    if let Some(im) = &ir.if_rule {
        let _ = writeln!(o, "                    if kind == {} {{", im.rule_kind);
        let _ = writeln!(o, "                        let cond_nid = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-if-cond\", nid, \"`if` statement missing condition\"))?;", im.cond_field);
        let _ = writeln!(o, "                        let cond = self.project_expr(cond_nid)?;");
        let _ = writeln!(o, "                        let then_nid = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-if-then\", nid, \"`if` statement missing `then` block\"))?;", im.then_field);
        let _ = writeln!(o, "                        let mut elif_conds = Vec::new();");
        let _ = writeln!(o, "                        let mut elif_bodies = Vec::new();");
        let _ = writeln!(o, "                        let mut else_nid = None;");
        let _ = writeln!(o, "                        for c in self.non_trivia_children(nid) {{");
        let _ = writeln!(o, "                            let ck = self.tree.kind(c);");
        if let (Some(er), Some(ec), Some(eb)) = (im.elif_rule, im.elif_cond_field, im.elif_body_field) {
            let _ = writeln!(o, "                            if ck == {er} {{");
            let _ = writeln!(o, "                                let econd_nid = self.field_child(c, {ec}).ok_or_else(|| self.diag_node(\"dialect.missing-elif-cond\", c, \"`elif` clause missing condition\"))?;");
            let _ = writeln!(o, "                                let ebody_nid = self.field_child(c, {eb}).ok_or_else(|| self.diag_node(\"dialect.missing-elif-body\", c, \"`elif` clause missing body\"))?;");
            let _ = writeln!(o, "                                elif_conds.push((self.project_expr(econd_nid)?, self.node_span(c)));");
            let _ = writeln!(o, "                                elif_bodies.push(ebody_nid);");
            let _ = writeln!(o, "                            }}");
        }
        if let (Some(olr), Some(ob)) = (im.else_rule, im.else_body_field) {
            let _ = writeln!(o, "                            if ck == {olr} {{");
            let _ = writeln!(o, "                                else_nid = Some(self.field_child(c, {ob}).ok_or_else(|| self.diag_node(\"dialect.missing-else-body\", c, \"`else` clause missing body\"))?);");
            let _ = writeln!(o, "                            }}");
        }
        let _ = writeln!(o, "                        }}");
        let _ = writeln!(o, "                        let has_else = else_nid.is_some();");
        let _ = writeln!(o, "                        frames.push(BFrame::FinishIf {{ cond, span, elif_conds, has_else }});");
        let _ = writeln!(o, "                        if let Some(en) = else_nid {{ frames.push(BFrame::EnterBlock {{ nid: en, push_scope: None }}); }}");
        let _ = writeln!(o, "                        for eb in elif_bodies.into_iter().rev() {{ frames.push(BFrame::EnterBlock {{ nid: eb, push_scope: None }}); }}");
        let _ = writeln!(o, "                        frames.push(BFrame::EnterBlock {{ nid: then_nid, push_scope: None }});");
        let _ = writeln!(o, "                        continue;");
        let _ = writeln!(o, "                    }}");
    }
    if let Some(wm) = &ir.while_rule {
        let _ = writeln!(o, "                    if kind == {} {{", wm.rule_kind);
        let _ = writeln!(o, "                        let cond_nid = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-while-cond\", nid, \"`while` loop missing condition\"))?;", wm.cond_field);
        let _ = writeln!(o, "                        let cond = self.project_expr(cond_nid)?;");
        let _ = writeln!(o, "                        let body_nid = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-while-body\", nid, \"`while` loop missing body\"))?;", wm.body_field);
        let _ = writeln!(o, "                        frames.push(BFrame::FinishWhile {{ cond, span }});");
        let _ = writeln!(o, "                        frames.push(BFrame::EnterBlock {{ nid: body_nid, push_scope: None }});");
        let _ = writeln!(o, "                        continue;");
        let _ = writeln!(o, "                    }}");
    }
    if let Some(fm) = &ir.for_in_rule {
        let _ = writeln!(o, "                    if kind == {} {{", fm.rule_kind);
        let _ = writeln!(o, "                        let var = self.find_ident_in_field(nid, {}, \"for-in.var\")?;", fm.var_field);
        let _ = writeln!(o, "                        let iter_nid = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-for-iter\", nid, \"`for` loop missing iterable\"))?;", fm.iter_field);
        let _ = writeln!(o, "                        let iter = self.project_expr(iter_nid)?;");
        let _ = writeln!(o, "                        let body_nid = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-for-body\", nid, \"`for` loop missing body\"))?;", fm.body_field);
        let _ = writeln!(o, "                        let vname = var.name.clone();");
        let _ = writeln!(o, "                        frames.push(BFrame::FinishForIn {{ var, iter, span }});");
        let _ = writeln!(o, "                        frames.push(BFrame::EnterBlock {{ nid: body_nid, push_scope: Some(vname) }});");
        let _ = writeln!(o, "                        continue;");
        let _ = writeln!(o, "                    }}");
    }
    if let Some(iam) = &ir.index_assign_rule {
        let _ = writeln!(o, "                    if kind == {} {{", iam.rule_kind);
        let _ = writeln!(o, "                        let base = self.find_ident_in_field(nid, {}, \"index-assign.base\")?;", iam.base_field);
        let _ = writeln!(o, "                        let idx_nid = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-index-assign-index\", nid, \"index assign missing index\"))?;", iam.index_field);
        let _ = writeln!(o, "                        let val_nid = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-index-assign-value\", nid, \"index assign missing value\"))?;", iam.value_field);
        let _ = writeln!(o, "                        let index = self.project_expr(idx_nid)?;");
        let _ = writeln!(o, "                        let value = self.project_expr(val_nid)?;");
        let _ = writeln!(o, "                        stmts_stack.push(Stmt::IndexAssign(IndexAssign {{ base, index, value, span }})); continue;");
        let _ = writeln!(o, "                    }}");
    }
    if let Some(mm) = &ir.is_match_rule {
        let _ = writeln!(o, "                    if kind == {} {{ let (scrutinee, arms) = self.project_is_match(nid, scopes)?; stmts_stack.push(Stmt::AggIsMatch {{ scrutinee, arms, span }}); continue; }}", mm.rule_kind);
    }
    if let Some(tm) = &ir.try_rule {
        let _ = writeln!(o, "                    if kind == {} {{", tm.rule_kind);
        let _ = writeln!(o, "                        let body_nid = self.field_child(nid, {}).ok_or_else(|| self.diag_node(\"dialect.missing-try-body\", nid, \"`try` missing body\"))?;", tm.body_field);
        let _ = writeln!(o, "                        let mut catch_info: Option<(Option<Ident>, u32, Span)> = None;");
        let _ = writeln!(o, "                        let mut finally_nid: Option<u32> = None;");
        let _ = writeln!(o, "                        for c in self.non_trivia_children(nid) {{");
        let _ = writeln!(o, "                            let ck = self.tree.kind(c);");
        if let Some(cr) = tm.catch_rule {
            let _ = writeln!(o, "                            if ck == {cr} {{");
            let _ = writeln!(o, "                                let bind = {:?}.and_then(|f| self.find_ident_in_field(c, f, \"catch.var\").ok());", tm.catch_var_field);
            let _ = writeln!(o, "                                let cb_nid = {:?}.and_then(|f| self.field_child(c, f)).ok_or_else(|| self.diag_node(\"dialect.missing-catch-body\", c, \"`catch` missing body\"))?;", tm.catch_body_field);
            let _ = writeln!(o, "                                catch_info = Some((bind, cb_nid, self.node_span(c)));");
            let _ = writeln!(o, "                            }}");
        }
        if let Some(fr) = tm.finally_rule {
            let _ = writeln!(o, "                            if ck == {fr} {{");
            let _ = writeln!(o, "                                finally_nid = Some({:?}.and_then(|f| self.field_child(c, f)).ok_or_else(|| self.diag_node(\"dialect.missing-finally-body\", c, \"`finally` missing body\"))?);", tm.finally_body_field);
            let _ = writeln!(o, "                            }}");
        }
        let _ = writeln!(o, "                        }}");
        let _ = writeln!(o, "                        let has_catch = catch_info.is_some();");
        let _ = writeln!(o, "                        let has_finally = finally_nid.is_some();");
        let _ = writeln!(o, "                        let (catch_bind, catch_nid, catch_span) = match catch_info {{ Some((b, n, s)) => (b, Some(n), s), None => (None, None, Span {{ start: 0, end: 0 }}) }};");
        let _ = writeln!(o, "                        let push_cb = catch_bind.as_ref().map(|b| b.name.clone());");
        let _ = writeln!(o, "                        frames.push(BFrame::FinishTry {{ span, has_catch, catch_bind, catch_span, has_finally }});");
        let _ = writeln!(o, "                        if let Some(fnid) = finally_nid {{ frames.push(BFrame::EnterBlock {{ nid: fnid, push_scope: None }}); }}");
        let _ = writeln!(o, "                        if let Some(cnid) = catch_nid {{ frames.push(BFrame::EnterBlock {{ nid: cnid, push_scope: push_cb }}); }}");
        let _ = writeln!(o, "                        frames.push(BFrame::EnterBlock {{ nid: body_nid, push_scope: None }});");
        let _ = writeln!(o, "                        continue;");
        let _ = writeln!(o, "                    }}");
    }
    if let Some(rm) = &ir.return_rule {
        let dtoks: Vec<String> = rm.direct_tokens.iter().map(|t| t.to_string()).collect();
        let _ = writeln!(o, "                    if kind == {} {{", rm.rule_kind);
        match rm.value_field {
            Some(vf) => {
                let _ = writeln!(o, "                        let val_nid = self.field_child(nid, {vf});");
            }
            None => {
                let _ = writeln!(o, "                        let dtoks: &[u32] = &[{}];", dtoks.join(", "));
                let _ = writeln!(o, "                        let val_nid = self.non_trivia_children(nid).into_iter().find(|&c| {{ let ck = self.tree.kind(c); !(self.is_token(ck) && dtoks.contains(&ck)) }});");
            }
        }
        let _ = writeln!(o, "                        let Some(val_nid) = val_nid else {{ return Err(self.diag_node(\"dialect.missing-return-value\", nid, format!(\"bare `return` without a value is not supported in `{{}}`\", PROFILE_NAME))); }};");
        let _ = writeln!(o, "                        let value = self.project_expr(val_nid)?;");
        let _ = writeln!(o, "                        stmts_stack.push(Stmt::Return {{ value, span }}); continue;");
        let _ = writeln!(o, "                    }}");
    }
    if let Some(esr) = ir.expr_stmt_rule {
        let _ = writeln!(o, "                    if kind == {esr} {{");
        let _ = writeln!(o, "                        let expr_child = self.non_trivia_children(nid).into_iter().find(|&c| {{ let ck = self.tree.kind(c); !(self.is_token(ck) && is_top_skip_token(ck)) }}).ok_or_else(|| self.diag_node(\"dialect.empty-expr-stmt\", nid, \"empty expression statement\"))?;");
        let _ = writeln!(o, "                        let expr_child = self.unwrap_transparent(expr_child);");
        let _ = writeln!(o, "                        if lookup_binop(self.tree.kind(expr_child)) == Some({}) {{", binop_code(DialectBinOp::Assign));
        let _ = writeln!(o, "                            let kids = self.non_trivia_children(expr_child);");
        let _ = writeln!(o, "                            if kids.len() != 3 {{ return Err(self.diag_node(\"dialect.malformed-assign-expr\", expr_child, \"expected `lhs = rhs` assignment expression\")); }}");
        let _ = writeln!(o, "                            let lhs = self.project_expr(kids[0])?;");
        let _ = writeln!(o, "                            let target = self.extract_assign_target(&lhs, kids[0])?;");
        let _ = writeln!(o, "                            let value = self.project_expr(kids[2])?;");
        let _ = writeln!(o, "                            stmts_stack.push(Stmt::Assign {{ target, value, span }}); continue;");
        let _ = writeln!(o, "                        }}");
        let _ = writeln!(o, "                        if ALLOWS_COLLECTIONS {{ let value = self.project_expr(expr_child)?; stmts_stack.push(Stmt::ExprStmt {{ value, span }}); continue; }}");
        let _ = writeln!(o, "                        return Err(self.diag_node(\"dialect.unsupported-expr-stmt\", expr_child, format!(\"expression statements other than variable assignment are not supported in `{{}}`\", PROFILE_NAME)));");
        let _ = writeln!(o, "                    }}");
    }
    let _ = writeln!(o, "                    return Err(self.diag_node(\"dialect.unsupported-stmt\", nid, format!(\"statement `{{}}` is not mapped in `{{}}` dialect\", self.kind_name(kind), PROFILE_NAME)));");
    let _ = writeln!(o, "                }}");
    let _ = writeln!(o, "            }}");
    let _ = writeln!(o, "        }}");
    let _ = writeln!(o, "        Ok(blocks_stack.pop().expect(\"block result\"))");
    let _ = writeln!(o, "    }}");
}

const RUST_TYPE_AND_LIT_HELPERS: &str = r#"
    fn extract_type_ann_child(&self, parent: u32, type_rule: Option<u32>, type_field: Option<u32>) -> std::result::Result<Option<TypeAnn>, DialectDiagnostic> {
        let (Some(tr), Some(tf)) = (type_rule, type_field) else { return Ok(None); };
        for child in self.non_trivia_children(parent) {
            if self.tree.kind(child) == tr {
                if ALLOWS_AUTO {
                    if let Some(tn) = self.field_child(child, tf) {
                        return self.parse_auto_type_text(self.node_text(tn).trim(), self.node_span(tn), tn).map(Some);
                    }
                    let raw = self.node_text(child).trim();
                    if !raw.is_empty() {
                        return self.parse_auto_type_text(raw, self.node_span(child), child).map(Some);
                    }
                }
                let tid = self.find_ident_in_field(child, tf, "type")?;
                return self.map_type_ident(&tid).map(Some);
            }
        }
        Ok(None)
    }
    fn parse_auto_type_text(&self, raw: &str, span: Span, nid: u32) -> std::result::Result<TypeAnn, DialectDiagnostic> {
        let s = raw.trim();
        if s.is_empty() { return Err(self.diag_node("dialect.empty-type", nid, "empty type annotation")); }
        if let Some(rest) = s.strip_prefix('?') { return Ok(TypeAnn { kind: TypeRef::Optional(Box::new(self.parse_auto_type_text(rest, span, nid)?)), span }); }
        if let Some(rest) = s.strip_prefix('!') { return Ok(TypeAnn { kind: TypeRef::ResultBang(Box::new(self.parse_auto_type_text(rest, span, nid)?)), span }); }
        if let Some(after_open) = s.strip_prefix('[') {
            if let Some((len_part, elem_part)) = after_open.split_once(']') {
                let len_s = len_part.trim();
                let elem = self.parse_auto_type_text(elem_part, span, nid)?;
                if len_s.is_empty() {
                    return Ok(TypeAnn { kind: TypeRef::Generic { name: Ident { name: "List".to_string(), span }, args: vec![elem] }, span });
                }
                let len = len_s.parse::<u32>().map_err(|_| self.diag_node("dialect.invalid-array-len", nid, format!("invalid fixed array length `{len_s}`")))?;
                return Ok(TypeAnn { kind: TypeRef::FixedArr { len, elem: Box::new(elem) }, span });
            }
        }
        if let Some(rest) = s.strip_prefix("fn(") {
            if let Some((params_s, ret_s)) = rest.split_once(')') {
                let ret_clean = ret_s.trim().strip_prefix("->").map(str::trim).unwrap_or("void");
                let mut params = Vec::new();
                if !params_s.trim().is_empty() {
                    for p in Self::split_top_level_commas(params_s) { params.push(self.parse_auto_type_text(p, span, nid)?); }
                }
                let result = self.parse_auto_type_text(ret_clean, span, nid)?;
                return Ok(TypeAnn { kind: TypeRef::Function { params, result: Box::new(result) }, span });
            }
        }
        if let Some(lt) = s.find('<') {
            if s.ends_with('>') {
                let gname = s[..lt].trim();
                let inner = &s[lt + 1..s.len() - 1];
                let mut args = Vec::new();
                for part in Self::split_top_level_commas(inner) { args.push(self.parse_auto_type_text(part, span, nid)?); }
                return Ok(TypeAnn { kind: TypeRef::Generic { name: Ident { name: gname.to_string(), span }, args }, span });
            }
        }
        if let Some(tw) = lookup_type_alias(s) { return Ok(TypeAnn { kind: TypeRef::Builtin(tw), span }); }
        Ok(TypeAnn { kind: TypeRef::Record(Ident { name: s.to_string(), span }), span })
    }
    fn decode_string_literal(&self, raw: &str, nid: u32) -> std::result::Result<String, DialectDiagnostic> {
        let (inner, is_triple) = if raw.starts_with("\"\"\"") && raw.ends_with("\"\"\"") && raw.len() >= 6 { (&raw[3..raw.len() - 3], true) }
        else if (raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2) || (raw.starts_with('\'') && raw.ends_with('\'') && raw.len() >= 2) { (&raw[1..raw.len() - 1], false) }
        else { return Err(self.diag_node("dialect.invalid-str-literal", nid, format!("malformed string literal `{raw}`"))); };
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch != '\\' { out.push(ch); continue; }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('\'') => out.push('\''),
                Some('0') => out.push('\0'),
                Some(other) if is_triple => { out.push('\\'); out.push(other); }
                Some(other) => return Err(self.diag_node("dialect.invalid-str-escape", nid, format!("unsupported escape `\\{other}` in string literal"))),
                None => return Err(self.diag_node("dialect.invalid-str-escape", nid, "trailing `\\` in string literal")),
            }
        }
        Ok(out)
    }
    fn parse_float_lit(&self, raw: &str, nid: u32, span: Span) -> std::result::Result<Expr, DialectDiagnostic> {
        let (num_s, ty) = if let Some(s) = raw.strip_suffix("f32") { (s, TypeWord::Float) }
        else if let Some(s) = raw.strip_suffix("f64") { (s, TypeWord::F64) }
        else if let Some(s) = raw.strip_suffix('d') { (s, TypeWord::F64) }
        else { (raw, TypeWord::F64) };
        let bits = match ty {
            TypeWord::Float => num_s.parse::<f32>().map(|v| v.to_bits() as u64).map_err(|_| self.diag_node("dialect.invalid-float-literal", nid, format!("invalid f32 literal `{raw}`")))?,
            _ => num_s.parse::<f64>().map(f64::to_bits).map_err(|_| self.diag_node("dialect.invalid-float-literal", nid, format!("invalid f64 literal `{raw}`")))?,
        };
        Ok(Expr { kind: ExprKind::TypedLit { ty, bits }, span })
    }
    fn try_parse_typed_int_lit(&self, raw: &str, nid: u32, span: Span) -> std::result::Result<Option<Expr>, DialectDiagnostic> {
        let suffixes: &[(&str, TypeWord)] = &[("i64", TypeWord::I64), ("u64", TypeWord::U64), ("u32", TypeWord::U32), ("i8", TypeWord::I8), ("u8", TypeWord::U8), ("b", TypeWord::U8)];
        for &(suf, ty) in suffixes {
            if let Some(num_s) = raw.strip_suffix(suf) {
                let bits = match ty {
                    TypeWord::I64 => num_s.parse::<i64>().map(|v| v as u64),
                    TypeWord::U64 => num_s.parse::<u64>(),
                    TypeWord::U32 => num_s.parse::<u32>().map(|v| v as u64),
                    TypeWord::I8 => num_s.parse::<i8>().map(|v| v as i64 as u64),
                    TypeWord::U8 => num_s.parse::<u8>().map(|v| v as u64),
                    _ => unreachable!(),
                }.map_err(|_| self.diag_node("dialect.invalid-typed-int", nid, format!("invalid typed integer literal `{raw}`")))?;
                return Ok(Some(Expr { kind: ExprKind::TypedLit { ty, bits }, span }));
            }
        }
        Ok(None)
    }
    fn split_top_level_commas<'s>(s: &'s str) -> Vec<&'s str> {
        let mut out = Vec::new();
        let mut depth = 0i32;
        let mut start = 0usize;
        for (i, ch) in s.char_indices() {
            match ch {
                '<' | '(' | '[' => depth += 1,
                '>' | ')' | ']' => depth = (depth - 1).max(0),
                ',' if depth == 0 => {
                    out.push(s[start..i].trim());
                    start = i + 1;
                }
                _ => {}
            }
        }
        let tail = s[start..].trim();
        if !tail.is_empty() { out.push(tail); }
        out
    }
"#;

// ============================================================================
// Auto Emitter (`--lang auto`, SourceProfile::Auto executable on AV VM)
// ============================================================================

pub fn emit_auto(ir: &CodegenIr) -> Result<String> {
    emit_auto_with_options(ir, &CodegenOptions::default())
}

pub fn emit_auto_with_options(ir: &CodegenIr, options: &CodegenOptions) -> Result<String> {
    match options.auto_mode {
        AutoCodegenMode::WireParity => emit_auto_wire_parity(ir),
        AutoCodegenMode::AstStructs => emit_auto_ast_structs(ir),
    }
}

fn emit_auto_wire_parity(ir: &CodegenIr) -> Result<String> {
    let mut o = String::with_capacity(12288);
    let _ = writeln!(o, "// @generated by auto-parser codegen (v{})", ir.generator_version);
    let _ = writeln!(o, "// mode: {}", ir.mode_name());
    let _ = writeln!(o, "// grammar: {}", ir.grammar_name);
    let _ = writeln!(o, "// grammar_id: {}", ir.grammar_id);
    let _ = writeln!(o, "// source_hash: {}", ir.source_hash);
    let _ = writeln!(o, "// profile: {}", ir.profile);
    let _ = writeln!(o, "// DO NOT EDIT BY HAND");
    let _ = writeln!(o);
    let _ = writeln!(o, "fn generated_grammar_id() Str {{");
    let _ = writeln!(o, "    let out str = {}", auto_str(&ir.grammar_id));
    let _ = writeln!(o, "    return out.clone()");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);
    let _ = writeln!(o, "fn generated_source_hash() Str {{");
    let _ = writeln!(o, "    let out str = {}", auto_str(&ir.source_hash));
    let _ = writeln!(o, "    return out.clone()");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    // Keyword-safe unique symbol getters for rules, tokens, fields
    let mut used = BTreeSet::new();
    for (&k, name) in &ir.rule_names {
        let sym = make_auto_fn_ident("kind_rule_", name, k, &mut used);
        let _ = writeln!(o, "fn {sym}() int {{ return {k} }}");
    }
    for (&k, name) in &ir.token_names {
        let sym = make_auto_fn_ident("kind_tok_", name, k, &mut used);
        let _ = writeln!(o, "fn {sym}() int {{ return {k} }}");
    }
    for (&f, name) in &ir.field_names {
        let sym = make_auto_fn_ident("field_id_", name, f, &mut used);
        let _ = writeln!(o, "fn {sym}() int {{ return {f} }}");
    }
    let _ = writeln!(o);

    // Static integer dispatchers (zero string hashing at runtime)
    let unwrap_rules = crate::bootstrap::collect_unwrap_rules(ir);
    emit_auto_bool_dispatcher(&mut o, "is_unwrap_rule", &unwrap_rules);
    emit_auto_bool_dispatcher(&mut o, "is_top_skip_token", &ir.top_skip_tokens);
    emit_auto_bool_dispatcher(&mut o, "is_block_skip_token", &ir.block_skip_tokens);
    emit_auto_bool_dispatcher(&mut o, "is_noop_rule", &ir.noop_rules);

    // classify_top_item: 1=fn, 2=record, 3=enum, 4=const, 5=skip, 6=pilot-decl, 0=unmapped
    let _ = writeln!(o, "fn classify_top_item(kind int) int {{");
    for (k, cls) in crate::bootstrap::collect_top_item_pairs(ir) {
        let _ = writeln!(o, "    if kind == {k} {{ return {cls} }}");
    }
    let _ = writeln!(o, "    if is_top_skip_token(kind) {{ return 5 }}");
    let _ = writeln!(o, "    return 0");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    // classify_binop: returns 1..18 matching BINOP_CODES, 0 otherwise
    let _ = writeln!(o, "fn classify_binop(tok int) int {{");
    for (&k, bop) in &ir.binops {
        let _ = writeln!(o, "    if tok == {k} {{ return {} }}", binop_code(*bop));
    }
    let _ = writeln!(o, "    return 0");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    // classify_unary: 1=Neg, 2=Not, 0=none
    let _ = writeln!(o, "fn classify_unary(rule int) int {{");
    for (&rk, u) in &ir.unary_rules {
        let code = match u.op {
            ace_core::source::ast::UnaryOp::Neg => 1,
            ace_core::source::ast::UnaryOp::Not => 2,
        };
        let _ = writeln!(o, "    if rule == {rk} {{ return {code} }}");
    }
    let _ = writeln!(o, "    return 0");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    // Real iterative CST wire parser & projector executable on AV VM
    // Wire format:
    //   has_err,err_start,err_end,node_count;kind,start,end,flags,depth;...
    // All non-negative decimal integers separated by `,` and `;`.
    o.push_str(AUTO_WIRE_PROJECTOR_BODY);
    Ok(o)
}

pub(crate) fn stage_id_of(stage: &str) -> i32 {
    match stage {
        "syntax" => 1,
        "project" => 2,
        "lex" => 3,
        "sema" => 4,
        _ => 5,
    }
}

/// Stable Wave 4 domain declaration class IDs shared by Rust, `APIR1`, and `auto-parser-auto`.
pub(crate) fn classify_domain_decl_kind(rule_name: &str) -> i32 {
    match rule_name {
        "cfg-document-item" => 1,
        "cfg-document-slot" => 2,
        "age-node-item" => 3,
        "age-node-c-item" => 4,
        "age-store-item" => 5,
        "age-design-member" => 6,
        _ => 0,
    }
}

/// Stage A emitter (`--lang auto --auto-mode ast`): emits real `SourceProfile::Auto`
/// AST/Diagnostic `type` structs, Wave 0..4 dispatchers, 4-tuple diagnostic lookups,
/// canonical `Str` summary emitter, and AV VM-callable entry wrappers.
pub fn emit_auto_ast_structs(ir: &CodegenIr) -> Result<String> {
    let mut o = emit_auto_wire_parity(ir)?;
    let _ = writeln!(o);
    let _ = writeln!(o, "// === Stage A: Real Auto AST/Diagnostic structs (auto-mode: ast) ===");
    let _ = writeln!(o);
    let _ = writeln!(o, "type AutoSpan {{ start int; end int }}");
    let _ = writeln!(o, "type AutoDiag {{ stage_id int; code_id int; span AutoSpan }}");
    let _ = writeln!(o, "type AutoDiagQuad {{ stage_id int; code_id int; start int; end int; rule_id int }}");
    let _ = writeln!(o, "type AutoWaveSummary {{ wave0_pilot_count int; wave1_decl_count int; wave2_stmt_count int; wave2_expr_count int; wave3_diag_rule_count int; wave4_domain_count int }}");
    let _ = writeln!(
        o,
        "type AutoProgramSummary {{ fn_count int; record_count int; enum_count int; const_count int; decl_ext_count int; stmt_count int; expr_count int; checksum int; has_diag int; diag AutoDiag }}"
    );
    let _ = writeln!(o);

    emit_auto_bool_dispatcher(&mut o, "is_stmt_rule", &ir.stmt_rule_kinds);
    emit_auto_bool_dispatcher(&mut o, "is_expr_kind", &ir.expr_rule_kinds);

    // Emit Wave 0 pilot-decls classifier
    let _ = writeln!(o, "fn classify_pilot_decl(kind int) int {{");
    for (k, cls) in crate::bootstrap::collect_pilot_decl_pairs(ir) {
        let _ = writeln!(o, "    if kind == {k} {{ return {cls} }}");
    }
    let _ = writeln!(o, "    return 0");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    // Emit Wave 1 top-level classification extension
    let _ = writeln!(o, "fn classify_wave1_decl(kind int) int {{");
    for (k, cls) in crate::bootstrap::collect_wave1_decl_pairs(ir) {
        let _ = writeln!(o, "    if kind == {k} {{ return {cls} }}");
    }
    let _ = writeln!(o, "    return 0");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    // Emit Wave 4 domain overlay classification extension
    let _ = writeln!(o, "fn classify_domain_decl(kind int) int {{");
    for (k, cls) in crate::bootstrap::collect_domain_decl_pairs(ir) {
        let _ = writeln!(o, "    if kind == {k} {{ return {cls} }}");
    }
    let _ = writeln!(o, "    return 0");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let mut diags: Vec<_> = ir.diag_rules.iter().collect();
    diags.sort_by_key(|d| d.id);

    // Emit deterministic diag-rules lookup (1-based code_id & stage_id)
    let _ = writeln!(o, "fn diag_rule_id_for_kind(kind int) int {{");
    for dr in &diags {
        if let Some(r) = dr.on_rule {
            let _ = writeln!(o, "    if kind == {r} {{ return {} }}", dr.id);
        }
        if let Some(t) = dr.on_token {
            let _ = writeln!(o, "    if kind == {t} {{ return {} }}", dr.id);
        }
    }
    let _ = writeln!(o, "    return 0");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let _ = writeln!(o, "fn diag_rule_stage_for_id(id int) int {{");
    for dr in &diags {
        let _ = writeln!(
            o,
            "    if id == {} {{ return {} }}",
            dr.id,
            stage_id_of(&dr.stage)
        );
    }
    let _ = writeln!(o, "    return 1");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let _ = writeln!(o, "fn diag_rule_code_str(id int) Str {{");
    for dr in &diags {
        let _ = writeln!(
            o,
            "    if id == {} {{ return {} }}",
            dr.id,
            auto_str(&dr.code)
        );
    }
    let _ = writeln!(o, "    return \"\"");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let _ = writeln!(o, "fn diag_rule_msg_str(id int) Str {{");
    for dr in &diags {
        let _ = writeln!(
            o,
            "    if id == {} {{ return {} }}",
            dr.id,
            auto_str(&dr.message)
        );
    }
    let _ = writeln!(o, "    return \"\"");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);

    let _ = writeln!(o, "fn diag_rule_count_const() int {{ return {} }}", diags.len());
    let _ = writeln!(o);

    o.push_str(AUTO_AST_PROJECTOR_BODY);
    Ok(o)
}

pub(crate) const AUTO_AST_PROJECTOR_BODY: &str = r#"
fn ap_digit_str(d int) Str {
    if d == 0 { return "0" }
    if d == 1 { return "1" }
    if d == 2 { return "2" }
    if d == 3 { return "3" }
    if d == 4 { return "4" }
    if d == 5 { return "5" }
    if d == 6 { return "6" }
    if d == 7 { return "7" }
    if d == 8 { return "8" }
    return "9"
}

fn ap_int_to_str(n int) Str {
    if n == 0 { return "0" }
    var v = n
    var neg = 0
    if v < 0 {
        neg = 1
        v = 0 - v
    }
    var rev = List<Str>.new()
    for v > 0 {
        let d = v % 10
        rev.push(ap_digit_str(d))
        v = v / 10
    }
    if neg != 0 {
        rev.push("-")
    }
    var out = ""
    var i = rev.len() - 1
    for i >= 0 {
        let part = rev.get(i).clone()
        out = out + part
        i = i - 1
    }
    return out
}

fn project_cst_to_ast(wire str) AutoProgramSummary {
    var pos = 0
    let has_err = parse_int_from(wire, pos)
    pos = next_sep_after(wire, pos)
    let err_start = parse_int_from(wire, pos)
    pos = next_sep_after(wire, pos)
    let err_end = parse_int_from(wire, pos)
    pos = next_sep_after(wire, pos)
    let node_count = parse_int_from(wire, pos)
    pos = next_sep_after(wire, pos)

    var fn_count = 0
    var record_count = 0
    var enum_count = 0
    var const_count = 0
    var decl_ext_count = 0
    var stmt_count = 0
    var expr_count = 0
    var acc = 17
    var top_unwrap_depth = 0
    var matched_diag_id = 0
    var matched_diag_start = err_start
    var matched_diag_end = err_end

    if has_err != 0 {
        var scan_idx = 0
        var scan_pos = pos
        for scan_idx < node_count {
            let skind = parse_int_from(wire, scan_pos)
            scan_pos = next_sep_after(wire, scan_pos)
            let sstart = parse_int_from(wire, scan_pos)
            scan_pos = next_sep_after(wire, scan_pos)
            let send = parse_int_from(wire, scan_pos)
            scan_pos = next_sep_after(wire, scan_pos)
            let sflags = parse_int_from(wire, scan_pos)
            scan_pos = next_sep_after(wire, scan_pos)
            let _sdepth = parse_int_from(wire, scan_pos)
            scan_pos = next_sep_after(wire, scan_pos)

            if matched_diag_id == 0 && (sflags == 2 || sflags == 4 || sflags == 6) {
                let rid = diag_rule_id_for_kind(skind)
                if rid != 0 {
                    matched_diag_id = rid
                    matched_diag_start = sstart
                    matched_diag_end = send
                }
            }
            scan_idx = scan_idx + 1
        }
        var d_stage = 1
        var d_code = -1
        if matched_diag_id != 0 {
            d_stage = diag_rule_stage_for_id(matched_diag_id)
            d_code = matched_diag_id
        }
        let dspan = AutoSpan { start: matched_diag_start, end: matched_diag_end }
        let d = AutoDiag { stage_id: d_stage, code_id: d_code, span: dspan }
        return AutoProgramSummary {
            fn_count: 0,
            record_count: 0,
            enum_count: 0,
            const_count: 0,
            decl_ext_count: 0,
            stmt_count: 0,
            expr_count: 0,
            checksum: -1,
            has_diag: 1,
            diag: d
        }
    }

    var idx = 0
    for idx < node_count {
        let kind = parse_int_from(wire, pos)
        pos = next_sep_after(wire, pos)
        let nstart = parse_int_from(wire, pos)
        pos = next_sep_after(wire, pos)
        let nend = parse_int_from(wire, pos)
        pos = next_sep_after(wire, pos)
        let flags = parse_int_from(wire, pos)
        pos = next_sep_after(wire, pos)
        let depth = parse_int_from(wire, pos)
        pos = next_sep_after(wire, pos)

        if flags == 0 {
            if depth == 1 {
                top_unwrap_depth = 0
            }
            if depth == 1 || (top_unwrap_depth > 0 && depth == top_unwrap_depth) {
                if is_unwrap_rule(kind) {
                    top_unwrap_depth = depth + 1
                } else if !is_top_skip_token(kind) {
                    top_unwrap_depth = 0
                    var cls = classify_top_item(kind)
                    if cls == 0 && classify_wave1_decl(kind) != 0 {
                        cls = 6
                    }
                    if cls == 0 && classify_domain_decl(kind) != 0 {
                        cls = 7
                    }
                    if cls == 0 {
                        let dspan = AutoSpan { start: nstart, end: nend }
                        let d = AutoDiag { stage_id: 2, code_id: -2, span: dspan }
                        return AutoProgramSummary {
                            fn_count: fn_count,
                            record_count: record_count,
                            enum_count: enum_count,
                            const_count: const_count,
                            decl_ext_count: decl_ext_count,
                            stmt_count: stmt_count,
                            expr_count: expr_count,
                            checksum: -2,
                            has_diag: 1,
                            diag: d
                        }
                    }
                    if cls == 1 { fn_count = fn_count + 1 }
                    if cls == 2 { record_count = record_count + 1 }
                    if cls == 3 { enum_count = enum_count + 1 }
                    if cls == 4 { const_count = const_count + 1 }
                    if cls == 6 || cls == 7 { decl_ext_count = decl_ext_count + 1 }
                    acc = (acc * 31 + cls * 1009 + kind + (nstart % 1000003) * 7 + (nend % 1000003) * 13) % 1000003
                } else {
                    top_unwrap_depth = 0
                }
            } else {
                if top_unwrap_depth > 0 && depth < top_unwrap_depth {
                    top_unwrap_depth = 0
                }
                if is_stmt_rule(kind) { stmt_count = stmt_count + 1 }
                if is_expr_kind(kind) { expr_count = expr_count + 1 }
                let b = classify_binop(kind)
                let u = classify_unary(kind)
                let tag = b * 17 + u * 23
                if tag != 0 {
                    acc = (acc * 31 + tag + kind + (nstart % 1000003) + (nend % 1000003)) % 1000003
                }
            }
        }
        idx = idx + 1
    }

    let ok_span = AutoSpan { start: 0, end: 0 }
    let ok_diag = AutoDiag { stage_id: 0, code_id: 0, span: ok_span }
    return AutoProgramSummary {
        fn_count: fn_count,
        record_count: record_count,
        enum_count: enum_count,
        const_count: const_count,
        decl_ext_count: decl_ext_count,
        stmt_count: stmt_count,
        expr_count: expr_count,
        checksum: acc,
        has_diag: 0,
        diag: ok_diag
    }
}

fn project_cst_waves(wire str) AutoWaveSummary {
    var pos = 0
    let has_err = parse_int_from(wire, pos)
    pos = next_sep_after(wire, pos)
    let _err_start = parse_int_from(wire, pos)
    pos = next_sep_after(wire, pos)
    let _err_end = parse_int_from(wire, pos)
    pos = next_sep_after(wire, pos)
    let node_count = parse_int_from(wire, pos)
    pos = next_sep_after(wire, pos)

    var w0 = 0
    var w1 = 0
    var w2_stmt = 0
    var w2_expr = 0
    var w4 = 0
    if has_err == 0 {
        var idx = 0
        for idx < node_count {
            let kind = parse_int_from(wire, pos)
            pos = next_sep_after(wire, pos)
            let _nstart = parse_int_from(wire, pos)
            pos = next_sep_after(wire, pos)
            let _nend = parse_int_from(wire, pos)
            pos = next_sep_after(wire, pos)
            let flags = parse_int_from(wire, pos)
            pos = next_sep_after(wire, pos)
            let _depth = parse_int_from(wire, pos)
            pos = next_sep_after(wire, pos)

            if flags == 0 {
                if classify_pilot_decl(kind) != 0 { w0 = w0 + 1 }
                if classify_wave1_decl(kind) != 0 { w1 = w1 + 1 }
                if is_stmt_rule(kind) { w2_stmt = w2_stmt + 1 }
                if is_expr_kind(kind) { w2_expr = w2_expr + 1 }
                if classify_domain_decl(kind) != 0 { w4 = w4 + 1 }
            }
            idx = idx + 1
        }
    }
    return AutoWaveSummary {
        wave0_pilot_count: w0,
        wave1_decl_count: w1,
        wave2_stmt_count: w2_stmt,
        wave2_expr_count: w2_expr,
        wave3_diag_rule_count: diag_rule_count_const(),
        wave4_domain_count: w4
    }
}

fn project_cst_canonical(wire str) Str {
    let s = project_cst_to_ast(wire)
    if s.has_diag != 0 {
        var code_text = diag_rule_code_str(s.diag.code_id)
        var msg_text = diag_rule_msg_str(s.diag.code_id)
        if code_text.len_bytes() == 0 {
            code_text = ap_int_to_str(s.diag.code_id)
        }
        return "DIAG|stage=" + ap_int_to_str(s.diag.stage_id) + "|code=" + code_text + "|span=" + ap_int_to_str(s.diag.span.start) + ".." + ap_int_to_str(s.diag.span.end) + "|msg=" + msg_text
    }
    let w = project_cst_waves(wire)
    return "OK|fn=" + ap_int_to_str(s.fn_count) + "|rec=" + ap_int_to_str(s.record_count) + "|enum=" + ap_int_to_str(s.enum_count) + "|const=" + ap_int_to_str(s.const_count) + "|ext=" + ap_int_to_str(s.decl_ext_count) + "|stmt=" + ap_int_to_str(s.stmt_count) + "|expr=" + ap_int_to_str(s.expr_count) + "|w0=" + ap_int_to_str(w.wave0_pilot_count) + "|w1=" + ap_int_to_str(w.wave1_decl_count) + "|w4=" + ap_int_to_str(w.wave4_domain_count) + "|chk=" + ap_int_to_str(s.checksum)
}

fn ast_fn_count(wire str) int { let s = project_cst_to_ast(wire); return s.fn_count }
fn ast_record_count(wire str) int { let s = project_cst_to_ast(wire); return s.record_count }
fn ast_enum_count(wire str) int { let s = project_cst_to_ast(wire); return s.enum_count }
fn ast_const_count(wire str) int { let s = project_cst_to_ast(wire); return s.const_count }
fn ast_stmt_count(wire str) int { let s = project_cst_to_ast(wire); return s.stmt_count }
fn ast_expr_count(wire str) int { let s = project_cst_to_ast(wire); return s.expr_count }
fn ast_checksum(wire str) int { let s = project_cst_to_ast(wire); return s.checksum }
fn ast_has_diag(wire str) int { let s = project_cst_to_ast(wire); return s.has_diag }
fn ast_diag_stage(wire str) int { let s = project_cst_to_ast(wire); return s.diag.stage_id }
fn ast_diag_code(wire str) int { let s = project_cst_to_ast(wire); return s.diag.code_id }
fn ast_diag_start(wire str) int { let s = project_cst_to_ast(wire); return s.diag.span.start }
fn ast_diag_end(wire str) int { let s = project_cst_to_ast(wire); return s.diag.span.end }
fn ast_wave0_count(wire str) int { let w = project_cst_waves(wire); return w.wave0_pilot_count }
fn ast_wave1_count(wire str) int { let w = project_cst_waves(wire); return w.wave1_decl_count }
fn ast_wave4_count(wire str) int { let w = project_cst_waves(wire); return w.wave4_domain_count }
fn ast_diag_rule_count(_wire str) int { return diag_rule_count_const() }
"#;

// ============================================================================
// Multi-Module Manifest Bundle Codegen (`codegen-bundle`)
// ============================================================================

pub(crate) struct BundleModuleSpec {
    pub(crate) name: String,
    pub(crate) grammar: PathBuf,
    pub(crate) overlays: Vec<PathBuf>,
    pub(crate) profile: Option<String>,
    pub(crate) dialect: PathBuf,
    lang: CodegenLang,
    options: CodegenOptions,
    out_rel: String,
}

pub(crate) fn codegen_bundle_specs(manifest_path: &Path) -> Result<Vec<BundleModuleSpec>> {
    parse_bundle_manifest(manifest_path)
}

fn atom_prop_str(node: &AtomNode, key: &str) -> Option<String> {
    match node.get_prop(key) {
        AtomValue::Str(s) => Some(s.to_string()),
        _ => None,
    }
}

fn atom_prop_int(node: &AtomNode, key: &str) -> Option<i64> {
    match node.get_prop(key) {
        AtomValue::Int(v) => Some(v.into()),
        _ => None,
    }
}

fn atom_prop_bool(node: &AtomNode, key: &str) -> Option<bool> {
    match node.get_prop(key) {
        AtomValue::Bool(b) => Some(b),
        _ => None,
    }
}

fn atom_prop_str_list(node: &AtomNode, key: &str) -> Vec<String> {
    match node.get_prop(key) {
        AtomValue::Array(items) => items
            .iter()
            .filter_map(|v| match v {
                AtomValue::Str(s) => Some(s.to_string()),
                _ => None,
            })
            .collect(),
        AtomValue::Str(s) => vec![s.to_string()],
        _ => Vec::new(),
    }
}

fn validate_safe_rel_path(raw: &str) -> Result<String> {
    let normalized = raw.replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.contains(':')
    {
        return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
            "codegen-bundle.unsafe-path",
            "codegen",
            format!("bundle output path `{raw}` must be a relative path inside `-o <out-dir>`"),
        )]));
    }
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "codegen-bundle.unsafe-path",
                "codegen",
                format!("bundle output path `{raw}` contains illegal segment `{seg}`"),
            )]));
        }
    }
    Ok(normalized)
}

fn is_valid_rust_mod_ident(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn parse_bundle_manifest(manifest_path: &Path) -> Result<Vec<BundleModuleSpec>> {
    let src = fs::read_to_string(manifest_path)
        .map_err(|e| DialectError::io(manifest_path.display().to_string(), e))?;
    let base_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let doc = AtomParser::parse(&src).map_err(|e| {
        DialectError::Schema(vec![DialectDiagnostic::unspanned(
            "codegen-bundle.atom-parse",
            "codegen",
            format!("failed to parse codegen bundle manifest: {e:?}"),
        )])
    })?;
    let root = match &doc {
        AtomDoc::Node(n) => n,
        _ => {
            return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "codegen-bundle.missing-root",
                "codegen",
                "expected root `codegen-bundle(version: 1) { ... }` node",
            )]));
        }
    };
    if root.name.as_str() != "codegen-bundle" {
        return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
            "codegen-bundle.bad-root",
            "codegen",
            format!("expected root `codegen-bundle`, got `{}`", root.name),
        )]));
    }
    if atom_prop_int(root, "version") != Some(1) {
        return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
            "codegen-bundle.unsupported-version",
            "codegen",
            "`codegen-bundle` requires `version: 1`",
        )]));
    }

    let mut seen_names = BTreeSet::new();
    let mut seen_outs = BTreeSet::new();
    let mut specs = Vec::new();
    for (_k, kid) in root.kids_iter() {
        let Kid::Node(node_box) = kid else {
            continue;
        };
        let node = node_box.as_ref();
        if node.name.as_str() != "module" {
            return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "codegen-bundle.unknown-entry",
                "codegen",
                format!("unknown entry `{}` in `codegen-bundle` (expected `module`)", node.name),
            )]));
        }
        let name = atom_prop_str(node, "name").unwrap_or_default();
        if !is_valid_rust_mod_ident(&name) {
            return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "codegen-bundle.invalid-name",
                "codegen",
                format!("module name `{name}` must be a valid ASCII identifier"),
            )]));
        }
        if !seen_names.insert(name.clone()) {
            return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "codegen-bundle.duplicate-name",
                "codegen",
                format!("duplicate module name `{name}` in `codegen-bundle`"),
            )]));
        }
        let grammar_s = atom_prop_str(node, "grammar").ok_or_else(|| {
            DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "codegen-bundle.missing-prop",
                "codegen",
                format!("module `{name}` missing required `grammar` property"),
            )])
        })?;
        let dialect_s = atom_prop_str(node, "dialect").ok_or_else(|| {
            DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "codegen-bundle.missing-prop",
                "codegen",
                format!("module `{name}` missing required `dialect` property"),
            )])
        })?;
        let lang_s = atom_prop_str(node, "lang").ok_or_else(|| {
            DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "codegen-bundle.missing-prop",
                "codegen",
                format!("module `{name}` missing required `lang` property"),
            )])
        })?;
        let lang = CodegenLang::parse(&lang_s).ok_or_else(|| {
            DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "codegen-bundle.invalid-lang",
                "codegen",
                format!("module `{name}` has unsupported `lang: \"{lang_s}\"`"),
            )])
        })?;
        let out_raw = atom_prop_str(node, "out").ok_or_else(|| {
            DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "codegen-bundle.missing-prop",
                "codegen",
                format!("module `{name}` missing required `out` property"),
            )])
        })?;
        let out_rel = validate_safe_rel_path(&out_raw)?;
        if !seen_outs.insert(out_rel.clone()) {
            return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "codegen-bundle.duplicate-out",
                "codegen",
                format!("duplicate output path `{out_rel}` in `codegen-bundle`"),
            )]));
        }
        let mut options = CodegenOptions::default();
        if let Some(t) = atom_prop_str(node, "target") {
            options.rust_target = RustCodegenTarget::parse(&t).ok_or_else(|| {
                DialectError::Schema(vec![DialectDiagnostic::unspanned(
                    "codegen-bundle.invalid-target",
                    "codegen",
                    format!("module `{name}` has unsupported `target: \"{t}\"`"),
                )])
            })?;
        }
        if let Some(ac) = atom_prop_str(node, "ast-crate") {
            options.ast_crate = ac;
        }
        if let Some(sd) = atom_prop_bool(node, "shadow-diff") {
            options.emit_shadow_diff = sd;
        }
        if let Some(am) = atom_prop_str(node, "auto-mode") {
            options.auto_mode = AutoCodegenMode::parse(&am).ok_or_else(|| {
                DialectError::Schema(vec![DialectDiagnostic::unspanned(
                    "codegen-bundle.invalid-auto-mode",
                    "codegen",
                    format!("module `{name}` has unsupported `auto-mode: \"{am}\"`"),
                )])
            })?;
        }
        let overlays = atom_prop_str_list(node, "overlays")
            .into_iter()
            .map(|p| base_dir.join(p))
            .collect();
        let profile = atom_prop_str(node, "profile");

        specs.push(BundleModuleSpec {
            name,
            grammar: base_dir.join(grammar_s),
            overlays,
            profile,
            dialect: base_dir.join(dialect_s),
            lang,
            options,
            out_rel,
        });
    }
    if specs.is_empty() {
        return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
            "codegen-bundle.empty",
            "codegen",
            "`codegen-bundle` manifest must declare at least one `module(...)`",
        )]));
    }
    specs.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(specs)
}

/// Validate and generate all modules declared in an Atom `codegen-bundle` manifest.
/// All files are rendered in memory before writing atomically; `--check` verifies every
/// module output, `mod.rs`, and `bundle-lock.json` byte-for-byte without touching disk.
pub fn codegen_bundle_from_manifest(
    manifest_path: &Path,
    out_dir: &Path,
    check_only: bool,
) -> Result<BundleCodegenReport> {
    let specs = parse_bundle_manifest(manifest_path)?;
    let mut rendered_files: Vec<(PathBuf, Vec<u8>, String)> = Vec::new();
    let mut module_reports = Vec::with_capacity(specs.len());
    let mut rust_mods: Vec<(String, String)> = Vec::new();

    for spec in &specs {
        let (ir, rendered) = render_codegen_in_memory(
            &spec.grammar,
            &spec.overlays,
            spec.profile.as_deref(),
            &spec.dialect,
            spec.lang,
            &spec.options,
        )?;
        let bytes = rendered.into_bytes();
        let mode = effective_mode_name(&ir, spec.lang, &spec.options).to_string();
        if spec.lang == CodegenLang::Rust {
            rust_mods.push((spec.name.clone(), spec.out_rel.clone()));
        }
        module_reports.push(BundleModuleReport {
            name: spec.name.clone(),
            lang: spec.lang.as_str().to_string(),
            mode,
            out: spec.out_rel.clone(),
            source_hash: ir.source_hash.clone(),
            bytes: bytes.len(),
        });
        rendered_files.push((out_dir.join(&spec.out_rel), bytes, spec.out_rel.clone()));
    }

    if !rust_mods.is_empty() {
        let mut mod_rs = String::new();
        let _ = writeln!(mod_rs, "// @generated by auto-parser codegen-bundle (v{GENERATOR_VERSION})");
        let _ = writeln!(mod_rs, "// DO NOT EDIT BY HAND");
        let _ = writeln!(mod_rs);
        for (name, rel) in &rust_mods {
            let _ = writeln!(mod_rs, "#[path = {}]", rs_str(rel));
            let _ = writeln!(mod_rs, "pub mod {name};");
        }
        rendered_files.push((
            out_dir.join("mod.rs"),
            mod_rs.into_bytes(),
            "mod.rs".to_string(),
        ));
    }

    #[derive(Serialize)]
    struct BundleLockFile<'a> {
        schema_version: u32,
        generator_version: &'static str,
        modules: &'a [BundleModuleReport],
    }

    let lock_json = serde_json::to_string_pretty(&BundleLockFile {
        schema_version: 1,
        generator_version: GENERATOR_VERSION,
        modules: &module_reports,
    })
    .map_err(|e| {
        DialectError::Schema(vec![DialectDiagnostic::unspanned(
            "codegen-bundle.lock-encode",
            "codegen",
            format!("failed to serialize bundle-lock.json: {e}"),
        )])
    })? + "\n";

    let lock_path = out_dir.join("bundle-lock.json");
    rendered_files.push((
        lock_path.clone(),
        lock_json.into_bytes(),
        "bundle-lock.json".to_string(),
    ));

    if check_only {
        for (abs, expected, rel) in &rendered_files {
            let existing = fs::read(abs)
                .map_err(|e| DialectError::io(abs.display().to_string(), e))?;
            if existing != *expected {
                return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
                    "codegen-bundle.drift-detected",
                    "codegen",
                    format!(
                        "bundle output `{rel}` is out of date (expected {} bytes, found {} bytes)",
                        expected.len(),
                        existing.len()
                    ),
                )]));
            }
        }
    } else {
        for (abs, bytes, _) in &rendered_files {
            write_atomic(abs, bytes)?;
        }
    }

    Ok(BundleCodegenReport {
        manifest_path: manifest_path.display().to_string(),
        out_dir: out_dir.display().to_string(),
        checked: check_only,
        module_count: module_reports.len(),
        lock_path: lock_path.display().to_string(),
        modules: module_reports,
    })
}

pub(crate) const AUTO_WIRE_PROJECTOR_BODY: &str = r#"
// Parse the next non-negative decimal integer starting at byte offset `pos`.
// Returns packed value in `parse_next_val` via helper pair (val / end_pos).
fn parse_int_from(s str, start int) int {
    let n = s.len_bytes()
    var i = start
    var acc = 0
    for i < n {
        let cp = s.char_at(i).to_codepoint()
        if cp < 48 || cp > 57 {
            return acc
        }
        acc = acc * 10 + (cp - 48)
        i = i + 1
    }
    return acc
}

fn next_sep_after(s str, start int) int {
    let n = s.len_bytes()
    var i = start
    for i < n {
        let cp = s.char_at(i).to_codepoint()
        if cp < 48 || cp > 57 {
            return i + 1
        }
        i = i + 1
    }
    return n
}

fn project_cst_wire_mode(wire str, mode int) int {
    // mode: 0 = checksum (or negative err code), 1 = error code, 2 = error start, 3 = error end
    var pos = 0
    let has_err = parse_int_from(wire, pos)
    pos = next_sep_after(wire, pos)
    let err_start = parse_int_from(wire, pos)
    pos = next_sep_after(wire, pos)
    let err_end = parse_int_from(wire, pos)
    pos = next_sep_after(wire, pos)
    let node_count = parse_int_from(wire, pos)
    pos = next_sep_after(wire, pos)

    if has_err != 0 {
        if mode == 0 { return -1 }
        if mode == 1 { return -1 }
        if mode == 2 { return err_start }
        return err_end
    }

    var idx = 0
    var acc = 17
    var top_unwrap_depth = 0
    for idx < node_count {
        let kind = parse_int_from(wire, pos)
        pos = next_sep_after(wire, pos)
        let nstart = parse_int_from(wire, pos)
        pos = next_sep_after(wire, pos)
        let nend = parse_int_from(wire, pos)
        pos = next_sep_after(wire, pos)
        let flags = parse_int_from(wire, pos)
        pos = next_sep_after(wire, pos)
        let depth = parse_int_from(wire, pos)
        pos = next_sep_after(wire, pos)

        if flags == 0 {
            if depth == 1 {
                top_unwrap_depth = 0
            }
            if depth == 1 || (top_unwrap_depth > 0 && depth == top_unwrap_depth) {
                if is_unwrap_rule(kind) {
                    top_unwrap_depth = depth + 1
                } else if !is_top_skip_token(kind) {
                    top_unwrap_depth = 0
                    let cls = classify_top_item(kind)
                    if cls == 0 {
                        if mode == 0 { return -2 }
                        if mode == 1 { return -2 }
                        if mode == 2 { return nstart }
                        return nend
                    }
                    acc = (acc * 31 + cls * 1009 + kind + (nstart % 1000003) * 7 + (nend % 1000003) * 13) % 1000003
                } else {
                    top_unwrap_depth = 0
                }
            } else {
                if top_unwrap_depth > 0 && depth < top_unwrap_depth {
                    top_unwrap_depth = 0
                }
                let b = classify_binop(kind)
                let u = classify_unary(kind)
                let tag = b * 17 + u * 23
                if tag != 0 {
                    acc = (acc * 31 + tag + kind + (nstart % 1000003) + (nend % 1000003)) % 1000003
                }
            }
        }
        idx = idx + 1
    }

    if mode == 0 { return acc }
    if mode == 1 { return 0 }
    if mode == 2 { return 0 }
    return 0
}

fn project_cst_wire(wire str) int {
    return project_cst_wire_mode(wire, 0)
}

fn project_cst_first_error_code(wire str) int {
    return project_cst_wire_mode(wire, 1)
}

fn project_cst_first_error_start(wire str) int {
    return project_cst_wire_mode(wire, 2)
}

fn project_cst_first_error_end(wire str) int {
    return project_cst_wire_mode(wire, 3)
}
"#;

fn emit_auto_bool_dispatcher(o: &mut String, fn_name: &str, items: &[u32]) {
    let _ = writeln!(o, "fn {fn_name}(kind int) bool {{");
    for &k in items {
        let _ = writeln!(o, "    if kind == {k} {{ return true }}");
    }
    let _ = writeln!(o, "    return false");
    let _ = writeln!(o, "}}");
    let _ = writeln!(o);
}

/// Encode a `ParserSession` CST into the flat wire format consumed by `--lang auto`.
pub fn encode_cst_wire(session: &ParserSession) -> String {
    let tree = &session.output().tree;
    let has_err = !session.output().lex_diags.is_empty()
        || !tree.diags.is_empty()
        || tree.has_error_nodes();
    let (err_start, err_end) = if let Some(ld) = session.output().lex_diags.first() {
        (ld.start, ld.end)
    } else if let Some(sd) = tree.diags.first() {
        (sd.start, sd.end)
    } else {
        (0, 0)
    };

    let mut rows: Vec<(u32, u32, u32, u32, u32)> = Vec::new();
    let mut stack: Vec<(u32, u32)> = Vec::new();
    let root_kids = tree.children(tree.root);
    for &c in root_kids.iter().rev() {
        stack.push((c, 1));
    }
    while let Some((nid, depth)) = stack.pop() {
        let nd = tree.node(nid);
        let (s, e) = tree.abs_range(nid);
        let flag = if nd.flags & (FLAG_TRIVIA | FLAG_ERROR | FLAG_MISSING) != 0 {
            1
        } else {
            0
        };
        rows.push((nd.kind, s as u32, e as u32, flag, depth));
        if flag == 0 {
            let kids = tree.children(nid);
            for &c in kids.iter().rev() {
                stack.push((c, depth + 1));
            }
        }
    }

    let mut out = String::with_capacity(64 + rows.len() * 24);
    let _ = write!(
        out,
        "{},{err_start},{err_end},{};",
        if has_err { 1 } else { 0 },
        rows.len()
    );
    for (k, s, e, f, d) in rows {
        let _ = write!(out, "{k},{s},{e},{f},{d};");
    }
    out
}

/// Compute the exact same canonical checksum / error summary in Rust using `DialectProgram`
/// (independent of `--lang auto` source text) for V-02 parity assertions.
pub fn compute_rust_wire_parity(
    session: &ParserSession,
    dialect: &DialectProgram,
) -> WireParitySummary {
    let tree = &session.output().tree;
    let has_err = !session.output().lex_diags.is_empty()
        || !tree.diags.is_empty()
        || tree.has_error_nodes();
    if has_err {
        let (err_start, err_end) = if let Some(ld) = session.output().lex_diags.first() {
            (ld.start, ld.end)
        } else if let Some(sd) = tree.diags.first() {
            (sd.start, sd.end)
        } else {
            (0, 0)
        };
        return WireParitySummary {
            checksum: -1,
            error_code: -1,
            error_start: err_start as i32,
            error_end: err_end as i32,
        };
    }

    let mut stack: Vec<(u32, u32)> = Vec::new();
    for &c in tree.children(tree.root).iter().rev() {
        stack.push((c, 1));
    }
    let mut acc: i64 = 17;
    let mut top_unwrap_depth: u32 = 0;
    while let Some((nid, depth)) = stack.pop() {
        let nd = tree.node(nid);
        let (s, e) = tree.abs_range(nid);
        if nd.flags & (FLAG_TRIVIA | FLAG_ERROR | FLAG_MISSING) != 0 {
            continue;
        }
        if depth == 1 {
            top_unwrap_depth = 0;
        }
        if depth == 1 || (top_unwrap_depth > 0 && depth == top_unwrap_depth) {
            if dialect.unwrap_rules.contains(&nd.kind) {
                top_unwrap_depth = depth + 1;
            } else if !dialect.top_skip_tokens.contains(&nd.kind) {
                top_unwrap_depth = 0;
                let cls = if dialect
                    .fn_rule
                    .as_ref()
                    .is_some_and(|m| m.rule_kind == nd.kind)
                {
                    1
                } else if dialect
                    .record_rule
                    .as_ref()
                    .is_some_and(|m| m.rule_kind == nd.kind)
                {
                    2
                } else if dialect
                    .enum_rule
                    .as_ref()
                    .is_some_and(|m| m.rule_kind == nd.kind)
                {
                    3
                } else if dialect
                    .const_rule
                    .as_ref()
                    .is_some_and(|m| m.rule_kind == nd.kind)
                {
                    4
                } else if dialect.pilot_decls.as_ref().is_some_and(|p| {
                    p.file_mode.as_ref().is_some_and(|m| m.rule_kind == nd.kind)
                        || p.retired_decls.iter().any(|m| m.rule_kind == nd.kind)
                        || p.extern_type
                            .as_ref()
                            .is_some_and(|m| m.rule_kind == nd.kind)
                        || p.use_foreigns.iter().any(|m| m.rule_kind == nd.kind)
                        || p.use_py.as_ref().is_some_and(|m| m.rule_kind == nd.kind)
                }) {
                    6
                } else {
                    0
                };
                if cls == 0 {
                    return WireParitySummary {
                        checksum: -2,
                        error_code: -2,
                        error_start: s as i32,
                        error_end: e as i32,
                    };
                }
                acc = (acc * 31
                    + cls * 1009
                    + nd.kind as i64
                    + (s as i64 % 1_000_003) * 7
                    + (e as i64 % 1_000_003) * 13)
                    % 1_000_003;
            } else {
                top_unwrap_depth = 0;
            }
        } else {
            if top_unwrap_depth > 0 && depth < top_unwrap_depth {
                top_unwrap_depth = 0;
            }
            let b = dialect.binops.get(&nd.kind).copied().map(binop_code).unwrap_or(0) as i64;
            let u = dialect
                .unary_rules
                .get(&nd.kind)
                .map(|m| match m.op {
                    ace_core::source::ast::UnaryOp::Neg => 1i64,
                    ace_core::source::ast::UnaryOp::Not => 2i64,
                })
                .unwrap_or(0);
            let tag = b * 17 + u * 23;
            if tag != 0 {
                acc = (acc * 31 + tag + nd.kind as i64 + (s as i64 % 1_000_003) + (e as i64 % 1_000_003))
                    % 1_000_003;
            }
        }
        for &c in tree.children(nid).iter().rev() {
            stack.push((c, depth + 1));
        }
    }

    WireParitySummary {
        checksum: acc as i32,
        error_code: 0,
        error_start: 0,
        error_end: 0,
    }
}

/// Compile one exported `(wire str) int` entry inside a generated `.at` projector through
/// the real ACE pipeline (`ace-core::verify_auto_language` → `ace-lowering` → `ace-av-core`
/// `verify_mir`/`encode_abc`/`decode_abc`/`verify_abc`).
pub fn compile_auto_projector_entry(auto_src: &str, entry_name: &str) -> Result<LoadedModule> {
    let prog = parse_program_with(auto_src, SourceProfile::Auto).map_err(|d| {
        DialectError::Hir(vec![DialectDiagnostic::from_source_span(
            "codegen.auto-parse",
            "codegen",
            d.message,
            auto_src,
            d.span.start as u64,
            d.span.end as u64,
        )])
    })?;
    let caps = vec![RUNTIME_TEXT_CAPABILITY.to_string()];
    let parts = compile_program_parts(&prog, auto_src, "aot_projector", &caps, SourceProfile::Auto)
        .map_err(|ds| {
            DialectError::Hir(
                ds.into_iter()
                    .map(|d| {
                        DialectDiagnostic::from_source_span(
                            "codegen.auto-compile",
                            "codegen",
                            d.message,
                            auto_src,
                            d.span.start as u64,
                            d.span.end as u64,
                        )
                    })
                    .collect(),
            )
        })?;
    let checked = verify_auto_language(parts.bundle).map_err(|ds| {
        DialectError::Hir(
            ds.into_iter()
                .map(|d| {
                    DialectDiagnostic::from_source_span(
                        "codegen.auto-verify",
                        "codegen",
                        d.message,
                        auto_src,
                        d.span.start as u64,
                        d.span.end as u64,
                    )
                })
                .collect(),
        )
    })?;
    let mir_entry = checked
        .bundle()
        .modules
        .first()
        .and_then(|m| {
            let pref = format!("d_{entry_name}");
            m.defs
                .iter()
                .find(|d| d.id_text == pref)
                .map(|d| d.id_text.clone())
        })
        .unwrap_or_else(|| entry_name.to_string());

    let mut mir = ace_lowering::lower_checked_auto_language(&checked, &mir_entry, 1).map_err(
        |e| {
            DialectError::Hir(vec![DialectDiagnostic::unspanned(
                "codegen.auto-lower",
                "codegen",
                format!("lower_checked_auto_language failed for `{entry_name}`: {e:?}"),
            )])
        },
    )?;
    if !mir
        .capabilities
        .iter()
        .any(|c| c == RUNTIME_TEXT_CAPABILITY)
    {
        mir.capabilities.push(RUNTIME_TEXT_CAPABILITY.to_string());
    }
    let verified = verify_mir(&mir).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "codegen.auto-mir-verify",
            "codegen",
            format!("MIR verify failed for `{entry_name}`: {e:?}"),
        )])
    })?;
    let abc = encode_abc(verified.module()).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "codegen.auto-abc-encode",
            "codegen",
            format!("ABC encode failed for `{entry_name}`: {e:?}"),
        )])
    })?;
    let decoded = decode_abc(&abc.to_flat()).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "codegen.auto-abc-decode",
            "codegen",
            format!("ABC decode failed for `{entry_name}`: {e:?}"),
        )])
    })?;
    let loaded = verify_abc(decoded, &verified.module().owner).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "codegen.auto-abc-verify",
            "codegen",
            format!("ABC verify failed for `{entry_name}`: {e:?}"),
        )])
    })?;
    Ok(loaded)
}

/// Run a compiled generated-Auto entry `(wire str) int` on the real AV VM.
pub fn run_loaded_projector_on_av(loaded: &LoadedModule, wire: &str) -> Result<i32> {
    let limits = ExecLimits {
        max_steps: 50_000_000,
        ..ExecLimits::default()
    };
    let cancel = CancelFlag::new(false);
    let (outcome, _trace) = execute_entry_text(loaded, &limits, &cancel, &[wire.as_bytes()]);
    match outcome {
        ExecOutcome::Success {
            value: Value::I32(v),
            ..
        } => Ok(v),
        ExecOutcome::Success { value, .. } => Err(DialectError::Hir(vec![
            DialectDiagnostic::unspanned(
                "codegen.auto-bad-return",
                "codegen",
                format!("expected i32 return from generated Auto projector, got {value:?}"),
            ),
        ])),
        other => Err(DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "codegen.auto-av-fail",
            "codegen",
            format!("AV execution of generated Auto projector failed: {other:?}"),
        )])),
    }
}

/// Compile one exported `(input str) Str` entry inside a generated `.at` source through
/// the real ACE pipeline (`verify_auto_language` → `lower_checked_auto_language` → `ace-av-core`
/// `verify_mir`/`encode_abc`/`decode_abc`/`verify_abc`) with `av.text-entry.str/1`.
pub fn compile_auto_str_entry(auto_src: &str, entry_name: &str) -> Result<LoadedModule> {
    let prog = parse_program_with(auto_src, SourceProfile::Auto).map_err(|d| {
        DialectError::Hir(vec![DialectDiagnostic::from_source_span(
            "codegen.auto-parse",
            "codegen",
            d.message,
            auto_src,
            d.span.start as u64,
            d.span.end as u64,
        )])
    })?;
    let caps = vec![RUNTIME_TEXT_CAPABILITY.to_string()];
    let parts = compile_program_parts(&prog, auto_src, "aot_projector", &caps, SourceProfile::Auto)
        .map_err(|ds| {
            DialectError::Hir(
                ds.into_iter()
                    .map(|d| {
                        DialectDiagnostic::from_source_span(
                            "codegen.auto-compile",
                            "codegen",
                            d.message,
                            auto_src,
                            d.span.start as u64,
                            d.span.end as u64,
                        )
                    })
                    .collect(),
            )
        })?;
    let mut checked = verify_auto_language(parts.bundle).map_err(|ds| {
        DialectError::Hir(
            ds.into_iter()
                .map(|d| {
                    DialectDiagnostic::from_source_span(
                        "codegen.auto-verify",
                        "codegen",
                        d.message,
                        auto_src,
                        d.span.start as u64,
                        d.span.end as u64,
                    )
                })
                .collect(),
        )
    })?;
    checked.require_capability(TEXT_STR_ENTRY_CAPABILITY);
    let mir_entry = checked
        .bundle()
        .modules
        .first()
        .and_then(|m| {
            let pref = format!("d_{entry_name}");
            m.defs
                .iter()
                .find(|d| d.id_text == pref)
                .map(|d| d.id_text.clone())
        })
        .unwrap_or_else(|| entry_name.to_string());

    let mut mir = ace_lowering::lower_checked_auto_language(&checked, &mir_entry, 1).map_err(
        |e| {
            DialectError::Hir(vec![DialectDiagnostic::unspanned(
                "codegen.auto-lower",
                "codegen",
                format!("lower_checked_auto_language failed for `{entry_name}`: {e:?}"),
            )])
        },
    )?;
    for cap in [RUNTIME_TEXT_CAPABILITY, TEXT_STR_ENTRY_CAPABILITY] {
        if !mir.capabilities.iter().any(|c| c == cap) {
            mir.capabilities.push(cap.to_string());
        }
    }
    let verified = verify_mir(&mir).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "codegen.auto-mir-verify",
            "codegen",
            format!("MIR verify failed for `{entry_name}`: {e:?}"),
        )])
    })?;
    let abc = encode_abc(verified.module()).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "codegen.auto-abc-encode",
            "codegen",
            format!("ABC encode failed for `{entry_name}`: {e:?}"),
        )])
    })?;
    let decoded = decode_abc(&abc.to_flat()).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "codegen.auto-abc-decode",
            "codegen",
            format!("ABC decode failed for `{entry_name}`: {e:?}"),
        )])
    })?;
    let loaded = verify_abc(decoded, &verified.module().owner).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "codegen.auto-abc-verify",
            "codegen",
            format!("ABC verify failed for `{entry_name}`: {e:?}"),
        )])
    })?;
    Ok(loaded)
}

/// Run a compiled generated-Auto entry `(input str) Str` on the real AV VM.
pub fn run_loaded_str_entry_on_av(loaded: &LoadedModule, input: &str) -> Result<String> {
    let limits = ExecLimits {
        max_steps: 200_000_000,
        wall: std::time::Duration::from_secs(60),
        ..ExecLimits::default()
    };
    let cancel = CancelFlag::new(false);
    let (outcome, _trace) = execute_entry_text(loaded, &limits, &cancel, &[input.as_bytes()]);
    match outcome {
        ExecOutcome::Success {
            value: Value::Str(handle),
            ..
        } => String::from_utf8(handle.bytes().to_vec()).map_err(|e| {
            DialectError::Hir(vec![DialectDiagnostic::unspanned(
                "codegen.auto-non-utf8",
                "codegen",
                format!("AV Str result is not valid UTF-8: {e}"),
            )])
        }),
        ExecOutcome::Success { value, .. } => Err(DialectError::Hir(vec![
            DialectDiagnostic::unspanned(
                "codegen.auto-bad-return",
                "codegen",
                format!("expected Str return from generated Auto entry, got {value:?}"),
            ),
        ])),
        other => Err(DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "codegen.auto-av-fail",
            "codegen",
            format!("AV execution of generated Auto entry failed: {other:?}"),
        )])),
    }
}

/// Compile and execute one exported `(input str) Str` function on the real AV VM.
pub fn compile_and_run_auto_str_entry_on_av(
    auto_src: &str,
    entry_name: &str,
    input: &str,
) -> Result<String> {
    let loaded = compile_auto_str_entry(auto_src, entry_name)?;
    run_loaded_str_entry_on_av(&loaded, input)
}

/// Compile and execute one exported `(wire str) int` function inside generated `.at` on real AV VM.
pub fn compile_and_run_auto_projector_on_av(
    auto_src: &str,
    entry_name: &str,
    wire: &str,
) -> Result<i32> {
    let loaded = compile_auto_projector_entry(auto_src, entry_name)?;
    run_loaded_projector_on_av(&loaded, wire)
}

/// Sanity helper ensuring callers can also verify `project_cst_to_ast` parity against generated code.
pub fn runtime_project_for_parity(
    session: &ParserSession,
    source: &str,
    dialect: &DialectProgram,
) -> Result<ace_core::source::ast::Program> {
    project_cst_to_ast(session, source, dialect)
}

// ============================================================================
// Formatting / Sanitization Helpers
// ============================================================================

const BINOP_CODES: &[(DialectBinOp, i32)] = &[
    (DialectBinOp::Add, 1),
    (DialectBinOp::Sub, 2),
    (DialectBinOp::Mul, 3),
    (DialectBinOp::Div, 4),
    (DialectBinOp::Rem, 5),
    (DialectBinOp::Lt, 6),
    (DialectBinOp::Le, 7),
    (DialectBinOp::Gt, 8),
    (DialectBinOp::Ge, 9),
    (DialectBinOp::Eq, 10),
    (DialectBinOp::Ne, 11),
    (DialectBinOp::And, 12),
    (DialectBinOp::Or, 13),
    (DialectBinOp::BitAnd, 14),
    (DialectBinOp::BitOr, 15),
    (DialectBinOp::BitXor, 16),
    (DialectBinOp::NullCoalesce, 17),
    (DialectBinOp::Assign, 18),
];

pub(crate) fn binop_code(op: DialectBinOp) -> i32 {
    BINOP_CODES
        .iter()
        .find(|(o, _)| *o == op)
        .map(|(_, c)| *c)
        .unwrap_or(0)
}

fn rs_type_word(dt: DialectType) -> &'static str {
    match dt {
        DialectType::Int => "TypeWord::Int",
        DialectType::Bool => "TypeWord::Bool",
        DialectType::Str => "TypeWord::Str",
        DialectType::StrOwned => "TypeWord::StrOwned",
        DialectType::Char => "TypeWord::Char",
        DialectType::I8 => "TypeWord::I8",
        DialectType::U8 => "TypeWord::U8",
        DialectType::U32 => "TypeWord::U32",
        DialectType::I64 => "TypeWord::I64",
        DialectType::U64 => "TypeWord::U64",
        DialectType::F32 => "TypeWord::Float",
        DialectType::F64 => "TypeWord::F64",
        DialectType::Void => "TypeWord::Void",
    }
}

fn rs_binop(op: ace_core::source::ast::BinOp) -> &'static str {
    match op {
        ace_core::source::ast::BinOp::Add => "BinOp::Add",
        ace_core::source::ast::BinOp::Sub => "BinOp::Sub",
        ace_core::source::ast::BinOp::Mul => "BinOp::Mul",
        ace_core::source::ast::BinOp::Div => "BinOp::Div",
        ace_core::source::ast::BinOp::Rem => "BinOp::Rem",
        ace_core::source::ast::BinOp::Lt => "BinOp::Lt",
        ace_core::source::ast::BinOp::Le => "BinOp::Le",
        ace_core::source::ast::BinOp::Gt => "BinOp::Gt",
        ace_core::source::ast::BinOp::Ge => "BinOp::Ge",
        ace_core::source::ast::BinOp::Eq => "BinOp::Eq",
        ace_core::source::ast::BinOp::Ne => "BinOp::Ne",
        ace_core::source::ast::BinOp::And => "BinOp::And",
        ace_core::source::ast::BinOp::Or => "BinOp::Or",
        ace_core::source::ast::BinOp::BitAnd => "BinOp::BitAnd",
        ace_core::source::ast::BinOp::BitOr => "BinOp::BitOr",
        ace_core::source::ast::BinOp::BitXor => "BinOp::BitXor",
        ace_core::source::ast::BinOp::NullCoalesce => "BinOp::NullCoalesce",
    }
}

fn rs_unary(op: ace_core::source::ast::UnaryOp) -> &'static str {
    match op {
        ace_core::source::ast::UnaryOp::Neg => "UnaryOp::Neg",
        ace_core::source::ast::UnaryOp::Not => "UnaryOp::Not",
    }
}

fn emit_u32_match_bool(o: &mut String, var: &str, vals: &[u32]) {
    if vals.is_empty() {
        let _ = writeln!(o, "    let _ = {var}; false");
    } else {
        let arms: Vec<String> = vals.iter().map(|v| v.to_string()).collect();
        let _ = writeln!(o, "    matches!({var}, {})", arms.join(" | "));
    }
}

fn rs_str(s: &str) -> String {
    format!("{s:?}")
}

fn auto_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn sanitize_ident(raw: &str, upper: bool) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(if upper {
                ch.to_ascii_uppercase()
            } else {
                ch.to_ascii_lowercase()
            });
        } else {
            out.push('_');
        }
    }
    if out.is_empty() || out.as_bytes()[0].is_ascii_digit() {
        out.insert(0, '_');
    }
    out
}

fn is_auto_reserved(s: &str) -> bool {
    matches!(
        s,
        "fn" | "let"
            | "var"
            | "if"
            | "else"
            | "while"
            | "for"
            | "in"
            | "is"
            | "type"
            | "enum"
            | "const"
            | "return"
            | "break"
            | "continue"
            | "loop"
            | "true"
            | "false"
            | "int"
            | "i32"
            | "i8"
            | "u8"
            | "byte"
            | "uint"
            | "u32"
            | "i64"
            | "u64"
            | "float"
            | "f32"
            | "double"
            | "f64"
            | "bool"
            | "str"
            | "Str"
            | "char"
            | "void"
            | "use"
            | "pub"
            | "mut"
            | "static"
            | "as"
            | "has"
            | "ext"
            | "spec"
            | "task"
            | "try"
            | "catch"
            | "finally"
            | "go"
            | "await"
            | "hold"
            | "with"
            | "yield"
            | "union"
            | "alias"
            | "dep"
            | "impl"
            | "link"
            | "mod"
            | "move"
            | "nil"
            | "null"
            | "outlet"
            | "pac"
            | "reply"
            | "routes"
            | "shared"
            | "spawn"
            | "super"
            | "take"
            | "to"
            | "view"
            | "extern"
            | "tag"
    )
}

fn make_const_ident(prefix: &str, raw: &str, id: u32, used: &mut BTreeSet<String>) -> String {
    let base = format!("{prefix}{}", sanitize_ident(raw, true));
    if used.insert(base.clone()) {
        return base;
    }
    let disamb = format!("{base}_{id}");
    used.insert(disamb.clone());
    disamb
}

pub(crate) fn make_auto_fn_ident(prefix: &str, raw: &str, id: u32, used: &mut BTreeSet<String>) -> String {
    let clean = sanitize_ident(raw, false);
    let mut base = format!("{prefix}{clean}");
    if is_auto_reserved(&base) {
        base.push_str("_id");
    }
    if used.insert(base.clone()) {
        return base;
    }
    let disamb = format!("{base}_{id}");
    used.insert(disamb.clone());
    disamb
}
