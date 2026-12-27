//! PLAN-020 (Phase 8A): AOT pure-Auto AACE frontend code generator (`--target aace-frontend`).
//!
//! Emits 5 deterministic, LF-only, zero-Rust-dependency `.at` modules targeting
//! `auto-lang/aac/semantics/semantic_tree.at`:
//!   1. `aace_frontend_rt.at`   - thin grammar-independent runtime primitives
//!   2. `aace_gen_kinds.at`     - AOT integer kind/field/token constants + binary-split lookups
//!   3. `aace_gen_lexer.at`     - AOT pre-bucketed Scanner v3 (incl. icase, delim-str, indent stack)
//!   4. `aace_gen_parser.at`    - AOT precomputed FIRST/NULLABLE + Parser v4 (`@reuse` + recovery)
//!   5. `aace_gen_ast.at`       - 10-col flat `source_ast` + `DomainRow` + `semantic_tree.at` facade
//!                                + AV text-entry verification harnesses
//!
//! Design invariants:
//!   * Strictly bounded to lossless CST + 10-col flat AST + DomainRow side table + syntax diags.
//!     No binding, type checking, monomorphization, or desugaring ever enters generated frontend code.
//!   * Paged storage (`PAGE_ELEMS = 32768`) obeys the frozen `MAX_LIST_ELEMS = 65536` contract.
//!   * All FIRST bitsets pack 30 bits per word (strictly positive signed `i32`, zero sign-bit ambiguity).
//!   * All dispatch trees split to <= 16 branches per leaf and table loaders stay <= 48 calls per fn
//!     so `verify_mir` stays well beneath `MAX_VERIFY_ANALYSIS_BYTES = 16 MiB`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use ace_av_core::abc_verify::LoadedModule;
use ace_av_core::av::execute_entry_text;
use ace_av_core::contract::{ExecOutcome, Value, TEXT_STR_ENTRY_CAPABILITY};
use ace_av_core::{decode_abc, encode_abc, verify_abc, verify_mir, CancelFlag, ExecLimits};
use ace_core::source::adapter::{
    compile_program_parts, emit_resolved_packages_parts_profile, RUNTIME_TEXT_CAPABILITY,
};
use ace_core::source::cst::FrontBudget;
use ace_core::source::packages::{bind_packages_auto, PackageModuleInput, PACKAGES_CAPABILITY};
use ace_core::source::parse_program_with;
use ace_core::source::resolve::resolve_with;
use ace_core::source::typecheck::typecheck_with;
use ace_core::source::SourceProfile;
use ace_core::verify::verify_auto_language;
use ace_syntax_runtime::program::{
    Assoc, Atom, CharSet, GrammarProgram, Matcher, Repeat, PROGRAM_CODEC_VERSION,
    PROGRAM_CODEC_VERSION_V2, RULE_KIND_BASE, TOKEN_KIND_BASE,
};
use auto_parser_core::{compile_grammar, compile_grammar_with_overlays, ApgArtifact};
use serde::{Deserialize, Serialize};

use crate::bootstrap::sha256_hex;
use crate::codegen::{make_auto_fn_ident, GENERATOR_VERSION};
use crate::error::{DialectDiagnostic, DialectError, Result};
use crate::schema::compile_dialect;

/// Frozen contract version for `--target aace-frontend`.
/// v2 (PLAN-021): real 3-arg `project_format_text`, `format_text_flag() == 16`,
/// declarative domain role mappings, cross-page 256/32768 interop, and `parse_semantic_source`.
pub const AACE_FRONTEND_CONTRACT_VERSION: u32 = 2;

/// Schema identifier for standalone declarative domain-role JSON files.
pub const AACE_DOMAIN_MAP_SCHEMA: &str = "aace-domain-roles/1";

/// Per-module source admission limit aligned with `auto-lang/aac/semantics/semantic_tree.at` (512 KiB).
pub const AACE_MAX_SOURCE_BYTES: usize = 524_288;

/// Internal page size (small to keep AV ownership `check_container_cycle` well under 16 MiB).
pub const AACE_INTERNAL_PAGE_ELEMS: usize = 256;

/// Host `auto-lang/aac/support/paged.at` page size.
pub const AACE_HOST_PAGE_ELEMS: usize = 32_768;

/// One declarative exact mapping from a grammar rule name to an explicit domain role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AaceDomainRoleEntry {
    pub rule: String,
    pub role: String,
}

/// Declarative domain role mapping replacing legacy rule-name prefix heuristics.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AaceDomainRoleMap {
    /// Optional schema version string (must equal `AACE_DOMAIN_MAP_SCHEMA` when present).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    /// Optional explicit allowlist of valid role names. When non-empty, any role not listed
    /// is rejected with `aace.domain.unknown-role`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_roles: Vec<String>,
    /// Exact `(rule -> role)` entries (no prefix matching).
    pub roles: Vec<AaceDomainRoleEntry>,
}

/// Resolved & validated domain role table bound to concrete rule IDs in one `GrammarProgram`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedDomainMap {
    /// Distinct sorted role names (`role_id = index`).
    role_names: Vec<String>,
    /// Sorted `(rule_id, role_id)` pairs.
    rule_roles: Vec<(usize, usize)>,
    /// Deterministic SHA-256 digest of the canonical mapping.
    digest: String,
}

fn is_valid_role_ident(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    for (i, &b) in bytes.iter().enumerate() {
        let alpha = b.is_ascii_alphabetic() || b == b'_';
        let ok = alpha || (i > 0 && (b.is_ascii_digit() || b == b'-'));
        if !ok {
            return false;
        }
    }
    true
}

/// Exact-match legacy compatibility list for built-in Auto overlays when the caller does
/// not supply an explicit `--domain-map` or `--dialect`. Contains NO prefix wildcards.
const BUILTIN_EXACT_OVERLAY_RULES: &[(&str, &str)] = &[
    // auto-age overlay & AGE H0 / AGE component (exact rule names, no prefix wildcards)
    ("age-overlay-meta", "overlay-meta"),
    ("age-node-item", "age-node"),
    ("age-node-c-item", "age-node"),
    ("age-node-c-body", "age-node-body"),
    ("age-node-head", "age-node-head"),
    ("age-node-member", "age-node-member"),
    ("age-node-decl", "age-node"),
    ("age-model-block", "age-model"),
    ("age-model-field", "age-field"),
    ("age-on-item", "age-handler"),
    ("age-view-block", "age-view"),
    ("age-view-member", "age-view-member"),
    ("age-view-item", "age-view-item"),
    ("age-text-item", "age-text"),
    ("age-let-item", "age-let"),
    ("age-use-sym-item", "age-use-sym"),
    ("age-use-module-item", "age-use-module"),
    // auto-ui-component overlay
    ("ui-component-overlay-meta", "overlay-meta"),
    // auto-config overlay (cfg- rules)
    ("cfg-document-item", "cfg-document"),
    ("cfg-json-document", "cfg-json-document"),
    ("cfg-pair", "cfg-pair"),
    ("cfg-node", "cfg-node"),
    ("cfg-value-node", "cfg-value-node"),
    ("cfg-var", "cfg-var"),
    ("cfg-if", "cfg-if"),
    ("cfg-for", "cfg-for"),
    ("cfg-object-block", "cfg-object-block"),
];

/// Build the default exact-name domain role map containing only built-in rules that actually
/// exist in `program`. No prefix matching is performed.
pub fn default_aace_domain_map_for_program(program: &GrammarProgram) -> AaceDomainRoleMap {
    let present: BTreeSet<&str> = program.rules.iter().map(|r| r.name.as_str()).collect();
    let mut roles = Vec::new();
    for &(rule, role) in BUILTIN_EXACT_OVERLAY_RULES {
        if present.contains(rule) {
            roles.push(AaceDomainRoleEntry {
                rule: rule.to_string(),
                role: role.to_string(),
            });
        }
    }
    AaceDomainRoleMap {
        schema: Some(AACE_DOMAIN_MAP_SCHEMA.to_string()),
        allowed_roles: Vec::new(),
        roles,
    }
}

/// Load a strict `aace-domain-roles/1` JSON domain mapping file.
pub fn load_aace_domain_map_from_file(path: &Path) -> Result<AaceDomainRoleMap> {
    let text = fs::read_to_string(path)
        .map_err(|e| DialectError::io(path.display().to_string(), e))?;
    let map: AaceDomainRoleMap = serde_json::from_str(&text).map_err(|e| {
        DialectError::Schema(vec![DialectDiagnostic::unspanned(
            "aace.domain.bad-json",
            "domain",
            format!("invalid domain role map `{}`: {e}", path.display()),
        )])
    })?;
    if let Some(ref s) = map.schema {
        if s != AACE_DOMAIN_MAP_SCHEMA {
            return Err(DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "aace.domain.bad-schema",
                "domain",
                format!(
                    "unsupported domain role map schema `{s}` (expected `{AACE_DOMAIN_MAP_SCHEMA}`)"
                ),
            )]));
        }
    }
    Ok(map)
}

/// Extract a declarative `AaceDomainRoleMap` from a `dialect-schema/2` `.at` file.
pub fn load_aace_domain_map_from_dialect(
    dialect_path: &Path,
    grammar: &GrammarProgram,
) -> Result<AaceDomainRoleMap> {
    let src = fs::read_to_string(dialect_path)
        .map_err(|e| DialectError::io(dialect_path.display().to_string(), e))?;
    let dialect = compile_dialect(&src, grammar)?;
    let mut roles = Vec::new();
    if let Some(dom) = dialect.domain {
        for row in dom.rows {
            let idx = row
                .rule_kind
                .checked_sub(RULE_KIND_BASE)
                .map(|v| v as usize);
            let rname = idx
                .and_then(|i| grammar.rules.get(i))
                .map(|r| r.name.clone())
                .ok_or_else(|| {
                    DialectError::Schema(vec![DialectDiagnostic::unspanned(
                        "aace.domain.unknown-rule",
                        "domain",
                        format!("dialect domain row references unknown rule kind {}", row.rule_kind),
                    )])
                })?;
            roles.push(AaceDomainRoleEntry {
                rule: rname,
                role: row.role,
            });
        }
    }
    Ok(AaceDomainRoleMap {
        schema: Some(AACE_DOMAIN_MAP_SCHEMA.to_string()),
        allowed_roles: Vec::new(),
        roles,
    })
}

/// Validate a declarative `AaceDomainRoleMap` against `program` and produce a canonical
/// `ResolvedDomainMap`. Fails closed on unknown rules, unknown roles, invalid role names,
/// duplicate rules, or case/whitespace-conflicting role names.
fn resolve_domain_map(
    program: &GrammarProgram,
    map: &AaceDomainRoleMap,
) -> Result<ResolvedDomainMap> {
    let mut diags = Vec::new();
    if let Some(ref s) = map.schema {
        if s != AACE_DOMAIN_MAP_SCHEMA {
            diags.push(DialectDiagnostic::unspanned(
                "aace.domain.bad-schema",
                "domain",
                format!(
                    "unsupported domain role map schema `{s}` (expected `{AACE_DOMAIN_MAP_SCHEMA}`)"
                ),
            ));
        }
    }
    let mut allowed: BTreeSet<String> = BTreeSet::new();
    let mut allowed_fold: BTreeMap<String, String> = BTreeMap::new();
    for ar in &map.allowed_roles {
        if !is_valid_role_ident(ar) {
            diags.push(DialectDiagnostic::unspanned(
                "aace.domain.invalid-role",
                "domain",
                format!("invalid role identifier `{ar}` in `allowed_roles`"),
            ));
            continue;
        }
        let fold = ar.to_ascii_lowercase();
        if let Some(prev) = allowed_fold.insert(fold, ar.clone()) {
            if prev != *ar {
                diags.push(DialectDiagnostic::unspanned(
                    "aace.domain.conflicting-role",
                    "domain",
                    format!("conflicting role names `{prev}` and `{ar}` differ only by case"),
                ));
            }
        }
        allowed.insert(ar.clone());
    }

    let rule_index: BTreeMap<&str, usize> = program
        .rules
        .iter()
        .enumerate()
        .map(|(i, r)| (r.name.as_str(), i))
        .collect();

    let mut seen_rules: BTreeMap<String, String> = BTreeMap::new();
    let mut role_set: BTreeSet<String> = BTreeSet::new();
    let mut role_fold: BTreeMap<String, String> = BTreeMap::new();
    let mut resolved_pairs: Vec<(usize, String)> = Vec::new();

    for entry in &map.roles {
        if entry.rule.trim().is_empty() {
            diags.push(DialectDiagnostic::unspanned(
                "aace.domain.unknown-rule",
                "domain",
                "domain role mapping has empty `rule` name",
            ));
            continue;
        }
        if !is_valid_role_ident(&entry.role) {
            diags.push(DialectDiagnostic::unspanned(
                "aace.domain.invalid-role",
                "domain",
                format!(
                    "invalid role identifier `{}` for rule `{}`",
                    entry.role, entry.rule
                ),
            ));
            continue;
        }
        if !allowed.is_empty() && !allowed.contains(&entry.role) {
            diags.push(DialectDiagnostic::unspanned(
                "aace.domain.unknown-role",
                "domain",
                format!(
                    "unknown role `{}` for rule `{}` (not in declared `allowed_roles`)",
                    entry.role, entry.rule
                ),
            ));
            continue;
        }
        let fold = entry.role.to_ascii_lowercase();
        if let Some(prev) = role_fold.insert(fold, entry.role.clone()) {
            if prev != entry.role {
                diags.push(DialectDiagnostic::unspanned(
                    "aace.domain.conflicting-role",
                    "domain",
                    format!(
                        "conflicting role names `{prev}` and `{}` differ only by case",
                        entry.role
                    ),
                ));
                continue;
            }
        }
        let Some(&rid) = rule_index.get(entry.rule.as_str()) else {
            diags.push(DialectDiagnostic::unspanned(
                "aace.domain.unknown-rule",
                "domain",
                format!(
                    "domain role mapping references unknown rule `{}` (not present in grammar `{}`)",
                    entry.rule, program.name
                ),
            ));
            continue;
        };
        if let Some(prev_role) = seen_rules.insert(entry.rule.clone(), entry.role.clone()) {
            diags.push(DialectDiagnostic::unspanned(
                "aace.domain.duplicate-rule",
                "domain",
                format!(
                    "duplicate domain role mapping for rule `{}` (previously `{prev_role}`, now `{}`)",
                    entry.rule, entry.role
                ),
            ));
            continue;
        }
        role_set.insert(entry.role.clone());
        resolved_pairs.push((rid, entry.role.clone()));
    }

    if !diags.is_empty() {
        return Err(DialectError::Schema(diags));
    }

    let role_names: Vec<String> = role_set.into_iter().collect();
    let role_ids: BTreeMap<&str, usize> = role_names
        .iter()
        .enumerate()
        .map(|(i, s)| (s.as_str(), i))
        .collect();
    resolved_pairs.sort_by_key(|(rid, _)| *rid);
    let rule_roles: Vec<(usize, usize)> = resolved_pairs
        .into_iter()
        .map(|(rid, rname)| (rid, role_ids[rname.as_str()]))
        .collect();

    let mut hbuf = String::with_capacity(256);
    hbuf.push_str(AACE_DOMAIN_MAP_SCHEMA);
    hbuf.push('\n');
    for ar in &allowed {
        let _ = writeln!(hbuf, "A {ar}");
    }
    for &(rid, role_id) in &rule_roles {
        let _ = writeln!(hbuf, "R {} {}", program.rules[rid].name, role_names[role_id]);
    }
    let digest = sha256_hex(hbuf.as_bytes());

    Ok(ResolvedDomainMap {
        role_names,
        rule_roles,
        digest,
    })
}

/// Frozen AV MIR ownership verification budget (`16 MiB`).
pub const AACE_MAX_VERIFY_ANALYSIS_BYTES: u64 = 16 * 1024 * 1024;

/// Fixed file names emitted into an `AaceFrontendBundle`.
pub const AACE_FILE_RT: &str = "aace_frontend_rt.at";
pub const AACE_FILE_KINDS: &str = "aace_gen_kinds.at";
pub const AACE_FILE_LEXER: &str = "aace_gen_lexer.at";
pub const AACE_FILE_PARSER: &str = "aace_gen_parser.at";
pub const AACE_FILE_AST: &str = "aace_gen_ast.at";

pub const AACE_FRONTEND_FILES: [&str; 5] = [
    AACE_FILE_RT,
    AACE_FILE_KINDS,
    AACE_FILE_LEXER,
    AACE_FILE_PARSER,
    AACE_FILE_AST,
];

/// Complete generated AACE Auto frontend bundle (5 deterministic `.at` files).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AaceFrontendBundle {
    pub grammar_name: String,
    pub grammar_id: String,
    pub codec_version: u16,
    pub overlays: Vec<String>,
    pub source_hash: String,
    pub files: BTreeMap<String, String>,
}

/// Digest of one emitted `.at` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AaceFrontendFileDigest {
    pub name: String,
    pub bytes: usize,
    pub sha256: String,
}

/// Summary report returned by `generate_aace_frontend_from_files` and CLI `--target aace-frontend`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AaceFrontendCodegenReport {
    pub grammar_name: String,
    pub grammar_id: String,
    pub codec_version: u16,
    pub overlays: Vec<String>,
    pub output_dir: String,
    pub source_hash: String,
    pub total_bytes: usize,
    pub files: Vec<AaceFrontendFileDigest>,
    pub checked: bool,
}

/// Real `ace-av-core` verification stats captured when compiling a generated frontend bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AaceAvVerifyStats {
    pub analysis_bytes: u64,
    pub max_budget_bytes: u64,
    pub abc_bytes: usize,
    pub total_blocks: usize,
    pub reachable_blocks: usize,
}

/// Generator revision folded into `source_hash` so behavior-affecting emission
/// changes produce a distinct bundle identity while keeping the frozen v2 API.
pub const AACE_GENERATOR_REVISION: &str = "v4-m7-eof-ctx-slot";

/// Derive the format-string dialect mode from the compiled grammar's profile
/// (`{base}/{profile}[+{overlay}...]`), mirroring
/// `auto-lang/aac/syntax/syntax_frontend.at::format_mode`:
/// `auto` -> default (1), `scheduler` -> scheduler (2), `aac` -> aac (3), else 0.
pub fn aace_profile_format_mode(program: &GrammarProgram) -> i64 {
    let after_slash = program
        .name
        .rsplit('/')
        .next()
        .unwrap_or(program.name.as_str());
    let base = after_slash.split('+').next().unwrap_or(after_slash);
    match base {
        "auto" => 1,
        "scheduler" => 2,
        "aac" => 3,
        _ => 0,
    }
}

/// Determine whether a `GrammarProgram` uses any v2 (Codec v6 / Scanner v3 / Parser v4) features.
pub fn detect_codec_version(program: &GrammarProgram) -> u16 {
    let has_v2_scanner = program.scanner.rules.iter().any(|r| {
        matches!(
            r.matcher,
            Matcher::LiteralIgnoreCase(_) | Matcher::DelimitedString { .. }
        )
    });
    let has_v2_parser = program.rules.iter().any(|r| r.reuse);
    if has_v2_scanner || has_v2_parser || program.indent.is_some() || program.schema_version >= 2 {
        PROGRAM_CODEC_VERSION_V2
    } else {
        PROGRAM_CODEC_VERSION
    }
}

/// Compute deterministic FIPS 180-4 SHA-256 over the grammar canonical bytes, overlays, and contract.
pub fn compute_aace_source_hash(program: &GrammarProgram, overlays: &[String]) -> String {
    let dm = default_aace_domain_map_for_program(program);
    let resolved = resolve_domain_map(program, &dm).expect("default exact domain map must be valid");
    compute_aace_source_hash_internal(program, overlays, &resolved.digest)
}

/// Compute deterministic SHA-256 including an explicit declarative domain role map digest.
pub fn compute_aace_source_hash_with_domain(
    program: &GrammarProgram,
    overlays: &[String],
    domain_map: &AaceDomainRoleMap,
) -> Result<String> {
    let resolved = resolve_domain_map(program, domain_map)?;
    Ok(compute_aace_source_hash_internal(program, overlays, &resolved.digest))
}

fn compute_aace_source_hash_internal(
    program: &GrammarProgram,
    overlays: &[String],
    domain_map_digest: &str,
) -> String {
    let mut buf = Vec::with_capacity(4096);
    buf.extend_from_slice(b"AACE-FRONTEND-V");
    buf.extend_from_slice(AACE_GENERATOR_REVISION.as_bytes());
    buf.push(0);
    buf.extend_from_slice(&AACE_FRONTEND_CONTRACT_VERSION.to_le_bytes());
    buf.extend_from_slice(GENERATOR_VERSION.as_bytes());
    buf.push(0);
    buf.extend_from_slice(program.grammar_id().as_str().as_bytes());
    buf.push(0);
    buf.extend_from_slice(&(overlays.len() as u32).to_le_bytes());
    for ov in overlays {
        buf.extend_from_slice(&(ov.len() as u32).to_le_bytes());
        buf.extend_from_slice(ov.as_bytes());
    }
    buf.extend_from_slice(domain_map_digest.as_bytes());
    buf.push(0);
    let canon = program.canonical_bytes();
    buf.extend_from_slice(&(canon.len() as u32).to_le_bytes());
    buf.extend_from_slice(&canon);
    sha256_hex(&buf)
}

/// Generate the 5-file pure-Auto AACE frontend bundle using default exact-match overlay rules.
pub fn generate_aace_frontend(
    program: &GrammarProgram,
    overlays: &[String],
) -> Result<AaceFrontendBundle> {
    let dm = default_aace_domain_map_for_program(program);
    generate_aace_frontend_with_domain(program, overlays, &dm)
}

/// Generate the 5-file pure-Auto AACE frontend bundle with an explicit declarative domain role map.
pub fn generate_aace_frontend_with_domain(
    program: &GrammarProgram,
    overlays: &[String],
    domain_map: &AaceDomainRoleMap,
) -> Result<AaceFrontendBundle> {
    let resolved_domain = resolve_domain_map(program, domain_map)?;
    let codec_version = detect_codec_version(program);
    let source_hash = compute_aace_source_hash_internal(program, overlays, &resolved_domain.digest);
    let header_meta = MetaHeader {
        grammar_name: &program.name,
        grammar_id: program.grammar_id().as_str(),
        codec_version,
        overlays,
        source_hash: &source_hash,
        domain_map_hash: &resolved_domain.digest,
    };

    let rt_src = emit_rt_module(&header_meta);
    let kinds_src = emit_kinds_module(program, &resolved_domain, &header_meta);
    let lexer_src = emit_lexer_module(program, &header_meta);
    let parser_src = emit_parser_module(program, &header_meta);
    let ast_src = emit_ast_module(program, &header_meta);

    let mut files = BTreeMap::new();
    files.insert(AACE_FILE_RT.to_string(), normalize_lf(&rt_src));
    files.insert(AACE_FILE_KINDS.to_string(), normalize_lf(&kinds_src));
    files.insert(AACE_FILE_LEXER.to_string(), normalize_lf(&lexer_src));
    files.insert(AACE_FILE_PARSER.to_string(), normalize_lf(&parser_src));
    files.insert(AACE_FILE_AST.to_string(), normalize_lf(&ast_src));

    Ok(AaceFrontendBundle {
        grammar_name: program.name.clone(),
        grammar_id: program.grammar_id().as_str().to_string(),
        codec_version,
        overlays: overlays.to_vec(),
        source_hash,
        files,
    })
}

/// Generate (or `--check`) an AACE frontend bundle directly from `.at`/`.apg` + optional overlays.
pub fn generate_aace_frontend_from_files(
    grammar_path: &Path,
    overlay_paths: &[PathBuf],
    profile: Option<&str>,
    out_dir: &Path,
    check_only: bool,
) -> Result<AaceFrontendCodegenReport> {
    generate_aace_frontend_from_files_with_domain(
        grammar_path,
        overlay_paths,
        profile,
        None,
        None,
        out_dir,
        check_only,
    )
}

/// Generate (or `--check`) an AACE frontend bundle with an optional declarative `--domain-map`
/// JSON (`aace-domain-roles/1`) or `--dialect` `.at` (`dialect-schema/2`) file.
pub fn generate_aace_frontend_from_files_with_domain(
    grammar_path: &Path,
    overlay_paths: &[PathBuf],
    profile: Option<&str>,
    domain_map_path: Option<&Path>,
    dialect_path: Option<&Path>,
    out_dir: &Path,
    check_only: bool,
) -> Result<AaceFrontendCodegenReport> {
    if domain_map_path.is_some() && dialect_path.is_some() {
        return Err(DialectError::Core(auto_parser_core::CoreError::InvalidInput(
            "`--domain-map` and `--dialect` are mutually exclusive for `--target aace-frontend`"
                .into(),
        )));
    }
    let is_apg = grammar_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("apg"));

    let (program, overlay_names) = if is_apg {
        if !overlay_paths.is_empty() {
            return Err(DialectError::Core(auto_parser_core::CoreError::InvalidInput(
                "`--overlay` cannot be combined with `.apg` (overlays are already baked into `.apg`)"
                    .into(),
            )));
        }
        let artifact = ApgArtifact::read_from_file(grammar_path)?;
        let ov_names = artifact
            .overlay_manifest
            .map(|m| m.overlays.into_iter().map(|e| e.name).collect())
            .unwrap_or_default();
        (artifact.program, ov_names)
    } else {
        let source = fs::read_to_string(grammar_path)
            .map_err(|e| DialectError::io(grammar_path.display().to_string(), e))?;
        if overlay_paths.is_empty() {
            let prog = compile_grammar(&source, profile).map_err(DialectError::from)?;
            (prog, Vec::new())
        } else {
            let mut ov_sources = Vec::with_capacity(overlay_paths.len());
            let mut ov_names = Vec::with_capacity(overlay_paths.len());
            for op in overlay_paths {
                ov_sources.push(
                    fs::read_to_string(op)
                        .map_err(|e| DialectError::io(op.display().to_string(), e))?,
                );
                let name = op
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("overlay")
                    .to_string();
                ov_names.push(name);
            }
            let ov_refs: Vec<&str> = ov_sources.iter().map(String::as_str).collect();
            let (prog, _) = compile_grammar_with_overlays(&source, profile, &ov_refs)
                .map_err(DialectError::from)?;
            (prog, ov_names)
        }
    };

    let bundle = if let Some(dmp) = domain_map_path {
        let dm = load_aace_domain_map_from_file(dmp)?;
        generate_aace_frontend_with_domain(&program, &overlay_names, &dm)?
    } else if let Some(dp) = dialect_path {
        let dm = load_aace_domain_map_from_dialect(dp, &program)?;
        generate_aace_frontend_with_domain(&program, &overlay_names, &dm)?
    } else {
        generate_aace_frontend(&program, &overlay_names)?
    };
    let mut digests = Vec::with_capacity(AACE_FRONTEND_FILES.len());
    let mut total_bytes = 0usize;

    if check_only {
        for name in AACE_FRONTEND_FILES {
            let expected = bundle.files.get(name).expect("bundle contains fixed file");
            let path = out_dir.join(name);
            let actual = fs::read_to_string(&path).map_err(|e| {
                DialectError::io(
                    format!("aace-frontend --check missing `{}`", path.display()),
                    e,
                )
            })?;
            if actual != *expected {
                return Err(DialectError::Hir(vec![DialectDiagnostic::unspanned(
                    "aace.codegen.drift",
                    "codegen",
                    format!(
                        "`{}` differs from freshly generated AACE frontend (expected {} bytes sha256={}, found {} bytes sha256={})",
                        path.display(),
                        expected.len(),
                        sha256_hex(expected.as_bytes()),
                        actual.len(),
                        sha256_hex(actual.as_bytes()),
                    ),
                )]));
            }
            total_bytes += expected.len();
            digests.push(AaceFrontendFileDigest {
                name: name.to_string(),
                bytes: expected.len(),
                sha256: sha256_hex(expected.as_bytes()),
            });
        }
    } else {
        fs::create_dir_all(out_dir)
            .map_err(|e| DialectError::io(out_dir.display().to_string(), e))?;
        for name in AACE_FRONTEND_FILES {
            let content = bundle.files.get(name).expect("bundle contains fixed file");
            let path = out_dir.join(name);
            fs::write(&path, content.as_bytes())
                .map_err(|e| DialectError::io(path.display().to_string(), e))?;
            total_bytes += content.len();
            digests.push(AaceFrontendFileDigest {
                name: name.to_string(),
                bytes: content.len(),
                sha256: sha256_hex(content.as_bytes()),
            });
        }
    }

    Ok(AaceFrontendCodegenReport {
        grammar_name: bundle.grammar_name,
        grammar_id: bundle.grammar_id,
        codec_version: bundle.codec_version,
        overlays: bundle.overlays,
        output_dir: out_dir.to_string_lossy().replace('\\', "/"),
        source_hash: bundle.source_hash,
        total_bytes,
        files: digests,
        checked: check_only,
    })
}

// Compile the 5 SEPARATE generated modules through real `use app.aace_*` imports
// (no flattening, no `pub fn` stripping) via `ace_core::source::packages::bind_packages_auto`.
pub fn compile_aace_frontend_modules_on_av(
    bundle: &AaceFrontendBundle,
    caller_src: &str,
    entry_name: &str,
) -> Result<(LoadedModule, AaceAvVerifyStats)> {
    let mut inputs: Vec<PackageModuleInput> = AACE_FRONTEND_FILES
        .iter()
        .map(|fname| {
            let mod_id = fname.strip_suffix(".at").unwrap_or(fname).to_string();
            let source = bundle
                .files
                .get(*fname)
                .expect("bundle contains fixed file")
                .clone();
            PackageModuleInput {
                package: "app".to_string(),
                version: "0.1.0".to_string(),
                id: mod_id,
                source,
                provider: None,
            }
        })
        .collect();
    inputs.push(PackageModuleInput {
        package: "app".to_string(),
        version: "0.1.0".to_string(),
        id: "main".to_string(),
        source: caller_src.to_string(),
        provider: None,
    });
    compile_package_modules_on_av(&inputs, "app::main", entry_name)
}

/// Compile a caller-provided set of `PackageModuleInput` modules via real multi-module binding
/// (`bind_packages_auto` -> `resolve_with` -> `typecheck_with` -> `verify_auto_language`
/// -> `lower_checked_ac_auto_package_with_init` -> `verify_mir` -> `encode_abc` -> `verify_abc`).
pub fn compile_package_modules_on_av(
    inputs: &[PackageModuleInput],
    entry_mod: &str,
    entry_fn: &str,
) -> Result<(LoadedModule, AaceAvVerifyStats)> {
    let caps = vec![
        PACKAGES_CAPABILITY.to_string(),
        RUNTIME_TEXT_CAPABILITY.to_string(),
    ];
    let bound = bind_packages_auto(inputs, entry_mod, &caps, FrontBudget::WORK_OWNED_64MIB).map_err(
        |d| {
            DialectError::Hir(vec![DialectDiagnostic::unspanned(
                "aace.modules.bind",
                "codegen",
                format!("multi-module bind failed: {}: {}", d.diagnostic.code, d.diagnostic.message),
            )])
        },
    )?;
    let resolved = resolve_with(&bound.program, &caps, SourceProfile::Auto).map_err(|ds| {
        DialectError::Hir(
            ds.into_iter()
                .map(|d| {
                    DialectDiagnostic::unspanned(
                        "aace.modules.resolve",
                        "codegen",
                        format!("multi-module resolve failed: {}: {}", d.code, d.message),
                    )
                })
                .collect(),
        )
    })?;
    typecheck_with(&resolved, SourceProfile::Auto).map_err(|ds| {
        DialectError::Hir(
            ds.into_iter()
                .map(|d| {
                    DialectDiagnostic::unspanned(
                        "aace.modules.typecheck",
                        "codegen",
                        format!("multi-module typecheck failed: {}: {}", d.code, d.message),
                    )
                })
                .collect(),
        )
    })?;
    let parts = emit_resolved_packages_parts_profile(
        &resolved,
        &bound,
        "aace_modules",
        SourceProfile::Auto,
    )
    .map_err(|ds| {
        DialectError::Hir(
            ds.into_iter()
                .map(|d| {
                    DialectDiagnostic::unspanned(
                        "aace.modules.emit",
                        "codegen",
                        format!("multi-module HIR emit failed: {}: {}", d.code, d.message),
                    )
                })
                .collect(),
        )
    })?;
    let mut checked = verify_auto_language(parts.bundle).map_err(|ds| {
        DialectError::Hir(
            ds.into_iter()
                .map(|d| {
                    DialectDiagnostic::unspanned(
                        "aace.modules.verify",
                        "codegen",
                        format!("multi-module HIR verify failed: {}: {}", d.code, d.message),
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
            let pref = format!("d_{entry_fn}");
            m.defs
                .iter()
                .find(|d| d.id_text == pref || d.id_text == entry_fn)
                .map(|d| d.id_text.clone())
        })
        .unwrap_or_else(|| entry_fn.to_string());
    let init_names: Vec<String> = bound
        .module_init_order
        .iter()
        .filter_map(|k| bound.module_init_fns.get(k).cloned())
        .collect();
    let mut mir =
        ace_lowering::lower_checked_ac_auto_package_with_init(&checked, &mir_entry, 1, &init_names)
            .map_err(|e| {
                DialectError::Hir(vec![DialectDiagnostic::unspanned(
                    "aace.modules.lower",
                    "codegen",
                    format!("lower_checked_ac_auto_package_with_init failed for `{entry_fn}`: {e:?}"),
                )])
            })?;
    for cap in [RUNTIME_TEXT_CAPABILITY, TEXT_STR_ENTRY_CAPABILITY] {
        if !mir.capabilities.iter().any(|c| c == cap) {
            mir.capabilities.push(cap.to_string());
        }
    }
    let verified = verify_mir(&mir).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "aace.modules.mir-verify",
            "codegen",
            format!("MIR verify failed for `{entry_fn}`: {e:?}"),
        )])
    })?;
    let stats_raw = *verified.stats();
    if stats_raw.analysis_bytes > AACE_MAX_VERIFY_ANALYSIS_BYTES {
        return Err(DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "aace.modules.verify-wall",
            "codegen",
            format!(
                "MIR ownership analysis_bytes {} exceeded 16 MiB budget {}",
                stats_raw.analysis_bytes, AACE_MAX_VERIFY_ANALYSIS_BYTES
            ),
        )]));
    }
    let abc = encode_abc(verified.module()).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "aace.modules.abc-encode",
            "codegen",
            format!("ABC encode failed: {e:?}"),
        )])
    })?;
    let abc_flat = abc.to_flat();
    let abc_bytes = abc_flat.len();
    let decoded = decode_abc(&abc_flat).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "aace.modules.abc-decode",
            "codegen",
            format!("ABC decode failed: {e:?}"),
        )])
    })?;
    let loaded = verify_abc(decoded, &verified.module().owner).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "aace.modules.abc-verify",
            "codegen",
            format!("ABC verify failed: {e:?}"),
        )])
    })?;
    Ok((
        loaded,
        AaceAvVerifyStats {
            analysis_bytes: stats_raw.analysis_bytes,
            max_budget_bytes: AACE_MAX_VERIFY_ANALYSIS_BYTES,
            abc_bytes,
            total_blocks: stats_raw.total_blocks,
            reachable_blocks: stats_raw.reachable_blocks,
        },
    ))
}

/// Emit the flattened generated AACE frontend plus a native caller (zero-argument
/// `Str`-returning entry) as an A2R language Rust file set into `out_dir`.
///
/// Native Rust verification lane for large inputs: the AV paged store charges
/// a deep-size walk per `List<List<int>>` write, which is quadratic in page
/// count, so a >64 KiB format-capture run belongs on the native lane. The
/// caller compiles `main.rs` with `rustc` and runs the binary (the wrapper
/// prints `value:<entry result>`).
pub fn emit_aace_frontend_rust_fileset(
    bundle: &AaceFrontendBundle,
    caller_src: &str,
    entry_name: &str,
    out_dir: &Path,
) -> Result<Vec<String>> {
    use ace_a2x_core::SemanticView;
    use ace_a2x_rust::{
        assemble_language_file_set, canonical_execution_config, lower_language_program,
    };

    let mut auto_src = assemble_aace_frontend_av_bundle(bundle);
    for line in caller_src.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("use app.aace_") {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("pub fn ") {
            auto_src.push_str("fn ");
            auto_src.push_str(rest);
            auto_src.push('\n');
        } else {
            auto_src.push_str(line);
            auto_src.push('\n');
        }
    }
    let auto_src = normalize_lf(&auto_src);
    fs::create_dir_all(out_dir)
        .map_err(|e| DialectError::io(out_dir.display().to_string(), e))?;
    let prog = parse_program_with(&auto_src, SourceProfile::Auto).map_err(|d| {
        DialectError::Hir(vec![DialectDiagnostic::from_source_span(
            "aace.codegen.native-parse",
            "codegen",
            d.message,
            &auto_src,
            d.span.start as u64,
            d.span.end as u64,
        )])
    })?;
    let caps = vec![
        PACKAGES_CAPABILITY.to_string(),
        RUNTIME_TEXT_CAPABILITY.to_string(),
    ];
    let parts = compile_program_parts(&prog, &auto_src, "aace_native", &caps, SourceProfile::Auto)
        .map_err(|ds| {
            DialectError::Hir(
                ds.into_iter()
                    .map(|d| {
                        DialectDiagnostic::from_source_span(
                            "aace.codegen.native-compile",
                            "codegen",
                            d.message,
                            &auto_src,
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
                        "aace.codegen.native-verify",
                        "codegen",
                        d.message,
                        &auto_src,
                        d.span.start as u64,
                        d.span.end as u64,
                    )
                })
                .collect(),
        )
    })?;
    checked.require_capability(TEXT_STR_ENTRY_CAPABILITY);
    let view = SemanticView::from_checked(&checked).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "aace.codegen.native-view",
            "codegen",
            format!("SemanticView::from_checked failed: {e}"),
        )])
    })?;
    let rust_prog = lower_language_program(&view, entry_name).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "aace.codegen.native-lower",
            "codegen",
            format!("lower_language_program failed for `{entry_name}`: {e}"),
        )])
    })?;
    let src_sha = sha256_hex(auto_src.as_bytes());
    let exec_cfg = canonical_execution_config("debug", 16_777_216, None, false, false);
    let fileset = assemble_language_file_set(
        &view,
        &rust_prog,
        &parts.input_hash,
        &src_sha,
        &exec_cfg,
        entry_name,
    );
    let mut names = Vec::with_capacity(fileset.files.len());
    for (name, body) in &fileset.files {
        // The language wrapper (`main.rs`) imports `A2xResult` only; when the
        // entry returns an owned `Str`, the wrapper names `A2xStr` too.
        let body = if name == "main.rs" && !body.contains("A2xStr;") {
            body.replace(
                "use a2x_runtime::A2xResult;",
                "use a2x_runtime::{A2xResult, A2xStr};",
            )
        } else {
            body.clone()
        };
        fs::write(out_dir.join(name), body.as_bytes())
            .map_err(|e| DialectError::io(out_dir.join(name).display().to_string(), e))?;
        names.push(name.clone());
    }
    Ok(names)
}

/// Flatten the 5 generated modules into one self-contained `SourceProfile::Auto` source unit
/// (strips internal `use app.aace_*` lines; zero external `std.*` imports).
pub fn assemble_aace_frontend_av_bundle(bundle: &AaceFrontendBundle) -> String {
    let mut out = String::new();
    for name in AACE_FRONTEND_FILES {
        let src = bundle
            .files
            .get(name)
            .expect("bundle contains all fixed files");
        let _ = writeln!(out, "// === module: {name} ===");
        for line in src.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("use app.aace_") {
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("pub fn ") {
                out.push_str("fn ");
                out.push_str(rest);
                out.push('\n');
            } else {
                out.push_str(line);
                out.push('\n');
            }
        }
        out.push('\n');
    }
    normalize_lf(&out)
}

/// Compile a generated AACE frontend bundle through the real ACE pipeline (`verify_auto_language`
/// -> `lower_checked_auto_language` -> `verify_mir` -> `encode_abc` -> `decode_abc` -> `verify_abc`)
/// and enforce `analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES`.
pub fn compile_aace_frontend_on_av(
    bundle: &AaceFrontendBundle,
    entry_name: &str,
) -> Result<(LoadedModule, AaceAvVerifyStats)> {
    let auto_src = assemble_aace_frontend_av_bundle(bundle);
    let prog = parse_program_with(&auto_src, SourceProfile::Auto).map_err(|d| {
        DialectError::Hir(vec![DialectDiagnostic::from_source_span(
            "aace.codegen.auto-parse",
            "codegen",
            d.message,
            &auto_src,
            d.span.start as u64,
            d.span.end as u64,
        )])
    })?;
    let caps = vec![
        PACKAGES_CAPABILITY.to_string(),
        RUNTIME_TEXT_CAPABILITY.to_string(),
    ];
    let parts = compile_program_parts(
        &prog,
        &auto_src,
        "aace_frontend",
        &caps,
        SourceProfile::Auto,
    )
    .map_err(|ds| {
        DialectError::Hir(
            ds.into_iter()
                .map(|d| {
                    DialectDiagnostic::from_source_span(
                        "aace.codegen.auto-compile",
                        "codegen",
                        d.message,
                        &auto_src,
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
                        "aace.codegen.auto-verify",
                        "codegen",
                        d.message,
                        &auto_src,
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
                "aace.codegen.auto-lower",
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
            "aace.codegen.auto-mir-verify",
            "codegen",
            format!("MIR verify failed for `{entry_name}`: {e:?}"),
        )])
    })?;
    let stats_raw = *verified.stats();
    if stats_raw.analysis_bytes > AACE_MAX_VERIFY_ANALYSIS_BYTES {
        return Err(DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "aace.codegen.verify-wall",
            "codegen",
            format!(
                "MIR ownership analysis_bytes {} exceeded 16 MiB budget {}",
                stats_raw.analysis_bytes, AACE_MAX_VERIFY_ANALYSIS_BYTES
            ),
        )]));
    }
    let abc = encode_abc(verified.module()).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "aace.codegen.auto-abc-encode",
            "codegen",
            format!("ABC encode failed for `{entry_name}`: {e:?}"),
        )])
    })?;
    let abc_flat = abc.to_flat();
    let abc_bytes = abc_flat.len();
    let decoded = decode_abc(&abc_flat).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "aace.codegen.auto-abc-decode",
            "codegen",
            format!("ABC decode failed for `{entry_name}`: {e:?}"),
        )])
    })?;
    let loaded = verify_abc(decoded, &verified.module().owner).map_err(|e| {
        DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "aace.codegen.auto-abc-verify",
            "codegen",
            format!("ABC verify failed for `{entry_name}`: {e:?}"),
        )])
    })?;
    Ok((
        loaded,
        AaceAvVerifyStats {
            analysis_bytes: stats_raw.analysis_bytes,
            max_budget_bytes: AACE_MAX_VERIFY_ANALYSIS_BYTES,
            abc_bytes,
            total_blocks: stats_raw.total_blocks,
            reachable_blocks: stats_raw.reachable_blocks,
        },
    ))
}

/// Run one compiled AACE frontend entry `(input str) Str` on the real AV VM.
pub fn run_aace_frontend_on_av(loaded: &LoadedModule, input: &str) -> Result<String> {
    run_aace_frontend_on_av_with_steps(loaded, input, 400_000_000)
}

/// Run one compiled AACE frontend entry `(input str) Str` on AV with an explicit step budget.
pub fn run_aace_frontend_on_av_with_steps(
    loaded: &LoadedModule,
    input: &str,
    max_steps: u64,
) -> Result<String> {
    let limits = ExecLimits {
        max_steps,
        wall: std::time::Duration::from_secs(120),
        ..ExecLimits::default()
    };
    run_aace_frontend_on_av_with_limits(loaded, input, &limits)
}

/// Run one compiled AACE frontend entry `(input str) Str` on AV with explicit `ExecLimits`.
pub fn run_aace_frontend_on_av_with_limits(
    loaded: &LoadedModule,
    input: &str,
    limits: &ExecLimits,
) -> Result<String> {
    let cancel = CancelFlag::new(false);
    let (outcome, _trace) = execute_entry_text(loaded, limits, &cancel, &[input.as_bytes()]);
    match outcome {
        ExecOutcome::Success {
            value: Value::Str(handle),
            ..
        } => String::from_utf8(handle.bytes().to_vec()).map_err(|e| {
            DialectError::Hir(vec![DialectDiagnostic::unspanned(
                "aace.codegen.non-utf8",
                "codegen",
                format!("AV Str result is not valid UTF-8: {e}"),
            )])
        }),
        ExecOutcome::Success { value, .. } => Err(DialectError::Hir(vec![
            DialectDiagnostic::unspanned(
                "aace.codegen.bad-return",
                "codegen",
                format!("expected Str return from generated AACE frontend entry, got {value:?}"),
            ),
        ])),
        other => Err(DialectError::Hir(vec![DialectDiagnostic::unspanned(
            "aace.codegen.av-fail",
            "codegen",
            format!("AV execution of generated AACE frontend entry failed: {other:?}"),
        )])),
    }
}

// ============================================================================
// Internal helpers
// ============================================================================

struct MetaHeader<'a> {
    grammar_name: &'a str,
    grammar_id: &'a str,
    codec_version: u16,
    overlays: &'a [String],
    source_hash: &'a str,
    domain_map_hash: &'a str,
}

fn write_banner(out: &mut String, file_name: &str, meta: &MetaHeader<'_>) {
    let overlays = if meta.overlays.is_empty() {
        "none".to_string()
    } else {
        meta.overlays.join(",")
    };
    let _ = writeln!(out, "// @generated by auto-parser {GENERATOR_VERSION} --target aace-frontend");
    let _ = writeln!(
        out,
        "// file={file_name} contract=aace-frontend/v{AACE_FRONTEND_CONTRACT_VERSION} grammar={} codec=v{}",
        meta.grammar_name, meta.codec_version
    );
    let _ = writeln!(
        out,
        "// grammar_id={} overlays=[{overlays}] domain_hash={} source_hash={}",
        meta.grammar_id, meta.domain_map_hash, meta.source_hash
    );
    out.push('\n');
}

fn normalize_lf(s: &str) -> String {
    s.replace("\r\n", "\n")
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

/// Emit a binary-split dispatcher returning `Str` for an integer key in `0..items.len()`.
fn emit_bin_str_table(out: &mut String, fn_name: &str, items: &[String], default_val: &str) {
    if items.is_empty() {
        let _ = writeln!(out, "pub fn {fn_name}(id int) Str {{ return {} }}", auto_str(default_val));
        return;
    }
    let mut emitted_nodes = Vec::new();
    emit_bin_str_node(out, fn_name, "id", items, 0, items.len(), default_val, &mut emitted_nodes);
}

fn emit_bin_str_node(
    out: &mut String,
    fn_name: &str,
    param: &str,
    items: &[String],
    lo: usize,
    hi: usize,
    default_val: &str,
    _emitted: &mut Vec<String>,
) {
    let len = hi - lo;
    let vis = if lo == 0 && hi == items.len() { "pub " } else { "" };
    if len <= 16 {
        let _ = writeln!(out, "{vis}fn {fn_name}({param} int) Str {{");
        for idx in lo..hi {
            let _ = writeln!(
                out,
                "    if ({param} == {idx}) {{ return {} }}",
                auto_str(&items[idx])
            );
        }
        let _ = writeln!(out, "    return {}", auto_str(default_val));
        let _ = writeln!(out, "}}");
        return;
    }
    let mid = lo + len / 2;
    let left_fn = format!("{fn_name}_{lo}_{mid}");
    let right_fn = format!("{fn_name}_{mid}_{hi}");
    emit_bin_str_node(out, &left_fn, param, items, lo, mid, default_val, _emitted);
    emit_bin_str_node(out, &right_fn, param, items, mid, hi, default_val, _emitted);
    let _ = writeln!(out, "{vis}fn {fn_name}({param} int) Str {{");
    let _ = writeln!(out, "    if ({param} < {mid}) {{ return {left_fn}({param}) }}");
    let _ = writeln!(out, "    return {right_fn}({param})");
    let _ = writeln!(out, "}}");
}

/// Emit a binary-split dispatcher returning `int` for an integer key in `0..items.len()`.
fn emit_bin_int_table(out: &mut String, fn_name: &str, items: &[i64], default_val: i64) {
    if items.is_empty() {
        let _ = writeln!(out, "pub fn {fn_name}(id int) int {{ return {default_val} }}");
        return;
    }
    emit_bin_int_node(out, fn_name, "id", items, 0, items.len(), default_val);
}

fn emit_bin_int_node(
    out: &mut String,
    fn_name: &str,
    param: &str,
    items: &[i64],
    lo: usize,
    hi: usize,
    default_val: i64,
) {
    let len = hi - lo;
    let vis = if lo == 0 && hi == items.len() { "pub " } else { "" };
    if len <= 16 {
        let _ = writeln!(out, "{vis}fn {fn_name}({param} int) int {{");
        for idx in lo..hi {
            if items[idx] != default_val {
                let _ = writeln!(out, "    if ({param} == {idx}) {{ return {} }}", items[idx]);
            }
        }
        let _ = writeln!(out, "    return {default_val}");
        let _ = writeln!(out, "}}");
        return;
    }
    let mid = lo + len / 2;
    let left_fn = format!("{fn_name}_{lo}_{mid}");
    let right_fn = format!("{fn_name}_{mid}_{hi}");
    emit_bin_int_node(out, &left_fn, param, items, lo, mid, default_val);
    emit_bin_int_node(out, &right_fn, param, items, mid, hi, default_val);
    let _ = writeln!(out, "{vis}fn {fn_name}({param} int) int {{");
    let _ = writeln!(out, "    if ({param} < {mid}) {{ return {left_fn}({param}) }}");
    let _ = writeln!(out, "    return {right_fn}({param})");
    let _ = writeln!(out, "}}");
}

/// Emit a binary-split dispatcher mapping string name -> integer id (or `default_val`).
fn emit_bin_name_to_id(out: &mut String, fn_name: &str, entries: &[(String, i64)], default_val: i64) {
    if entries.is_empty() {
        let _ = writeln!(out, "pub fn {fn_name}(name str) int {{ return {default_val} }}");
        return;
    }
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    sorted.dedup_by(|a, b| a.0 == b.0);
    emit_bin_name_node(out, fn_name, &sorted, 0, sorted.len(), default_val);
}

fn emit_bin_name_node(
    out: &mut String,
    fn_name: &str,
    entries: &[(String, i64)],
    lo: usize,
    hi: usize,
    default_val: i64,
) {
    let len = hi - lo;
    let vis = if lo == 0 && hi == entries.len() { "pub " } else { "" };
    if len <= 16 {
        let _ = writeln!(out, "{vis}fn {fn_name}(name str) int {{");
        for (name, id) in &entries[lo..hi] {
            let _ = writeln!(out, "    if (name == {}) {{ return {id} }}", auto_str(name));
        }
        let _ = writeln!(out, "    return {default_val}");
        let _ = writeln!(out, "}}");
        return;
    }
    let mid = lo + len / 2;
    let left_fn = format!("{fn_name}_{lo}_{mid}");
    let right_fn = format!("{fn_name}_{mid}_{hi}");
    emit_bin_name_node(out, &left_fn, entries, lo, mid, default_val);
    emit_bin_name_node(out, &right_fn, entries, mid, hi, default_val);
    let _ = writeln!(out, "{vis}fn {fn_name}(name str) int {{");
    let _ = writeln!(out, "    let hit = {left_fn}(name)");
    let _ = writeln!(out, "    if (hit >= 0) {{ return hit }}");
    let _ = writeln!(out, "    return {right_fn}(name)");
    let _ = writeln!(out, "}}");
}

/// Emit a binary-split boolean predicate for true indices in `0..count`.
fn emit_bin_bool_set(out: &mut String, fn_name: &str, true_ids: &[usize]) {
    if true_ids.is_empty() {
        let _ = writeln!(out, "pub fn {fn_name}(id int) bool {{ return false }}");
        return;
    }
    let mut sorted = true_ids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    emit_bin_bool_node(out, fn_name, &sorted, 0, sorted.len());
}

fn emit_bin_bool_node(out: &mut String, fn_name: &str, ids: &[usize], lo: usize, hi: usize) {
    let len = hi - lo;
    let vis = if lo == 0 && hi == ids.len() { "pub " } else { "" };
    if len <= 16 {
        let _ = writeln!(out, "{vis}fn {fn_name}(id int) bool {{");
        for &idx in &ids[lo..hi] {
            let _ = writeln!(out, "    if (id == {idx}) {{ return true }}");
        }
        let _ = writeln!(out, "    return false");
        let _ = writeln!(out, "}}");
        return;
    }
    let mid = lo + len / 2;
    let mid_val = ids[mid];
    let left_fn = format!("{fn_name}_{lo}_{mid}");
    let right_fn = format!("{fn_name}_{mid}_{hi}");
    emit_bin_bool_node(out, &left_fn, ids, lo, mid);
    emit_bin_bool_node(out, &right_fn, ids, mid, hi);
    let _ = writeln!(out, "{vis}fn {fn_name}(id int) bool {{");
    let _ = writeln!(out, "    if (id < {mid_val}) {{ return {left_fn}(id) }}");
    let _ = writeln!(out, "    return {right_fn}(id)");
    let _ = writeln!(out, "}}");
}

/// Emit a binary-split dispatcher mapping sparse integer keys (sorted) -> `int` (or `default_val`).
fn emit_bin_sparse_int_table(
    out: &mut String,
    fn_name: &str,
    entries: &[(usize, i64)],
    default_val: i64,
    is_pub: bool,
) {
    let vis = if is_pub { "pub " } else { "" };
    if entries.is_empty() {
        let _ = writeln!(out, "{vis}fn {fn_name}(id int) int {{ return {default_val} }}");
        return;
    }
    let mut sorted: Vec<(usize, i64)> = entries
        .iter()
        .copied()
        .filter(|&(_, v)| v != default_val)
        .collect();
    if sorted.is_empty() {
        let _ = writeln!(out, "{vis}fn {fn_name}(id int) int {{ return {default_val} }}");
        return;
    }
    sorted.sort_by_key(|&(k, _)| k);
    sorted.dedup_by_key(|e| e.0);
    emit_bin_sparse_int_node(out, fn_name, &sorted, 0, sorted.len(), default_val, is_pub);
}

fn emit_bin_sparse_int_node(
    out: &mut String,
    fn_name: &str,
    entries: &[(usize, i64)],
    lo: usize,
    hi: usize,
    default_val: i64,
    is_pub: bool,
) {
    let len = hi - lo;
    let vis = if lo == 0 && hi == entries.len() && is_pub {
        "pub "
    } else {
        ""
    };
    if len <= 16 {
        let _ = writeln!(out, "{vis}fn {fn_name}(id int) int {{");
        for &(k, v) in &entries[lo..hi] {
            let _ = writeln!(out, "    if (id == {k}) {{ return {v} }}");
        }
        let _ = writeln!(out, "    return {default_val}");
        let _ = writeln!(out, "}}");
        return;
    }
    let mid = lo + len / 2;
    let mid_key = entries[mid].0;
    let left_fn = format!("{fn_name}_{lo}_{mid}");
    let right_fn = format!("{fn_name}_{mid}_{hi}");
    emit_bin_sparse_int_node(out, &left_fn, entries, lo, mid, default_val, false);
    emit_bin_sparse_int_node(out, &right_fn, entries, mid, hi, default_val, false);
    let _ = writeln!(out, "{vis}fn {fn_name}(id int) int {{");
    let _ = writeln!(out, "    if (id < {mid_key}) {{ return {left_fn}(id) }}");
    let _ = writeln!(out, "    return {right_fn}(id)");
    let _ = writeln!(out, "}}");
}

// ============================================================================
// Module 1: aace_frontend_rt.at (thin grammar-independent runtime base)
// ============================================================================

fn emit_rt_module(meta: &MetaHeader<'_>) -> String {
    let mut out = String::with_capacity(14_000);
    write_banner(&mut out, AACE_FILE_RT, meta);
    out.push_str(
        r#"// Thin grammar-independent runtime base for generated AACE Auto frontends.
// Zero `std.*` imports; strictly obeys MAX_LIST_ELEMS = 65536 via 256-element pages
// (256 * 65536 = 16M ints capacity, while keeping AV `check_container_cycle` tiny O(256)).

pub fn page_elems() int { return 256 }

pub fn paged_new() List<List<int>> {
    return List<List<int>>.new()
}

pub fn paged_len(p List<List<int>>) int {
    let pages = p.len()
    if (pages == 0) { return 0 }
    return (pages - 1) * 256 + p.get(pages - 1).len()
}

pub fn paged_get(p List<List<int>>, i int) int {
    return p.get(i / 256).get(i % 256)
}

pub fn paged_set(p List<List<int>>, i int, v int) int {
    let idx = i / 256
    let off = i % 256
    let last = p.len() - 1
    if (idx == last) {
        var fixed = p.remove(last)
        fixed.set(off, v)
        p.push(fixed.move)
        return 0
    }
    var fixed = p.remove(idx)
    fixed.set(off, v)
    p.insert(idx, fixed.move)
    return 0
}

pub fn paged_push(p List<List<int>>, v int) int {
    let pages = p.len()
    if (pages == 0) {
        var first = List<int>.new()
        first.push(v)
        p.push(first.move)
        return 0
    }
    var tail = p.remove(pages - 1)
    if (tail.len() == 256) {
        p.push(tail.move)
        var fresh = List<int>.new()
        fresh.push(v)
        p.push(fresh.move)
        return 0
    }
    tail.push(v)
    p.push(tail.move)
    return 0
}

pub fn paged_push2(p List<List<int>>, v0 int, v1 int) int {
    let pages = p.len()
    if (pages > 0) {
        var tail = p.remove(pages - 1)
        if (tail.len() <= 254) {
            tail.push(v0)
            tail.push(v1)
            p.push(tail.move)
            return 0
        }
        p.push(tail.move)
    }
    paged_push(p, v0)
    paged_push(p, v1)
    return 0
}

pub fn paged_push8(p List<List<int>>, v0 int, v1 int, v2 int, v3 int, v4 int, v5 int, v6 int, v7 int) int {
    let pages = p.len()
    if (pages > 0) {
        var tail = p.remove(pages - 1)
        if (tail.len() <= 248) {
            tail.push(v0)
            tail.push(v1)
            tail.push(v2)
            tail.push(v3)
            tail.push(v4)
            tail.push(v5)
            tail.push(v6)
            tail.push(v7)
            p.push(tail.move)
            return 0
        }
        p.push(tail.move)
    }
    paged_push2(p, v0, v1)
    paged_push2(p, v2, v3)
    paged_push2(p, v4, v5)
    paged_push2(p, v6, v7)
    return 0
}

pub fn paged_truncate(p List<List<int>>, new_len int) int {
    if (new_len <= 0) {
        for (p.len() > 0) {
            let _drop = p.remove(p.len() - 1)
        }
        return 0
    }
    let keep_pages = (new_len - 1) / 256 + 1
    let tail_len = new_len - (keep_pages - 1) * 256
    for (p.len() > keep_pages) {
        let _drop = p.remove(p.len() - 1)
    }
    if (p.len() == keep_pages) {
        var tail = p.remove(keep_pages - 1)
        for (tail.len() > tail_len) {
            let _d = tail.remove(tail.len() - 1)
        }
        p.push(tail.move)
    }
    return 0
}

pub fn paged_from_flat(src List<int>) List<List<int>> {
    var p = paged_new()
    var i = 0
    for (i < src.len()) {
        paged_push(p, src.get(i))
        i = i + 1
    }
    return p.move
}

pub fn rt_bit_lo(k int) int {
    if (k == 0) { return 1 }
    if (k == 1) { return 2 }
    if (k == 2) { return 4 }
    if (k == 3) { return 8 }
    if (k == 4) { return 16 }
    if (k == 5) { return 32 }
    if (k == 6) { return 64 }
    if (k == 7) { return 128 }
    if (k == 8) { return 256 }
    if (k == 9) { return 512 }
    if (k == 10) { return 1024 }
    if (k == 11) { return 2048 }
    if (k == 12) { return 4096 }
    if (k == 13) { return 8192 }
    if (k == 14) { return 16384 }
    return 32768
}

pub fn rt_bit(k int) int {
    if (k < 16) { return rt_bit_lo(k) }
    if (k == 16) { return 65536 }
    if (k == 17) { return 131072 }
    if (k == 18) { return 262144 }
    if (k == 19) { return 524288 }
    if (k == 20) { return 1048576 }
    if (k == 21) { return 2097152 }
    if (k == 22) { return 4194304 }
    if (k == 23) { return 8388608 }
    if (k == 24) { return 16777216 }
    if (k == 25) { return 33554432 }
    if (k == 26) { return 67108864 }
    if (k == 27) { return 134217728 }
    if (k == 28) { return 268435456 }
    return 536870912
}

pub fn rt_push_cp_utf8(out List<int>, cp int) int {
    if (cp < 128) {
        out.push(cp)
        return 1
    }
    if (cp < 2048) {
        out.push(192 + cp / 64)
        out.push(128 + cp % 64)
        return 2
    }
    if (cp < 65536) {
        out.push(224 + cp / 4096)
        out.push(128 + (cp / 64) % 64)
        out.push(128 + cp % 64)
        return 3
    }
    out.push(240 + cp / 262144)
    out.push(128 + (cp / 4096) % 64)
    out.push(128 + (cp / 64) % 64)
    out.push(128 + cp % 64)
    return 4
}

pub fn rt_push_cp_utf8_paged(out List<List<int>>, cp int) int {
    if (cp < 128) {
        paged_push(out, cp)
        return 1
    }
    if (cp < 2048) {
        paged_push2(out, 192 + cp / 64, 128 + cp % 64)
        return 2
    }
    if (cp < 65536) {
        paged_push2(out, 224 + cp / 4096, 128 + (cp / 64) % 64)
        paged_push(out, 128 + cp % 64)
        return 3
    }
    paged_push2(out, 240 + cp / 262144, 128 + (cp / 4096) % 64)
    paged_push2(out, 128 + (cp / 64) % 64, 128 + cp % 64)
    return 4
}

pub fn str_to_bytes(s str) List<int> {
    var out = List<int>.new()
    let n = s.len()
    var i = 0
    for (i < n) {
        let cp = s.char_at(i).to_codepoint()
        let _step = rt_push_cp_utf8(out, cp)
        i = i + 1
    }
    return out
}

pub fn rt_str_to_paged_bytes(s str) List<List<int>> {
    var out = paged_new()
    let n = s.len()
    var i = 0
    for (i < n) {
        let cp = s.char_at(i).to_codepoint()
        let _step = rt_push_cp_utf8_paged(out, cp)
        i = i + 1
    }
    return out
}

fn rt_digit(d int) Str {
    let tab = "0123456789"
    return tab.slice(d, d + 1).clone()
}

pub fn rt_int_to_str(v int) Str {
    if (v == 0) { return "0" }
    if (v < 0) {
        return "-" + rt_int_to_str(0 - v)
    }
    var digits = paged_new()
    var x = v
    for (x > 0) {
        paged_push(digits, x % 10)
        x = x / 10
    }
    var rows = List<Str>.new()
    var i = paged_len(digits) - 1
    for (i >= 0) {
        let d = paged_get(digits, i)
        rows.push(rt_digit(d))
        i = i - 1
    }
    return join_rows(rows, rows.len())
}

pub fn rt_parse_int(s str) int {
    let n = s.len()
    if (n == 0) { return -1 }
    var i = 0
    var neg = 0
    if (s.char_at(0).to_codepoint() == 45) {
        neg = 1
        i = 1
        if (n == 1) { return -1 }
    }
    var acc = 0
    for (i < n) {
        let cp = s.char_at(i).to_codepoint()
        if (cp < 48 || cp > 57) { return -1 }
        acc = acc * 10 + (cp - 48)
        i = i + 1
    }
    if (neg != 0) { return 0 - acc }
    return acc
}

pub fn rt_hex_val(c int) int {
    if (c >= 48 && c <= 57) { return c - 48 }
    if (c >= 97 && c <= 102) { return c - 87 }
    if (c >= 65 && c <= 70) { return c - 55 }
    return -1
}

pub fn rt_hex_to_bytes(s str) List<int> {
    var out = List<int>.new()
    let n = s.len()
    if (n % 2 != 0) { return out }
    var i = 0
    for (i < n) {
        let hi = rt_hex_val(s.char_at(i).to_codepoint())
        let lo = rt_hex_val(s.char_at(i + 1).to_codepoint())
        if (hi < 0 || lo < 0) { return List<int>.new() }
        out.push(hi * 16 + lo)
        i = i + 2
    }
    return out
}

pub fn join_rows(rows List<Str>, count int) Str {
    if (count == 0) { return "" }
    if (count == 1) { return rows.remove(rows.len() - 1) }
    let nright = count / 2
    let right = join_rows(rows, nright)
    let left = join_rows(rows, count - nright)
    return left + right
}

pub fn identifier(name str) bool {
    let n = name.len()
    if (n == 0) { return false }
    var i = 0
    for (i < n) {
        let c = name.char_at(i).to_codepoint()
        let alpha = (c >= 65 && c <= 90) || (c >= 97 && c <= 122) || c == 95
        if (!alpha && !(i > 0 && c >= 48 && c <= 57)) { return false }
        i = i + 1
    }
    return true
}

// CST flags & accessors (stride 8 node, stride 2 edge, stride 3 decl).
// Exact parity with `auto-lang/aac/syntax/syntax_cst.at` & `syntax_fstr.at`.
pub fn flag_missing() int { return 1 }
pub fn flag_error() int { return 2 }
pub fn flag_trivia() int { return 4 }
pub fn flag_generated() int { return 8 }
pub fn format_text_flag() int { return 16 }
pub fn node_stride() int { return 8 }

// Cross-page layout interoperability helpers (internal 256 vs host `aac/support/paged.at` 32768).
pub fn host_page_elems() int { return 32768 }

pub fn paged_check_layout(p List<List<int>>, expected_page int) int {
    if (expected_page <= 0 || expected_page > 65536) { return -1 }
    let pages = p.len()
    var i = 0
    for (i < pages) {
        let clen = p.get(i).len()
        if (i + 1 < pages) {
            if (clen != expected_page) { return -1 }
        } else {
            if (clen == 0 || clen > expected_page) { return -1 }
        }
        i = i + 1
    }
    return 0
}

pub fn paged_len_with(p List<List<int>>, page int) int {
    let pages = p.len()
    if (pages == 0) { return 0 }
    return (pages - 1) * page + p.get(pages - 1).len()
}

pub fn paged_get_with(p List<List<int>>, page int, i int) int {
    return p.get(i / page).get(i % page)
}

pub fn paged_push_with(p List<List<int>>, page int, v int) int {
    if (page <= 0 || page > 65536) { return -1 }
    let pages = p.len()
    var chk = 0
    for (chk < pages) {
        let clen = p.get(chk).len()
        if (clen > page) { return -1 }
        if (chk + 1 < pages && clen != page) { return -1 }
        chk = chk + 1
    }
    if (pages == 0) {
        var first = List<int>.new()
        first.push(v)
        p.push(first.move)
        return 0
    }
    var tail = p.remove(pages - 1)
    if (tail.len() == page) {
        p.push(tail.move)
        var fresh = List<int>.new()
        fresh.push(v)
        p.push(fresh.move)
        return 0
    }
    tail.push(v)
    p.push(tail.move)
    return 0
}

pub fn paged_from_host_checked(host List<List<int>>, out List<List<int>>) int {
    if (out.len() != 0 || paged_check_layout(host, 32768) != 0) { return -1 }
    let hpages = host.len()
    var total = 0
    var cur = List<int>.new()
    var p = 0
    for (p < hpages) {
        let clen = host.get(p).len()
        var j = 0
        for (j < clen) {
            cur.push(host.get(p).get(j))
            if (cur.len() == 256) {
                out.push(cur.move)
                cur = List<int>.new()
            }
            j = j + 1
        }
        total = total + clen
        p = p + 1
    }
    if (cur.len() > 0) {
        out.push(cur.move)
    }
    return total
}

pub fn paged_to_host_checked(internal List<List<int>>, out List<List<int>>) int {
    if (out.len() != 0 || paged_check_layout(internal, 256) != 0) { return -1 }
    let ipages = internal.len()
    var total = 0
    var cur = List<int>.new()
    var p = 0
    for (p < ipages) {
        let clen = internal.get(p).len()
        var j = 0
        for (j < clen) {
            cur.push(internal.get(p).get(j))
            if (cur.len() == 32768) {
                out.push(cur.move)
                cur = List<int>.new()
            }
            j = j + 1
        }
        total = total + clen
        p = p + 1
    }
    if (cur.len() > 0) {
        out.push(cur.move)
    }
    return total
}

// Streaming UTF-8 validator over a paged byte store (no flat copy; supports 512 KiB+).
pub fn paged_utf8_valid(bs List<List<int>>) bool {
    let n = paged_len(bs)
    var i = 0
    for (i < n) {
        let b0 = paged_get(bs, i)
        if (b0 < 0 || b0 > 255) { return false }
        if (b0 < 128) {
            i = i + 1
        } else {
            if (b0 < 194) { return false }
            var extra = 1
            var lowest = 128
            var highest = 191
            if (b0 < 224) {
                extra = 1
            } else if (b0 < 240) {
                extra = 2
                if (b0 == 224) { lowest = 160 }
                if (b0 == 237) { highest = 159 }
            } else {
                if (b0 > 244) { return false }
                extra = 3
                if (b0 == 240) { lowest = 144 }
                if (b0 == 244) { highest = 143 }
            }
            if (i + extra >= n) { return false }
            var k = 1
            for (k <= extra) {
                let bk = paged_get(bs, i + k)
                if (k == 1 && (bk < lowest || bk > highest)) { return false }
                if (k > 1 && (bk < 128 || bk > 191)) { return false }
                k = k + 1
            }
            i = i + extra + 1
        }
    }
    return true
}

pub fn nk(t List<List<int>>, n int) int { return paged_get(t, n * 8) }
pub fn nstart(t List<List<int>>, n int) int { return paged_get(t, n * 8 + 1) }
pub fn nlen(t List<List<int>>, n int) int { return paged_get(t, n * 8 + 2) }
pub fn nfc(t List<List<int>>, n int) int { return paged_get(t, n * 8 + 3) }
pub fn ncc(t List<List<int>>, n int) int { return paged_get(t, n * 8 + 4) }
pub fn nexpected(t List<List<int>>, n int) int { return paged_get(t, n * 8 + 5) }
pub fn nflags(t List<List<int>>, n int) int { return paged_get(t, n * 8 + 6) }
pub fn ndecl(t List<List<int>>, n int) int { return paged_get(t, n * 8 + 7) }
pub fn decl_origin(decls List<List<int>>, d int) int { return paged_get(decls, d * 3) }
pub fn decl_node(decls List<List<int>>, d int) int { return paged_get(decls, d * 3 + 1) }
pub fn decl_node_lo(decls List<List<int>>, d int) int { return paged_get(decls, d * 3 + 2) }

pub fn abs_range(t List<List<int>>, decls List<List<int>>, n int, out List<List<int>>) int {
    var base = 0
    let d = ndecl(t, n)
    if (d > 0) {
        base = decl_origin(decls, d - 1)
    }
    let s = base + nstart(t, n)
    paged_set(out, 0, s)
    paged_set(out, 1, s + nlen(t, n))
    return 0
}

pub fn has_error_nodes(t List<List<int>>, ef List<List<int>>, root int) bool {
    var stack = paged_new()
    paged_push(stack, root)
    var depth = 1
    for (depth > 0) {
        let cur = paged_get(stack, depth - 1)
        depth = depth - 1
        let fl = nflags(t, cur)
        if ((fl & (flag_error() | flag_missing())) != 0) {
            return true
        }
        var k = ncc(t, cur) - 1
        for (k >= 0) {
            let e = nfc(t, cur) + k
            let c = paged_get(ef, e * 2)
            if (depth == paged_len(stack)) {
                paged_push(stack, c)
            } else {
                paged_set(stack, depth, c)
            }
            depth = depth + 1
            k = k - 1
        }
    }
    return false
}

pub fn leaves_in_order(t List<List<int>>, ef List<List<int>>, decls List<List<int>>, root int, out List<List<int>>) int {
    var stack = paged_new()
    paged_push(stack, root)
    var depth = 1
    for (depth > 0) {
        let cur = paged_get(stack, depth - 1)
        depth = depth - 1
        if (ncc(t, cur) == 0) {
            var base = 0
            let d = ndecl(t, cur)
            if (d > 0) {
                base = decl_origin(decls, d - 1)
            }
            let s = base + nstart(t, cur)
            var is_err = 0
            if ((nflags(t, cur) & flag_error()) != 0) { is_err = 1 }
            paged_push2(out, s, s + nlen(t, cur))
            paged_push2(out, nk(t, cur), is_err)
        } else {
            var k = ncc(t, cur) - 1
            for (k >= 0) {
                let e = nfc(t, cur) + k
                let c = paged_get(ef, e * 2)
                if (depth == paged_len(stack)) {
                    paged_push(stack, c)
                } else {
                    paged_set(stack, depth, c)
                }
                depth = depth + 1
                k = k - 1
            }
        }
    }
    return 0
}

pub fn assert_lossless(t List<List<int>>, ef List<List<int>>, decls List<List<int>>, root int, total_len int) int {
    var lv = paged_new()
    leaves_in_order(t, ef, decls, root, lv)
    var expect = 0
    var i = 0
    let n = paged_len(lv) / 4
    for (i < n) {
        let s = paged_get(lv, i * 4)
        let e = paged_get(lv, i * 4 + 1)
        if (s < 0 || e < s || e > total_len) { return -1 }
        if (e > s) {
            if (s != expect) { return -1 }
            expect = e
        }
        i = i + 1
    }
    if (expect != total_len) { return -1 }
    return 0
}

pub fn cst_canonical(t List<List<int>>, ef List<List<int>>, decls List<List<int>>, root int) Str {
    var rows = List<Str>.new()
    var sn = paged_new()
    var sd = paged_new()
    paged_push(sn, root)
    paged_push(sd, 0)
    var depth = 1
    var visited = 0
    let limit = (paged_len(t) / 8) * 4 + 16
    var rng = paged_new()
    paged_push2(rng, 0, 0)
    for (depth > 0) {
        visited = visited + 1
        if (visited > limit) {
            return "CYCLE"
        }
        let node = paged_get(sn, depth - 1)
        let d = paged_get(sd, depth - 1)
        depth = depth - 1
        var line = List<Str>.new()
        var i = 0
        for (i < d) {
            line.push(" ")
            i = i + 1
        }
        line.push("n")
        line.push(rt_int_to_str(nk(t, node)))
        let fl = nflags(t, node)
        if ((fl & flag_missing()) != 0) { line.push("!") }
        if ((fl & flag_error()) != 0) { line.push("^") }
        if ((fl & flag_trivia()) != 0) { line.push("~") }
        if ((fl & flag_generated()) != 0) { line.push("+") }
        abs_range(t, decls, node, rng)
        line.push(":[")
        line.push(rt_int_to_str(paged_get(rng, 0)))
        line.push(",")
        line.push(rt_int_to_str(paged_get(rng, 1)))
        line.push(") exp=")
        line.push(rt_int_to_str(nexpected(t, node)))
        line.push(" f=[")
        let cc = ncc(t, node)
        let fc = nfc(t, node)
        var k = 0
        for (k < cc) {
            line.push(rt_int_to_str(paged_get(ef, (fc + k) * 2 + 1)))
            line.push(",")
            k = k + 1
        }
        line.push("]\n")
        rows.push(join_rows(line, line.len()))
        var c = cc - 1
        for (c >= 0) {
            let cn = paged_get(ef, (fc + c) * 2)
            if (depth == paged_len(sn)) {
                paged_push(sn, cn)
                paged_push(sd, d + 1)
            } else {
                paged_set(sn, depth, cn)
                paged_set(sd, depth, d + 1)
            }
            depth = depth + 1
            c = c - 1
        }
    }
    return join_rows(rows, rows.len())
}

// Low-level scanning primitives.
pub fn rt_hard_len(b List<List<int>>, limit int) int {
    let n = paged_len(b)
    if (limit >= 0 && limit < n) { return limit }
    return n
}

pub fn rt_byte_at(b List<List<int>>, limit int, at int) int {
    if (at < 0 || at >= rt_hard_len(b, limit)) { return -1 }
    return paged_get(b, at)
}

pub fn rt_ascii_lower(c int) int {
    if (c >= 65 && c <= 90) { return c + 32 }
    return c
}

pub fn rt_scan_string(b List<List<int>>, limit int, at int, quote int, escape bool) int {
    if (rt_byte_at(b, limit, at) != quote) { return -1 }
    let hard = rt_hard_len(b, limit)
    var i = at + 1
    var pending = 0
    for (i < hard) {
        let c = paged_get(b, i)
        if (pending != 0) {
            pending = 0
            i = i + 1
        } else {
            if (escape && c == 92) {
                pending = 1
                i = i + 1
            } else {
                if (c == quote) {
                    return (i + 1 - at) * 2
                }
                i = i + 1
            }
        }
    }
    return (hard - at) * 2 + 1
}

pub fn rt_count_newlines(b List<List<int>>, limit int, from int, end_pos int) int {
    var n = 0
    var i = from
    let hard = rt_hard_len(b, limit)
    var stop = end_pos
    if (stop > hard) { stop = hard }
    for (i < stop) {
        if (paged_get(b, i) == 10) { n = n + 1 }
        i = i + 1
    }
    return n
}

// LineIndex helpers (1-based line, UTF-8 byte col, UTF-16 unit col).
pub fn rt_line_index_build(bytes List<List<int>>, length int, index List<List<int>>) int {
    var at = 0
    for (at < length) {
        if (paged_get(bytes, at) == 10) {
            paged_push(index, at)
        }
        at = at + 1
    }
    return paged_len(index) + 1
}

fn rt_utf8_width(head int) int {
    if (head < 128) { return 1 }
    if (head < 224) { return 2 }
    if (head < 240) { return 3 }
    return 4
}

pub fn rt_position_at(bytes List<List<int>>, length int, index List<List<int>>, requested int, out List<List<int>>) int {
    var offset = requested
    if (offset < 0) { offset = 0 }
    if (offset > length) { offset = length }
    var lo = 0
    var hi = paged_len(index)
    for (lo < hi) {
        let mid = lo + (hi - lo) / 2
        if (paged_get(index, mid) < offset) { lo = mid + 1 } else { hi = mid }
    }
    var start = 0
    if (lo > 0) {
        start = paged_get(index, lo - 1) + 1
    }
    var units = 0
    var at = start
    for (at < offset) {
        let width = rt_utf8_width(paged_get(bytes, at))
        units = units + 1
        if (width == 4) { units = units + 1 }
        at = at + width
    }
    paged_push(out, lo + 1)
    paged_push(out, offset - start + 1)
    paged_push(out, units + 1)
    return 0
}

// ---------------------------------------------------------------------------
// Format-string normalization and raw-range capture (parity with
// `auto-lang/aac/syntax/syntax_fstr.at`). Currently grammar-independent: the
// dialect `mode` is supplied by the generated kinds module (`format_mode()`).
// ---------------------------------------------------------------------------

pub fn fstr_default() int { return 1 }
pub fn fstr_scheduler() int { return 2 }
pub fn fstr_aac() int { return 3 }
pub fn rt_fstr_format_resource() int { return 0 - 2147483646 }
pub fn rt_fstr_format_open_boundary() int { return 0 - 2147483647 }

fn rt_fstr_ident_start(c int) bool {
    return (c >= 65 && c <= 90) || (c >= 97 && c <= 122) || c == 95
}

fn rt_fstr_ident_continue(c int) bool {
    return rt_fstr_ident_start(c) || (c >= 48 && c <= 57)
}

fn rt_fstr_ident_end(src List<List<int>>, start int, limit int) int {
    var end = start
    for (end < limit && rt_fstr_ident_continue(paged_get(src, end))) {
        end = end + 1
    }
    return end
}

fn rt_fstr_plain_quote_end(src List<List<int>>, start int, limit int) int {
    let quote = paged_get(src, start)
    var at = start + 1
    for (at < limit) {
        let c = paged_get(src, at)
        at = at + 1
        if (c == quote) { return at }
        if (c == 92 && at < limit) { at = at + 1 }
    }
    return -1
}

fn rt_fstr_block_comment_end(src List<List<int>>, start int, limit int) int {
    var depth = 1
    var at = start + 2
    for (at + 1 < limit) {
        let c = paged_get(src, at)
        let next = paged_get(src, at + 1)
        if (c == 42 && next == 47) {
            depth = depth - 1
            if (depth == 0) { return at + 2 }
            at = at + 1
        }
        if (c == 47 && next == 42) {
            depth = depth + 1
            at = at + 1
        }
        at = at + 1
    }
    return -1
}

fn rt_fstr_ordinary_end(src List<List<int>>, at int, limit int) int {
    let c = paged_get(src, at)
    if (c == 34 || c == 39) { return rt_fstr_plain_quote_end(src, at, limit) }
    if (c == 47 && at + 1 < limit && paged_get(src, at + 1) == 47) {
        var end = at + 2
        for (end < limit && paged_get(src, end) != 10) { end = end + 1 }
        return end
    }
    if (c == 47 && at + 1 < limit && paged_get(src, at + 1) == 42) {
        return rt_fstr_block_comment_end(src, at, limit)
    }
    return at + 1
}

// Ordered interval rows [virtual_start, virtual_end, raw_start, raw_end].
fn rt_fstr_map_range(map List<List<int>>, vlo int, vhi int, rlo int, rhi int) int {
    paged_push(map, vlo)
    paged_push(map, vhi)
    paged_push(map, rlo)
    paged_push(map, rhi)
    return 0
}

fn rt_fstr_format_room(out List<List<int>>, map List<List<int>>, slots int, bytes int, entries int) bool {
    if (slots <= 0 || bytes < 0 || entries < 0) { return false }
    return bytes + entries <= slots - paged_len(out) - paged_len(map)
}

// Append bytes `src[lo..hi]` to paged `out` in whole 256-element chunk batches.
// Per-byte `paged_push` on a nested `List<List<int>>` charges the AV container
// cycle/size walk for every byte (quadratic on >64 KiB inputs); batching keeps
// one outer push per chunk so the 512 KiB budget is reachable on AV.
fn rt_paged_append_slice(out List<List<int>>, src List<List<int>>, lo int, hi int) int {
    var at = lo
    if (paged_len(out) % 256 != 0) {
        var tail = out.remove(out.len() - 1)
        for (at < hi && tail.len() < 256) {
            tail.push(paged_get(src, at))
            at = at + 1
        }
        out.push(tail.move)
    }
    for (at < hi) {
        var page = List<int>.new()
        var chunk = hi - at
        if (chunk > 256) { chunk = 256 }
        var k = 0
        for (k < chunk) {
            page.push(paged_get(src, at + k))
            k = k + 1
        }
        out.push(page.move)
        at = at + chunk
    }
    return 0
}

fn rt_fstr_copy_bytes(src List<List<int>>, lo int, hi int, out List<List<int>>, map List<List<int>>, slots int) bool {
    var vlo = 0
    var rlo = 0
    if (paged_len(map) > 0) {
        vlo = paged_get(map, paged_len(map) - 3)
        rlo = paged_get(map, paged_len(map) - 1)
    }
    let start = paged_len(out)
    var entries = 0
    if (start != vlo || lo != rlo) { entries = entries + 4 }
    if (hi > lo) { entries = entries + 4 }
    if (!rt_fstr_format_room(out, map, slots, hi - lo, entries)) { return false }
    if (start != vlo || lo != rlo) {
        rt_fstr_map_range(map, vlo, start, rlo, lo)
    }
    if (hi > lo) {
        rt_paged_append_slice(out, src, lo, hi)
    }
    if (hi > lo) {
        rt_fstr_map_range(map, start, paged_len(out), lo, hi)
    }
    return true
}

fn rt_fstr_push_call_open(out List<List<int>>) int {
    paged_push(out, 95)
    paged_push(out, 95)
    paged_push(out, 102)
    paged_push(out, 115)
    paged_push(out, 116)
    paged_push(out, 114)
    paged_push(out, 40)
    return 0
}

fn rt_fstr_separate_part(out List<List<int>>, map List<List<int>>, slots int, parts int) bool {
    if (parts > 0) {
        if (!rt_fstr_format_room(out, map, slots, 2, 0)) { return false }
        paged_push(out, 44)
        paged_push(out, 32)
    }
    return true
}

fn rt_fstr_brace_end(src List<List<int>>, at int, limit int, mode int) int {
    var i = at
    var depth = 1
    for (i < limit) {
        let c = paged_get(src, i)
        if (mode == fstr_aac() && (c == 34 || c == 39)) {
            var q = i + 1
            for (q < limit) {
                let qc = paged_get(src, q)
                if (qc == 92) { q = q + 2; continue }
                if (qc == c) { break }
                q = q + 1
            }
            if (q >= limit) { return 0 - limit - 1 }
            i = q + 1
            continue
        }
        if (c == 34) { return 0 - i - 1 }
        if (c == 123) { depth = depth + 1 }
        if (c == 125) {
            depth = depth - 1
            if (depth == 0) { return i }
        }
        i = i + 1
    }
    return 0 - limit - 1
}

fn rt_fstr_emit_text(src List<List<int>>, start int, end int, out List<List<int>>, map List<List<int>>, slots int, fragments List<List<int>>, capture bool) bool {
    var available = slots - paged_len(fragments)
    if (capture) { available = available - 4 }
    if (!rt_fstr_format_room(out, map, available, 1, 0)) { return false }
    let virtual_start = paged_len(out)
    paged_push(out, 34)
    var copy_from = start
    var at = start
    for (at + 1 < end) {
        if (paged_get(src, at) == 92) {
            if (paged_get(src, at + 1) == 36) {
                if (!rt_fstr_copy_bytes(src, copy_from, at, out, map, available) || !rt_fstr_format_room(out, map, available, 1, 0)) { return false }
                paged_push(out, 92)
                copy_from = at
            }
            at = at + 1
        }
        at = at + 1
    }
    if (!rt_fstr_copy_bytes(src, copy_from, end, out, map, available) || !rt_fstr_format_room(out, map, available, 1, 0)) { return false }
    paged_push(out, 34)
    if (capture) { rt_fstr_map_range(fragments, virtual_start, paged_len(out), start, end) }
    return true
}

fn rt_fstr_emit_format(src List<List<int>>, start int, limit int, mode int, out List<List<int>>, map List<List<int>>, slots int, fragments List<List<int>>, capture bool) int {
    if (!rt_fstr_format_room(out, map, slots - paged_len(fragments), 7, 0)) { return rt_fstr_format_resource() }
    rt_fstr_push_call_open(out)
    var text = start + 2
    var at = text
    var parts = 0
    for (at < limit) {
        let c = paged_get(src, at)
        if (c == 34) {
            if (text < at || parts == 0) {
                if (!rt_fstr_separate_part(out, map, slots - paged_len(fragments), parts) || !rt_fstr_emit_text(src, text, at, out, map, slots, fragments, capture)) { return rt_fstr_format_resource() }
            }
            if (!rt_fstr_format_room(out, map, slots - paged_len(fragments), 1, 0)) { return rt_fstr_format_resource() }
            paged_push(out, 41)
            return at + 1
        }
        if (c == 92) {
            at = at + 2
        } else {
            var expr = -1
            var end = -1
            var after = -1
            if (at + 1 < limit) {
                let next = paged_get(src, at + 1)
                if (c == 36 && rt_fstr_ident_start(next)) {
                    expr = at + 1
                    end = rt_fstr_ident_end(src, expr, limit)
                    if (mode == fstr_aac()) {
                        for (end + 1 < limit && paged_get(src, end) == 46 && rt_fstr_ident_start(paged_get(src, end + 1))) {
                            end = rt_fstr_ident_end(src, end + 1, limit)
                        }
                    }
                    after = end
                }
                if (c == 36 && next == 123) {
                    expr = at + 2
                    end = rt_fstr_brace_end(src, expr, limit, mode)
                    if (end < 0) { return end }
                    after = end + 1
                }
                if (mode == fstr_scheduler() && c == 123 && rt_fstr_ident_start(next)) {
                    let stop = rt_fstr_ident_end(src, at + 1, limit)
                    if (stop < limit && paged_get(src, stop) == 125) {
                        expr = at + 1
                        end = stop
                        after = stop + 1
                    }
                }
            }
            if (expr >= 0) {
                if (text < at) {
                    if (!rt_fstr_separate_part(out, map, slots - paged_len(fragments), parts) || !rt_fstr_emit_text(src, text, at, out, map, slots, fragments, capture)) { return rt_fstr_format_resource() }
                    parts = parts + 1
                }
                let available = slots - paged_len(fragments)
                if (!rt_fstr_separate_part(out, map, available, parts) || !rt_fstr_copy_bytes(src, expr, end, out, map, available)) { return rt_fstr_format_resource() }
                parts = parts + 1
                text = after
                at = after
            } else {
                if (c == 36 && text < at) {
                    if (!rt_fstr_separate_part(out, map, slots - paged_len(fragments), parts) || !rt_fstr_emit_text(src, text, at, out, map, slots, fragments, capture)) { return rt_fstr_format_resource() }
                    parts = parts + 1
                    text = at
                }
                at = at + 1
            }
        }
    }
    return 0 - limit - 1
}

fn rt_fstr_normalize_window(src List<List<int>>, limit int, mode int, work int, must_close bool, out List<List<int>>, map List<List<int>>, marks List<List<int>>, fragments List<List<int>>, capture bool) int {
    if (mode == 0) { return 0 }
    var copy_from = 0
    var at = 0
    for (at < limit) {
        let c = paged_get(src, at)
        if (c == 102 && at + 1 < limit && paged_get(src, at + 1) == 34 && (at == 0 || !rt_fstr_ident_continue(paged_get(src, at - 1)))) {
            let slots = work / 4 - paged_len(marks) - 4
            if (slots <= 0 || !rt_fstr_copy_bytes(src, copy_from, at, out, map, slots - paged_len(fragments))) { return rt_fstr_format_resource() }
            let virtual_start = paged_len(out)
            let end = rt_fstr_emit_format(src, at, limit, mode, out, map, slots, fragments, capture)
            if (end < 0) { return end }
            rt_fstr_map_range(marks, virtual_start, paged_len(out), at, end)
            copy_from = end
            at = end
        } else {
            at = rt_fstr_ordinary_end(src, at, limit)
            if (at < 0) {
                if (must_close) { return rt_fstr_format_open_boundary() }
                at = limit
            }
        }
    }
    if (paged_len(marks) == 0) { return 0 }
    if (!rt_fstr_copy_bytes(src, copy_from, limit, out, map, work / 4 - paged_len(marks) - paged_len(fragments))) { return rt_fstr_format_resource() }
    return 1
}

pub fn rt_fstr_normalize_formats(src List<List<int>>, limit int, mode int, work int, out List<List<int>>, map List<List<int>>, marks List<List<int>>) int {
    return rt_fstr_normalize_window(src, limit, mode, work, false, out, map, marks, paged_new(), false)
}

pub fn rt_fstr_normalize_semantic_formats(src List<List<int>>, limit int, mode int, work int, out List<List<int>>, map List<List<int>>, marks List<List<int>>, fragments List<List<int>>) int {
    return rt_fstr_normalize_window(src, limit, mode, work, false, out, map, marks, fragments, true)
}

pub fn rt_fstr_raw_offset(map List<List<int>>, offset int) int {
    var lo = 0
    var hi = paged_len(map) / 4 - 1
    for (lo < hi) {
        let mid = lo + (hi - lo) / 2
        if (paged_get(map, mid * 4 + 1) < offset) { lo = mid + 1 } else { hi = mid }
    }
    let row = lo * 4
    let ve = paged_get(map, row + 1)
    let rs = paged_get(map, row + 2)
    let re = paged_get(map, row + 3)
    if (offset >= ve) { return re }
    let vs = paged_get(map, row)
    if (ve - vs == re - rs) { return rs + offset - vs }
    return rs
}

fn rt_fstr_range_at(marks List<List<int>>, start int) int {
    var lo = 0
    let count = paged_len(marks) / 4
    var hi = count
    for (lo < hi) {
        let mid = lo + (hi - lo) / 2
        if (paged_get(marks, mid * 4) < start) { lo = mid + 1 } else { hi = mid }
    }
    if (lo < count && paged_get(marks, lo * 4) == start) { return lo * 4 }
    return -1
}

pub fn rt_fstr_remap_format_nodes(map List<List<int>>, marks List<List<int>>, nodes List<List<int>>, edges List<List<int>>, decls List<List<int>>, diags List<List<int>>, fragments List<List<int>>, captures List<List<int>>, root int) int {
    let total = paged_len(nodes) / 8
    // Only nodes reachable from `root` belong to the live tree; the generated
    // parser's arena also retains nodes left behind by failed alternatives.
    var live = paged_new()
    var li = 0
    for (li < total) {
        paged_push(live, 0)
        li = li + 1
    }
    var stack = paged_new()
    if (root >= 0 && root < total) { paged_push(stack, root) }
    for (paged_len(stack) > 0) {
        let cur = paged_get(stack, paged_len(stack) - 1)
        paged_truncate(stack, paged_len(stack) - 1)
        if (paged_get(live, cur) == 0) {
            paged_set(live, cur, 1)
            let fc = paged_get(nodes, cur * 8 + 3)
            let cc = paged_get(nodes, cur * 8 + 4)
            var k = 0
            for (k < cc) {
                let child = paged_get(edges, (fc + k) * 2)
                if (child >= 0 && child < total && paged_get(live, child) == 0) { paged_push(stack, child) }
                k = k + 1
            }
        }
    }
    var n = 0
    for (n < total) {
        if (paged_get(live, n) == 1) {
            let at = n * 8
            let ordinal = paged_get(nodes, at + 7)
            var base = 0
            if (ordinal > 0) { base = decl_origin(decls, ordinal - 1) }
            let start = base + paged_get(nodes, at + 1)
            let end = start + paged_get(nodes, at + 2)
            let raw_start = rt_fstr_raw_offset(map, start)
            let raw_end = rt_fstr_raw_offset(map, end)
            paged_set(nodes, at + 1, raw_start - rt_fstr_raw_offset(map, base))
            paged_set(nodes, at + 2, raw_end - raw_start)
            if (paged_get(nodes, at + 4) == 0) {
                if (end - start == 6 && rt_fstr_range_at(marks, start) >= 0) {
                    paged_set(nodes, at + 6, paged_get(nodes, at + 6) | flag_generated())
                }
                if (paged_len(fragments) > 0) {
                    let fragment = rt_fstr_range_at(fragments, start)
                    if (fragment >= 0 && paged_get(fragments, fragment + 1) == end) {
                        paged_push(captures, at)
                        paged_push(captures, paged_get(fragments, fragment + 2))
                        paged_push(captures, paged_get(fragments, fragment + 3))
                    }
                }
            }
        }
        n = n + 1
    }
    var at = 0
    for (at < paged_len(decls)) {
        paged_set(decls, at, rt_fstr_raw_offset(map, paged_get(decls, at)))
        at = at + 3
    }
    at = 0
    for (at < paged_len(diags)) {
        paged_set(diags, at + 1, rt_fstr_raw_offset(map, paged_get(diags, at + 1)))
        paged_set(diags, at + 2, rt_fstr_raw_offset(map, paged_get(diags, at + 2)))
        at = at + 4
    }
    return 0
}

// Fail-closed APG1/APG2 container header check hook for dynamic dialect plugins.
// Returns: 1 or 2 on valid header, -1 truncated, -2 bad magic, -3 bad version, -4 bad flags.
pub fn rt_validate_apg_header(bytes List<int>) int {
    let n = bytes.len()
    if (n < 40) { return -1 }
    if (bytes.get(0) != 65 || bytes.get(1) != 80 || bytes.get(2) != 71 || bytes.get(3) != 49) {
        return -2
    }
    let ver = bytes.get(4) + bytes.get(5) * 256
    if (ver != 1 && ver != 2) { return -3 }
    let flags = bytes.get(6) + bytes.get(7) * 256
    var allowed = 15
    if (ver == 2) { allowed = 31 }
    if ((flags & (0 - allowed - 1)) != 0) { return -4 }
    return ver
}
"#,
    );
    out
}

// ============================================================================
// Module 2: aace_gen_kinds.at (AOT constants + binary-split lookups)
// ============================================================================

fn emit_kinds_module(
    program: &GrammarProgram,
    resolved_domain: &ResolvedDomainMap,
    meta: &MetaHeader<'_>,
) -> String {
    let mut out = String::with_capacity(16_000);
    write_banner(&mut out, AACE_FILE_KINDS, meta);
    out.push_str("use app.aace_frontend_rt.rt_bit\n\n");

    let _ = writeln!(out, "pub fn token_kind_base() int {{ return {TOKEN_KIND_BASE} }}");
    let _ = writeln!(out, "pub fn rule_kind_base() int {{ return {RULE_KIND_BASE} }}");
    let _ = writeln!(out, "pub fn kind_error() int {{ return -1 }}");
    let _ = writeln!(out, "pub fn kind_missing() int {{ return -2 }}");
    let _ = writeln!(out, "pub fn kind_call() int {{ return -3 }}");
    let _ = writeln!(out, "pub fn kind_postfix() int {{ return -4 }}");
    let _ = writeln!(out, "pub fn no_field() int {{ return -1 }}");
    let _ = writeln!(out, "pub fn token_kind(t int) int {{ return {TOKEN_KIND_BASE} + t }}");
    let _ = writeln!(out, "pub fn rule_kind(r int) int {{ return {RULE_KIND_BASE} + r }}");
    let _ = writeln!(out, "pub fn n_tokens() int {{ return {} }}", program.tokens.len());
    let _ = writeln!(out, "pub fn n_rules() int {{ return {} }}", program.rules.len());
    let _ = writeln!(out, "pub fn n_fields() int {{ return {} }}", program.field_names.len());
    let _ = writeln!(out, "pub fn n_pratt() int {{ return {} }}", program.pratt.len());
    let _ = writeln!(out, "pub fn n_scan() int {{ return {} }}", program.scanner.rules.len());
    let _ = writeln!(out, "pub fn n_ctx() int {{ return {} }}", program.ctx_names.len());
    let _ = writeln!(out, "pub fn start_rule() int {{ return {} }}", program.start);
    let _ = writeln!(out, "pub fn grammar_name() Str {{ return {} }}", auto_str(&program.name));
    let _ = writeln!(out, "pub fn grammar_codec_version() int {{ return {} }}", meta.codec_version);
    let _ = writeln!(
        out,
        "pub fn format_mode() int {{ return {} }}",
        aace_profile_format_mode(program)
    );
    let _ = writeln!(
        out,
        "pub fn newline_significant() bool {{ return {} }}",
        program.newline.significant
    );
    let _ = writeln!(
        out,
        "pub fn has_indent() bool {{ return {} }}",
        program.indent.is_some()
    );
    let _ = writeln!(out, "pub fn overlay_count() int {{ return {} }}", meta.overlays.len());
    out.push('\n');

    // Named constants for tokens, rules, fields.
    // Pre-seed with all fixed/dispatcher names emitted in this module to avoid collisions
    // (e.g., field `"name"` would otherwise collide with `pub fn field_name(id int) Str`).
    let mut used: BTreeSet<String> = [
        "token_kind_base",
        "rule_kind_base",
        "kind_error",
        "kind_missing",
        "kind_call",
        "kind_postfix",
        "no_field",
        "token_kind",
        "rule_kind",
        "n_tokens",
        "n_rules",
        "n_fields",
        "n_pratt",
        "n_scan",
        "n_ctx",
        "start_rule",
        "grammar_name",
        "grammar_codec_version",
        "format_mode",
        "newline_significant",
        "has_indent",
        "overlay_count",
        "token_name",
        "token_name_len",
        "token_name_is",
        "find_token_kind",
        "rule_name",
        "rule_name_len",
        "rule_name_is",
        "find_rule_kind",
        "rule_expect",
        "rule_has_expect",
        "rule_is_recover",
        "rule_is_reuse",
        "is_domain_rule",
        "field_name",
        "field_name_len",
        "field_name_is",
        "find_field_id",
        "ctx_spelling",
        "ctx_role",
        "ctx_token",
        "ctx_is_domain",
        "ast_kind_name",
        "ast_kind_name_len",
        "ast_kind_is",
        "find_ast_kind",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    for (i, t) in program.tokens.iter().enumerate() {
        let cname = make_auto_fn_ident("tok_", &t.name, i as u32, &mut used);
        let kname = make_auto_fn_ident("kind_tok_", &t.name, i as u32, &mut used);
        let _ = writeln!(out, "pub fn {cname}() int {{ return {i} }}");
        let _ = writeln!(
            out,
            "pub fn {kname}() int {{ return {} }}",
            TOKEN_KIND_BASE + i as u32
        );
    }
    for (i, r) in program.rules.iter().enumerate() {
        let cname = make_auto_fn_ident("rule_", &r.name, i as u32, &mut used);
        let kname = make_auto_fn_ident("kind_rule_", &r.name, i as u32, &mut used);
        let _ = writeln!(out, "pub fn {cname}() int {{ return {i} }}");
        let _ = writeln!(
            out,
            "pub fn {kname}() int {{ return {} }}",
            RULE_KIND_BASE + i as u32
        );
    }
    for (i, f) in program.field_names.iter().enumerate() {
        let fname = make_auto_fn_ident("field_", f, i as u32, &mut used);
        let _ = writeln!(out, "pub fn {fname}() int {{ return {i} }}");
    }
    out.push('\n');

    // Token name / len / lookup tables.
    let tok_names: Vec<String> = program.tokens.iter().map(|t| t.name.clone()).collect();
    let tok_lens: Vec<i64> = tok_names.iter().map(|s| s.len() as i64).collect();
    let tok_entries: Vec<(String, i64)> = tok_names
        .iter()
        .enumerate()
        .map(|(i, s)| (s.clone(), (TOKEN_KIND_BASE + i as u32) as i64))
        .collect();
    emit_bin_str_table(&mut out, "token_name", &tok_names, "");
    emit_bin_int_table(&mut out, "token_name_len", &tok_lens, 0);
    out.push_str("pub fn token_name_is(id int, expected str) bool { return token_name(id) == expected }\n");
    emit_bin_name_to_id(&mut out, "find_token_kind", &tok_entries, -99);
    out.push('\n');

    // Rule name / len / expect / recover / reuse / domain tables.
    let rule_names: Vec<String> = program.rules.iter().map(|r| r.name.clone()).collect();
    let rule_lens: Vec<i64> = rule_names.iter().map(|s| s.len() as i64).collect();
    let rule_entries: Vec<(String, i64)> = rule_names
        .iter()
        .enumerate()
        .map(|(i, s)| (s.clone(), (RULE_KIND_BASE + i as u32) as i64))
        .collect();
    let rule_expects: Vec<String> = (0..program.rules.len())
        .map(|i| program.rule_expect(i as u32).unwrap_or("").to_string())
        .collect();
    let has_expect_ids: Vec<usize> = (0..program.rules.len())
        .filter(|&i| program.rule_expect(i as u32).is_some())
        .collect();
    let recover_ids: Vec<usize> = program
        .rules
        .iter()
        .enumerate()
        .filter(|(_, r)| r.recover)
        .map(|(i, _)| i)
        .collect();
    let reuse_ids: Vec<usize> = program
        .rules
        .iter()
        .enumerate()
        .filter(|(_, r)| r.reuse)
        .map(|(i, _)| i)
        .collect();
    let domain_ids: Vec<usize> = resolved_domain.rule_roles.iter().map(|&(rid, _)| rid).collect();
    let domain_role_pairs: Vec<(usize, i64)> = resolved_domain
        .rule_roles
        .iter()
        .map(|&(rid, role_id)| (rid, role_id as i64))
        .collect();
    emit_bin_str_table(&mut out, "rule_name", &rule_names, "");
    emit_bin_int_table(&mut out, "rule_name_len", &rule_lens, 0);
    out.push_str("pub fn rule_name_is(id int, expected str) bool { return rule_name(id) == expected }\n");
    emit_bin_name_to_id(&mut out, "find_rule_kind", &rule_entries, -99);
    emit_bin_str_table(&mut out, "rule_expect", &rule_expects, "");
    emit_bin_bool_set(&mut out, "rule_has_expect", &has_expect_ids);
    emit_bin_bool_set(&mut out, "rule_is_recover", &recover_ids);
    emit_bin_bool_set(&mut out, "rule_is_reuse", &reuse_ids);
    emit_bin_bool_set(&mut out, "is_domain_rule", &domain_ids);
    let _ = writeln!(
        out,
        "pub fn n_domain_roles() int {{ return {} }}",
        resolved_domain.role_names.len()
    );
    let _ = writeln!(
        out,
        "pub fn domain_map_hash() Str {{ return {} }}",
        auto_str(&resolved_domain.digest)
    );
    emit_bin_str_table(&mut out, "domain_role_name", &resolved_domain.role_names, "");
    emit_bin_sparse_int_table(&mut out, "domain_role_id", &domain_role_pairs, -1, true);
    out.push_str(
        "pub fn domain_role_of_rule(rule_id int) Str { let rid = domain_role_id(rule_id); if (rid < 0) { return \"\" }; return domain_role_name(rid) }\n",
    );
    out.push('\n');

    // Field name / len / lookup tables.
    let field_names = program.field_names.clone();
    let field_lens: Vec<i64> = field_names.iter().map(|s| s.len() as i64).collect();
    let field_entries: Vec<(String, i64)> = field_names
        .iter()
        .enumerate()
        .map(|(i, s)| (s.clone(), i as i64))
        .collect();
    emit_bin_str_table(&mut out, "field_name", &field_names, "");
    emit_bin_int_table(&mut out, "field_name_len", &field_lens, 0);
    out.push_str("pub fn field_name_is(id int, expected str) bool { return field_name(id) == expected }\n");
    emit_bin_name_to_id(&mut out, "find_field_id", &field_entries, -1);
    out.push('\n');

    // Ctx names (spelling, role, token).
    let ctx_spellings: Vec<String> = program.ctx_names.iter().map(|c| c.spelling.clone()).collect();
    let ctx_roles: Vec<String> = program.ctx_names.iter().map(|c| c.role.clone()).collect();
    let ctx_tokens: Vec<i64> = program.ctx_names.iter().map(|c| c.token as i64).collect();
    let ctx_domain_ids: Vec<usize> = program
        .ctx_names
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.role.is_empty())
        .map(|(i, _)| i)
        .collect();
    emit_bin_str_table(&mut out, "ctx_spelling", &ctx_spellings, "");
    emit_bin_str_table(&mut out, "ctx_role", &ctx_roles, "");
    emit_bin_int_table(&mut out, "ctx_token", &ctx_tokens, -1);
    emit_bin_bool_set(&mut out, "ctx_is_domain", &ctx_domain_ids);
    out.push('\n');

    // Unified AST kind helpers.
    out.push_str(
        r#"pub fn ast_kind_name(k int) Str {
    if (k >= 2097152) { return rule_name(k - 2097152) }
    if (k >= 1048576) { return token_name(k - 1048576) }
    if (k == -1) { return "error" }
    if (k == -2) { return "missing" }
    if (k == -3) { return "call" }
    if (k == -4) { return "postfix" }
    return "unknown"
}

pub fn ast_kind_name_len(k int) int {
    if (k >= 2097152) { return rule_name_len(k - 2097152) }
    if (k >= 1048576) { return token_name_len(k - 1048576) }
    if (k == -1) { return 5 }
    if (k == -3) { return 4 }
    return 7
}

pub fn ast_kind_is(k int, expected str) bool {
    if (k >= 2097152) { return rule_name_is(k - 2097152, expected) }
    if (k >= 1048576) { return token_name_is(k - 1048576, expected) }
    if (k == -1) { return expected == "error" }
    if (k == -2) { return expected == "missing" }
    if (k == -3) { return expected == "call" }
    if (k == -4) { return expected == "postfix" }
    return expected == "unknown"
}

pub fn find_ast_kind(expected str) int {
    let rk = find_rule_kind(expected)
    if (rk >= 0) { return rk }
    let tk = find_token_kind(expected)
    if (tk >= 0) { return tk }
    if (expected == "error") { return -1 }
    if (expected == "missing") { return -2 }
    if (expected == "call") { return -3 }
    if (expected == "postfix") { return -4 }
    if (expected == "unknown") { return -5 }
    return -99
}
"#,
    );
    out
}

// ============================================================================
// Module 3: aace_gen_lexer.at (AOT pre-bucketed Scanner v3 + indent stack)
// ============================================================================

fn charset_to_5x30(cs: &CharSet) -> [i64; 5] {
    let mut words = [0i64; 5];
    for c in 0..128u8 {
        if cs.contains(c) {
            let w = (c as usize) / 30;
            let b = (c as usize) % 30;
            words[w] |= 1i64 << b;
        }
    }
    words
}

fn matcher_lit_len(m: &Matcher) -> usize {
    match m {
        Matcher::Literal(s)
        | Matcher::LiteralIgnoreCase(s)
        | Matcher::LineComment(s)
        | Matcher::LineText { start: s, .. } => s.len(),
        Matcher::BlockComment { start, .. } | Matcher::DelimitedString { start, .. } => {
            start.len()
        }
        _ => 0,
    }
}

fn is_prefix_matcher(m: &Matcher) -> bool {
    matches!(
        m,
        Matcher::Literal(_)
            | Matcher::LiteralIgnoreCase(_)
            | Matcher::LineComment(_)
            | Matcher::LineText { .. }
            | Matcher::BlockComment { .. }
            | Matcher::DelimitedString { .. }
    )
}

fn emit_lexer_module(program: &GrammarProgram, meta: &MetaHeader<'_>) -> String {
    let mut out = String::with_capacity(24_000);
    write_banner(&mut out, AACE_FILE_LEXER, meta);
    out.push_str(
        "use app.aace_frontend_rt.paged_new\n\
         use app.aace_frontend_rt.paged_len\n\
         use app.aace_frontend_rt.paged_get\n\
         use app.aace_frontend_rt.paged_set\n\
         use app.aace_frontend_rt.paged_push\n\
         use app.aace_frontend_rt.paged_push2\n\
         use app.aace_frontend_rt.paged_truncate\n\
         use app.aace_frontend_rt.rt_bit\n\
         use app.aace_frontend_rt.rt_hard_len\n\
         use app.aace_frontend_rt.rt_byte_at\n\
         use app.aace_frontend_rt.rt_ascii_lower\n\
         use app.aace_frontend_rt.rt_scan_string\n\
         use app.aace_frontend_rt.rt_count_newlines\n\
         use app.aace_gen_kinds.n_tokens\n\
         use app.aace_gen_kinds.n_scan\n\n",
    );

    // Precompute pool bytes, charset 5x30 words, scan rule rows (stride 10), sorted CSR buckets.
    let mut pool: Vec<i64> = Vec::new();
    let mut pool_intern: BTreeMap<Vec<u8>, (usize, usize)> = BTreeMap::new();
    let mut intern_bytes = |bytes: &[u8]| -> (i64, i64) {
        if let Some(&(off, len)) = pool_intern.get(bytes) {
            return (off as i64, len as i64);
        }
        let off = pool.len();
        for &b in bytes {
            pool.push(b as i64);
        }
        pool_intern.insert(bytes.to_vec(), (off, bytes.len()));
        (off as i64, bytes.len() as i64)
    };

    let mut cstab: Vec<i64> = Vec::new();
    let mut cs_intern: BTreeMap<[i64; 5], usize> = BTreeMap::new();
    let mut intern_cs = |cs: &CharSet| -> i64 {
        let words = charset_to_5x30(cs);
        if let Some(&idx) = cs_intern.get(&words) {
            return idx as i64;
        }
        let idx = cstab.len();
        cstab.extend_from_slice(&words);
        cs_intern.insert(words, idx);
        idx as i64
    };

    // Scan rule layout (stride 10):
    // [0]=mtag [1]=a [2]=b [3]=c [4]=d [5]=e [6]=mode [7]=token [8]=trivia [9]=next_mode
    let mut scan_rows: Vec<i64> = Vec::with_capacity(program.scanner.rules.len() * 10);
    let mut trivia_tokens = vec![0i64; program.tokens.len()];
    let mut has_range_token = false;
    let mut buckets: Vec<Vec<usize>> = (0..256).map(|_| Vec::new()).collect();

    for (ri, r) in program.scanner.rules.iter().enumerate() {
        let (mtag, a, b, c, d, e) = match &r.matcher {
            Matcher::Literal(s) => {
                if s == ".." {
                    has_range_token = true;
                }
                if let Some(&b0) = s.as_bytes().first() {
                    buckets[b0 as usize].push(ri);
                }
                let (off, len) = intern_bytes(s.as_bytes());
                (0, off, len, 0, 0, 0)
            }
            Matcher::Charset {
                first,
                cont,
                min_len,
            } => {
                for ch in 0..128u8 {
                    if first.contains(ch) {
                        buckets[ch as usize].push(ri);
                    }
                }
                let fidx = intern_cs(first);
                let cidx = intern_cs(cont);
                (
                    1,
                    fidx,
                    if first.non_ascii { 1 } else { 0 },
                    *min_len as i64,
                    cidx,
                    if cont.non_ascii { 1 } else { 0 },
                )
            }
            Matcher::LineComment(s) => {
                if let Some(&b0) = s.as_bytes().first() {
                    buckets[b0 as usize].push(ri);
                }
                let (off, len) = intern_bytes(s.as_bytes());
                (2, off, len, 0, 0, 0)
            }
            Matcher::BlockComment { start, end, nested } => {
                if let Some(&b0) = start.as_bytes().first() {
                    buckets[b0 as usize].push(ri);
                }
                let (soff, slen) = intern_bytes(start.as_bytes());
                let (eoff, elen) = intern_bytes(end.as_bytes());
                (3, soff, slen, eoff, elen, if *nested { 1 } else { 0 })
            }
            Matcher::StringLit { quote, escape } => {
                buckets[*quote as usize].push(ri);
                (4, *quote as i64, if *escape { 1 } else { 0 }, 0, 0, 0)
            }
            Matcher::LineText { start, close } => {
                if let Some(&b0) = start.as_bytes().first() {
                    buckets[b0 as usize].push(ri);
                }
                let (off, len) = intern_bytes(start.as_bytes());
                (5, off, len, *close as i64, 0, 0)
            }
            Matcher::LiteralIgnoreCase(s) => {
                if let Some(&b0) = s.as_bytes().first() {
                    let lo = b0.to_ascii_lowercase() as usize;
                    let hi = b0.to_ascii_uppercase() as usize;
                    buckets[lo].push(ri);
                    if hi != lo {
                        buckets[hi].push(ri);
                    }
                }
                let (off, len) = intern_bytes(s.as_bytes());
                (6, off, len, 0, 0, 0)
            }
            Matcher::DelimitedString { start, end, escape } => {
                if let Some(&b0) = start.as_bytes().first() {
                    buckets[b0 as usize].push(ri);
                }
                let (soff, slen) = intern_bytes(start.as_bytes());
                let (eoff, elen) = intern_bytes(end.as_bytes());
                (7, soff, slen, eoff, elen, if *escape { 1 } else { 0 })
            }
        };
        if r.trivia {
            trivia_tokens[r.token as usize] = 2;
        }
        scan_rows.extend_from_slice(&[
            mtag,
            a,
            b,
            c,
            d,
            e,
            r.mode as i64,
            r.token as i64,
            if r.trivia { 1 } else { 0 },
            r.next_mode as i64,
        ]);
    }

    // Sort buckets identically to CompiledScanner::compile:
    // literal length DESC, declaration order ASC.
    for bucket in &mut buckets {
        bucket.sort_by(|&a, &b| {
            let la = matcher_lit_len(&program.scanner.rules[a].matcher);
            let lb = matcher_lit_len(&program.scanner.rules[b].matcher);
            lb.cmp(&la).then_with(|| a.cmp(&b))
        });
    }

    // CSR layout: [257 offsets][rule_ids]
    let mut csr: Vec<i64> = Vec::with_capacity(257 + buckets.iter().map(Vec::len).sum::<usize>());
    let mut acc = 257i64;
    for b in &buckets {
        csr.push(acc);
        acc += b.len() as i64;
    }
    csr.push(acc);
    for b in &buckets {
        for &ri in b {
            csr.push(ri as i64);
        }
    }

    // Contextual line_text collision pairs: [raw_ri, literal_token]
    let mut lt_collisions: Vec<i64> = Vec::new();
    let mut lt_contextual_ids: Vec<usize> = Vec::new();
    for (raw_ri, raw_r) in program.scanner.rules.iter().enumerate() {
        if let Matcher::LineText { start, .. } = &raw_r.matcher {
            let mut has_coll = false;
            for lit_r in &program.scanner.rules {
                if let Matcher::Literal(ls) = &lit_r.matcher {
                    if lit_r.mode == raw_r.mode && ls == start {
                        lt_collisions.push(raw_ri as i64);
                        lt_collisions.push(lit_r.token as i64);
                        has_coll = true;
                    }
                }
            }
            if has_coll {
                lt_contextual_ids.push(raw_ri);
            }
        }
    }
    let has_lt_alt = !lt_collisions.is_empty();
    let _ = is_prefix_matcher;

    let trivia_ids: Vec<usize> = trivia_tokens
        .iter()
        .enumerate()
        .filter(|(_, &v)| v != 0)
        .map(|(i, _)| i)
        .collect();

    // Pure AOT binary-split lexer tables (zero runtime List allocation / deep_size fuel).
    let n_rules_lex = program.scanner.rules.len();
    let mut meta_tab: Vec<i64> = Vec::with_capacity(n_rules_lex);
    let mut rule_a_tab: Vec<(usize, i64)> = Vec::new();
    let mut rule_b_tab: Vec<(usize, i64)> = Vec::new();
    let mut rule_c_tab: Vec<(usize, i64)> = Vec::new();
    let mut rule_d_tab: Vec<(usize, i64)> = Vec::new();
    let mut rule_e_tab: Vec<(usize, i64)> = Vec::new();
    for ri in 0..n_rules_lex {
        let base = ri * 10;
        let mtag = scan_rows[base];
        let a = scan_rows[base + 1];
        let bv = scan_rows[base + 2];
        let c = scan_rows[base + 3];
        let d = scan_rows[base + 4];
        let e = scan_rows[base + 5];
        let mode = scan_rows[base + 6];
        let token = scan_rows[base + 7];
        let trivia = scan_rows[base + 8];
        let next_mode = scan_rows[base + 9];
        assert!(
            (0..8).contains(&mtag)
                && (0..2).contains(&trivia)
                && (0..64).contains(&mode)
                && (0..64).contains(&next_mode)
                && (0..8192).contains(&token),
            "lex_rule_meta overflow at rule {ri}"
        );
        meta_tab.push(mtag + trivia * 8 + mode * 16 + next_mode * 1024 + token * 65536);
        if a != 0 {
            rule_a_tab.push((ri, a));
        }
        if bv != 0 {
            rule_b_tab.push((ri, bv));
        }
        if c != 0 {
            rule_c_tab.push((ri, c));
        }
        if d != 0 {
            rule_d_tab.push((ri, d));
        }
        if e != 0 {
            rule_e_tab.push((ri, e));
        }
    }
    emit_bin_int_table(&mut out, "lex_pool_byte", &pool, 0);
    emit_bin_int_table(&mut out, "lex_cstab_word", &cstab, 0);
    emit_bin_int_table(&mut out, "lex_csr_val", &csr, 0);
    emit_bin_int_table(&mut out, "lex_lt_coll_at", &lt_collisions, 0);
    let _ = writeln!(
        out,
        "pub fn lex_lt_coll_len() int {{ return {} }}",
        lt_collisions.len()
    );
    emit_bin_int_table(&mut out, "lex_rule_meta", &meta_tab, 0);
    emit_bin_sparse_int_table(&mut out, "lex_rule_a", &rule_a_tab, 0, false);
    emit_bin_sparse_int_table(&mut out, "lex_rule_b", &rule_b_tab, 0, false);
    emit_bin_sparse_int_table(&mut out, "lex_rule_c", &rule_c_tab, 0, false);
    emit_bin_sparse_int_table(&mut out, "lex_rule_d", &rule_d_tab, 0, false);
    emit_bin_sparse_int_table(&mut out, "lex_rule_e", &rule_e_tab, 0, false);
    emit_bin_bool_set(&mut out, "lex_tok_is_trivia", &trivia_ids);
    emit_bin_bool_set(&mut out, "lex_is_contextual_lt", &lt_contextual_ids);

    let _ = writeln!(
        out,
        "pub fn has_range_token() bool {{ return {has_range_token} }}"
    );
    let _ = writeln!(
        out,
        "pub fn has_line_text_alternatives() bool {{ return {has_lt_alt} }}"
    );
    match &program.indent {
        Some(ind) => {
            let _ = writeln!(out, "pub fn indent_enabled() bool {{ return true }}");
            let _ = writeln!(out, "fn indent_tok_nl() int {{ return {} }}", ind.newline);
            let _ = writeln!(out, "fn indent_tok_in() int {{ return {} }}", ind.indent);
            let _ = writeln!(out, "fn indent_tok_de() int {{ return {} }}", ind.dedent);
            let _ = writeln!(out, "fn indent_tok_ws() int {{ return {} }}", ind.ws);
            let _ = writeln!(
                out,
                "fn indent_tok_comment() int {{ return {} }}",
                ind.comment.map(|c| c as i64).unwrap_or(-1)
            );
            let _ = writeln!(
                out,
                "fn indent_tab_width() int {{ return {} }}",
                ind.tab_width.max(1)
            );
        }
        None => {
            let _ = writeln!(out, "pub fn indent_enabled() bool {{ return false }}");
            let _ = writeln!(out, "fn indent_tok_nl() int {{ return -1 }}");
            let _ = writeln!(out, "fn indent_tok_in() int {{ return -1 }}");
            let _ = writeln!(out, "fn indent_tok_de() int {{ return -1 }}");
            let _ = writeln!(out, "fn indent_tok_ws() int {{ return -1 }}");
            let _ = writeln!(out, "fn indent_tok_comment() int {{ return -1 }}");
            let _ = writeln!(out, "fn indent_tab_width() int {{ return 4 }}");
        }
    }
    out.push('\n');

    out.push_str(
        r#"// Token accessors (stride 5: [token, start, end, line, flags(1=err,2=trivia)]).
pub fn tok_count(toks List<List<int>>) int { return paged_len(toks) / 5 }
pub fn tok_token(toks List<List<int>>, i int) int { return paged_get(toks, i * 5) }
pub fn tok_start(toks List<List<int>>, i int) int { return paged_get(toks, i * 5 + 1) }
pub fn tok_end(toks List<List<int>>, i int) int { return paged_get(toks, i * 5 + 2) }
pub fn tok_line(toks List<List<int>>, i int) int { return paged_get(toks, i * 5 + 3) }
pub fn tok_error(toks List<List<int>>, i int) bool { return (paged_get(toks, i * 5 + 4) & 1) != 0 }
pub fn tok_trivia(toks List<List<int>>, i int) bool { return (paged_get(toks, i * 5 + 4) & 2) != 0 }

fn lex_push_tok(toks List<List<int>>, tok int, start int, end int, line int, flags int) int {
    paged_push2(toks, tok, start)
    paged_push2(toks, end, line)
    paged_push(toks, flags)
    return 0
}

fn lex_rule_mtag(ri int) int { return lex_rule_meta(ri) % 8 }
fn lex_rule_trivia(ri int) bool { return ((lex_rule_meta(ri) / 8) % 2) != 0 }
fn lex_rule_mode(ri int) int { return (lex_rule_meta(ri) / 16) % 64 }
fn lex_rule_next_mode(ri int) int { return (lex_rule_meta(ri) / 1024) % 64 }
fn lex_rule_token(ri int) int { return lex_rule_meta(ri) / 65536 }

fn lex_match_lit_bytes(b List<List<int>>, limit int, at int, off int, slen int) bool {
    if (at + slen > rt_hard_len(b, limit)) { return false }
    var k = 0
    for (k < slen) {
        if (paged_get(b, at + k) != lex_pool_byte(off + k)) { return false }
        k = k + 1
    }
    return true
}

fn lex_match_icase_bytes(b List<List<int>>, limit int, at int, off int, slen int) bool {
    if (at + slen > rt_hard_len(b, limit)) { return false }
    var k = 0
    for (k < slen) {
        if (rt_ascii_lower(paged_get(b, at + k)) != rt_ascii_lower(lex_pool_byte(off + k))) {
            return false
        }
        k = k + 1
    }
    return true
}

fn lex_scan_line_comment(b List<List<int>>, limit int, at int, off int, slen int) int {
    if (!lex_match_lit_bytes(b, limit, at, off, slen)) { return -1 }
    var i = at + slen
    let hard = rt_hard_len(b, limit)
    for (i < hard) {
        if (paged_get(b, i) == 10) { break }
        i = i + 1
    }
    return (i - at) * 2
}

fn lex_scan_line_text(b List<List<int>>, limit int, at int, off int, slen int, close_b int) int {
    if (!lex_match_lit_bytes(b, limit, at, off, slen)) { return -1 }
    var i = at + slen
    let hard = rt_hard_len(b, limit)
    for (i < hard) {
        let c = paged_get(b, i)
        if (c == 10 || c == 13 || c == close_b) { break }
        i = i + 1
    }
    return (i - at) * 2
}

fn lex_scan_block(b List<List<int>>, limit int, at int, s_off int, s_len int, e_off int, e_len int, nested bool) int {
    if (!lex_match_lit_bytes(b, limit, at, s_off, s_len)) { return -1 }
    var i = at + s_len
    var depth = 1
    let hard = rt_hard_len(b, limit)
    for (i < hard) {
        if (lex_match_lit_bytes(b, limit, i, e_off, e_len) && depth == 1) {
            return (i + e_len - at) * 2
        }
        if (nested && lex_match_lit_bytes(b, limit, i, s_off, s_len)) {
            depth = depth + 1
            i = i + s_len
        } else {
            if (lex_match_lit_bytes(b, limit, i, e_off, e_len)) {
                depth = depth - 1
                i = i + e_len
            } else {
                i = i + 1
            }
        }
    }
    return (hard - at) * 2 + 1
}

fn lex_scan_delim_string(b List<List<int>>, limit int, at int, s_off int, s_len int, e_off int, e_len int, escape bool) int {
    if (!lex_match_lit_bytes(b, limit, at, s_off, s_len)) { return -1 }
    let hard = rt_hard_len(b, limit)
    var i = at + s_len
    var pending = 0
    for (i < hard) {
        let c = paged_get(b, i)
        if (pending != 0) {
            pending = 0
            i = i + 1
        } else {
            if (escape && c == 92) {
                pending = 1
                i = i + 1
            } else {
                if (lex_match_lit_bytes(b, limit, i, e_off, e_len)) {
                    return (i + e_len - at) * 2
                }
                i = i + 1
            }
        }
    }
    return (hard - at) * 2 + 1
}

pub fn line_text_alternative(raw_tok int, lit_tok int) bool {
    var k = 0
    let n = lex_lt_coll_len()
    for (k < n) {
        let ri = lex_lt_coll_at(k)
        if (lex_lt_coll_at(k + 1) == lit_tok && lex_rule_token(ri) == raw_tok) {
            return true
        }
        k = k + 2
    }
    return false
}

fn lex_cs_has(base int, non_ascii int, ch int) bool {
    if (ch >= 128) { return non_ascii != 0 }
    let w = ch / 30
    let b = ch % 30
    return (lex_cstab_word(base + w) & rt_bit(b)) != 0
}

fn lex_is_alpha_u(c int) bool {
    return (c >= 65 && c <= 90) || (c >= 97 && c <= 122) || c == 95
}

fn lex_is_alnum_u(c int) bool {
    return lex_is_alpha_u(c) || (c >= 48 && c <= 57)
}

fn lex_starts_postfix_method(b List<List<int>>, limit int, at int) bool {
    let first = rt_byte_at(b, limit, at)
    if (first < 0 || !lex_is_alpha_u(first)) { return false }
    var p = at + 1
    let hard = rt_hard_len(b, limit)
    for (p < hard) {
        let c = paged_get(b, p)
        if (!lex_is_alnum_u(c)) {
            return c == 40
        }
        p = p + 1
    }
    return false
}

fn lex_try_charset(b List<List<int>>, limit int, at int, fbase int, fna int, min_len int, cbase int, cna int, split_range bool) int {
    let f = rt_byte_at(b, limit, at)
    if (f < 0 || !lex_cs_has(fbase, fna, f)) { return -1 }
    let hard = rt_hard_len(b, limit)
    var n = 1
    for (at + n < hard) {
        let c = paged_get(b, at + n)
        if (split_range && c == 46) {
            let nxt = rt_byte_at(b, limit, at + n + 1)
            if (nxt == 46 || lex_starts_postfix_method(b, limit, at + n + 1)) {
                break
            }
        }
        if (lex_cs_has(cbase, cna, c)) {
            n = n + 1
        } else {
            break
        }
    }
    if (n < min_len) { return -1 }
    return n * 2
}

fn lex_try_rule(b List<List<int>>, limit int, ri int, at int, split_range bool) int {
    let mtag = lex_rule_mtag(ri)
    let a = lex_rule_a(ri)
    let bv = lex_rule_b(ri)
    let c = lex_rule_c(ri)
    let d = lex_rule_d(ri)
    let e = lex_rule_e(ri)
    if (mtag == 0) {
        if (lex_match_lit_bytes(b, limit, at, a, bv)) { return bv * 2 }
        return -1
    }
    if (mtag == 1) {
        return lex_try_charset(b, limit, at, a, bv, c, d, e, split_range)
    }
    if (mtag == 2) {
        return lex_scan_line_comment(b, limit, at, a, bv)
    }
    if (mtag == 3) {
        return lex_scan_block(b, limit, at, a, bv, c, d, e != 0)
    }
    if (mtag == 4) {
        return rt_scan_string(b, limit, at, a, bv != 0)
    }
    if (mtag == 5) {
        return lex_scan_line_text(b, limit, at, a, bv, c)
    }
    if (mtag == 6) {
        if (lex_match_icase_bytes(b, limit, at, a, bv)) { return bv * 2 }
        return -1
    }
    if (mtag == 7) {
        return lex_scan_delim_string(b, limit, at, a, bv, c, d, e != 0)
    }
    return -1
}

// st: [0]=pos [1]=line [2]=mode [3]=limit (-1=unbounded)
pub fn lex_st_new(limit int) List<int> {
    var st = List<int>.new()
    st.push(0)
    st.push(1)
    st.push(0)
    st.push(limit)
    return st
}

pub fn lex_scan_next(b List<List<int>>, st List<int>, toks List<List<int>>, diags List<List<int>>, raw_token int, contextual bool) int {
    let pos = st.get(0)
    let limit = st.get(3)
    let hard = rt_hard_len(b, limit)
    if (pos >= hard) { return 0 }
    let line = st.get(1)
    let mode = st.get(2)
    let first = paged_get(b, pos)
    let split_range = has_range_token() && first >= 48 && first <= 57
    let lo = lex_csr_val(first)
    let hi = lex_csr_val(first + 1)
    var best_rule = -1
    var best_len = -1
    var best_err = 0
    var selected_lt = false
    var k = lo
    for (k < hi) {
        let ri = lex_csr_val(k)
        if (lex_rule_mode(ri) == mode) {
            let mtag = lex_rule_mtag(ri)
            let is_lt = mtag == 5
            var skip = false
            if (is_lt && best_rule >= 0) {
                if (lex_rule_mtag(best_rule) == 0 && best_len > lex_rule_b(ri)) {
                    skip = true
                }
            }
            var selected = false
            if (!skip && contextual && is_lt && lex_is_contextual_lt(ri)) {
                if (raw_token != lex_rule_token(ri)) {
                    skip = true
                } else {
                    selected = true
                }
            }
            if (!skip) {
                let r = lex_try_rule(b, limit, ri, pos, split_range)
                if (r >= 0) {
                    let mlen = r / 2
                    let merr = r % 2
                    var better = false
                    if (best_rule < 0) {
                        better = true
                    } else {
                        if (selected || (!selected_lt && (mlen > best_len || (mlen == best_len && ri < best_rule)))) {
                            better = true
                        }
                    }
                    if (better) {
                        best_rule = ri
                        best_len = mlen
                        best_err = merr
                        selected_lt = selected
                    }
                }
            }
        }
        k = k + 1
    }
    if (best_rule < 0) {
        let nl = rt_count_newlines(b, limit, pos, pos + 1)
        st.set(1, line + nl)
        st.set(0, pos + 1)
        lex_push_tok(toks, -1, pos, pos + 1, line, 1)
        paged_push2(diags, pos, pos + 1)
        return 1
    }
    let end = pos + best_len
    let nl = rt_count_newlines(b, limit, pos, end)
    let new_line = line + nl
    st.set(1, new_line)
    st.set(0, end)
    st.set(2, lex_rule_next_mode(best_rule))
    let tok = lex_rule_token(best_rule)
    var fl = best_err
    if (lex_rule_trivia(best_rule)) { fl = fl | 2 }
    lex_push_tok(toks, tok, pos, end, new_line, fl)
    return 1
}

fn lex_indent_flush_line(b List<List<int>>, line_buf List<List<int>>, out List<List<int>>, diags List<List<int>>, istack List<int>, eof int) int {
    let n = paged_len(line_buf) / 5
    if (n == 0) { return 0 }
    let t_nl = indent_tok_nl()
    let t_in = indent_tok_in()
    let t_de = indent_tok_de()
    let t_ws = indent_tok_ws()
    let t_cm = indent_tok_comment()
    let tw = indent_tab_width()
    var first_code = -1
    var i = 0
    for (i < n) {
        let tk = paged_get(line_buf, i * 5)
        if (tk != t_ws && tk != t_cm && tk != t_nl) {
            first_code = i
            break
        }
        i = i + 1
    }
    if (first_code < 0) {
        i = 0
        for (i < n) {
            let base = i * 5
            var tk = paged_get(line_buf, base)
            var fl = paged_get(line_buf, base + 4)
            if (tk == t_nl) {
                tk = t_ws
                if (lex_tok_is_trivia(t_ws)) { fl = fl | 2 }
            }
            lex_push_tok(out, tk, paged_get(line_buf, base + 1), paged_get(line_buf, base + 2), paged_get(line_buf, base + 3), fl)
            i = i + 1
        }
        return 0
    }
    var col = 0
    i = 0
    for (i < first_code) {
        let base = i * 5
        if (paged_get(line_buf, base) == t_ws) {
            var p = paged_get(line_buf, base + 1)
            let pe = paged_get(line_buf, base + 2)
            for (p < pe) {
                let ch = paged_get(b, p)
                if (ch == 32) {
                    col = col + 1
                } else {
                    if (ch == 9) {
                        col = col + (tw - (col % tw))
                    }
                }
                p = p + 1
            }
        }
        i = i + 1
    }
    let line_start_pos = paged_get(line_buf, 1)
    let line_start_line = paged_get(line_buf, 3)
    let first_code_pos = paged_get(line_buf, first_code * 5 + 1)
    let first_code_line = paged_get(line_buf, first_code * 5 + 3)
    let last_base = (n - 1) * 5
    let ended_nl = paged_get(line_buf, last_base) == t_nl
    let end_line = paged_get(line_buf, last_base + 3)
    let top = istack.get(istack.len() - 1)
    if (col > top) {
        i = 0
        for (i < first_code) {
            let base = i * 5
            lex_push_tok(out, paged_get(line_buf, base), paged_get(line_buf, base + 1), paged_get(line_buf, base + 2), paged_get(line_buf, base + 3), paged_get(line_buf, base + 4))
            i = i + 1
        }
        istack.push(col)
        var in_fl = 0
        if (lex_tok_is_trivia(t_in)) { in_fl = 2 }
        lex_push_tok(out, t_in, first_code_pos, first_code_pos, first_code_line, in_fl)
        i = first_code
        for (i < n) {
            let base = i * 5
            lex_push_tok(out, paged_get(line_buf, base), paged_get(line_buf, base + 1), paged_get(line_buf, base + 2), paged_get(line_buf, base + 3), paged_get(line_buf, base + 4))
            i = i + 1
        }
    } else {
        if (col < top) {
            var de_fl = 0
            if (lex_tok_is_trivia(t_de)) { de_fl = 2 }
            for (istack.len() > 0 && istack.get(istack.len() - 1) > col) {
                let _p = istack.remove(istack.len() - 1)
                lex_push_tok(out, t_de, line_start_pos, line_start_pos, line_start_line, de_fl)
            }
            if (istack.len() == 0 || istack.get(istack.len() - 1) != col) {
                paged_push2(diags, line_start_pos, first_code_pos)
                lex_push_tok(out, t_de, line_start_pos, line_start_pos, line_start_line, de_fl | 1)
            }
        }
        i = 0
        for (i < n) {
            let base = i * 5
            lex_push_tok(out, paged_get(line_buf, base), paged_get(line_buf, base + 1), paged_get(line_buf, base + 2), paged_get(line_buf, base + 3), paged_get(line_buf, base + 4))
            i = i + 1
        }
    }
    if (!ended_nl) {
        var nl_fl = 0
        if (lex_tok_is_trivia(t_nl)) { nl_fl = 2 }
        lex_push_tok(out, t_nl, eof, eof, end_line, nl_fl)
    }
    return 0
}

fn lex_apply_indent_stack(b List<List<int>>, raw List<List<int>>, out List<List<int>>, diags List<List<int>>, eof int) int {
    var istack = List<int>.new()
    istack.push(0)
    var line_buf = paged_new()
    let t_nl = indent_tok_nl()
    let total = tok_count(raw)
    var i = 0
    for (i < total) {
        let base = i * 5
        let tk = paged_get(raw, base)
        lex_push_tok(line_buf, tk, paged_get(raw, base + 1), paged_get(raw, base + 2), paged_get(raw, base + 3), paged_get(raw, base + 4))
        if (tk == t_nl) {
            lex_indent_flush_line(b, line_buf, out, diags, istack, eof)
            line_buf = paged_new()
        }
        i = i + 1
    }
    lex_indent_flush_line(b, line_buf, out, diags, istack, eof)
    var eof_line = 1
    let out_n = tok_count(out)
    if (out_n > 0) {
        eof_line = tok_line(out, out_n - 1)
    }
    var de_fl = 0
    if (lex_tok_is_trivia(indent_tok_de())) { de_fl = 2 }
    for (istack.len() > 1) {
        let _p = istack.remove(istack.len() - 1)
        lex_push_tok(out, indent_tok_de(), eof, eof, eof_line, de_fl)
    }
    return 0
}

pub fn lex_all_in_slots(b List<List<int>>, limit int, toks List<List<int>>, diags List<List<int>>, slots List<List<int>>, contextual bool) int {
    let st = lex_st_new(limit)
    let nslots = paged_len(slots)
    var slot = 0
    if (indent_enabled() && limit < 0) {
        var raw = paged_new()
        for (true) {
            let pos = st.get(0)
            for (slot < nslots && paged_get(slots, slot) < pos) { slot = slot + 2 }
            var raw_tok = -1
            if (slot < nslots && paged_get(slots, slot) == pos) { raw_tok = paged_get(slots, slot + 1) }
            if (lex_scan_next(b, st, raw, diags, raw_tok, contextual) == 0) {
                break
            }
        }
        lex_apply_indent_stack(b, raw, toks, diags, rt_hard_len(b, limit))
        return st.get(0)
    }
    for (true) {
        let pos = st.get(0)
        for (slot < nslots && paged_get(slots, slot) < pos) { slot = slot + 2 }
        var raw_tok = -1
        if (slot < nslots && paged_get(slots, slot) == pos) { raw_tok = paged_get(slots, slot + 1) }
        if (lex_scan_next(b, st, toks, diags, raw_tok, contextual) == 0) {
            break
        }
    }
    return st.get(0)
}

pub fn lex_all(b List<List<int>>, limit int, toks List<List<int>>, diags List<List<int>>) int {
    return lex_all_in_slots(b, limit, toks, diags, paged_new(), false)
}

// Incremental lex (K=8 alignment, 64 KiB rescan window).
// Output slots: [0]=ok, [1]=fallback, [2]=rescan_bytes, [3]=new_base, [4]=old_base, [5]=prefix_len, [6]=tok_count.
pub fn incremental_lex(old_toks List<List<int>>, srcb List<List<int>>, new_len int, e_start int, e_end int, delta int, toks_out List<List<int>>, out List<List<int>>) int {
    var scratch = paged_new()
    return incremental_lex_diags(old_toks, paged_new(), srcb, new_len, e_start, e_end, delta, toks_out, scratch, out)
}

// Same splice, additionally rebuilding the lexer-diagnostic byte pairs of the
// spliced tokens: the retained old prefix unchanged, the rescanned head as
// scanned, the retained old suffix shifted by `delta`. `old_lexd` is the cold
// lexd of `old_toks`; an old error inside the rescanned range is dropped and
// only the rescan's own result is kept.
pub fn incremental_lex_diags(old_toks List<List<int>>, old_lexd List<List<int>>, srcb List<List<int>>, new_len int, e_start int, e_end int, delta int, toks_out List<List<int>>, lexd_out List<List<int>>, out List<List<int>>) int {
    paged_truncate(lexd_out, 0)
    var s = 0
    for (s < 7) {
        paged_push(out, 0)
        s = s + 1
    }
    if (indent_enabled()) {
        paged_set(out, 1, 5)
        return 0
    }
    if (has_line_text_alternatives()) {
        paged_set(out, 1, 4)
        return 0
    }
    let old_count = tok_count(old_toks)
    var lo = 0
    var hi = old_count
    for (lo < hi) {
        let mid = (lo + hi) / 2
        if (tok_end(old_toks, mid) <= e_start) { lo = mid + 1 } else { hi = mid }
    }
    var cp = lo
    if (cp == old_count && old_count > 0) { cp = old_count - 1 }
    for (cp > 0 && tok_trivia(old_toks, cp - 1)) { cp = cp - 1 }
    for (cp > 0 && !tok_trivia(old_toks, cp - 1) && tok_end(old_toks, cp - 1) == tok_start(old_toks, cp)) { cp = cp - 1 }
    let st = lex_st_new(new_len)
    if (old_count > 0) { st.set(0, tok_start(old_toks, cp)) }
    if (cp > 0) {
        if (tok_error(old_toks, cp - 1)) {
            paged_set(out, 1, 1)
            return 0
        }
        st.set(1, tok_line(old_toks, cp - 1))
    }
    let rescan_start = st.get(0)
    let hard_end = rescan_start + 65536 + 1
    if (hard_end < new_len) { st.set(3, hard_end) }
    var head = paged_new()
    var diags = paged_new()
    var run_old = -1
    var run_len = 0
    for (lex_scan_next(srcb, st, head, diags, -1, false) != 0) {
        let scanned = st.get(0) - rescan_start
        if (scanned > 65536) {
            paged_set(out, 1, 2)
            paged_set(out, 2, scanned)
            return 0
        }
        let j = tok_count(head) - 1
        var aligned = false
        if (run_len > 0 && run_old + run_len < old_count) {
            let oi = run_old + run_len
            let ns = tok_start(head, j)
            let os = tok_start(old_toks, oi)
            if (ns - os == delta && tok_token(head, j) == tok_token(old_toks, oi) && tok_end(head, j) - ns == tok_end(old_toks, oi) - os && tok_error(head, j) == tok_error(old_toks, oi)) {
                aligned = true
            }
        }
        if (aligned) {
            run_len = run_len + 1
            if (run_len == 8) {
                let old_base = run_old + run_len
                let new_head_count = j + 1
                let lines = tok_line(head, j) - tok_line(old_toks, old_base - 1)
                inc_append_toks(toks_out, old_toks, 0, cp, 0, 0)
                inc_append_toks(toks_out, head, 0, new_head_count, 0, 0)
                inc_append_toks(toks_out, old_toks, old_base, old_count, delta, lines)
                inc_splice_lex_diags(old_lexd, diags, old_toks, rescan_start, old_base, delta, lexd_out)
                paged_set(out, 0, 1)
                paged_set(out, 2, scanned)
                paged_set(out, 3, cp + new_head_count)
                paged_set(out, 4, old_base)
                paged_set(out, 5, cp)
                paged_set(out, 6, tok_count(toks_out))
                return 1
            }
        } else {
            run_old = inc_align_anchor(head, j, old_toks, cp, e_end + delta, delta)
            run_len = 0
            if (run_old >= 0) { run_len = 1 }
        }
    }
    paged_set(out, 1, 2)
    paged_set(out, 2, st.get(0) - rescan_start)
    return 0
}

fn inc_align_anchor(head List<List<int>>, j int, old_toks List<List<int>>, cp int, edited_end int, delta int) int {
    let start = tok_start(head, j)
    if (start < edited_end || tok_trivia(head, j)) { return -1 }
    let want = start - delta
    var lo = cp
    var hi = tok_count(old_toks)
    for (lo < hi) {
        let mid = (lo + hi) / 2
        if (tok_start(old_toks, mid) < want) { lo = mid + 1 } else { hi = mid }
    }
    if (lo >= tok_count(old_toks) || tok_start(old_toks, lo) != want) { return -1 }
    let ns = start
    let os = want
    if (tok_token(head, j) != tok_token(old_toks, lo) || tok_end(head, j) - ns != tok_end(old_toks, lo) - os || tok_error(head, j) != tok_error(old_toks, lo)) {
        return -1
    }
    if (lo == 0) { return 0 }
    if (tok_trivia(old_toks, lo - 1) || tok_end(old_toks, lo - 1) < tok_start(old_toks, lo)) { return lo }
    return -1
}

fn inc_splice_lex_diags(old_lexd List<List<int>>, head_lexd List<List<int>>, old_toks List<List<int>>, rescan_start int, old_base int, delta int, out List<List<int>>) int {
    let suffix_start = tok_start(old_toks, old_base)
    let old_n = paged_len(old_lexd) / 2
    var i = 0
    for (i < old_n) {
        let ds = paged_get(old_lexd, i * 2)
        let de = paged_get(old_lexd, i * 2 + 1)
        if (de <= rescan_start) {
            paged_push2(out, ds, de)
        }
        i = i + 1
    }
    let head_n = paged_len(head_lexd) / 2
    i = 0
    for (i < head_n) {
        paged_push2(out, paged_get(head_lexd, i * 2), paged_get(head_lexd, i * 2 + 1))
        i = i + 1
    }
    i = 0
    for (i < old_n) {
        let ds = paged_get(old_lexd, i * 2)
        if (ds >= suffix_start) {
            paged_push2(out, ds + delta, paged_get(old_lexd, i * 2 + 1) + delta)
        }
        i = i + 1
    }
    return 0
}

fn inc_append_toks(dst List<List<int>>, src List<List<int>>, from int, end int, delta int, lines int) int {
    var i = from
    for (i < end) {
        let base = i * 5
        lex_push_tok(dst, paged_get(src, base), paged_get(src, base + 1) + delta, paged_get(src, base + 2) + delta, paged_get(src, base + 3) + lines, paged_get(src, base + 4))
        i = i + 1
    }
    return 0
}
"#,
    );
    out
}

// ============================================================================
// Module 4: aace_gen_parser.at (AOT precomputed FIRST/NULLABLE + Parser v4)
// ============================================================================

/// Precompute FIRST bitsets (30 bits per word, strictly positive signed i32) and NULLABLE.
fn precompute_first_nullable(program: &GrammarProgram) -> (Vec<i64>, Vec<i64>, usize) {
    let nt = program.tokens.len();
    let nr = program.rules.len();
    let width = (nt + 29) / 30;
    let mut firsts = vec![0i64; nr * width];
    let mut nullable = vec![false; nr];

    let mut changed = true;
    while changed {
        changed = false;
        for (ri, r) in program.rules.iter().enumerate() {
            for alt in &r.alts {
                let mut all_null = true;
                for step in &alt.steps {
                    match step.atom {
                        Atom::Tok(t) | Atom::TokAdjacent(t) => {
                            let idx = ri * width + (t as usize) / 30;
                            let bit = 1i64 << ((t as usize) % 30);
                            if (firsts[idx] & bit) == 0 {
                                firsts[idx] |= bit;
                                changed = true;
                            }
                            all_null = false;
                            break;
                        }
                        Atom::CtxName(cid) => {
                            let t = program.ctx_names[cid as usize].token;
                            let idx = ri * width + (t as usize) / 30;
                            let bit = 1i64 << ((t as usize) % 30);
                            if (firsts[idx] & bit) == 0 {
                                firsts[idx] |= bit;
                                changed = true;
                            }
                            all_null = false;
                            break;
                        }
                        Atom::Rule(sub) => {
                            let sub_i = sub as usize;
                            for w in 0..width {
                                let old = firsts[ri * width + w];
                                let upd = old | firsts[sub_i * width + w];
                                if upd != old {
                                    firsts[ri * width + w] = upd;
                                    changed = true;
                                }
                            }
                            if !nullable[sub_i] {
                                all_null = false;
                                break;
                            }
                        }
                        Atom::Pratt(pid) => {
                            let prim = program.pratt[pid as usize].primary as usize;
                            for w in 0..width {
                                let old = firsts[ri * width + w];
                                let upd = old | firsts[prim * width + w];
                                if upd != old {
                                    firsts[ri * width + w] = upd;
                                    changed = true;
                                }
                            }
                            if !nullable[prim] {
                                all_null = false;
                                break;
                            }
                        }
                    }
                }
                if all_null && !nullable[ri] {
                    nullable[ri] = true;
                    changed = true;
                }
            }
        }
    }
    let null_ids: Vec<i64> = nullable
        .iter()
        .enumerate()
        .filter(|(_, &v)| v)
        .map(|(i, _)| i as i64)
        .collect();
    (firsts, null_ids, width)
}

fn emit_parser_module(program: &GrammarProgram, meta: &MetaHeader<'_>) -> String {
    let mut out = String::with_capacity(48_000);
    write_banner(&mut out, AACE_FILE_PARSER, meta);
    out.push_str(
        "use app.aace_frontend_rt.paged_new\n\
         use app.aace_frontend_rt.paged_len\n\
         use app.aace_frontend_rt.paged_get\n\
         use app.aace_frontend_rt.paged_set\n\
         use app.aace_frontend_rt.paged_push\n\
         use app.aace_frontend_rt.paged_push2\n\
         use app.aace_frontend_rt.paged_push8\n\
         use app.aace_frontend_rt.rt_bit\n\
         use app.aace_frontend_rt.flag_missing\n\
         use app.aace_frontend_rt.flag_error\n\
         use app.aace_frontend_rt.flag_trivia\n\
         use app.aace_gen_kinds.token_kind\n\
         use app.aace_gen_kinds.rule_kind\n\
         use app.aace_gen_kinds.kind_call\n\
         use app.aace_gen_kinds.kind_postfix\n\
         use app.aace_gen_kinds.no_field\n\
         use app.aace_gen_kinds.n_tokens\n\
         use app.aace_gen_kinds.n_rules\n\
         use app.aace_gen_kinds.n_pratt\n\
         use app.aace_gen_kinds.start_rule\n\
         use app.aace_gen_kinds.newline_significant\n\
         use app.aace_gen_kinds.rule_is_recover\n\
         use app.aace_gen_kinds.rule_is_reuse\n\
         use app.aace_gen_kinds.rule_has_expect\n\
         use app.aace_gen_kinds.ctx_token\n\
         use app.aace_gen_kinds.ctx_spelling\n\
         use app.aace_gen_lexer.tok_count\n\
         use app.aace_gen_lexer.tok_token\n\
         use app.aace_gen_lexer.tok_start\n\
         use app.aace_gen_lexer.tok_end\n\
         use app.aace_gen_lexer.tok_line\n\
         use app.aace_gen_lexer.tok_error\n\
         use app.aace_gen_lexer.tok_trivia\n\
         use app.aace_gen_lexer.line_text_alternative\n\n",
    );

    // Build flat AOT rule/alt/step/pratt/ops/ctx_bytes tables.
    let mut rules_tab: Vec<i64> = Vec::with_capacity(program.rules.len() * 2);
    let mut alts_tab: Vec<i64> = Vec::new();
    let mut steps_tab: Vec<i64> = Vec::new();
    for r in &program.rules {
        let astart = (alts_tab.len() / 2) as i64;
        let acount = r.alts.len() as i64;
        rules_tab.push(astart);
        rules_tab.push(acount);
        for alt in &r.alts {
            let sstart = (steps_tab.len() / 6) as i64;
            let scount = alt.steps.len() as i64;
            alts_tab.push(sstart);
            alts_tab.push(scount);
            for st in &alt.steps {
                let (mtag, aref) = match st.atom {
                    Atom::Tok(t) => (0i64, t as i64),
                    Atom::Rule(sub) => (1, sub as i64),
                    Atom::Pratt(pid) => (2, pid as i64),
                    Atom::CtxName(cid) => (3, cid as i64),
                    Atom::TokAdjacent(t) => (4, t as i64),
                };
                let rep = match st.repeat {
                    Repeat::Once => 0i64,
                    Repeat::Optional => 1,
                    Repeat::ZeroOrMore => 2,
                    Repeat::ListPlain => 3,
                    Repeat::ListNewline => 4,
                };
                let field_p1 = st.field.map(|f| f as i64 + 1).unwrap_or(0);
                steps_tab.extend_from_slice(&[
                    mtag,
                    aref,
                    rep,
                    if st.same_line { 1 } else { 0 },
                    if st.cut { 1 } else { 0 },
                    field_p1,
                ]);
            }
        }
    }

    let mut ops_tab: Vec<i64> = Vec::new();
    let mut pratt_tab: Vec<i64> = Vec::with_capacity(program.pratt.len() * 12);
    let mut open_toks: Vec<usize> = Vec::new();
    let mut close_toks: Vec<usize> = Vec::new();
    for p in &program.pratt {
        let ostart = (ops_tab.len() / 4) as i64;
        let ocount = p.ops.len() as i64;
        for op in &p.ops {
            ops_tab.extend_from_slice(&[
                op.op as i64,
                op.binding as i64,
                match op.assoc {
                    Assoc::Left => 0,
                    Assoc::Right => 1,
                },
                if op.rhs_newline { 1 } else { 0 },
            ]);
        }
        let go = p.group_open.map(|t| t as i64).unwrap_or(-1);
        let gc = p.group_close.map(|t| t as i64).unwrap_or(-1);
        if let Some(t) = p.group_open {
            open_toks.push(t as usize);
        }
        if let Some(t) = p.group_close {
            close_toks.push(t as usize);
        }
        let (has_cp, cpo, cpc, cpnf, cpcsl) = match p.call_paren {
            Some(cp) => {
                open_toks.push(cp.open as usize);
                close_toks.push(cp.close as usize);
                (
                    1,
                    cp.open as i64,
                    cp.close as i64,
                    if cp.newline_free_inside { 1 } else { 0 },
                    if cp.callee_same_line { 1 } else { 0 },
                )
            }
            None => (0, -1, -1, 0, 0),
        };
        let ca = p.call_args.map(|r| r as i64).unwrap_or(-1);
        let pt = p.postfix_tail.map(|r| r as i64).unwrap_or(-1);
        pratt_tab.extend_from_slice(&[
            p.primary as i64,
            ostart,
            ocount,
            go,
            gc,
            has_cp,
            cpo,
            cpc,
            cpnf,
            cpcsl,
            ca,
            pt,
        ]);
    }

    let (firsts, null_ids, first_width) = precompute_first_nullable(program);
    let sep_ids: Vec<usize> = program.newline.sep_consume.iter().map(|&t| t as usize).collect();
    let stmt_end_ids: Vec<usize> = program.newline.stmt_end.iter().map(|&t| t as usize).collect();
    let sync_ids: Vec<usize> = program.recovery.sync.iter().map(|&t| t as usize).collect();
    let null_usize: Vec<usize> = null_ids.iter().map(|&v| v as usize).collect();

    // Ctx spelling raw bytes table: [off, len] stride 2 + flat byte table.
    let mut ctx_meta: Vec<i64> = Vec::with_capacity(program.ctx_names.len() * 2);
    let mut ctx_bytes: Vec<i64> = Vec::new();
    for c in &program.ctx_names {
        let bs = c.spelling.as_bytes();
        ctx_meta.push(ctx_bytes.len() as i64);
        ctx_meta.push(bs.len() as i64);
        for &b in bs {
            ctx_bytes.push(b as i64);
        }
    }

    let _ = writeln!(out, "pub fn first_word_width() int {{ return {first_width} }}");
    // Pure AOT binary-split parser tables (zero runtime List allocation / deep_size fuel).
    let n_r = program.rules.len();
    let mut pr_packed: Vec<i64> = Vec::with_capacity(n_r);
    for r in 0..n_r {
        let astart = rules_tab[r * 2];
        let acount = rules_tab[r * 2 + 1];
        assert!(
            (0..16384).contains(&astart) && (0..16384).contains(&acount),
            "pr_packed overflow at rule {r}: start={astart} count={acount}"
        );
        pr_packed.push(astart * 16384 + acount);
    }
    let n_a = alts_tab.len() / 2;
    let mut pa_packed: Vec<i64> = Vec::with_capacity(n_a);
    for a in 0..n_a {
        let sstart = alts_tab[a * 2];
        let scount = alts_tab[a * 2 + 1];
        assert!(
            (0..32768).contains(&sstart) && (0..8192).contains(&scount),
            "pa_packed overflow at alt {a}: start={sstart} count={scount}"
        );
        pa_packed.push(sstart * 8192 + scount);
    }
    let n_s = steps_tab.len() / 6;
    let mut ps_packed: Vec<i64> = Vec::with_capacity(n_s);
    for s in 0..n_s {
        let mtag = steps_tab[s * 6];
        let aref = steps_tab[s * 6 + 1];
        let rep = steps_tab[s * 6 + 2];
        let same_line = steps_tab[s * 6 + 3];
        let cut = steps_tab[s * 6 + 4];
        let field_p1 = steps_tab[s * 6 + 5];
        assert!(
            (0..8).contains(&mtag)
                && (0..8).contains(&rep)
                && (0..2).contains(&same_line)
                && (0..2).contains(&cut)
                && (0..512).contains(&field_p1)
                && (0..4096).contains(&aref),
            "ps_packed overflow at step {s}: mtag={mtag} rep={rep} field_p1={field_p1} aref={aref}"
        );
        ps_packed.push(mtag + rep * 8 + same_line * 64 + cut * 128 + field_p1 * 256 + aref * 131072);
    }
    let n_p = program.pratt.len();
    let pp_col = |offset: usize| -> Vec<i64> { (0..n_p).map(|i| pratt_tab[i * 12 + offset]).collect() };
    let n_o = ops_tab.len() / 4;
    let po_col = |offset: usize| -> Vec<i64> { (0..n_o).map(|i| ops_tab[i * 4 + offset]).collect() };
    let n_c = program.ctx_names.len();
    let tcm_off_tab: Vec<i64> = (0..n_c).map(|i| ctx_meta[i * 2]).collect();
    let tcm_len_tab: Vec<i64> = (0..n_c).map(|i| ctx_meta[i * 2 + 1]).collect();
    let first_sparse: Vec<(usize, i64)> = firsts
        .iter()
        .enumerate()
        .filter(|(_, &w)| w != 0)
        .map(|(i, &w)| (i, w))
        .collect();

    emit_bin_int_table(&mut out, "pr_packed", &pr_packed, 0);
    emit_bin_int_table(&mut out, "pa_packed", &pa_packed, 0);
    emit_bin_int_table(&mut out, "ps_packed", &ps_packed, 0);
    emit_bin_sparse_int_table(&mut out, "par_first_word", &first_sparse, 0, false);
    emit_bin_int_table(&mut out, "pp_primary_val", &pp_col(0), 0);
    emit_bin_int_table(&mut out, "pp_op_start_val", &pp_col(1), 0);
    emit_bin_int_table(&mut out, "pp_op_count_val", &pp_col(2), 0);
    emit_bin_int_table(&mut out, "pp_group_open_val", &pp_col(3), -1);
    emit_bin_int_table(&mut out, "pp_group_close_val", &pp_col(4), -1);
    emit_bin_int_table(&mut out, "pp_has_cp_val", &pp_col(5), 0);
    emit_bin_int_table(&mut out, "pp_cp_open_val", &pp_col(6), -1);
    emit_bin_int_table(&mut out, "pp_cp_close_val", &pp_col(7), -1);
    emit_bin_int_table(&mut out, "pp_cp_csl_val", &pp_col(9), 0);
    emit_bin_int_table(&mut out, "pp_call_args_val", &pp_col(10), -1);
    emit_bin_int_table(&mut out, "pp_postfix_tail_val", &pp_col(11), -1);
    emit_bin_int_table(&mut out, "po_token_val", &po_col(0), -1);
    emit_bin_int_table(&mut out, "po_binding_val", &po_col(1), -1);
    emit_bin_int_table(&mut out, "po_assoc_val", &po_col(2), 0);
    emit_bin_int_table(&mut out, "po_rhs_nl_val", &po_col(3), 0);
    emit_bin_int_table(&mut out, "tcm_off", &tcm_off_tab, 0);
    emit_bin_int_table(&mut out, "tcm_len", &tcm_len_tab, 0);
    emit_bin_int_table(&mut out, "tcb_byte", &ctx_bytes, 0);
    let name_like_toks: Vec<usize> = program
        .tokens
        .iter()
        .enumerate()
        .filter(|(_, t)| t.name == "ident" || t.name.starts_with("r-"))
        .map(|(i, _)| i)
        .collect();
    emit_bin_bool_set(&mut out, "par_is_nullable", &null_usize);
    emit_bin_bool_set(&mut out, "par_in_sep_consume", &sep_ids);
    emit_bin_bool_set(&mut out, "par_in_stmt_end", &stmt_end_ids);
    emit_bin_bool_set(&mut out, "par_in_sync", &sync_ids);
    emit_bin_bool_set(&mut out, "par_is_open_tok", &open_toks);
    emit_bin_bool_set(&mut out, "par_is_close_tok", &close_toks);
    emit_bin_bool_set(&mut out, "par_tok_is_name_like", &name_like_toks);
    out.push('\n');

    out.push_str(
        r#"// AOT Parser v4 state machine (explicit work stack, precomputed FIRST/NULLABLE,
// Pratt engine, declaration recovery, top-level decl graft AND @reuse container graft).

fn pr_alt_start(r int) int { return pr_packed(r) / 16384 }
fn pr_alt_count(r int) int { return pr_packed(r) % 16384 }
fn pa_step_start(a int) int { return pa_packed(a) / 8192 }
fn pa_step_count(a int) int { return pa_packed(a) % 8192 }
fn ps_mtag(s int) int { return ps_packed(s) % 8 }
fn ps_rep(s int) int { return (ps_packed(s) / 8) % 8 }
fn ps_same_line(s int) bool { return ((ps_packed(s) / 64) % 2) != 0 }
fn ps_cut(s int) bool { return ((ps_packed(s) / 128) % 2) != 0 }
fn ps_field_p1(s int) int { return (ps_packed(s) / 256) % 512 }
fn ps_aref(s int) int { return ps_packed(s) / 131072 }

fn pp_primary(id int) int { return pp_primary_val(id) }
fn pp_op_start(id int) int { return pp_op_start_val(id) }
fn pp_op_count(id int) int { return pp_op_count_val(id) }
fn pp_has_cp(id int) bool { return pp_has_cp_val(id) != 0 }
fn pp_cp_open(id int) int { return pp_cp_open_val(id) }
fn pp_cp_close(id int) int { return pp_cp_close_val(id) }
fn pp_cp_csl(id int) bool { return pp_cp_csl_val(id) != 0 }
fn pp_call_args(id int) int { return pp_call_args_val(id) }
fn pp_postfix_tail(id int) int { return pp_postfix_tail_val(id) }

fn po_token(k int) int { return po_token_val(k) }
fn po_binding(k int) int { return po_binding_val(k) }
fn po_assoc(k int) int { return po_assoc_val(k) }
fn po_rhs_nl(k int) bool { return po_rhs_nl_val(k) != 0 }

pub fn first_set_has(rule int, token int) bool {
    let w = first_word_width()
    if (token < 0 || token >= n_tokens() || rule < 0 || w == 0) { return false }
    let word = par_first_word(rule * w + token / 30)
    return (word & rt_bit(token % 30)) != 0
}

// Frame stride 40
fn fg(fr List<int>, i int, slot int) int { return fr.get(i * 40 + slot) }
fn fset(fr List<int>, i int, slot int, v int) int {
    fr.set(i * 40 + slot, v)
    return 0
}

// mc slots (24):
// 0=i 1=lastline 2=bracket 3=anchor 4=slp 5=cutdepth 6=steps 7=root 8=graftcnt
// 9=nframes 10=maxdepth 11=workbytes 12=plen 13=ndecls 14=ardepth 15=nt 16=running
// 17=efhi 18=ntoks 19=savehi 20=lt_en 21=lt_off 22=lt_tok 23=reusecnt
fn mk_mc(depth int, work int) List<int> {
    var mc = List<int>.new()
    var i = 0
    for (i < 24) {
        mc.push(0)
        i = i + 1
    }
    mc.set(3, -1)
    mc.set(7, -1)
    mc.set(10, depth)
    mc.set(11, work)
    mc.set(1, 1)
    mc.set(16, 1)
    mc.set(21, -1)
    return mc
}

fn mk_memo() List<int> {
    var fm = List<int>.new()
    fm.push(0)
    fm.push(256)
    var i = 0
    for (i < 256 * 5) {
        fm.push(-999999)
        i = i + 1
    }
    return fm
}

fn p_memo_hash(rule int, i int, slp int, bracket int, cap int) int {
    let h = (rule * 131 + i * 37 + slp * 7 + bracket * 3) % cap
    if (h < 0) { return h + cap }
    return h
}

fn p_memo_get(fm List<int>, rule int, i int, slp int, bracket int) int {
    let cap = fm.get(1)
    var h = p_memo_hash(rule, i, slp, bracket, cap)
    var k = 0
    for (k < 64) {
        let slot = 2 + h * 5
        if (fm.get(slot) == -999999) { return -1 }
        if (fm.get(slot) == rule && fm.get(slot + 1) == i && fm.get(slot + 2) == slp && fm.get(slot + 3) == bracket) {
            return fm.get(slot + 4)
        }
        h = h + 1
        if (h >= cap) { h = 0 }
        k = k + 1
    }
    return -1
}

fn p_memo_put(fm List<int>, rule int, i int, slp int, bracket int, consumed int) int {
    let cap = fm.get(1)
    if (fm.get(0) * 4 >= cap * 3) {
        var j = 2
        for (j < fm.len()) {
            fm.set(j, -999999)
            j = j + 1
        }
        fm.set(0, 0)
    }
    var h = p_memo_hash(rule, i, slp, bracket, cap)
    var probe = 0
    for (probe < 64) {
        let slot = 2 + h * 5
        if (fm.get(slot) == -999999) {
            fm.set(slot, rule)
            fm.set(slot + 1, i)
            fm.set(slot + 2, slp)
            fm.set(slot + 3, bracket)
            fm.set(slot + 4, consumed)
            fm.set(0, fm.get(0) + 1)
            return 0
        }
        if (fm.get(slot) == rule && fm.get(slot + 1) == i && fm.get(slot + 2) == slp && fm.get(slot + 3) == bracket) {
            return 0
        }
        h = h + 1
        if (h >= cap) { h = 0 }
        probe = probe + 1
    }
    return 0
}

fn p_pend_push(mc List<int>, pending List<List<int>>, v int) int {
    let pl = mc.get(12)
    if (pl == paged_len(pending)) {
        paged_push(pending, v)
    } else {
        paged_set(pending, pl, v)
    }
    mc.set(12, pl + 1)
    return 0
}

fn p_peek(toks List<List<int>>, mc List<int>, pending List<List<int>>) int {
    let nt = mc.get(18)
    var i = mc.get(0)
    for (i < nt && tok_trivia(toks, i)) {
        p_pend_push(mc, pending, i)
        i = i + 1
    }
    mc.set(0, i)
    if (i >= nt) { return -1 }
    return i
}

fn p_alloc_leaf(toks List<List<int>>, t List<List<int>>, ti int, extra int) int {
    let tk = tok_token(toks, ti)
    var kind = -1
    if (tk != -1) { kind = 1048576 + tk }
    var flags = extra
    if (tok_error(toks, ti)) { flags = flags | flag_error() }
    let st = tok_start(toks, ti)
    paged_push8(t, kind, st, tok_end(toks, ti) - st, 0, 0, 0, flags, 0)
    return paged_len(t) / 8 - 1
}

fn p_child_push(ef List<List<int>>, fr List<int>, top int, node int, field int, mc List<int>) int {
    let base = top * 40
    var cstart = fr.get(base + 4)
    let clen = fr.get(base + 5)
    var at = cstart + clen
    var cend = fr.get(base + 36)
    if (at >= cend) {
        if (cend < mc.get(17)) {
            let nc = mc.get(17)
            var k = 0
            for (k < clen) {
                let v = paged_get(ef, (cstart + k) * 2)
                let f2 = paged_get(ef, (cstart + k) * 2 + 1)
                let pos = nc + k
                if (pos * 2 == paged_len(ef)) {
                    paged_push2(ef, v, f2)
                } else {
                    paged_set(ef, pos * 2, v)
                    paged_set(ef, pos * 2 + 1, f2)
                }
                k = k + 1
            }
            cstart = nc
            fr.set(base + 4, cstart)
        }
        var room = clen * 2
        if (room < clen + 8) { room = clen + 8 }
        cend = cstart + room
        var fill = paged_len(ef)
        for (fill < cend * 2) {
            paged_push2(ef, 0, 0)
            fill = fill + 2
        }
        mc.set(17, cend)
        fr.set(base + 36, cend)
        at = cstart + clen
    }
    paged_set(ef, at * 2, node)
    paged_set(ef, at * 2 + 1, field)
    fr.set(base + 5, clen + 1)
    return 0
}

fn p_flush_pending(mc List<int>, pending List<List<int>>, toks List<List<int>>, t List<List<int>>, ef List<List<int>>, fr List<int>, top int) int {
    var k = 0
    for (k < mc.get(12)) {
        let leaf = p_alloc_leaf(toks, t, paged_get(pending, k), flag_trivia())
        p_child_push(ef, fr, top, leaf, -1, mc)
        k = k + 1
    }
    mc.set(12, 0)
    return 0
}

fn p_consume(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>) int {
    let ti = p_peek(toks, mc, pending)
    if (ti < 0) { return -1 }
    let top = mc.get(9) - 1
    let anchor = mc.get(3)
    if (anchor >= 0) {
        if (mc.get(2) == 0 && tok_line(toks, ti) != anchor) { return -1 }
        mc.set(3, -1)
    }
    if (mc.get(4) != 0) {
        if (newline_significant() && mc.get(2) == 0 && tok_line(toks, ti) != mc.get(1)) { return -1 }
        mc.set(4, 0)
    }
    if (mc.get(12) > 0) {
        p_flush_pending(mc, pending, toks, t, ef, fr, top)
    }
    let tk = tok_token(toks, ti)
    if (tk != -1 && par_is_open_tok(tk)) { mc.set(2, mc.get(2) + 1) }
    if (tk != -1 && par_is_close_tok(tk) && mc.get(2) > 0) { mc.set(2, mc.get(2) - 1) }
    mc.set(1, tok_line(toks, ti))
    mc.set(0, ti + 1)
    fr.set(top * 40 + 12, 1)
    let leaf = p_alloc_leaf(toks, t, ti, 0)
    p_child_push(ef, fr, top, leaf, -1, mc)
    return leaf
}

fn p_consume_same_line(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, same_line bool) int {
    if (same_line && newline_significant() && mc.get(2) == 0) {
        let ti = p_peek(toks, mc, pending)
        if (ti >= 0 && tok_line(toks, ti) != mc.get(1)) { return -1 }
    }
    return p_consume(toks, t, ef, mc, pending, fr)
}

fn p_save_capture(mc List<int>, pending List<List<int>>, saves List<int>) int {
    let off = mc.get(19)
    let pl = mc.get(12)
    let need = off + 7 + pl
    for (saves.len() < need) { saves.push(0) }
    saves.set(off, mc.get(0))
    saves.set(off + 1, mc.get(1))
    saves.set(off + 2, mc.get(2))
    saves.set(off + 3, mc.get(13))
    saves.set(off + 4, mc.get(3))
    saves.set(off + 5, mc.get(4))
    saves.set(off + 6, pl)
    var k = 0
    for (k < pl) {
        saves.set(off + 7 + k, paged_get(pending, k))
        k = k + 1
    }
    mc.set(19, need)
    return off
}

fn p_save_restore(mc List<int>, pending List<List<int>>, saves List<int>, off int) int {
    mc.set(0, saves.get(off))
    mc.set(1, saves.get(off + 1))
    mc.set(2, saves.get(off + 2))
    mc.set(13, saves.get(off + 3))
    mc.set(3, saves.get(off + 4))
    mc.set(4, saves.get(off + 5))
    let pl = saves.get(off + 6)
    var k = 0
    for (k < pl) {
        if (k == paged_len(pending)) {
            paged_push(pending, saves.get(off + 7 + k))
        } else {
            paged_set(pending, k, saves.get(off + 7 + k))
        }
        k = k + 1
    }
    mc.set(12, pl)
    return 0
}

fn p_frame_push(mc List<int>, fr List<int>) int {
    let i = mc.get(9)
    let limit = (i + 1) * 40
    for (fr.len() < limit) { fr.push(0) }
    mc.set(9, i + 1)
    return i
}

fn p_pop_frame(mc List<int>, fr List<int>, top int) int {
    mc.set(19, fr.get(top * 40 + 7))
    mc.set(9, top)
    return 0
}

fn p_ar_push(mc List<int>, arule List<int>, ai List<int>, rule int) int {
    let d = mc.get(14)
    if (d == arule.len()) {
        arule.push(rule)
        ai.push(mc.get(0))
    } else {
        arule.set(d, rule)
        ai.set(d, mc.get(0))
    }
    mc.set(14, d + 1)
    return 0
}

fn p_ar_left_rec(mc List<int>, arule List<int>, ai List<int>, rule int) bool {
    let cursor = mc.get(0)
    var k = mc.get(14) - 1
    for (k >= 0) {
        if (arule.get(k) == rule && ai.get(k) == cursor) { return true }
        k = k - 1
    }
    return false
}

fn p_init_frame(fr List<int>, f int, rule int, field int, save_off int, active int, is_decl int, cover_from int, t_len int, ef_len2 int) int {
    let base = f * 40
    fr.set(base + 1, rule)
    fr.set(base + 2, 0)
    fr.set(base + 3, 0)
    fr.set(base + 4, ef_len2)
    fr.set(base + 36, ef_len2)
    fr.set(base + 5, 0)
    fr.set(base + 6, save_off)
    fr.set(base + 7, save_off)
    fr.set(base + 8, -1)
    fr.set(base + 9, -1)
    fr.set(base + 10, 0)
    fr.set(base + 11, 0)
    fr.set(base + 12, 0)
    fr.set(base + 13, 0)
    fr.set(base + 14, 0)
    fr.set(base + 15, 0)
    fr.set(base + 16, active)
    fr.set(base + 17, is_decl)
    fr.set(base + 18, cover_from)
    fr.set(base + 19, t_len)
    fr.set(base + 20, -1)
    fr.set(base + 27, field)
    return 0
}

fn p_alloc_node(t List<List<int>>, ef List<List<int>>, fr List<int>, top int, kind int, missing int, err int, toks List<List<int>>, mc List<int>) int {
    let base = top * 40
    let cs = fr.get(base + 4)
    let cl = fr.get(base + 5)
    var min_start = 2147483647
    var max_end = 0
    var found = 0
    var k = 0
    for (k < cl) {
        let c = paged_get(ef, (cs + k) * 2)
        let fl = paged_get(t, c * 8 + 6)
        if ((fl & flag_trivia()) == 0) {
            let clen2 = paged_get(t, c * 8 + 2)
            let ccc = paged_get(t, c * 8 + 4)
            if (clen2 > 0 || ccc > 0 || ((fl & flag_missing()) != 0)) {
                let s = paged_get(t, c * 8 + 1)
                let e = s + clen2
                if (s < min_start) { min_start = s }
                if (e > max_end) { max_end = e }
                found = 1
            }
        }
        k = k + 1
    }
    var start = 0
    var len = 0
    if (found == 0) {
        var pos = 0
        let i = mc.get(0)
        if (i > 0) {
            pos = tok_end(toks, i - 1)
        } else {
            if (i < mc.get(18)) { pos = tok_start(toks, i) }
        }
        start = pos
        len = 0
    } else {
        start = min_start
        len = max_end - min_start
    }
    var flags = 0
    if (err != 0) { flags = flag_error() }
    if (missing != 0) { flags = flags | flag_missing() }
    let fc = paged_len(ef) / 2
    k = 0
    for (k < cl) {
        let eoff = (cs + k) * 2
        paged_push2(ef, paged_get(ef, eoff), paged_get(ef, eoff + 1))
        k = k + 1
    }
    if (paged_len(ef) / 2 > mc.get(17)) { mc.set(17, paged_len(ef) / 2) }
    paged_push8(t, kind, start, len, fc, cl, missing, flags, 0)
    return paged_len(t) / 8 - 1
}

fn p_alloc_kids(t List<List<int>>, ef List<List<int>>, kids List<int>, kind int, flags_extra int, mc List<int>) int {
    var min_start = 2147483647
    var max_end = 0
    var found = 0
    var k = 0
    for (k < kids.len()) {
        let c = kids.get(k)
        let fl = paged_get(t, c * 8 + 6)
        if ((fl & flag_trivia()) == 0) {
            let clen2 = paged_get(t, c * 8 + 2)
            let ccc = paged_get(t, c * 8 + 4)
            if (clen2 > 0 || ccc > 0 || ((fl & flag_missing()) != 0)) {
                let s = paged_get(t, c * 8 + 1)
                let e = s + clen2
                if (s < min_start) { min_start = s }
                if (e > max_end) { max_end = e }
                found = 1
            }
        }
        k = k + 1
    }
    var start = 0
    var len = 0
    if (found != 0) {
        start = min_start
        len = max_end - min_start
    }
    let fc = paged_len(ef) / 2
    k = 0
    for (k < kids.len()) {
        paged_push2(ef, kids.get(k), -1)
        k = k + 1
    }
    if (paged_len(ef) / 2 > mc.get(17)) { mc.set(17, paged_len(ef) / 2) }
    paged_push8(t, kind, start, len, fc, kids.len(), 0, flags_extra, 0)
    return paged_len(t) / 8 - 1
}

fn p_alloc_kids_paged(t List<List<int>>, ef List<List<int>>, kids List<List<int>>, kind int, flags_extra int, mc List<int>) int {
    var min_start = 2147483647
    var max_end = 0
    var found = 0
    let nkids = paged_len(kids)
    var k = 0
    for (k < nkids) {
        let c = paged_get(kids, k)
        let fl = paged_get(t, c * 8 + 6)
        if ((fl & flag_trivia()) == 0) {
            let clen2 = paged_get(t, c * 8 + 2)
            let ccc = paged_get(t, c * 8 + 4)
            if (clen2 > 0 || ccc > 0 || ((fl & flag_missing()) != 0)) {
                let s = paged_get(t, c * 8 + 1)
                let e = s + clen2
                if (s < min_start) { min_start = s }
                if (e > max_end) { max_end = e }
                found = 1
            }
        }
        k = k + 1
    }
    var start = 0
    var len = 0
    if (found != 0) {
        start = min_start
        len = max_end - min_start
    }
    let fc = paged_len(ef) / 2
    k = 0
    for (k < nkids) {
        paged_push2(ef, paged_get(kids, k), -1)
        k = k + 1
    }
    if (paged_len(ef) / 2 > mc.get(17)) { mc.set(17, paged_len(ef) / 2) }
    paged_push8(t, kind, start, len, fc, nkids, 0, flags_extra, 0)
    return paged_len(t) / 8 - 1
}

fn p_diag(dmsg List<List<int>>, kind int, param int, start int, end int) int {
    paged_push2(dmsg, kind, start)
    paged_push2(dmsg, end, param)
    return 0
}

fn p_hint(hints List<List<int>>, depth int, start int, end int, kind int, param int) int {
    let n = paged_len(hints) / 5
    var i = 0
    for (i < n) {
        let base = i * 5
        if (paged_get(hints, base + 1) == start && paged_get(hints, base + 2) == end && paged_get(hints, base + 3) == kind && paged_get(hints, base + 4) == param) {
            if (depth > paged_get(hints, base)) { paged_set(hints, base, depth) }
            return 0
        }
        i = i + 1
    }
    paged_push2(hints, depth, start)
    paged_push2(hints, end, kind)
    paged_push(hints, param)
    return 0
}

fn p_op_find(tk int, which int) int {
    var i = 0
    let np = n_pratt()
    for (i < np) {
        let os = pp_op_start(i)
        let oc = pp_op_count(i)
        var k = 0
        for (k < oc) {
            if (po_token(os + k) == tk) {
                if (which == 0) { return po_binding(os + k) }
                if (which == 1) { return po_assoc(os + k) }
                if (po_rhs_nl(os + k)) { return 1 }
                return 0
            }
            k = k + 1
        }
        i = i + 1
    }
    if (which == 0) { return -1 }
    return 0
}

fn p_ctx_matches(toks List<List<int>>, srcb List<List<int>>, mc List<int>, pending List<List<int>>, c int) bool {
    let ti = p_peek(toks, mc, pending)
    if (ti < 0) { return false }
    if (tok_token(toks, ti) != ctx_token(c)) { return false }
    let off = tcm_off(c)
    let len = tcm_len(c)
    let s = tok_start(toks, ti)
    if (tok_end(toks, ti) - s != len) { return false }
    var k = 0
    for (k < len) {
        if (paged_get(srcb, s + k) != tcb_byte(off + k)) { return false }
        k = k + 1
    }
    return true
}

fn p_atom_starts(si int, tk int) bool {
    if (tk < 0) { return false }
    let mtag = ps_mtag(si)
    let aref = ps_aref(si)
    if (mtag == 0 || mtag == 4) { return aref == tk }
    if (mtag == 1) { return first_set_has(aref, tk) }
    if (mtag == 2) { return first_set_has(pp_primary(aref), tk) }
    return ctx_token(aref) == tk
}

fn p_cont_can_start(rule int, alt_no int, from_step int, tok int) bool {
    let alt = pr_alt_start(rule) + alt_no
    let ns = pa_step_count(alt)
    var si = from_step + 1
    for (si < ns) {
        let s = pa_step_start(alt) + si
        if (p_atom_starts(s, tok)) { return true }
        let mtag = ps_mtag(s)
        var pass = false
        if (mtag == 1 && par_is_nullable(ps_aref(s))) { pass = true }
        let rep = ps_rep(s)
        if (!pass && rep != 1 && rep != 2 && rep != 3 && rep != 4) { return false }
        si = si + 1
    }
    return false
}

// Graft helpers (top-level decls AND Parser v4 @reuse containers).
// ginfo: [0]=active [1]=new_base [2]=old_base [3]=prefix_len [4]=reused_decls [5]=reused_containers
// gcand: [old_tok_idx, decl_idx, tok_lo, tok_hi] stride 4 (sorted by old_tok_idx)
// greuse: [rule, old_tok_idx, old_node, old_origin, tok_lo, tok_hi] stride 6
// gshift: [end, delta] stride 2
fn p_graft_old_index(ginfo List<List<int>>, cur_new int) int {
    if (cur_new >= paged_get(ginfo, 1)) {
        return paged_get(ginfo, 2) + (cur_new - paged_get(ginfo, 1))
    }
    if (cur_new < paged_get(ginfo, 3)) { return cur_new }
    return -1
}

fn p_graft_shift_for(gshift List<List<int>>, origin int) int {
    var total = 0
    var i = 0
    let n = paged_len(gshift) / 2
    for (i < n) {
        if (origin >= paged_get(gshift, i * 2)) {
            total = total + paged_get(gshift, i * 2 + 1)
        }
        i = i + 1
    }
    return total
}

fn p_graft_range_valid(ot List<List<int>>, oef List<List<int>>, lo int, root int) bool {
    if (lo < 0 || lo > root || root >= paged_len(ot) / 8) { return false }
    var n = lo
    for (n <= root) {
        let first = paged_get(ot, n * 8 + 3)
        let count = paged_get(ot, n * 8 + 4)
        if (first < 0 || count < 0 || first > paged_len(oef) / 2 - count) { return false }
        var k = 0
        for (k < count) {
            let child = paged_get(oef, (first + k) * 2)
            if (child < lo || child >= n) { return false }
            k = k + 1
        }
        n = n + 1
    }
    return true
}

fn p_try_decl_graft(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, decls List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, ginfo List<List<int>>, gcand List<List<int>>, gshift List<List<int>>, ot List<List<int>>, oef List<List<int>>, odecls List<List<int>>, field int) int {
    var cur_new = mc.get(0)
    if (mc.get(12) > 0) { cur_new = paged_get(pending, 0) }
    let old_idx = p_graft_old_index(ginfo, cur_new)
    if (old_idx < 0) { return 0 }
    var lo = 0
    var hi = paged_len(gcand) / 4
    var found = -1
    for (lo < hi) {
        let mid = (lo + hi) / 2
        let key = paged_get(gcand, mid * 4)
        if (key == old_idx) {
            found = mid
            break
        }
        if (key < old_idx) { lo = mid + 1 } else { hi = mid }
    }
    if (found < 0) { return 0 }
    let decl_idx = paged_get(gcand, found * 4 + 1)
    let tok_lo = paged_get(gcand, found * 4 + 2)
    let tok_hi = paged_get(gcand, found * 4 + 3)
    let ni = cur_new + tok_hi - tok_lo
    if (ni <= mc.get(0) || ni > mc.get(18)) { return 0 }
    if (cur_new < paged_get(ginfo, 3) && tok_hi > paged_get(ginfo, 3)) { return 0 }
    let onode = paged_get(odecls, decl_idx * 3 + 1)
    let olo = paged_get(odecls, decl_idx * 3 + 2)
    if (!p_graft_range_valid(ot, oef, olo, onode)) { return 0 }
    let delta = paged_len(t) / 8 - olo
    let d = mc.get(13)
    var n = olo
    for (n <= onode) {
        let base = n * 8
        let first = paged_get(ot, base + 3)
        let count = paged_get(ot, base + 4)
        paged_push8(t, paged_get(ot, base), paged_get(ot, base + 1), paged_get(ot, base + 2), paged_len(ef) / 2, count, paged_get(ot, base + 5), paged_get(ot, base + 6), d + 1)
        var k = 0
        for (k < count) {
            let edge = (first + k) * 2
            paged_push2(ef, paged_get(oef, edge) + delta, paged_get(oef, edge + 1))
            k = k + 1
        }
        n = n + 1
    }
    mc.set(17, paged_len(ef) / 2)
    let oorigin = paged_get(odecls, decl_idx * 3)
    let new_origin = oorigin + p_graft_shift_for(gshift, oorigin)
    if (d * 3 == paged_len(decls)) {
        paged_push2(decls, new_origin, delta + onode)
        paged_push(decls, delta + olo)
    } else {
        paged_set(decls, d * 3, new_origin)
        paged_set(decls, d * 3 + 1, delta + onode)
        paged_set(decls, d * 3 + 2, delta + olo)
    }
    mc.set(13, d + 1)
    mc.set(0, ni)
    mc.set(12, 0)
    mc.set(1, tok_line(toks, ni - 1))
    let top = mc.get(9) - 1
    p_child_push(ef, fr, top, delta + onode, field, mc)
    fset(fr, top, 10, 0)
    fset(fr, top, 15, 1)
    fset(fr, top, 12, 1)
    mc.set(8, mc.get(8) + 1)
    return 1
}

fn p_reuse_copy_subtree(t List<List<int>>, ef List<List<int>>, ot List<List<int>>, oef List<List<int>>, odecls List<List<int>>, old_root int, shift int, mc List<int>) int {
    var dfs_n = paged_new()
    var dfs_e = paged_new()
    var built = paged_new()
    paged_push(dfs_n, old_root)
    paged_push(dfs_e, 0)
    var sp = 1
    var bsp = 0
    for (sp > 0) {
        sp = sp - 1
        let oid = paged_get(dfs_n, sp)
        let expanded = paged_get(dfs_e, sp)
        if (expanded == 0) {
            paged_set(dfs_n, sp, oid)
            paged_set(dfs_e, sp, 1)
            sp = sp + 1
            let cc = paged_get(ot, oid * 8 + 4)
            let fc = paged_get(ot, oid * 8 + 3)
            var c = cc - 1
            for (c >= 0) {
                let cn = paged_get(oef, (fc + c) * 2)
                if (sp == paged_len(dfs_n)) {
                    paged_push(dfs_n, cn)
                    paged_push(dfs_e, 0)
                } else {
                    paged_set(dfs_n, sp, cn)
                    paged_set(dfs_e, sp, 0)
                }
                sp = sp + 1
                c = c - 1
            }
        } else {
            let ob = oid * 8
            let cc = paged_get(ot, ob + 4)
            let fc = paged_get(ot, ob + 3)
            let new_fc = paged_len(ef) / 2
            let dstart = bsp - cc
            var k = 0
            for (k < cc) {
                let new_c = paged_get(built, dstart + k)
                let cf = paged_get(oef, (fc + k) * 2 + 1)
                paged_push2(ef, new_c, cf)
                k = k + 1
            }
            bsp = dstart
            var obase = 0
            let odecl = paged_get(ot, ob + 7)
            if (odecl > 0) { obase = paged_get(odecls, (odecl - 1) * 3) }
            let new_start = obase + paged_get(ot, ob + 1) + shift
            let new_id = paged_len(t) / 8
            paged_push8(t, paged_get(ot, ob), new_start, paged_get(ot, ob + 2), new_fc, cc, paged_get(ot, ob + 5), paged_get(ot, ob + 6), 0)
            if (bsp == paged_len(built)) {
                paged_push(built, new_id)
            } else {
                paged_set(built, bsp, new_id)
            }
            bsp = bsp + 1
        }
    }
    if (paged_len(ef) / 2 > mc.get(17)) { mc.set(17, paged_len(ef) / 2) }
    return paged_get(built, bsp - 1)
}

fn p_try_reuse_graft(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, ginfo List<List<int>>, greuse List<List<int>>, gshift List<List<int>>, ot List<List<int>>, oef List<List<int>>, odecls List<List<int>>, rule int, field int) int {
    let ncand = paged_len(greuse) / 6
    if (ncand == 0) { return 0 }
    var cur_new = mc.get(0)
    if (mc.get(12) > 0) { cur_new = paged_get(pending, 0) }
    let old_idx = p_graft_old_index(ginfo, cur_new)
    if (old_idx < 0) { return 0 }
    var hit = -1
    var k = 0
    for (k < ncand) {
        let base = k * 6
        if (paged_get(greuse, base) == rule && paged_get(greuse, base + 1) == old_idx) {
            hit = k
            break
        }
        k = k + 1
    }
    if (hit < 0) { return 0 }
    let hbase = hit * 6
    let old_node = paged_get(greuse, hbase + 2)
    let old_origin = paged_get(greuse, hbase + 3)
    let tok_lo = paged_get(greuse, hbase + 4)
    let tok_hi = paged_get(greuse, hbase + 5)
    let ni = cur_new + tok_hi - tok_lo
    if (ni <= mc.get(0) || ni > mc.get(18)) { return 0 }
    if (cur_new < paged_get(ginfo, 3) && tok_hi > paged_get(ginfo, 3)) { return 0 }
    let shift = p_graft_shift_for(gshift, old_origin)
    let new_node = p_reuse_copy_subtree(t, ef, ot, oef, odecls, old_node, shift, mc)
    mc.set(0, ni)
    mc.set(12, 0)
    mc.set(1, tok_line(toks, ni - 1))
    let top = mc.get(9) - 1
    p_child_push(ef, fr, top, new_node, field, mc)
    let w = fg(fr, top, 10)
    fset(fr, top, 10, 0)
    if (w == 2) { mc.set(19, fg(fr, top, 9)) }
    if (w == 0 || w == 1 || w == 2) {
        fset(fr, top, 3, fg(fr, top, 3) + 1)
    } else {
        let mark = fg(fr, top, 8)
        if (mark >= 0) { mc.set(19, mark) }
        fset(fr, top, 15, 1)
    }
    fset(fr, top, 12, 1)
    mc.set(23, mc.get(23) + 1)
    return 1
}

fn p_push_rule(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, decls List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, saves List<int>, arule List<int>, ai List<int>, fm List<int>, ot List<List<int>>, oef List<List<int>>, odecls List<List<int>>, gcand List<List<int>>, greuse List<List<int>>, gshift List<List<int>>, ginfo List<List<int>>, rule int, field int) int {
    if (p_ar_left_rec(mc, arule, ai, rule)) {
        let save_off = p_save_capture(mc, pending, saves)
        let f = p_frame_push(mc, fr)
        fr.set(f * 40, 0)
        p_init_frame(fr, f, rule, field, save_off, 0, 0, 0, paged_len(t) / 8, mc.get(17))
        fr.set(f * 40 + 2, -1)
        return 0
    }
    var is_decl = 0
    if (mc.get(9) == 1) { is_decl = 1 }
    if (is_decl == 1) {
        if (paged_get(ginfo, 0) != 0 && fr.get(10) == 3) {
            if (p_try_decl_graft(toks, t, ef, decls, mc, pending, fr, ginfo, gcand, gshift, ot, oef, odecls, field) != 0) {
                mc.set(19, fr.get(8))
                return 0
            }
        }
    } else {
        if (rule != start_rule() && rule_is_reuse(rule) && paged_get(ginfo, 0) != 0) {
            if (p_try_reuse_graft(toks, t, ef, mc, pending, fr, ginfo, greuse, gshift, ot, oef, odecls, rule, field) != 0) {
                return 0
            }
        }
    }
    p_ar_push(mc, arule, ai, rule)
    var cover_from = 0
    if (mc.get(12) > 0) {
        cover_from = tok_start(toks, paged_get(pending, 0))
    } else {
        let i = mc.get(0)
        if (i < mc.get(18)) { cover_from = tok_start(toks, i) }
    }
    var fail_fast = -1
    var frozen = false
    if (mc.get(5) > 0 && mc.get(9) <= mc.get(5)) { frozen = true }
    if (!frozen) {
        let hit = p_memo_get(fm, rule, mc.get(0), mc.get(4), mc.get(2))
        if (hit >= 0) { fail_fast = hit }
    }
    let save_off = p_save_capture(mc, pending, saves)
    let f = p_frame_push(mc, fr)
    fr.set(f * 40, 0)
    p_init_frame(fr, f, rule, field, save_off, 1, is_decl, cover_from, paged_len(t) / 8, mc.get(17))
    fr.set(f * 40 + 20, fail_fast)
    return 0
}

fn p_push_pratt(mc List<int>, fr List<int>, saves List<int>, pending List<List<int>>, table int, field int) int {
    let save_off = p_save_capture(mc, pending, saves)
    let f = p_frame_push(mc, fr)
    fset(fr, f, 0, 1)
    p_init_frame(fr, f, 0, field, save_off, 0, 0, 0, 0, mc.get(17))
    fset(fr, f, 21, table)
    fset(fr, f, 22, 0)
    fset(fr, f, 23, -1)
    fset(fr, f, 24, 0)
    fset(fr, f, 25, 0)
    fset(fr, f, 26, 0)
    fset(fr, f, 28, 0)
    fset(fr, f, 29, 0)
    fset(fr, f, 30, 0)
    fset(fr, f, 31, 0)
    fset(fr, f, 32, 0)
    fset(fr, f, 33, 0)
    fset(fr, f, 34, 0)
    fset(fr, f, 35, 0)
    var parent = f - 1
    for (parent >= 0) {
        if (fg(fr, parent, 0) == 1) {
            fset(fr, f, 32, fg(fr, parent, 32) + fg(fr, parent, 33))
            fset(fr, f, 34, fg(fr, parent, 34) + fg(fr, parent, 35))
            return 0
        }
        parent = parent - 1
    }
    return 0
}

fn p_advance_alt(mc List<int>, pending List<List<int>>, fr List<int>, saves List<int>) int {
    let top = mc.get(9) - 1
    let base = top * 40
    let entry = fr.get(base + 6)
    p_save_restore(mc, pending, saves, entry)
    mc.set(19, entry + 7 + saves.get(entry + 6))
    fr.set(base + 5, 0)
    fr.set(base + 2, fr.get(base + 2) + 1)
    fr.set(base + 3, 0)
    return 0
}

fn p_end_list_step(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, top int) int {
    let ti = p_peek(toks, mc, pending)
    if (top == 0 && ti < 0 && mc.get(12) > 0) {
        p_flush_pending(mc, pending, toks, t, ef, fr, top)
    }
    fset(fr, top, 3, fg(fr, top, 3) + 1)
    return 0
}

fn p_root_failure_wrap(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, dmsg List<List<int>>) int {
    var kids = paged_new()
    var k = 0
    for (k < mc.get(12)) {
        paged_push(kids, p_alloc_leaf(toks, t, paged_get(pending, k), flag_trivia()))
        k = k + 1
    }
    mc.set(12, 0)
    var i = mc.get(0)
    for (i < mc.get(18)) {
        var extra = 0
        if (tok_trivia(toks, i)) { extra = flag_trivia() }
        paged_push(kids, p_alloc_leaf(toks, t, i, extra))
        i = i + 1
    }
    mc.set(0, mc.get(18))
    var end = 0
    if (mc.get(18) > 0) { end = tok_end(toks, mc.get(18) - 1) }
    let node = p_alloc_kids_paged(t, ef, kids, rule_kind(start_rule()), flag_error(), mc)
    p_diag(dmsg, 4, 0, 0, end)
    mc.set(9, 0)
    mc.set(7, node)
    return 0
}

fn p_complete_success(ef List<List<int>>, saves List<int>, mc List<int>, fr List<int>, node int, field int) int {
    let top = mc.get(9) - 1
    if (fr.get(top * 40 + 16) != 0) { mc.set(14, mc.get(14) - 1) }
    p_pop_frame(mc, fr, top)
    if (mc.get(9) == 0) {
        mc.set(7, node)
        return 0
    }
    let parent = mc.get(9) - 1
    let pbase = parent * 40
    p_child_push(ef, fr, parent, node, field, mc)
    let w = fr.get(pbase + 10)
    fr.set(pbase + 10, 0)
    if (w == 2) { mc.set(19, fr.get(pbase + 9)) }
    if (w == 0 || w == 1 || w == 2) {
        fr.set(pbase + 3, fr.get(pbase + 3) + 1)
        return 0
    }
    let mark = fr.get(pbase + 8)
    var no_progress = true
    if (mark >= 0) {
        if (saves.get(mark) != mc.get(0)) { no_progress = false }
        mc.set(19, mark)
    }
    if (no_progress) {
        fr.set(pbase + 3, fr.get(pbase + 3) + 1)
        return 0
    }
    fr.set(pbase + 15, 1)
    return 0
}

fn p_decl_relativize(t List<List<int>>, mc List<int>, node_start int, origin int, decls List<List<int>>, node int) int {
    var n = node_start
    let total = paged_len(t) / 8
    let ordinal = mc.get(13) + 1
    for (n < total) {
        let s = paged_get(t, n * 8 + 1)
        if (s >= origin) {
            paged_set(t, n * 8 + 1, s - origin)
        } else {
            paged_set(t, n * 8 + 1, 0)
        }
        paged_set(t, n * 8 + 7, ordinal)
        n = n + 1
    }
    let d = mc.get(13)
    if (d * 3 == paged_len(decls)) {
        paged_push2(decls, origin, node)
        paged_push(decls, node_start)
    } else {
        paged_set(decls, d * 3, origin)
        paged_set(decls, d * 3 + 1, node)
        paged_set(decls, d * 3 + 2, node_start)
    }
    mc.set(13, d + 1)
    return 0
}

fn p_handle_frame_success(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, decls List<List<int>>, mc List<int>, fr List<int>, saves List<int>) int {
    let top = mc.get(9) - 1
    let base = top * 40
    let rule = fr.get(base + 1)
    let field = fr.get(base + 27)
    let node_start = fr.get(base + 19)
    let is_decl = fr.get(base + 17)
    if (fr.get(base + 14) != 0) { mc.set(5, 0) }
    let node = p_alloc_node(t, ef, fr, top, rule_kind(rule), 0, 0, toks, mc)
    if (is_decl != 0) {
        mc.set(5, 0)
        p_decl_relativize(t, mc, node_start, fr.get(base + 18), decls, node)
    }
    p_complete_success(ef, saves, mc, fr, node, field)
    return 0
}

fn p_anc_consumed(mc List<int>, fr List<int>, saves List<int>, top int) bool {
    let cur_i = mc.get(0)
    let nf = mc.get(9)
    var k = 0
    for (k < nf) {
        if (k != top) {
            let kb = k * 40
            if (fr.get(kb) == 0 && cur_i > saves.get(fr.get(kb + 6))) { return true }
        }
        k = k + 1
    }
    return false
}

fn p_inside_list_item_attempt_with_items(mc List<int>, fr List<int>) bool {
    let nf = mc.get(9)
    if (nf < 2) { return false }
    let pbase = (nf - 2) * 40
    return fr.get(pbase) == 0 && fr.get(pbase + 15) != 0 && fr.get(pbase + 10) == 3
}

fn p_ctx_matches_hint(toks List<List<int>>, srcb List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, saves List<int>, hints List<List<int>>, c int) bool {
    let ti = p_peek(toks, mc, pending)
    if (ti < 0) { return false }
    let hit = p_ctx_matches(toks, srcb, mc, pending, c)
    if (!hit) {
        let tk = tok_token(toks, ti)
        let top = mc.get(9) - 1
        if ((par_tok_is_name_like(tk) || p_anc_consumed(mc, fr, saves, top)) && !p_inside_list_item_attempt_with_items(mc, fr)) {
            p_hint(hints, mc.get(9), tok_start(toks, ti), tok_end(toks, ti), 8, c)
        }
    }
    return hit
}

fn p_record_expect_hint(toks List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, top int, saves List<int>, hints List<List<int>>) int {
    let base = top * 40
    if (fr.get(base) == 1) { return 0 }
    let rule = fr.get(base + 1)
    if (!rule_has_expect(rule)) { return 0 }
    let alt_no = fr.get(base + 2)
    let step_idx = fr.get(base + 3)
    var started = mc.get(0) > saves.get(fr.get(base + 6))
    let alt = pr_alt_start(rule) + alt_no
    if (step_idx == 0 && pa_step_count(alt) > 0) {
        let si0 = pa_step_start(alt)
        if (ps_mtag(si0) == 3 && !started) { return 0 }
    }
    if (!started && p_anc_consumed(mc, fr, saves, top)) { started = true }
    if (!started) { return 0 }
    if (step_idx > 0 && step_idx < pa_step_count(alt)) {
        let si = pa_step_start(alt) + step_idx
        let dtag = ps_mtag(si)
        let prev = pa_step_start(alt) + step_idx - 1
        let prep = ps_rep(prev)
        if ((dtag == 0 || dtag == 4) && (prep == 3 || prep == 4) && fg(fr, top, 15) == 0) {
            return 0
        }
    }
    var s = 0
    var e = 0
    let ti = p_peek(toks, mc, pending)
    if (ti >= 0) {
        s = tok_start(toks, ti)
        e = tok_end(toks, ti)
    } else {
        if (mc.get(18) > 0) { e = tok_end(toks, mc.get(18) - 1) }
        s = e
    }
    p_hint(hints, mc.get(9), s, e, 9, rule)
    return 0
}

fn p_dispatch_child_failure(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, saves List<int>, child_consumed int, hints List<List<int>>) bool {
    let top = mc.get(9) - 1
    let base = top * 40
    if (fr.get(base) == 1) { return true }
    p_record_expect_hint(toks, mc, pending, fr, top, saves, hints)
    if (child_consumed != 0) { fr.set(base + 12, 1) }
    let w = fr.get(base + 10)
    fr.set(base + 10, 0)
    if (w == 0 || w == 1) {
        if (fr.get(base + 2) + 1 < pr_alt_count(fr.get(base + 1))) {
            p_advance_alt(mc, pending, fr, saves)
            return false
        }
        return true
    }
    if (w == 2) {
        let off = fr.get(base + 9)
        if (off < 0) {
            p_save_restore(mc, pending, saves, fr.get(base + 6))
        } else {
            p_save_restore(mc, pending, saves, off)
            mc.set(19, off)
        }
        fr.set(base + 3, fr.get(base + 3) + 1)
        return false
    }
    let off = fr.get(base + 8)
    if (off < 0) {
        p_save_restore(mc, pending, saves, fr.get(base + 6))
    } else {
        p_save_restore(mc, pending, saves, off)
        mc.set(19, off)
    }
    p_end_list_step(toks, t, ef, mc, pending, fr, top)
    return false
}

fn p_recover_decl(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, saves List<int>, rule int, field int, dmsg List<List<int>>) int {
    let top = mc.get(9) - 1
    let base_i = mc.get(0)
    mc.set(12, 0)
    var lead = paged_new()
    var k = base_i - 1
    for (k >= 0 && tok_trivia(toks, k)) {
        paged_push(lead, k)
        k = k - 1
    }
    var kids = paged_new()
    var bi = paged_len(lead) - 1
    for (bi >= 0) {
        paged_push(kids, p_alloc_leaf(toks, t, paged_get(lead, bi), flag_trivia()))
        bi = bi - 1
    }
    var ate = 0
    for (true) {
        let ti = p_peek(toks, mc, pending)
        if (ti < 0) { break }
        let tk = tok_token(toks, ti)
        var stop = false
        if (tk != -1) {
            if (par_in_sync(tk)) {
                stop = true
            } else {
                if (ate > 0 && first_set_has(rule, tk)) { stop = true }
            }
        }
        if (stop) { break }
        let clen_before = fg(fr, top, 5)
        if (p_consume(toks, t, ef, mc, pending, fr) < 0) { break }
        let clen_after = fg(fr, top, 5)
        let cstart_after = fg(fr, top, 4)
        var j = clen_before
        for (j < clen_after) {
            paged_push(kids, paged_get(ef, (cstart_after + j) * 2))
            j = j + 1
        }
        fset(fr, top, 5, clen_before)
        ate = ate + 1
    }
    var s0 = 0
    var e0 = 0
    if (paged_len(kids) == 0) {
        let ti = p_peek(toks, mc, pending)
        if (ti >= 0) { s0 = tok_start(toks, ti) }
        e0 = s0
    } else {
        s0 = paged_get(t, paged_get(kids, 0) * 8 + 1)
        let lastn = paged_get(kids, paged_len(kids) - 1)
        e0 = paged_get(t, lastn * 8 + 1) + paged_get(t, lastn * 8 + 2)
    }
    paged_push8(t, -2, s0, 0, 0, 0, rule_kind(rule), flag_missing(), 0)
    let miss = paged_len(t) / 8 - 1
    var kids2 = paged_new()
    paged_push(kids2, miss)
    var m = 0
    for (m < paged_len(kids)) {
        paged_push(kids2, paged_get(kids, m))
        m = m + 1
    }
    let node = p_alloc_kids_paged(t, ef, kids2, rule_kind(rule), flag_error(), mc)
    p_diag(dmsg, 2, rule, s0, e0)
    p_complete_success(ef, saves, mc, fr, node, field)
    return 0
}

fn p_handle_frame_failure(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, saves List<int>, hints List<List<int>>, dmsg List<List<int>>, fm List<int>) int {
    p_record_expect_hint(toks, mc, pending, fr, mc.get(9) - 1, saves, hints)
    for (true) {
        let top = mc.get(9) - 1
        let base = top * 40
        let rule = fr.get(base + 1)
        let frame_save = fr.get(base + 7)
        let consumed = fr.get(base + 12)
        var recover = false
        if (fr.get(base) == 0 && rule_is_recover(rule)) { recover = true }
        let field = fr.get(base + 27)
        let pushed_active = fr.get(base + 16)
        p_save_restore(mc, pending, saves, frame_save)
        if (recover && consumed != 0) {
            p_recover_decl(toks, t, ef, mc, pending, fr, saves, rule, field, dmsg)
            return 0
        }
        if (pushed_active != 0) {
            var frozen = false
            if (mc.get(5) > 0 && mc.get(9) <= mc.get(5)) { frozen = true }
            if (!frozen) { p_memo_put(fm, rule, mc.get(0), mc.get(4), mc.get(2), consumed) }
            mc.set(14, mc.get(14) - 1)
        }
        p_pop_frame(mc, fr, top)
        if (mc.get(9) == 0) {
            p_root_failure_wrap(toks, t, ef, mc, pending, dmsg)
            return 0
        }
        if (!p_dispatch_child_failure(toks, t, ef, mc, pending, fr, saves, consumed, hints)) {
            return 0
        }
    }
    return 0
}

fn p_fail_alt(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, saves List<int>, hints List<List<int>>, dmsg List<List<int>>, fm List<int>) int {
    let top = mc.get(9) - 1
    let base = top * 40
    let rule = fr.get(base + 1)
    let has_next = fr.get(base + 2) + 1 < pr_alt_count(rule)
    let committed = fr.get(base + 13) != 0
    var frozen = false
    if (mc.get(5) > 0 && mc.get(9) <= mc.get(5)) { frozen = true }
    if (has_next && !committed && !frozen) {
        p_advance_alt(mc, pending, fr, saves)
        return 0
    }
    p_handle_frame_failure(toks, t, ef, mc, pending, fr, saves, hints, dmsg, fm)
    return 0
}

fn p_consume_marked(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, si int, field int) int {
    let top = mc.get(9) - 1
    if (p_consume_same_line(toks, t, ef, mc, pending, fr, ps_same_line(si)) < 0) { return -1 }
    let base = top * 40
    let at = fr.get(base + 4) + fr.get(base + 5) - 1
    paged_set(ef, at * 2 + 1, field)
    let is_cut = ps_cut(si)
    if (is_cut) {
        fr.set(base + 13, 1)
        fr.set(base + 14, 1)
    }
    fr.set(base + 3, fr.get(base + 3) + 1)
    if (is_cut) { mc.set(5, mc.get(9)) }
    return 0
}

fn p_rule_once(toks List<List<int>>, srcb List<List<int>>, t List<List<int>>, ef List<List<int>>, decls List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, saves List<int>, arule List<int>, ai List<int>, hints List<List<int>>, dmsg List<List<int>>, fm List<int>, ot List<List<int>>, oef List<List<int>>, odecls List<List<int>>, gcand List<List<int>>, greuse List<List<int>>, gshift List<List<int>>, ginfo List<List<int>>, si int, field int) int {
    let mtag = ps_mtag(si)
    let aref = ps_aref(si)
    if (mtag == 0 || mtag == 4) {
        let ti = p_peek(toks, mc, pending)
        var ok = false
        if (ti >= 0) {
            var adj = true
            if (mtag == 4) {
                adj = mc.get(12) == 0 && ti > 0 && tok_end(toks, ti - 1) == tok_start(toks, ti)
            }
            if (adj && tok_token(toks, ti) == aref) { ok = true }
        }
        if (!ok) {
            if (mtag == 0 && ti >= 0 && mc.get(20) == 1) {
                let sl_ok = !(ps_same_line(si) && newline_significant() && mc.get(2) == 0 && tok_line(toks, ti) != mc.get(1))
                if (sl_ok && line_text_alternative(aref, tok_token(toks, ti))) {
                    mc.set(21, tok_start(toks, ti))
                    mc.set(22, aref)
                    mc.set(16, 0)
                    return 0
                }
            }
            p_fail_alt(toks, t, ef, mc, pending, fr, saves, hints, dmsg, fm)
            return 0
        }
        if (p_consume_marked(toks, t, ef, mc, pending, fr, si, field) < 0) {
            p_fail_alt(toks, t, ef, mc, pending, fr, saves, hints, dmsg, fm)
        }
        return 0
    }
    if (mtag == 3) {
        if (!p_ctx_matches_hint(toks, srcb, mc, pending, fr, saves, hints, aref)) {
            p_fail_alt(toks, t, ef, mc, pending, fr, saves, hints, dmsg, fm)
            return 0
        }
        if (p_consume_marked(toks, t, ef, mc, pending, fr, si, field) < 0) {
            p_fail_alt(toks, t, ef, mc, pending, fr, saves, hints, dmsg, fm)
        }
        return 0
    }
    if (mtag == 1) {
        if (ps_same_line(si)) { mc.set(4, 1) }
        fr.set((mc.get(9) - 1) * 40 + 10, 1)
        p_push_rule(toks, t, ef, decls, mc, pending, fr, saves, arule, ai, fm, ot, oef, odecls, gcand, greuse, gshift, ginfo, aref, field)
        return 0
    }
    if (aref >= n_pratt()) {
        p_fail_alt(toks, t, ef, mc, pending, fr, saves, hints, dmsg, fm)
        return 0
    }
    if (ps_same_line(si)) { mc.set(4, 1) }
    p_push_pratt(mc, fr, saves, pending, aref, field)
    return 0
}

fn p_rule_optional(toks List<List<int>>, srcb List<List<int>>, t List<List<int>>, ef List<List<int>>, decls List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, saves List<int>, arule List<int>, ai List<int>, hints List<List<int>>, dmsg List<List<int>>, fm List<int>, ot List<List<int>>, oef List<List<int>>, odecls List<List<int>>, gcand List<List<int>>, greuse List<List<int>>, gshift List<List<int>>, ginfo List<List<int>>, si int, field int) int {
    let top = mc.get(9) - 1
    let mtag = ps_mtag(si)
    let aref = ps_aref(si)
    if (mtag == 1 || mtag == 2) {
        let save_off = p_save_capture(mc, pending, saves)
        fset(fr, top, 10, 2)
        fset(fr, top, 9, save_off)
        if (mtag == 1) {
            p_push_rule(toks, t, ef, decls, mc, pending, fr, saves, arule, ai, fm, ot, oef, odecls, gcand, greuse, gshift, ginfo, aref, field)
        } else {
            if (ps_same_line(si)) { mc.set(4, 1) }
            p_push_pratt(mc, fr, saves, pending, aref, field)
        }
        return 0
    }
    var ok = false
    if (mtag == 0) {
        let ti = p_peek(toks, mc, pending)
        if (ti >= 0 && tok_token(toks, ti) == aref) { ok = true }
    } else {
        if (p_ctx_matches_hint(toks, srcb, mc, pending, fr, saves, hints, aref)) { ok = true }
    }
    if (!ok) {
        fset(fr, top, 3, fg(fr, top, 3) + 1)
        return 0
    }
    if (p_consume_same_line(toks, t, ef, mc, pending, fr, ps_same_line(si)) < 0) {
        p_fail_alt(toks, t, ef, mc, pending, fr, saves, hints, dmsg, fm)
        return 0
    }
    let at = fg(fr, top, 4) + fg(fr, top, 5) - 1
    paged_set(ef, at * 2 + 1, field)
    fset(fr, top, 3, fg(fr, top, 3) + 1)
    return 0
}

fn p_list_sep_and_gate(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, kind int, top int) int {
    var consumed_sep = false
    for (true) {
        let ti = p_peek(toks, mc, pending)
        if (ti < 0) { break }
        if (par_in_sep_consume(tok_token(toks, ti))) {
            if (p_consume(toks, t, ef, mc, pending, fr) < 0) { return -1 }
            consumed_sep = true
        } else {
            break
        }
    }
    if (kind == 2 && fg(fr, top, 15) != 0 && newline_significant() && mc.get(2) == 0 && !consumed_sep) {
        let ti = p_peek(toks, mc, pending)
        if (ti >= 0) {
            if (!par_in_stmt_end(tok_token(toks, ti)) && tok_line(toks, ti) <= mc.get(1)) {
                p_end_list_step(toks, t, ef, mc, pending, fr, top)
                return 1
            }
        }
    }
    return 0
}

fn p_root_garbage_skip(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, si int, rule int, step_idx int, dmsg List<List<int>>) bool {
    let ti = p_peek(toks, mc, pending)
    if (ti < 0) { return false }
    let top = mc.get(9) - 1
    let alt_no = fg(fr, top, 2)
    let tk = tok_token(toks, ti)
    if (p_atom_starts(si, tk) || p_cont_can_start(rule, alt_no, step_idx, tk)) {
        return false
    }
    var ate = 0
    for (true) {
        let ti2 = p_peek(toks, mc, pending)
        if (ti2 < 0) { break }
        let tk2 = tok_token(toks, ti2)
        if (p_atom_starts(si, tk2) || p_cont_can_start(rule, alt_no, step_idx, tk2)) {
            break
        }
        if (p_consume(toks, t, ef, mc, pending, fr) < 0) { break }
        let at = fg(fr, top, 4) + fg(fr, top, 5) - 1
        let ls = tok_start(toks, ti2)
        let le = tok_end(toks, ti2)
        var kids = List<int>.new()
        kids.push(paged_get(ef, at * 2))
        let node = p_alloc_kids(t, ef, kids, -1, flag_error(), mc)
        paged_set(ef, at * 2, node)
        p_diag(dmsg, 3, 0, ls, le)
        ate = ate + 1
    }
    if (ate > 0) {
        fset(fr, top, 15, 1)
    } else {
        p_end_list_step(toks, t, ef, mc, pending, fr, top)
    }
    return true
}

fn p_rule_list(toks List<List<int>>, srcb List<List<int>>, t List<List<int>>, ef List<List<int>>, decls List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, saves List<int>, arule List<int>, ai List<int>, hints List<List<int>>, dmsg List<List<int>>, fm List<int>, ot List<List<int>>, oef List<List<int>>, odecls List<List<int>>, gcand List<List<int>>, greuse List<List<int>>, gshift List<List<int>>, ginfo List<List<int>>, si int, field int, rule int, step_idx int) int {
    let top = mc.get(9) - 1
    let kind = ps_rep(si) - 2
    if (kind >= 1) {
        let gate_r = p_list_sep_and_gate(toks, t, ef, mc, pending, fr, kind, top)
        if (gate_r < 0) {
            p_fail_alt(toks, t, ef, mc, pending, fr, saves, hints, dmsg, fm)
            return 0
        }
        if (gate_r > 0) { return 0 }
    }
    if (mc.get(9) == 1 && p_root_garbage_skip(toks, t, ef, mc, pending, fr, si, rule, step_idx, dmsg)) {
        return 0
    }
    let mtag = ps_mtag(si)
    let aref = ps_aref(si)
    if (mtag == 1 || mtag == 2) {
        let save_off = p_save_capture(mc, pending, saves)
        fset(fr, top, 10, 3)
        fset(fr, top, 11, kind)
        fset(fr, top, 8, save_off)
        if (mtag == 1) {
            p_push_rule(toks, t, ef, decls, mc, pending, fr, saves, arule, ai, fm, ot, oef, odecls, gcand, greuse, gshift, ginfo, aref, field)
        } else {
            if (ps_same_line(si)) { mc.set(4, 1) }
            p_push_pratt(mc, fr, saves, pending, aref, field)
        }
        return 0
    }
    var ok = false
    if (mtag == 0) {
        let ti = p_peek(toks, mc, pending)
        if (ti >= 0 && tok_token(toks, ti) == aref) { ok = true }
    } else {
        if (p_ctx_matches_hint(toks, srcb, mc, pending, fr, saves, hints, aref)) { ok = true }
    }
    if (!ok) {
        p_end_list_step(toks, t, ef, mc, pending, fr, top)
        return 0
    }
    if (p_consume_same_line(toks, t, ef, mc, pending, fr, ps_same_line(si)) < 0) {
        p_fail_alt(toks, t, ef, mc, pending, fr, saves, hints, dmsg, fm)
        return 0
    }
    let at = fg(fr, top, 4) + fg(fr, top, 5) - 1
    paged_set(ef, at * 2 + 1, field)
    fset(fr, top, 15, 1)
    return 0
}

// Pratt engine
fn p_pops_push(pops List<List<int>>, at int, binding int, assoc int, leaf int, tk int, ts int, tl int) int {
    if (at * 6 == paged_len(pops)) {
        paged_push2(pops, binding, assoc)
        paged_push2(pops, leaf, tk)
        paged_push2(pops, ts, tl)
    } else {
        paged_set(pops, at * 6, binding)
        paged_set(pops, at * 6 + 1, assoc)
        paged_set(pops, at * 6 + 2, leaf)
        paged_set(pops, at * 6 + 3, tk)
        paged_set(pops, at * 6 + 4, ts)
        paged_set(pops, at * 6 + 5, tl)
    }
    return 0
}

fn p_reduce_one(fr List<int>, pvals List<List<int>>, pops List<List<int>>, t List<List<int>>, ef List<List<int>>, optriv List<List<int>>, top int, mc List<int>) int {
    let os = fg(fr, top, 34)
    let ol = fg(fr, top, 35)
    fset(fr, top, 35, ol - 1)
    let ob = (os + ol - 1) * 6
    let op_leaf = paged_get(pops, ob + 2)
    let op_tok = paged_get(pops, ob + 3)
    let ts = paged_get(pops, ob + 4)
    let tl = paged_get(pops, ob + 5)
    let vs = fg(fr, top, 32)
    let vl = fg(fr, top, 33)
    var rhs = -1
    var lhs = -1
    if (vl >= 2) {
        rhs = paged_get(pvals, vs + vl - 1)
        lhs = paged_get(pvals, vs + vl - 2)
        fset(fr, top, 33, vl - 2)
    } else {
        if (vl == 1) {
            lhs = paged_get(pvals, vs + vl - 1)
            fset(fr, top, 33, 0)
        }
    }
    let op_start = paged_get(t, op_leaf * 8 + 1)
    if (lhs < 0) {
        paged_push8(t, -2, op_start, 0, 0, 0, token_kind(op_tok), flag_missing(), 0)
        lhs = paged_len(t) / 8 - 1
    }
    if (rhs < 0) {
        paged_push8(t, -2, op_start, 0, 0, 0, token_kind(op_tok), flag_missing(), 0)
        rhs = paged_len(t) / 8 - 1
    }
    var kids = List<int>.new()
    kids.push(lhs)
    var k = 0
    for (k < tl) {
        kids.push(paged_get(optriv, ts + k))
        k = k + 1
    }
    kids.push(op_leaf)
    kids.push(rhs)
    let node = p_alloc_kids(t, ef, kids, token_kind(op_tok), 0, mc)
    let vs2 = fg(fr, top, 32)
    let vl2 = fg(fr, top, 33)
    if (vs2 + vl2 == paged_len(pvals)) {
        paged_push(pvals, node)
    } else {
        paged_set(pvals, vs2 + vl2, node)
    }
    fset(fr, top, 33, vl2 + 1)
    return 0
}

fn p_fail_pratt(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, saves List<int>, hints List<List<int>>, dmsg List<List<int>>) int {
    let failed = mc.get(9) - 1
    p_save_restore(mc, pending, saves, fg(fr, failed, 7))
    p_pop_frame(mc, fr, failed)
    for (true) {
        if (mc.get(9) == 0) {
            p_root_failure_wrap(toks, t, ef, mc, pending, dmsg)
            return 0
        }
        let top = mc.get(9) - 1
        if (p_dispatch_child_failure(toks, t, ef, mc, pending, fr, saves, 1, hints)) {
            let pushed_active = fg(fr, top, 16)
            p_save_restore(mc, pending, saves, fg(fr, top, 7))
            if (pushed_active != 0) { mc.set(14, mc.get(14) - 1) }
            p_pop_frame(mc, fr, top)
        } else {
            return 0
        }
    }
    return 0
}

fn p_finish_pratt(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, saves List<int>, pvals List<List<int>>, pops List<List<int>>, optriv List<List<int>>, hints List<List<int>>, dmsg List<List<int>>) int {
    let top = mc.get(9) - 1
    for (fg(fr, top, 35) > 0 && fg(fr, top, 33) >= 2) {
        p_reduce_one(fr, pvals, pops, t, ef, optriv, top, mc)
    }
    let vl = fg(fr, top, 33)
    if (vl == 0) {
        p_fail_pratt(toks, t, ef, mc, pending, fr, saves, hints, dmsg)
        return 0
    }
    let node = paged_get(pvals, fg(fr, top, 32) + vl - 1)
    fset(fr, top, 22, 4)
    fset(fr, top, 26, node)
    return 0
}

fn p_close_call(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, saves List<int>, pvals List<List<int>>, optriv List<List<int>>, hints List<List<int>>, dmsg List<List<int>>, callee int, open_leaf int, args_node int) int {
    let top = mc.get(9) - 1
    let table = fg(fr, top, 21)
    let close_tok = pp_cp_close(table)
    let ti = p_peek(toks, mc, pending)
    if (ti < 0 || tok_token(toks, ti) != close_tok) {
        p_fail_pratt(toks, t, ef, mc, pending, fr, saves, hints, dmsg)
        return 0
    }
    if (p_consume(toks, t, ef, mc, pending, fr) < 0) {
        p_fail_pratt(toks, t, ef, mc, pending, fr, saves, hints, dmsg)
        return 0
    }
    let cl = fg(fr, top, 5)
    let cs2 = fg(fr, top, 4)
    let close_leaf = paged_get(ef, (cs2 + cl - 1) * 2)
    var close_triv = paged_new()
    var k = 0
    for (k < cl - 1) {
        let n = paged_get(ef, (cs2 + k) * 2)
        if (args_node < 0 || n != args_node) { paged_push(close_triv, n) }
        k = k + 1
    }
    fset(fr, top, 5, 0)
    var kids = List<int>.new()
    kids.push(callee)
    k = 0
    for (k < fg(fr, top, 31)) {
        kids.push(paged_get(optriv, fg(fr, top, 30) + k))
        k = k + 1
    }
    kids.push(open_leaf)
    if (args_node >= 0) { kids.push(args_node) }
    k = 0
    for (k < paged_len(close_triv)) {
        kids.push(paged_get(close_triv, k))
        k = k + 1
    }
    kids.push(close_leaf)
    let node = p_alloc_kids(t, ef, kids, kind_call(), 0, mc)
    fset(fr, top, 29, 0)
    paged_set(pvals, fg(fr, top, 32) + fg(fr, top, 33) - 1, node)
    fset(fr, top, 22, 1)
    return 0
}

fn p_step_pratt(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, decls List<List<int>>, mc List<int>, pending List<List<int>>, fr List<int>, saves List<int>, pvals List<List<int>>, pops List<List<int>>, optriv List<List<int>>, arule List<int>, ai List<int>, hints List<List<int>>, dmsg List<List<int>>, fm List<int>, ot List<List<int>>, oef List<List<int>>, odecls List<List<int>>, gcand List<List<int>>, greuse List<List<int>>, gshift List<List<int>>, ginfo List<List<int>>) int {
    let top = mc.get(9) - 1
    let stage = fg(fr, top, 22)
    if (stage == 0) {
        var anchor = fg(fr, top, 23)
        if (mc.get(2) != 0 || !newline_significant()) { anchor = -1 }
        mc.set(3, anchor)
        fset(fr, top, 10, 1)
        fset(fr, top, 22, 1)
        fset(fr, top, 29, 0)
        p_push_rule(toks, t, ef, decls, mc, pending, fr, saves, arule, ai, fm, ot, oef, odecls, gcand, greuse, gshift, ginfo, pp_primary(fg(fr, top, 21)), no_field())
        return 0
    }
    if (stage == 1) {
        if (fg(fr, top, 28) != 0) {
            fset(fr, top, 28, 0)
            let cl = fg(fr, top, 5)
            let cs2 = fg(fr, top, 4)
            var tail = -1
            if (cl > 0) { tail = paged_get(ef, (cs2 + cl - 1) * 2) }
            fset(fr, top, 5, 0)
            let vs = fg(fr, top, 32)
            let vl = fg(fr, top, 33)
            var op = -1
            if (vl > 0) { op = paged_get(pvals, vs + vl - 1) }
            if (tail >= 0 && op >= 0 && paged_get(t, tail * 8 + 4) > 0) {
                var kids = List<int>.new()
                kids.push(op)
                kids.push(tail)
                let node = p_alloc_kids(t, ef, kids, kind_postfix(), 0, mc)
                paged_set(pvals, vs + vl - 1, node)
            } else {
                if (op >= 0) { fset(fr, top, 29, 1) }
            }
        }
        // bootstrap children -> pvals
        let cl = fg(fr, top, 5)
        let cs2 = fg(fr, top, 4)
        let vs = fg(fr, top, 32)
        var vl = fg(fr, top, 33)
        var k = 0
        for (k < cl) {
            let v = paged_get(ef, (cs2 + k) * 2)
            if (vs + vl == paged_len(pvals)) {
                paged_push(pvals, v)
            } else {
                paged_set(pvals, vs + vl, v)
            }
            vl = vl + 1
            k = k + 1
        }
        fset(fr, top, 33, vl)
        fset(fr, top, 5, 0)
        let ti = p_peek(toks, mc, pending)
        if (ti < 0) {
            p_finish_pratt(toks, t, ef, mc, pending, fr, saves, pvals, pops, optriv, hints, dmsg)
            return 0
        }
        let table = fg(fr, top, 21)
        let tk = tok_token(toks, ti)
        if (pp_has_cp(table) && tk == pp_cp_open(table)) {
            if (pp_cp_csl(table) && mc.get(2) == 0 && tok_line(toks, ti) != mc.get(1)) {
                p_finish_pratt(toks, t, ef, mc, pending, fr, saves, pvals, pops, optriv, hints, dmsg)
                return 0
            }
            if (vl == 0) {
                p_fail_pratt(toks, t, ef, mc, pending, fr, saves, hints, dmsg)
                return 0
            }
            let callee = paged_get(pvals, vs + vl - 1)
            if (p_consume(toks, t, ef, mc, pending, fr) < 0) {
                p_fail_pratt(toks, t, ef, mc, pending, fr, saves, hints, dmsg)
                return 0
            }
            let ocl = fg(fr, top, 5)
            let ocs = fg(fr, top, 4)
            let open_leaf = paged_get(ef, (ocs + ocl - 1) * 2)
            let ts = paged_len(optriv)
            k = 0
            for (k < ocl - 1) {
                paged_push(optriv, paged_get(ef, (ocs + k) * 2))
                k = k + 1
            }
            fset(fr, top, 5, 0)
            fset(fr, top, 24, callee)
            fset(fr, top, 25, open_leaf)
            fset(fr, top, 30, ts)
            fset(fr, top, 31, ocl - 1)
            let args_rule = pp_call_args(table)
            if (args_rule >= 0) {
                fset(fr, top, 22, 2)
                fset(fr, top, 10, 1)
                p_push_rule(toks, t, ef, decls, mc, pending, fr, saves, arule, ai, fm, ot, oef, odecls, gcand, greuse, gshift, ginfo, args_rule, no_field())
            } else {
                fset(fr, top, 22, 3)
            }
            return 0
        }
        let tail_rule = pp_postfix_tail(table)
        if (tail_rule >= 0 && fg(fr, top, 29) == 0 && tk >= 0 && first_set_has(tail_rule, tk)) {
            fset(fr, top, 28, 1)
            fset(fr, top, 10, 1)
            p_push_rule(toks, t, ef, decls, mc, pending, fr, saves, arule, ai, fm, ot, oef, odecls, gcand, greuse, gshift, ginfo, tail_rule, no_field())
            return 0
        }
        var b = -1
        if (tk >= 0) { b = p_op_find(tk, 0) }
        if (b < 0 || (newline_significant() && mc.get(2) == 0 && tok_line(toks, ti) > mc.get(1))) {
            p_finish_pratt(toks, t, ef, mc, pending, fr, saves, pvals, pops, optriv, hints, dmsg)
            return 0
        }
        for (fg(fr, top, 35) > 0) {
            let os = fg(fr, top, 34)
            let ol = fg(fr, top, 35)
            let tb = paged_get(pops, (os + ol - 1) * 6)
            let ta = paged_get(pops, (os + ol - 1) * 6 + 1)
            if ((ta == 0 && tb >= b) || (ta != 0 && tb > b)) {
                p_reduce_one(fr, pvals, pops, t, ef, optriv, top, mc)
            } else {
                break
            }
        }
        if (p_consume(toks, t, ef, mc, pending, fr) < 0) {
            p_fail_pratt(toks, t, ef, mc, pending, fr, saves, hints, dmsg)
            return 0
        }
        let ocl = fg(fr, top, 5)
        let ocs = fg(fr, top, 4)
        let op_leaf = paged_get(ef, (ocs + ocl - 1) * 2)
        let ts = paged_len(optriv)
        k = 0
        for (k < ocl - 1) {
            paged_push(optriv, paged_get(ef, (ocs + k) * 2))
            k = k + 1
        }
        fset(fr, top, 5, 0)
        let os = fg(fr, top, 34)
        let ol = fg(fr, top, 35)
        p_pops_push(pops, os + ol, b, p_op_find(tk, 1), op_leaf, tk, ts, ocl - 1)
        fset(fr, top, 35, ol + 1)
        fset(fr, top, 22, 0)
        if (p_op_find(tk, 2) != 0) {
            fset(fr, top, 23, -1)
        } else {
            fset(fr, top, 23, mc.get(1))
        }
        return 0
    }
    if (stage == 2) {
        let cl = fg(fr, top, 5)
        var args_node = -1
        if (cl > 0) { args_node = paged_get(ef, (fg(fr, top, 4) + cl - 1) * 2) }
        p_close_call(toks, t, ef, mc, pending, fr, saves, pvals, optriv, hints, dmsg, fg(fr, top, 24), fg(fr, top, 25), args_node)
        return 0
    }
    if (stage == 3) {
        p_close_call(toks, t, ef, mc, pending, fr, saves, pvals, optriv, hints, dmsg, fg(fr, top, 24), fg(fr, top, 25), -1)
        return 0
    }
    p_complete_success(ef, saves, mc, fr, fg(fr, top, 26), fg(fr, top, 27))
    return 0
}

fn p_merge_hints(hints List<List<int>>, dmsg List<List<int>>) int {
    let n = paged_len(hints) / 5
    var idx = paged_new()
    var i = 0
    for (i < n) {
        paged_push(idx, i)
        i = i + 1
    }
    var k = 1
    for (k < n) {
        let cur = paged_get(idx, k)
        let cd = paged_get(hints, cur * 5)
        var j = k - 1
        for (j >= 0 && paged_get(hints, paged_get(idx, j) * 5) < cd) {
            paged_set(idx, j + 1, paged_get(idx, j))
            j = j - 1
        }
        paged_set(idx, j + 1, cur)
        k = k + 1
    }
    var m = 0
    let dn = paged_len(dmsg) / 4
    for (m < n) {
        let hi = paged_get(idx, m)
        let s = paged_get(hints, hi * 5 + 1)
        let e = paged_get(hints, hi * 5 + 2)
        let kind = paged_get(hints, hi * 5 + 3)
        let param = paged_get(hints, hi * 5 + 4)
        var dup = false
        var q = 0
        for (q < dn) {
            if (paged_get(dmsg, q * 4 + 1) == s && paged_get(dmsg, q * 4 + 2) == e && paged_get(dmsg, q * 4) == kind && paged_get(dmsg, q * 4 + 3) == param) {
                dup = true
                break
            }
            q = q + 1
        }
        if (!dup) { p_diag(dmsg, kind, param, s, e) }
        m = m + 1
    }
    return 0
}

fn p_parse_finish(toks List<List<int>>, t List<List<int>>, ef List<List<int>>, mc List<int>, pending List<List<int>>, dmsg List<List<int>>, hints List<List<int>>) int {
    if (mc.get(7) < 0) { p_root_failure_wrap(toks, t, ef, mc, pending, dmsg) }
    let root = mc.get(7)
    var kids = paged_new()
    var pi = 0
    for (pi < mc.get(12)) {
        paged_push(kids, p_alloc_leaf(toks, t, paged_get(pending, pi), flag_trivia()))
        pi = pi + 1
    }
    mc.set(12, 0)
    if (mc.get(0) < mc.get(18)) {
        var tail_err = false
        var i = mc.get(0)
        for (i < mc.get(18)) {
            var extra = flag_error()
            if (tok_trivia(toks, i)) {
                extra = flag_trivia()
            } else {
                tail_err = true
            }
            paged_push(kids, p_alloc_leaf(toks, t, i, extra))
            i = i + 1
        }
        if (paged_len(kids) > 0) { p_diag(dmsg, 5, 0, 0, 0) }
        mc.set(0, mc.get(18))
        if (tail_err || paged_len(dmsg) > 0) { p_merge_hints(hints, dmsg) }
    }
    var k = 0
    for (k < paged_len(kids)) {
        paged_push2(ef, paged_get(kids, k), -1)
        paged_set(t, root * 8 + 4, paged_get(t, root * 8 + 4) + 1)
        k = k + 1
    }
    paged_set(t, root * 8 + 7, 0)
    return root
}

pub fn parse_tokens_with_reuse(toks List<List<int>>, srcb List<List<int>>, t List<List<int>>, ef List<List<int>>, decls List<List<int>>, dmsg List<List<int>>, ot List<List<int>>, oef List<List<int>>, odecls List<List<int>>, gcand List<List<int>>, greuse List<List<int>>, gshift List<List<int>>, ginfo List<List<int>>, budget_depth int, budget_work int, ntoks int, request List<int>) int {
    var mc = mk_mc(budget_depth, budget_work)
    mc.set(18, ntoks)
    mc.set(15, n_tokens())
    if (request.len() == 2) { mc.set(20, 1) }
    var pending = paged_new()
    var fr = List<int>.new()
    var saves = List<int>.new()
    var pvals = paged_new()
    var pops = paged_new()
    var optriv = paged_new()
    var arule = List<int>.new()
    var ai = List<int>.new()
    var hints = paged_new()
    var fm = mk_memo()
    p_push_rule(toks, t, ef, decls, mc, pending, fr, saves, arule, ai, fm, ot, oef, odecls, gcand, greuse, gshift, ginfo, start_rule(), no_field())
    for (mc.get(16) == 1) {
        if (mc.get(9) == 0) { break }
        let steps = mc.get(6) + 1
        mc.set(6, steps)
        if (steps > 32000000) {
            p_diag(dmsg, 99, 0, mc.get(0), mc.get(9))
            return -4
        }
        if (steps == 1 || steps % 128 == 0) {
            let mem = (paged_len(t) / 8) * 32 + paged_len(ef) * 4 + (paged_len(toks) / 5) * 32
            if (mem > mc.get(11)) { return -3 }
        }
        if (mc.get(9) > mc.get(10)) { return -2 }
        let top = mc.get(9) - 1
        if (fr.get(top * 40) == 1) {
            p_step_pratt(toks, t, ef, decls, mc, pending, fr, saves, pvals, pops, optriv, arule, ai, hints, dmsg, fm, ot, oef, odecls, gcand, greuse, gshift, ginfo)
        } else {
            let ff = fr.get(top * 40 + 20)
            if (ff >= 0) {
                fr.set(top * 40 + 12, ff)
                fr.set(top * 40 + 20, -1)
                p_handle_frame_failure(toks, t, ef, mc, pending, fr, saves, hints, dmsg, fm)
            } else {
                let cur_alt = fr.get(top * 40 + 2)
                if (cur_alt == -1) {
                    p_handle_frame_failure(toks, t, ef, mc, pending, fr, saves, hints, dmsg, fm)
                } else {
                    let rule = fr.get(top * 40 + 1)
                    let alt = pr_alt_start(rule) + cur_alt
                    let step_idx = fr.get(top * 40 + 3)
                    if (step_idx >= pa_step_count(alt)) {
                        p_handle_frame_success(toks, t, ef, decls, mc, fr, saves)
                    } else {
                        let si = pa_step_start(alt) + step_idx
                        let field = ps_field_p1(si) - 1
                        let rep = ps_rep(si)
                        if (rep == 0) {
                            p_rule_once(toks, srcb, t, ef, decls, mc, pending, fr, saves, arule, ai, hints, dmsg, fm, ot, oef, odecls, gcand, greuse, gshift, ginfo, si, field)
                        } else {
                            if (rep == 1) {
                                p_rule_optional(toks, srcb, t, ef, decls, mc, pending, fr, saves, arule, ai, hints, dmsg, fm, ot, oef, odecls, gcand, greuse, gshift, ginfo, si, field)
                            } else {
                                p_rule_list(toks, srcb, t, ef, decls, mc, pending, fr, saves, arule, ai, hints, dmsg, fm, ot, oef, odecls, gcand, greuse, gshift, ginfo, si, field, rule, step_idx)
                            }
                        }
                    }
                }
            }
        }
    }
    let lt_off = mc.get(21)
    if (lt_off >= 0) {
        request.set(0, lt_off)
        request.set(1, mc.get(22))
        return -1
    }
    p_parse_finish(toks, t, ef, mc, pending, dmsg, hints)
    if (paged_get(ginfo, 0) != 0) {
        paged_set(ginfo, 4, mc.get(8))
        paged_set(ginfo, 5, mc.get(23))
    }
    return mc.get(7)
}

pub fn parse_tokens_with_requests(toks List<List<int>>, srcb List<List<int>>, t List<List<int>>, ef List<List<int>>, decls List<List<int>>, dmsg List<List<int>>, ot List<List<int>>, oef List<List<int>>, odecls List<List<int>>, gcand List<List<int>>, gshift List<List<int>>, ginfo List<List<int>>, budget_depth int, budget_work int, ntoks int, request List<int>) int {
    return parse_tokens_with_reuse(toks, srcb, t, ef, decls, dmsg, ot, oef, odecls, gcand, paged_new(), gshift, ginfo, budget_depth, budget_work, ntoks, request)
}
"#,
    );
    out
}

// ============================================================================
// Module 5: aace_gen_ast.at (10-col AST, DomainRow, semantic_tree facade, AV entrypoints)
// ============================================================================

fn emit_ast_module(_program: &GrammarProgram, meta: &MetaHeader<'_>) -> String {
    let mut out = String::with_capacity(14_000);
    write_banner(&mut out, AACE_FILE_AST, meta);
    out.push_str(
        r#"use app.aace_frontend_rt.paged_new
use app.aace_frontend_rt.paged_len
use app.aace_frontend_rt.paged_get
use app.aace_frontend_rt.paged_set
use app.aace_frontend_rt.paged_push
use app.aace_frontend_rt.paged_push2
use app.aace_frontend_rt.paged_truncate
use app.aace_frontend_rt.str_to_bytes
use app.aace_frontend_rt.rt_str_to_paged_bytes
use app.aace_frontend_rt.rt_int_to_str
use app.aace_frontend_rt.rt_parse_int
use app.aace_frontend_rt.rt_hex_to_bytes
use app.aace_frontend_rt.join_rows
use app.aace_frontend_rt.identifier
use app.aace_frontend_rt.flag_trivia
use app.aace_frontend_rt.flag_generated
use app.aace_frontend_rt.format_text_flag
use app.aace_frontend_rt.nk
use app.aace_frontend_rt.nstart
use app.aace_frontend_rt.nlen
use app.aace_frontend_rt.nfc
use app.aace_frontend_rt.ncc
use app.aace_frontend_rt.nexpected
use app.aace_frontend_rt.nflags
use app.aace_frontend_rt.ndecl
use app.aace_frontend_rt.abs_range
use app.aace_frontend_rt.has_error_nodes
use app.aace_frontend_rt.assert_lossless
use app.aace_frontend_rt.cst_canonical
use app.aace_frontend_rt.page_elems
use app.aace_frontend_rt.host_page_elems
use app.aace_frontend_rt.paged_check_layout
use app.aace_frontend_rt.paged_from_host_checked
use app.aace_frontend_rt.paged_to_host_checked
use app.aace_frontend_rt.paged_utf8_valid
use app.aace_frontend_rt.paged_push_with
use app.aace_frontend_rt.paged_len_with
use app.aace_frontend_rt.paged_get_with
use app.aace_frontend_rt.decl_origin
use app.aace_frontend_rt.rt_validate_apg_header
use app.aace_frontend_rt.rt_fstr_normalize_formats
use app.aace_frontend_rt.rt_fstr_normalize_semantic_formats
use app.aace_frontend_rt.rt_fstr_format_resource
use app.aace_frontend_rt.rt_fstr_remap_format_nodes
use app.aace_gen_kinds.format_mode
use app.aace_gen_kinds.rule_kind_base
use app.aace_gen_kinds.token_kind_base
use app.aace_gen_kinds.n_rules
use app.aace_gen_kinds.rule_kind
use app.aace_gen_kinds.rule_name
use app.aace_gen_kinds.rule_expect
use app.aace_gen_kinds.rule_is_reuse
use app.aace_gen_kinds.ctx_spelling
use app.aace_gen_kinds.ctx_role
use app.aace_gen_kinds.is_domain_rule
use app.aace_gen_kinds.domain_role_id
use app.aace_gen_kinds.domain_role_name
use app.aace_gen_kinds.domain_role_of_rule
use app.aace_gen_kinds.n_domain_roles
use app.aace_gen_kinds.domain_map_hash
use app.aace_gen_kinds.ast_kind_name
use app.aace_gen_kinds.ast_kind_name_len
use app.aace_gen_kinds.ast_kind_is
use app.aace_gen_kinds.find_ast_kind
use app.aace_gen_kinds.field_name
use app.aace_gen_kinds.field_name_len
use app.aace_gen_kinds.field_name_is
use app.aace_gen_lexer.lex_all_in_slots
use app.aace_gen_lexer.has_line_text_alternatives
use app.aace_gen_lexer.indent_enabled
use app.aace_gen_lexer.tok_count
use app.aace_gen_lexer.tok_start
use app.aace_gen_lexer.tok_end
use app.aace_gen_lexer.tok_token
use app.aace_gen_lexer.tok_trivia
use app.aace_gen_lexer.incremental_lex_diags
use app.aace_gen_parser.parse_tokens_with_requests
use app.aace_gen_parser.parse_tokens_with_reuse

// Preorder 10-column flat AST row layout (exact parity with `aac/source/source_ast.at`).
pub fn ast_stride() int { return 10 }
pub fn ast_parent() int { return 0 }
pub fn ast_field() int { return 1 }
pub fn ast_kind() int { return 2 }
pub fn ast_flags() int { return 3 }
pub fn ast_start() int { return 4 }
pub fn ast_end() int { return 5 }
pub fn ast_source() int { return 6 }
pub fn ast_origin() int { return 7 }
pub fn ast_expected() int { return 8 }
pub fn ast_decl() int { return 9 }

fn ast_stack_write(stack List<List<int>>, depth int, node int, parent int, field int) int {
    let base = depth * 3
    if (base == paged_len(stack)) {
        paged_push2(stack, node, parent)
        paged_push(stack, field)
    } else {
        paged_set(stack, base, node)
        paged_set(stack, base + 1, parent)
        paged_set(stack, base + 2, field)
    }
    return 0
}

pub fn project_ast(t List<List<int>>, edges List<List<int>>, decls List<List<int>>, root int, size int, source_id int, origin_id int, out List<List<int>>) int {
    let total = paged_len(t) / 8
    var stack = paged_new()
    var range = paged_new()
    paged_push2(range, 0, 0)
    ast_stack_write(stack, 0, root, -1, -1)
    var depth = 1
    var visited = 0
    for (depth > 0) {
        depth = depth - 1
        let node = paged_get(stack, depth * 3)
        let parent = paged_get(stack, depth * 3 + 1)
        let field = paged_get(stack, depth * 3 + 2)
        visited = visited + 1
        if (node < 0 || node >= total || visited > total) { return -1 }
        let flags = nflags(t, node)
        if ((flags & flag_trivia()) == 0) {
            let decl = ndecl(t, node)
            if (decl < 0 || decl > paged_len(decls) / 3) { return -1 }
            abs_range(t, decls, node, range)
            let start = paged_get(range, 0)
            let end = paged_get(range, 1)
            if (start < 0 || end < start || end > size) { return -1 }
            let first = nfc(t, node)
            let count = ncc(t, node)
            if (first < 0 || count < 0 || first > paged_len(edges) / 2 - count) { return -1 }
            let index = paged_len(out) / 10
            paged_push2(out, parent, field)
            paged_push2(out, nk(t, node), flags)
            paged_push2(out, start, end)
            paged_push2(out, source_id, origin_id)
            paged_push2(out, nexpected(t, node), decl)
            var k = count - 1
            for (k >= 0) {
                let edge = (first + k) * 2
                ast_stack_write(stack, depth, paged_get(edges, edge), index, paged_get(edges, edge + 1))
                depth = depth + 1
                k = k - 1
            }
        }
    }
    return paged_len(out) / 10
}

// Contract constants exported for multi-module consumers (`PLAN-021`).
pub fn aace_frontend_contract_version() int { return 2 }
pub fn aace_max_source_bytes() int { return 524288 }
pub fn aace_max_list_elems() int { return 65536 }
pub fn aace_layout_page_elems() int { return page_elems() }
pub fn aace_host_page_elems() int { return host_page_elems() }

// Domain side-table extraction (legacy stride 4: [row, kind_id, start, end]).
pub fn extract_domain_rows(ast List<List<int>>, out List<List<int>>) int {
    let n = paged_len(ast) / 10
    var row = 0
    var count = 0
    for (row < n) {
        let base = row * 10
        let k = paged_get(ast, base + 2)
        if (k >= rule_kind_base() && is_domain_rule(k - rule_kind_base())) {
            paged_push2(out, row, k)
            paged_push2(out, paged_get(ast, base + 4), paged_get(ast, base + 5))
            count = count + 1
        }
        row = row + 1
    }
    return count
}

// Declarative domain role side-table extraction (stride 5: [row, kind_id, role_id, start, end]).
pub fn extract_domain_role_rows(ast List<List<int>>, out List<List<int>>) int {
    let n = paged_len(ast) / 10
    var row = 0
    var count = 0
    for (row < n) {
        let base = row * 10
        let k = paged_get(ast, base + 2)
        if (k >= rule_kind_base()) {
            let role_id = domain_role_id(k - rule_kind_base())
            if (role_id >= 0) {
                paged_push2(out, row, k)
                paged_push2(out, role_id, paged_get(ast, base + 4))
                paged_push(out, paged_get(ast, base + 5))
                count = count + 1
            }
        }
        row = row + 1
    }
    return count
}

pub fn domain_roles_canonical(drows List<List<int>>) Str {
    var rows = List<Str>.new()
    let total = paged_len(drows) / 5
    var i = 0
    for (i < total) {
        let b = i * 5
        let row_idx = paged_get(drows, b)
        let kind_id = paged_get(drows, b + 1)
        let role_id = paged_get(drows, b + 2)
        let st = paged_get(drows, b + 3)
        let en = paged_get(drows, b + 4)
        rows.push(rt_int_to_str(row_idx) + " " + ast_kind_name(kind_id) + " " + domain_role_name(role_id) + " " + rt_int_to_str(st) + ".." + rt_int_to_str(en) + "\n")
        i = i + 1
    }
    return join_rows(rows, rows.len())
}

pub fn ast_canonical(ast List<List<int>>) Str {
    var rows = List<Str>.new()
    rows.push("AST\n")
    var base = 0
    let total = paged_len(ast)
    for (base < total) {
        let p = rt_int_to_str(paged_get(ast, base))
        let f = paged_get(ast, base + 1)
        var fs = "_"
        if (f >= 0) { fs = field_name(f) }
        let k = ast_kind_name(paged_get(ast, base + 2))
        let fl = rt_int_to_str(paged_get(ast, base + 3))
        let s = rt_int_to_str(paged_get(ast, base + 4))
        let e = rt_int_to_str(paged_get(ast, base + 5))
        let sid = rt_int_to_str(paged_get(ast, base + 6))
        let oid = rt_int_to_str(paged_get(ast, base + 7))
        rows.push(p + " " + fs + " " + k + " " + s + ".." + e + " " + sid + " " + oid + " " + fl + "\n")
        base = base + 10
    }
    return join_rows(rows, rows.len())
}

// semantic_tree.at facade parity: exact 3-arg `project_format_text` matching `aac/syntax/syntax_fstr.at`.
// Captures layout: stride 3 [node_arena_offset, raw_start, raw_end].
// Sets `format_text_flag()` (16) without disturbing `flag_generated()` (8).
// Atomic: every capture is validated before any node is mutated.
pub fn project_format_text(nodes List<List<int>>, decls List<List<int>>, captures List<List<int>>) int {
    let n = paged_len(captures)
    if (n % 3 != 0) { return -1 }
    let node_len = paged_len(nodes)
    let decl_len = paged_len(decls)
    var at = 0
    for (at < n) {
        let node = paged_get(captures, at)
        let start = paged_get(captures, at + 1)
        let end = paged_get(captures, at + 2)
        if (node < 0 || node % 8 != 0 || node + 7 >= node_len || start < 0 || end < start) {
            return -1
        }
        let ordinal = paged_get(nodes, node + 7)
        if (ordinal < 0) { return -1 }
        var base = 0
        if (ordinal > 0) {
            let di = (ordinal - 1) * 3
            if (decl_len % 3 != 0 || di + 2 >= decl_len) { return -1 }
            base = decl_origin(decls, ordinal - 1)
        }
        if (start < base) { return -1 }
        at = at + 3
    }
    at = 0
    for (at < n) {
        let node = paged_get(captures, at)
        let start = paged_get(captures, at + 1)
        let end = paged_get(captures, at + 2)
        let ordinal = paged_get(nodes, node + 7)
        var base = 0
        if (ordinal > 0) { base = decl_origin(decls, ordinal - 1) }
        paged_set(nodes, node + 1, start - base)
        paged_set(nodes, node + 2, end - start)
        paged_set(nodes, node + 6, paged_get(nodes, node + 6) | format_text_flag())
        at = at + 3
    }
    return 0
}

// Standalone semantic admission matching `aac/semantics/semantic_tree.at::parse_semantic_source`.
// Returns row count (>= 0) on success, or negative stage code:
//   -3 = resource refusal (> 512 KiB or parser step/cap refusal)
//   -4 = malformed UTF-8
//   -7 = syntax error / error nodes
//   -8 = losslessness check failed
//   -9 = incompatible page layout (expected 256 internal / 32768 host) or non-empty output buffers
pub fn parse_semantic_source(src List<List<int>>, id int, origin int, rows List<List<int>>, diagnostic List<List<int>>, captures List<List<int>>) int {
    if (paged_check_layout(src, 256) != 0) { return -9 }
    if (rows.len() != 0 || diagnostic.len() != 0 || captures.len() != 0) { return -9 }
    let src_len = paged_len(src)
    if (src_len > 67108864 || src_len > 524288) { return -3 }
    if (!paged_utf8_valid(src)) { return -4 }
    var tree = paged_new()
    var edges = paged_new()
    var decls = paged_new()
    let root = parse_cst_for_semantics(src, tree, edges, decls, diagnostic, 1048576, 1073741824, captures)
    if (root == -4 || root == -5) { return -3 }
    if (root < 0) { return root }
    if (paged_len(diagnostic) != 0 || has_error_nodes(tree, edges, root)) { return -7 }
    if (assert_lossless(tree, edges, decls, root, src_len) != 0) { return -8 }
    if (project_format_text(tree, decls, captures) != 0) { return -1 }
    return project_ast(tree, edges, decls, root, src_len, id, origin, rows)
}

// Prove both 256-page outputs deliverable before either host buffer is
// written, so a late conversion failure can never leave rows without their
// captures. Diagnostics are not routed through here: they are published even
// on a strict refusal (see `parse_semantic_source_host`).
fn host_publish_checked(irows List<List<int>>, icaps List<List<int>>, rows List<List<int>>, captures List<List<int>>) int {
    if (rows.len() != 0 || captures.len() != 0) { return -1 }
    if (paged_check_layout(irows, 256) != 0 || paged_check_layout(icaps, 256) != 0) { return -1 }
    if (paged_to_host_checked(irows, rows) < 0) { return -1 }
    if (paged_to_host_checked(icaps, captures) < 0) {
        for (rows.len() > 0) {
            let _drop = rows.remove(rows.len() - 1)
        }
        return -1
    }
    return 0
}

// Host-facing semantic admission: accepts 32768-page source, returns 32768-page
// `rows` / `diagnostic` / `captures`. Both the input layout and every output
// buffer layout are checked; diagnostics are published even on a strict
// refusal so callers can report the original span, while `rows` and `captures`
// are published together or not at all.
pub fn parse_semantic_source_host(host_src List<List<int>>, id int, origin int, rows List<List<int>>, diagnostic List<List<int>>, captures List<List<int>>) int {
    if (paged_check_layout(host_src, 32768) != 0) { return -9 }
    if (rows.len() != 0 || diagnostic.len() != 0 || captures.len() != 0) { return -9 }
    var internal = paged_new()
    if (paged_from_host_checked(host_src, internal) < 0) { return -9 }
    var irows = paged_new()
    var idiag = paged_new()
    var icaps = paged_new()
    let rc = parse_semantic_source(internal, id, origin, irows, idiag, icaps)
    if (paged_to_host_checked(idiag, diagnostic) < 0) { return -9 }
    if (rc < 0) { return rc }
    if (host_publish_checked(irows, icaps, rows, captures) < 0) { return -9 }
    return rc
}

fn insert_lt_slot(slots List<List<int>>, at int, tok int) bool {
    let len = paged_len(slots)
    var lo = 0
    var hi = len / 2
    for (lo < hi) {
        let mid = lo + (hi - lo) / 2
        if (paged_get(slots, mid * 2) < at) { lo = mid + 1 } else { hi = mid }
    }
    let idx = lo * 2
    if (idx < len && paged_get(slots, idx) == at) { return false }
    paged_push2(slots, 0, 0)
    var i = len
    for (i > idx) {
        paged_set(slots, i, paged_get(slots, i - 2))
        paged_set(slots, i + 1, paged_get(slots, i - 1))
        i = i - 2
    }
    paged_set(slots, idx, at)
    paged_set(slots, idx + 1, tok)
    return true
}

fn ast_merge_lex_diags(lexd List<List<int>>, dmsg List<List<int>>) int {
    let n = paged_len(lexd) / 2
    var i = 0
    for (i < n) {
        paged_push2(dmsg, 12, paged_get(lexd, i * 2))
        paged_push2(dmsg, paged_get(lexd, i * 2 + 1), 0)
        i = i + 1
    }
    return 0
}

fn parse_with_tables(srcb List<List<int>>, t List<List<int>>, ef List<List<int>>, decls List<List<int>>, dmsg List<List<int>>, depth int, work int, toks_out List<List<int>>, lexd_out List<List<int>>) int {
    let contextual = has_line_text_alternatives()
    var slots = paged_new()
    var request = List<int>.new()
    if (contextual) {
        request.push(-1)
        request.push(-1)
    }
    let src_len = paged_len(srcb)
    var remaining = work
    for (remaining >= 0) {
        paged_truncate(toks_out, 0)
        paged_truncate(lexd_out, 0)
        paged_truncate(t, 0)
        paged_truncate(ef, 0)
        paged_truncate(decls, 0)
        paged_truncate(dmsg, 0)
        let _sc = lex_all_in_slots(srcb, -1, toks_out, lexd_out, slots, contextual)
        var cold = paged_new()
        paged_push(cold, 0)
        let root = parse_tokens_with_requests(toks_out, srcb, t, ef, decls, dmsg, paged_new(), paged_new(), paged_new(), paged_new(), paged_new(), cold, depth, work, tok_count(toks_out), request)
        if (!contextual || request.get(0) < 0) {
            ast_merge_lex_diags(lexd_out, dmsg)
            return root
        }
        let at = request.get(0)
        if (!insert_lt_slot(slots, at, request.get(1))) { return -6 }
        request.set(0, -1)
        if (src_len == 0) { return -3 }
        remaining = remaining - src_len
    }
    return -3
}

fn ast_has_open_brace(toks List<List<int>>, srcb List<List<int>>) bool {
    var braces = 0
    var i = 0
    for (i < tok_count(toks)) {
        let start = tok_start(toks, i)
        if (tok_end(toks, i) == start + 1 && tok_token(toks, i) >= 0 && !tok_trivia(toks, i)) {
            let c = paged_get(srcb, start)
            if (c == 123) { braces = braces + 1 }
            if (c == 125 && braces > 0) { braces = braces - 1 }
        }
        i = i + 1
    }
    return braces > 0
}

fn ast_add_format_eof(toks List<List<int>>, srcb List<List<int>>, length int, dmsg List<List<int>>) int {
    if (paged_len(dmsg) > 0 && ast_has_open_brace(toks, srcb)) {
        paged_push(dmsg, 11)
        paged_push(dmsg, length)
        paged_push(dmsg, length)
        paged_push(dmsg, 0)
    }
    return 0
}

// Shared format-normalizing parse matching `aac/syntax/syntax_frontend.at::parse_cst_internal`.
// `capture` selects semantic fragment capture (true) vs marks only (false).
fn ast_parse_formats(srcb List<List<int>>, t List<List<int>>, ef List<List<int>>, decls List<List<int>>, dmsg List<List<int>>, depth int, work int, captures List<List<int>>, capture bool) int {
    let mode = format_mode()
    var virtual = paged_new()
    var mapping = paged_new()
    var marks = paged_new()
    var fragments = paged_new()
    var prepared = 0
    if (capture) {
        prepared = rt_fstr_normalize_semantic_formats(srcb, paged_len(srcb), mode, work, virtual, mapping, marks, fragments)
    } else {
        prepared = rt_fstr_normalize_formats(srcb, paged_len(srcb), mode, work, virtual, mapping, marks)
    }
    if (prepared == rt_fstr_format_resource()) { return -3 }
    if (prepared <= 0) {
        var toks0 = paged_new()
        var lexd0 = paged_new()
        let root0 = parse_with_tables(srcb, t, ef, decls, dmsg, depth, work, toks0, lexd0)
        if (prepared < 0 && root0 >= 0) {
            let at = 0 - prepared - 1
            var end = at
            if (at < paged_len(srcb)) { end = at + 1 }
            paged_push(dmsg, 10)
            paged_push(dmsg, at)
            paged_push(dmsg, end)
            paged_push(dmsg, 0)
        }
        return root0
    }
    let extra = (paged_len(virtual) + paged_len(mapping) + paged_len(marks) + paged_len(fragments)) * 4
    if (extra > work) { return -3 }
    var toks = paged_new()
    var lexd = paged_new()
    let root = parse_with_tables(virtual, t, ef, decls, dmsg, depth, work - extra, toks, lexd)
    if (root >= 0) {
        ast_add_format_eof(toks, virtual, paged_len(virtual), dmsg)
        rt_fstr_remap_format_nodes(mapping, marks, t, ef, decls, dmsg, fragments, captures, root)
    }
    return root
}

pub fn parse_cst(srcb List<List<int>>, t List<List<int>>, ef List<List<int>>, decls List<List<int>>, dmsg List<List<int>>, depth int, work int) int {
    return ast_parse_formats(srcb, t, ef, decls, dmsg, depth, work, paged_new(), false)
}

pub fn parse_cst_for_semantics(srcb List<List<int>>, t List<List<int>>, ef List<List<int>>, decls List<List<int>>, dmsg List<List<int>>, depth int, work int, captures List<List<int>>) int {
    return ast_parse_formats(srcb, t, ef, decls, dmsg, depth, work, captures, true)
}

fn render_diags(dmsg List<List<int>>) Str {
    var rows = List<Str>.new()
    var i = 0
    let dn = paged_len(dmsg) / 4
    for (i < dn) {
        let kind = paged_get(dmsg, i * 4)
        let st = paged_get(dmsg, i * 4 + 1)
        let en = paged_get(dmsg, i * 4 + 2)
        let param = paged_get(dmsg, i * 4 + 3)
        var msg = ""
        if (kind == 2) { msg = "recovered at malformed `" + rule_name(param) + "`" }
        if (kind == 3) { msg = "skipped unexpected token at top level" }
        if (kind == 4) { msg = "root parse failed; partial error tree" }
        if (kind == 5) { msg = "trailing unparsed tokens" }
        if (kind == 6) { msg = "rule `" + rule_name(param) + "` recurses without consuming input (left recursion)" }
        if (kind == 7) { msg = "unknown rule #" + rt_int_to_str(param) }
        if (kind == 8) { msg = "expected `" + ctx_spelling(param) + "` at the declared `" + ctx_role(param) + "` slot" }
        if (kind == 9) { msg = "unexpected token in " + rule_expect(param) }
        if (kind == 10) { msg = "source.fstr-syntax malformed format string" }
        if (kind == 11) { msg = "expected `}` before end of source" }
        if (kind == 12) {
            rows.push("LEX " + rt_int_to_str(st) + ".." + rt_int_to_str(en) + "\n")
        } else {
            rows.push(rt_int_to_str(st) + ".." + rt_int_to_str(en) + " " + msg + "\n")
        }
        i = i + 1
    }
    return join_rows(rows, rows.len())
}

// ============================================================================
// AV text-entry verification endpoints (`av.text-entry.str/1`)
// ============================================================================

pub fn aace_parse_report(src str) Str {
    let srcb = rt_str_to_paged_bytes(src)
    var t = paged_new()
    var ef = paged_new()
    var decls = paged_new()
    var dmsg = paged_new()
    var toks = paged_new()
    var lexd = paged_new()
    let root = parse_with_tables(srcb, t, ef, decls, dmsg, 1048576, 67108864, toks, lexd)
    if (root < 0) {
        return "ERR " + rt_int_to_str(root) + "\n"
    }
    var loss = 0
    if (assert_lossless(t, ef, decls, root, paged_len(srcb)) == 0) { loss = 1 }
    return "CANON\n" + cst_canonical(t, ef, decls, root) + "DIAGS\n" + render_diags(dmsg) + "LOSSLESS " + rt_int_to_str(loss) + "\n"
}

pub fn aace_ast_report(src str) Str {
    let srcb = rt_str_to_paged_bytes(src)
    var t = paged_new()
    var ef = paged_new()
    var decls = paged_new()
    var dmsg = paged_new()
    var toks = paged_new()
    var lexd = paged_new()
    let root = parse_with_tables(srcb, t, ef, decls, dmsg, 1048576, 67108864, toks, lexd)
    if (root < 0) {
        return "ERR " + rt_int_to_str(root) + "\n"
    }
    var ast = paged_new()
    let nrows = project_ast(t, ef, decls, root, paged_len(srcb), 0, 0, ast)
    if (nrows < 0) { return "AST_ERR\n" }
    var dows = paged_new()
    let nd = extract_domain_rows(ast, dows)
    var rrows = paged_new()
    let nr = extract_domain_role_rows(ast, rrows)
    return ast_canonical(ast) + "DOMAINS " + rt_int_to_str(nd) + "\nDOMAIN_ROLES " + rt_int_to_str(nr) + "\n" + domain_roles_canonical(rrows)
}

// AV verification endpoint for the real format-capture path (`parse_semantic_source`
// returns captures + AST flags 8/16) and malformed-format diagnostics (kind 10/11).
pub fn aace_format_capture_report(src str) Str {
    let srcb = rt_str_to_paged_bytes(src)
    var rows = paged_new()
    var diag = paged_new()
    var captures = paged_new()
    let rc = parse_semantic_source(srcb, 0, 0, rows, diag, captures)
    var out = "RC " + rt_int_to_str(rc) + " ROWS " + rt_int_to_str(paged_len(rows) / 10) + " CAPS " + rt_int_to_str(paged_len(captures) / 3) + " DIAGS " + rt_int_to_str(paged_len(diag) / 4) + "\n"
    let cn = paged_len(captures) / 3
    var ci = 0
    for (ci < cn) {
        out = out + "CAP " + rt_int_to_str(paged_get(captures, ci * 3)) + " " + rt_int_to_str(paged_get(captures, ci * 3 + 1)) + ".." + rt_int_to_str(paged_get(captures, ci * 3 + 2)) + "\n"
        ci = ci + 1
    }
    out = out + "AST\n" + ast_canonical(rows)
    out = out + "DIAGDETAIL\n" + render_diags(diag)
    return out
}

// AV verification endpoint for cross-page 256/32768 conversion, layout checks, and UTF-8.
pub fn aace_cross_page_report(mode str) Str {
    var count = rt_parse_int(mode)
    if (count < 0) {
        // Negative-control mode: intentionally corrupted 256-page layout (short non-tail chunk).
        var bad = paged_new()
        var c0 = List<int>.new()
        c0.push(1)
        bad.push(c0.move)
        var c1 = List<int>.new()
        c1.push(2)
        bad.push(c1.move)
        var out = paged_new()
        let rc = paged_to_host_checked(bad, out)
        return "LAYOUT_ERR " + rt_int_to_str(rc) + "\n"
    }
    var src = paged_new()
    var cur = List<int>.new()
    var i = 0
    for (i < count) {
        cur.push(i % 127)
        if (cur.len() == 256) {
            src.push(cur.move)
            cur = List<int>.new()
        }
        i = i + 1
    }
    if (cur.len() > 0) {
        src.push(cur.move)
    }
    var host = paged_new()
    let n_host = paged_to_host_checked(src, host)
    var back = paged_new()
    let n_back = paged_from_host_checked(host, back)
    var ok = 1
    if (n_host != count || n_back != count || paged_len(back) != count) { ok = 0 }
    if (ok == 1) {
        let bp = back.len()
        var idx = 0
        var p = 0
        for (p < bp) {
            let clen = back.get(p).len()
            var j = 0
            for (j < clen) {
                if (back.get(p).get(j) != (idx % 127)) {
                    ok = 0
                    break
                }
                idx = idx + 1
                j = j + 1
            }
            if (ok == 0) { break }
            p = p + 1
        }
    }
    return "OK " + rt_int_to_str(ok) + " LEN " + rt_int_to_str(count) + " INT_PAGES " + rt_int_to_str(src.len()) + " HOST_PAGES " + rt_int_to_str(host.len()) + "\n"
}

// AV verification endpoint for `project_format_text`, `flag_generated` (8), `format_text_flag` (16).
pub fn aace_format_text_report(mode str) Str {
    var nodes = paged_new()
    // One synthetic CST node at offset 0: [kind=0, start=0, len=10, fc=0, cc=0, exp=0, flags=8, decl=1]
    paged_push2(nodes, 0, 0)
    paged_push2(nodes, 10, 0)
    paged_push2(nodes, 0, 0)
    paged_push2(nodes, flag_generated(), 1)
    var decls = paged_new()
    paged_push2(decls, 5, 0)
    paged_push(decls, 0)
    var captures = paged_new()
    if (mode == "bad_stride") {
        paged_push(captures, 0)
    } else if (mode == "bad_range") {
        paged_push2(captures, 0, 12)
        paged_push(captures, 8)
    } else if (mode == "bad_node") {
        paged_push2(captures, 99, 7)
        paged_push(captures, 11)
    } else {
        paged_push2(captures, 0, 7)
        paged_push(captures, 11)
    }
    let rc = project_format_text(nodes, decls, captures)
    if (rc != 0) {
        return "FMT_ERR " + rt_int_to_str(rc) + " GEN " + rt_int_to_str(flag_generated()) + " FMT " + rt_int_to_str(format_text_flag()) + "\n"
    }
    return "FMT_OK GEN " + rt_int_to_str(flag_generated()) + " FMT " + rt_int_to_str(format_text_flag()) + " START " + rt_int_to_str(paged_get(nodes, 1)) + " LEN " + rt_int_to_str(paged_get(nodes, 2)) + " FLAGS " + rt_int_to_str(paged_get(nodes, 6)) + "\n"
}

// AV verification endpoint for `parse_semantic_source` admission codes (-3/-4/-7/-8/-9).
pub fn aace_semantic_source_report(payload str) Str {
    var src = paged_new()
    if (payload == "BAD_UTF8") {
        paged_push(src, 255)
        paged_push(src, 254)
    } else if (payload == "OVER_512K") {
        // Build 524,289 bytes as 2,048 full 256-byte chunks + 1 trailing byte (no list clone).
        var pi = 0
        for (pi < 2048) {
            var ch = List<int>.new()
            var fi = 0
            for (fi < 256) {
                ch.push(32)
                fi = fi + 1
            }
            src.push(ch.move)
            pi = pi + 1
        }
        var last = List<int>.new()
        last.push(32)
        src.push(last.move)
    } else {
        src = rt_str_to_paged_bytes(payload)
    }
    var rows = paged_new()
    var diags = paged_new()
    var caps = paged_new()
    let rc = parse_semantic_source(src, 0, 0, rows, diags, caps)
    return "SEM " + rt_int_to_str(rc) + " DIAGS " + rt_int_to_str(paged_len(diags) / 4) + "\n"
}

// AV endpoint for `parse_semantic_source_host` (32768-in / 32768-out).
// Payload is a valid Auto source; prints rc, host row count, host diag count,
// capture count and whether all three host output buffers keep a 32768 layout.
pub fn aace_host_semantic_report(src str) Str {
    let internal = rt_str_to_paged_bytes(src)
    var host = paged_new()
    if (paged_to_host_checked(internal, host) < 0) { return "HOST_ERR -9\n" }
    var rows = paged_new()
    var diags = paged_new()
    var caps = paged_new()
    let rc = parse_semantic_source_host(host, 0, 0, rows, diags, caps)
    let ok_rows = paged_check_layout(rows, 32768)
    let ok_diags = paged_check_layout(diags, 32768)
    let ok_caps = paged_check_layout(caps, 32768)
    return "HOST rc=" + rt_int_to_str(rc) + " rows=" + rt_int_to_str(paged_len(rows) / 10) + " diags=" + rt_int_to_str(paged_len(diags) / 4) + " caps=" + rt_int_to_str(paged_len(caps) / 3) + " layout=" + rt_int_to_str(ok_rows + ok_diags + ok_caps)
}

fn host_same_elems(internal List<List<int>>, host List<List<int>>, host_page int) int {
    let n = paged_len(internal)
    if (n != paged_len_with(host, host_page)) { return 0 }
    var i = 0
    for (i < n) {
        if (paged_get(internal, i) != paged_get_with(host, host_page, i)) { return 0 }
        i = i + 1
    }
    return 1
}

// AV endpoint for host/internal output consistency: the same source through the
// internal 256-page entry and the host 32768-page entry, compared element by
// element, plus the host page layouts.
pub fn aace_host_semantic_dump(src str) Str {
    let internal = rt_str_to_paged_bytes(src)
    var irows = paged_new()
    var idiag = paged_new()
    var icaps = paged_new()
    let irc = parse_semantic_source(internal, 0, 0, irows, idiag, icaps)
    var host = paged_new()
    if (paged_to_host_checked(internal, host) < 0) { return "HOST_ERR -9\n" }
    var rows = paged_new()
    var diags = paged_new()
    var caps = paged_new()
    let hrc = parse_semantic_source_host(host, 0, 0, rows, diags, caps)
    return "DUMP irc=" + rt_int_to_str(irc) + " hrc=" + rt_int_to_str(hrc) + " rows=" + rt_int_to_str(paged_len(irows)) + " diags=" + rt_int_to_str(paged_len(idiag)) + " caps=" + rt_int_to_str(paged_len(icaps)) + " same=" + rt_int_to_str(host_same_elems(irows, rows, 32768)) + rt_int_to_str(host_same_elems(idiag, diags, 32768)) + rt_int_to_str(host_same_elems(icaps, caps, 32768)) + " layout=" + rt_int_to_str(paged_check_layout(rows, 32768)) + "," + rt_int_to_str(paged_check_layout(diags, 32768)) + "," + rt_int_to_str(paged_check_layout(caps, 32768)) + " hpages=" + rt_int_to_str(rows.len()) + "," + rt_int_to_str(diags.len()) + "," + rt_int_to_str(caps.len()) + "\n"
}

// AV endpoint for the host output boundary: the real publish path fed with an
// internally malformed 256-page list for one output and a good one for the other.
pub fn aace_host_publish_neg(mode str) Str {
    var irows = paged_new()
    var icaps = paged_new()
    var i = 0
    for (i < 300) {
        paged_push(irows, i)
        paged_push(icaps, i)
        i = i + 1
    }
    if (mode == "bad_caps") {
        icaps = paged_new()
        for (i < 256) {
            paged_push(icaps, i)
            i = i + 1
        }
        var mid = List<int>.new()
        mid.push(1)
        icaps.push(mid.move)
        var tail = List<int>.new()
        tail.push(2)
        icaps.push(tail.move)
    }
    if (mode == "bad_rows") {
        irows = paged_new()
        for (i < 256) {
            paged_push(irows, i)
            i = i + 1
        }
        var rmid = List<int>.new()
        rmid.push(1)
        irows.push(rmid.move)
        var rtail = List<int>.new()
        rtail.push(2)
        irows.push(rtail.move)
    }
    var rows = paged_new()
    var caps = paged_new()
    if (mode == "prepopulated_rows") { paged_push(rows, 1) }
    if (mode == "prepopulated_caps") { paged_push(caps, 1) }
    let rc = host_publish_checked(irows, icaps, rows, caps)
    return "PUB " + rt_int_to_str(rc) + " ROWS " + rt_int_to_str(paged_len(rows)) + " CAPS " + rt_int_to_str(paged_len(caps)) + " PAGES " + rt_int_to_str(rows.len()) + "+" + rt_int_to_str(caps.len()) + "\n"
}

// AV endpoint for host-path refusals: bad layout, pre-populated outputs, bad source.
pub fn aace_host_semantic_neg(mode str) Str {
    var host = paged_new()
    var rows = paged_new()
    var diags = paged_new()
    var caps = paged_new()
    if (mode == "prepopulated") {
        paged_push(rows, 1)
        var src = paged_new()
        let rc = parse_semantic_source_host(src, 0, 0, rows, diags, caps)
        return "NEG " + rt_int_to_str(rc) + " ROWS " + rt_int_to_str(paged_len(rows)) + "\n"
    }
    if (mode == "bad_layout") {
        var c0 = List<int>.new()
        c0.push(1)
        host.push(c0.move)
        var c1 = List<int>.new()
        c1.push(2)
        host.push(c1.move)
        let rc = parse_semantic_source_host(host, 0, 0, rows, diags, caps)
        return "NEG " + rt_int_to_str(rc) + "\n"
    }
    let internal = rt_str_to_paged_bytes("fn main() int { return 1")
    if (paged_to_host_checked(internal, host) < 0) { return "NEG -9\n" }
    let rc = parse_semantic_source_host(host, 0, 0, rows, diags, caps)
    return "NEG " + rt_int_to_str(rc) + " DIAGS " + rt_int_to_str(paged_len(diags) / 4) + " LAYOUT " + rt_int_to_str(paged_check_layout(diags, 32768)) + "\n"
}

// AV endpoint for internal `parse_semantic_source` layout / non-empty-buffer guards.
pub fn aace_semantic_source_neg(mode str) Str {
    var rows = paged_new()
    var diags = paged_new()
    var caps = paged_new()
    if (mode == "prepopulated_rows") {
        paged_push(rows, 1)
        let rc = parse_semantic_source(paged_new(), 0, 0, rows, diags, caps)
        return "NEG " + rt_int_to_str(rc) + " ROWS " + rt_int_to_str(paged_len(rows)) + "\n"
    }
    if (mode == "prepopulated_diag") {
        paged_push(diags, 1)
        let rc = parse_semantic_source(paged_new(), 0, 0, rows, diags, caps)
        return "NEG " + rt_int_to_str(rc) + " DIAGS " + rt_int_to_str(paged_len(diags)) + "\n"
    }
    if (mode == "prepopulated_caps") {
        paged_push(caps, 1)
        let rc = parse_semantic_source(paged_new(), 0, 0, rows, diags, caps)
        return "NEG " + rt_int_to_str(rc) + " CAPS " + rt_int_to_str(paged_len(caps)) + "\n"
    }
    // Two short non-tail chunks: internal layout must be 256, so -9.
    var bad = paged_new()
    var c0 = List<int>.new()
    c0.push(102)
    bad.push(c0.move)
    var c1 = List<int>.new()
    c1.push(110)
    bad.push(c1.move)
    let rc = parse_semantic_source(bad, 0, 0, rows, diags, caps)
    return "NEG " + rt_int_to_str(rc) + "\n"
}

// AV endpoint for direct `parse_cst` (capture=false) lexer diagnostic retention.
pub fn aace_parse_cst_report(src str) Str {
    let srcb = rt_str_to_paged_bytes(src)
    var t = paged_new()
    var ef = paged_new()
    var decls = paged_new()
    var dmsg = paged_new()
    let root = parse_cst(srcb, t, ef, decls, dmsg, 1048576, 67108864)
    if (root < 0) { return "CST_ERR " + rt_int_to_str(root) + "\n" }
    var lex_rows = 0
    let dn = paged_len(dmsg) / 4
    var i = 0
    for (i < dn) {
        if (paged_get(dmsg, i * 4) == 12) { lex_rows = lex_rows + 1 }
        i = i + 1
    }
    return "CST_OK lex_rows=" + rt_int_to_str(lex_rows) + "\n" + render_diags(dmsg)
}

// AV endpoint for `project_format_text` atomic validation (ordinal < 0).
pub fn aace_format_atomic_report(mode str) Str {
    var nodes = paged_new()
    // node 0: [kind=0, start=0, len=10, fc=0, cc=0, exp=0, flags=8, decl=1]
    paged_push2(nodes, 0, 0)
    paged_push2(nodes, 10, 0)
    paged_push2(nodes, 0, 0)
    paged_push2(nodes, flag_generated(), 1)
    // node 1: [kind=0, start=0, len=4, fc=0, cc=0, exp=0, flags=8, decl=ord]
    var ord = 1
    if (mode == "ordinal_neg") { ord = -1 }
    paged_push2(nodes, 0, 0)
    paged_push2(nodes, 4, 0)
    paged_push2(nodes, 0, 0)
    paged_push2(nodes, flag_generated(), ord)
    var decls = paged_new()
    paged_push2(decls, 5, 0)
    paged_push(decls, 0)
    var captures = paged_new()
    // capture for node 0 (arena offset 0), then node 1 (arena offset 8)
    paged_push2(captures, 0, 7)
    paged_push(captures, 11)
    paged_push2(captures, 8, 7)
    paged_push(captures, 11)
    let rc = project_format_text(nodes, decls, captures)
    // Atomicity: when rc != 0, node 0 must remain unmodified.
    return "FMT_ATOMIC rc=" + rt_int_to_str(rc) + " s0=" + rt_int_to_str(paged_get(nodes, 1)) + " l0=" + rt_int_to_str(paged_get(nodes, 2)) + " f0=" + rt_int_to_str(paged_get(nodes, 6)) + " s1=" + rt_int_to_str(paged_get(nodes, 9)) + " l1=" + rt_int_to_str(paged_get(nodes, 10)) + " f1=" + rt_int_to_str(paged_get(nodes, 14)) + "\n"
}

// AV endpoint for `paged_push_with` page-size and existing-layout guards.
pub fn aace_paged_push_with_report(mode str) Str {
    var p = paged_new()
    var page = 4
    if (mode == "page_zero") {
        return "PPW " + rt_int_to_str(paged_push_with(p, 0, 9)) + " LEN " + rt_int_to_str(paged_len_with(p, 4)) + "\n"
    }
    if (mode == "page_huge") {
        return "PPW " + rt_int_to_str(paged_push_with(p, 65537, 9)) + "\n"
    }
    if (mode == "bad_layout") {
        // short non-tail chunk (len 2) followed by another chunk -> invalid
        var c0 = List<int>.new()
        c0.push(1)
        c0.push(2)
        p.push(c0.move)
        var c1 = List<int>.new()
        c1.push(3)
        p.push(c1.move)
        return "PPW " + rt_int_to_str(paged_push_with(p, 4, 9)) + "\n"
    }
    if (mode == "chunk_too_big") {
        // existing chunk longer than requested page -> invalid
        var c0 = List<int>.new()
        var i = 0
        for (i < 5) {
            c0.push(1)
            i = i + 1
        }
        p.push(c0.move)
        return "PPW " + rt_int_to_str(paged_push_with(p, 4, 9)) + "\n"
    }
    // Valid: fill page capacity 4 then auto-open the next page.
    var k = 0
    for (k < 6) {
        let rc = paged_push_with(p, 4, k)
        if (rc != 0) { return "PPW_VALID_FAIL " + rt_int_to_str(rc) + "\n" }
        k = k + 1
    }
    return "PPW_OK len=" + rt_int_to_str(paged_len_with(p, 4)) + " pages=" + rt_int_to_str(p.len()) + " last=" + rt_int_to_str(p.get(p.len() - 1).len()) + " v5=" + rt_int_to_str(paged_get_with(p, 4, 5)) + "\n"
}

fn b2i(b bool) int {
    if (b) { return 1 }
    return 0
}

// AV endpoint for non-ASCII inputs to `rt_parse_int`, `rt_hex_to_bytes`, `identifier`.
pub fn aace_nonascii_report(mode str) Str {
    if (mode == "parse_int") {
        return "PI_CN=" + rt_int_to_str(rt_parse_int("中文")) + " PI_EMOJI=" + rt_int_to_str(rt_parse_int("😀")) + " PI_OK=" + rt_int_to_str(rt_parse_int("42")) + " PI_NEG=" + rt_int_to_str(rt_parse_int("-5")) + " PI_MIX=" + rt_int_to_str(rt_parse_int("12中")) + "\n"
    }
    if (mode == "hex") {
        let b1 = rt_hex_to_bytes("中文")
        let b2 = rt_hex_to_bytes("😀")
        let b3 = rt_hex_to_bytes("4142")
        return "HX_CN=" + rt_int_to_str(b1.len()) + " HX_EMOJI=" + rt_int_to_str(b2.len()) + " HX_OK=" + rt_int_to_str(b3.len()) + " HX_B0=" + rt_int_to_str(b3.get(0)) + " HX_B1=" + rt_int_to_str(b3.get(1)) + "\n"
    }
    if (mode == "identifier") {
        return "ID_CN=" + rt_int_to_str(b2i(identifier("中文"))) + " ID_EMOJI=" + rt_int_to_str(b2i(identifier("😀"))) + " ID_OK=" + rt_int_to_str(b2i(identifier("abc_1"))) + " ID_MIX=" + rt_int_to_str(b2i(identifier("a中"))) + " ID_EMPTY=" + rt_int_to_str(b2i(identifier(""))) + "\n"
    }
    // APG hex path: non-ASCII strings must report `APG -1` (zero StrIndex trap).
    let r1 = aace_apg_validate_report("中文")
    let r2 = aace_apg_validate_report("😀")
    let r3 = aace_apg_validate_report("4e47")
    let r4 = aace_apg_validate_report("00000000000000000000000000000000000000000000000000000000000000000000000000000000")
    return "APG_CN=" + r1 + "APG_EMOJI=" + r2 + "APG_TRUNC=" + r3 + "APG_BADMAGIC=" + r4
}

fn inc_find_tok_range(toks List<List<int>>, start int, end int, out List<int>) int {
    let nt = tok_count(toks)
    var lo = 0
    for (lo < nt && tok_end(toks, lo) <= start) { lo = lo + 1 }
    var hi = lo
    for (hi < nt && tok_start(toks, hi) < end) { hi = hi + 1 }
    out.set(0, lo)
    out.set(1, hi)
    return 0
}

fn inc_collect_reuse_cands(t List<List<int>>, ef List<List<int>>, decls List<List<int>>, toks List<List<int>>, root int, out List<List<int>>) int {
    var stack = paged_new()
    var rng = paged_new()
    paged_push2(rng, 0, 0)
    var tr = List<int>.new()
    tr.push(0)
    tr.push(0)
    paged_push(stack, root)
    var sp = 1
    for (sp > 0) {
        sp = sp - 1
        let node = paged_get(stack, sp)
        let k = nk(t, node)
        if (node != root && k >= rule_kind_base() && rule_is_reuse(k - rule_kind_base()) && !has_error_nodes(t, ef, node)) {
            abs_range(t, decls, node, rng)
            let s = paged_get(rng, 0)
            let e = paged_get(rng, 1)
            if (e > s) {
                inc_find_tok_range(toks, s, e, tr)
                if (tr.get(1) > tr.get(0)) {
                    let origin = s
                    paged_push2(out, k - rule_kind_base(), tr.get(0))
                    paged_push2(out, node, origin)
                    paged_push2(out, tr.get(0), tr.get(1))
                }
            }
        }
        let cc = ncc(t, node)
        let fc = nfc(t, node)
        var c = cc - 1
        for (c >= 0) {
            let cn = paged_get(ef, (fc + c) * 2)
            if (sp == paged_len(stack)) {
                paged_push(stack, cn)
            } else {
                paged_set(stack, sp, cn)
            }
            sp = sp + 1
            c = c - 1
        }
    }
    return 0
}

// Payload format (all header numbers are UTF-8 byte offsets/lengths):
//   "<start>|<end>|<insert_bytes>|<old_bytes>\n<old_src><insert_text>"
// Every slicing and splice below stays in the same byte domain as the parser's
// token/tree offsets, so CJK/emoji inputs never mix scalar indices with UTF-8
// byte offsets.
fn inc_slice_bytes(src List<List<int>>, lo int, hi int, out List<List<int>>) int {
    var i = lo
    for (i < hi) {
        paged_push(out, paged_get(src, i))
        i = i + 1
    }
    return 0
}

// Non-negative decimal field. `limit` is the payload byte count: a field can
// never name an offset or length past it, so the value is refused by
// subtraction before the multiply-add can overflow. Zeros and leading zeros
// stay legal.
fn inc_parse_header_int(src List<List<int>>, lo int, hi int, limit int) int {
    if (lo >= hi) { return -1 }
    var i = lo
    var acc = 0
    for (i < hi) {
        let c = paged_get(src, i)
        if (c < 48 || c > 57) { return -1 }
        if (acc > (limit - (c - 48)) / 10) { return -1 }
        acc = acc * 10 + (c - 48)
        i = i + 1
    }
    return acc
}

fn inc_copy_elems(src List<List<int>>, out List<List<int>>) int {
    let n = paged_len(src)
    var i = 0
    for (i < n) {
        paged_push(out, paged_get(src, i))
        i = i + 1
    }
    return n
}

// Shared incremental-vs-fresh comparison. Fills `idiags` / `fdiags` with the raw
// diagnostic quadruples of both parses and `meta` with [fallback, matched,
// reused_decls, reused_containers] (matched is -1 when the splice fell back).
fn inc_compare_report(payload str, idiags List<List<int>>, fdiags List<List<int>>, meta List<int>) Str {
    let pb = rt_str_to_paged_bytes(payload)
    let n = paged_len(pb)
    var nl = -1
    var i = 0
    for (i < n) {
        if (paged_get(pb, i) == 10) {
            nl = i
            break
        }
        i = i + 1
    }
    if (nl < 0) { return "BAD_PAYLOAD\n" }
    var pipes = List<int>.new()
    i = 0
    for (i < nl) {
        if (paged_get(pb, i) == 124) { pipes.push(i) }
        i = i + 1
    }
    if (pipes.len() != 3) { return "BAD_HEADER\n" }
    let e_start = inc_parse_header_int(pb, 0, pipes.get(0), n)
    let e_end = inc_parse_header_int(pb, pipes.get(0) + 1, pipes.get(1), n)
    let ins_len = inc_parse_header_int(pb, pipes.get(1) + 1, pipes.get(2), n)
    let old_len = inc_parse_header_int(pb, pipes.get(2) + 1, nl, n)
    if (e_start < 0 || e_end < e_start || ins_len < 0 || old_len < e_end) {
        return "BAD_BOUNDS\n"
    }
    if (nl + 1 + old_len + ins_len != n) { return "BAD_BOUNDS\n" }
    let old_b = paged_new()
    inc_slice_bytes(pb, nl + 1, nl + 1 + old_len, old_b)
    let new_b = paged_new()
    inc_slice_bytes(pb, nl + 1, nl + 1 + e_start, new_b)
    inc_slice_bytes(pb, nl + 1 + old_len, n, new_b)
    inc_slice_bytes(pb, nl + 1 + e_end, nl + 1 + old_len, new_b)
    let delta = ins_len - (e_end - e_start)

    var ot = paged_new()
    var oef = paged_new()
    var odecls = paged_new()
    var odmsg = paged_new()
    var old_toks = paged_new()
    var old_lexd = paged_new()
    let oroot = parse_with_tables(old_b, ot, oef, odecls, odmsg, 1048576, 67108864, old_toks, old_lexd)

    var ft = paged_new()
    var fef = paged_new()
    var fdecls = paged_new()
    var fdmsg = paged_new()
    var ftoks = paged_new()
    var flexd = paged_new()
    let froot = parse_with_tables(new_b, ft, fef, fdecls, fdmsg, 1048576, 67108864, ftoks, flexd)
    if (oroot < 0 || froot < 0) { return "PARSE_ERR\n" }
    let fresh_canon = cst_canonical(ft, fef, fdecls, froot)
    let fresh_diags = render_diags(fdmsg)
    inc_copy_elems(fdmsg, fdiags)

    var inc_toks = paged_new()
    var splice = paged_new()
    var inc_lexd = paged_new()
    let inc_ok = incremental_lex_diags(old_toks, old_lexd, new_b, paged_len(new_b), e_start, e_end, delta, inc_toks, inc_lexd, splice)
    let fb = paged_get(splice, 1)
    if (inc_ok == 0) {
        meta.push(fb)
        meta.push(-1)
        meta.push(0)
        meta.push(0)
        return "MATCH 1 REUSED_DECLS 0 REUSED_CONTAINERS 0 FALLBACK " + rt_int_to_str(fb) + "\n"
    }

    let new_base = paged_get(splice, 3)
    let old_base = paged_get(splice, 4)
    let prefix_len = paged_get(splice, 5)
    let inc_ntoks = paged_get(splice, 6)

    // Collect top-level decl graft candidates (sorted by old_tok_idx). A decl
    // holding error nodes is re-parsed instead: a graft copies tree nodes only,
    // so the recovery diagnostics of its original parse would be lost.
    var gcand = paged_new()
    var rng = paged_new()
    paged_push2(rng, 0, 0)
    var tr = List<int>.new()
    tr.push(0)
    tr.push(0)
    let nd = paged_len(odecls) / 3
    var di = 0
    for (di < nd) {
        let onode = paged_get(odecls, di * 3 + 1)
        abs_range(ot, odecls, onode, rng)
        let ds = paged_get(rng, 0)
        let de = paged_get(rng, 1)
        if ((de <= e_start || ds >= e_end) && !has_error_nodes(ot, oef, onode)) {
            inc_find_tok_range(old_toks, ds, de, tr)
            if (tr.get(1) > tr.get(0)) {
                paged_push2(gcand, tr.get(0), di)
                paged_push2(gcand, tr.get(0), tr.get(1))
            }
        }
        di = di + 1
    }

    // Collect Parser v4 @reuse container candidates strictly outside the edited range.
    var greuse_all = paged_new()
    inc_collect_reuse_cands(ot, oef, odecls, old_toks, oroot, greuse_all)
    var greuse = paged_new()
    var ri = 0
    let rcnt = paged_len(greuse_all) / 6
    for (ri < rcnt) {
        let rb = ri * 6
        let tlo = paged_get(greuse_all, rb + 4)
        let thi = paged_get(greuse_all, rb + 5)
        let s0 = tok_start(old_toks, tlo)
        let e0 = tok_end(old_toks, thi - 1)
        if (e0 <= e_start || s0 >= e_end) {
            paged_push2(greuse, paged_get(greuse_all, rb), paged_get(greuse_all, rb + 1))
            paged_push2(greuse, paged_get(greuse_all, rb + 2), paged_get(greuse_all, rb + 3))
            paged_push2(greuse, tlo, thi)
        }
        ri = ri + 1
    }

    var gshift = paged_new()
    paged_push2(gshift, e_end, delta)
    var ginfo = paged_new()
    paged_push2(ginfo, 1, new_base)
    paged_push2(ginfo, old_base, prefix_len)
    paged_push2(ginfo, 0, 0)

    var it = paged_new()
    var ief = paged_new()
    var idecls = paged_new()
    var idmsg = paged_new()
    let iroot = parse_tokens_with_reuse(inc_toks, new_b, it, ief, idecls, idmsg, ot, oef, odecls, gcand, greuse, gshift, ginfo, 1048576, 67108864, inc_ntoks, List<int>.new())
    if (iroot < 0) { return "INC_ERR " + rt_int_to_str(iroot) + "\n" }
    let inc_canon = cst_canonical(it, ief, idecls, iroot)
    ast_merge_lex_diags(inc_lexd, idmsg)
    inc_copy_elems(idmsg, idiags)
    let inc_diags = render_diags(idmsg)
    let reused_decls = paged_get(ginfo, 4)
    let reused_containers = paged_get(ginfo, 5)
    var matched = 0
    if (inc_canon == fresh_canon && inc_diags == fresh_diags) { matched = 1 }
    meta.push(fb)
    meta.push(matched)
    meta.push(reused_decls)
    meta.push(reused_containers)
    if (matched == 1) {
        return "MATCH 1 REUSED_DECLS " + rt_int_to_str(reused_decls) + " REUSED_CONTAINERS " + rt_int_to_str(reused_containers) + " FALLBACK 0\n"
    }
    return "MATCH 0 REUSED_DECLS " + rt_int_to_str(reused_decls) + " REUSED_CONTAINERS " + rt_int_to_str(reused_containers) + " FALLBACK 0\nFRESH\n" + fresh_canon + "INC\n" + inc_canon
}

pub fn aace_incremental_report(payload str) Str {
    return inc_compare_report(payload, paged_new(), paged_new(), List<int>.new())
}

// AV endpoint exposing the incremental lexer diagnostics: fallback reason,
// match flag and both rendered diagnostic lists (fresh vs incremental).
pub fn aace_incremental_diag_report(payload str) Str {
    var idiags = paged_new()
    var fdiags = paged_new()
    var meta = List<int>.new()
    let _keep = inc_compare_report(payload, idiags, fdiags, meta)
    return "FB " + rt_int_to_str(meta.get(0)) + " MATCH " + rt_int_to_str(meta.get(1)) + " REUSED_DECLS " + rt_int_to_str(meta.get(2)) + " REUSED_CONTAINERS " + rt_int_to_str(meta.get(3)) + "\nFRESH\n" + render_diags(fdiags) + "INC\n" + render_diags(idiags)
}

pub fn aace_apg_validate_report(hex str) Str {
    let bytes = rt_hex_to_bytes(hex)
    if (bytes.len() == 0) { return "APG -1\n" }
    let code = rt_validate_apg_header(bytes)
    return "APG " + rt_int_to_str(code) + "\n"
}
"#,
    );
    out
}
