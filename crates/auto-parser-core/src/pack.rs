use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

use ace_syntax_runtime::program::{Atom, GrammarProgram, Matcher, RuleId};
use auto_ape::editor_view::{FoldingKind, FoldingRule, FoldingRules, ViewportSyntaxRules};
use auto_ape::pkg::{read_apepkg, valid_suffix, write_apepkg, Contribution};
use auto_ape::store::{inspect_apepkg, pack_apepkg, sign_apepkg, Package};
use auto_ape::trust::KeyPairFile;
use auto_ape::{
    parse_compiler_dialect_manifest, parse_editor_parser_manifest, sha256_hex,
    CompilerDialectManifest, EditorParserManifest, OutlineRules, COMPILER_DIALECT_POINT,
    COMPILER_DIALECT_SCHEMA, EDITOR_PARSER_POINT, EDITOR_PARSER_SCHEMA, FOLDING_POINT,
    OUTLINE_POINT, SYNTAX_V2_POINT,
};
use auto_atom::{Atom as AtomDoc, AtomParser};
use auto_val::{Node as AtomNode, Value};
use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use crate::apd::ApdArtifact;
use crate::apg::{AbiVersions, ApgArtifact};
use crate::error::{CoreError, Diagnostic, Result};
use crate::fold::{compile_folds, FoldKind, FoldMatcher, FoldProgram};
use crate::highlight::{compile_highlights, HighlightKind, HighlightMatcher, HighlightProgram};
use crate::injection::{compile_injections, InjectionProgram};
use crate::outline::{compile_outline, LevelSpec, NameSelector, OutlineProgram};
use crate::symbols::{compile_symbols, SymbolProgram};
use crate::{compile_grammar, compile_grammar_with_overlays};

const MAX_APE_SYNTAX_WORDS: usize = 64;
const MAX_APE_LINE_COMMENTS: usize = 8;
const MAX_APE_STRING_DELIMITERS: usize = 4;
const MAX_APE_FOLDING_RULES: usize = 32;
const MAX_APE_OUTLINE_RULES: usize = 32;
const EMBEDDED_APG_ENTRY: &str = "grammar.apg";
const EMBEDDED_APD_ENTRY: &str = "dialect.apd";
const EMBEDDED_LOWER_ABC_ENTRY: &str = "lower.abc";
const EMBEDDED_DIALECT_MANIFEST_ENTRY: &str = "dialect_manifest.json";
const EMBEDDED_PARSER_MANIFEST_ENTRY: &str = "parser_manifest.json";
const EMBEDDED_INJECTIONS_ENTRY: &str = "injections.at";
pub const EMBEDDED_SYMBOLS_ENTRY: &str = "symbols.sym1";

fn parse_abi_num(raw: &str) -> u16 {
    raw.rsplit('/')
        .next()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0)
}

/// Embedded `editor.parser/v1` verification summary reported by `inspect_apepkg_file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EditorParserEmbeddedInfo {
    pub grammar_id: String,
    pub container_version: u16,
    pub scanner_abi: u16,
    pub parser_abi: u16,
    pub grammar_sha256: String,
    pub grammar_blake3: String,
    pub grammar_binding_ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbols_binding_ok: Option<bool>,
}

/// Pure Layer-A payload input for embedding a `compiler.dialect/v1` contribution.
#[derive(Debug, Clone)]
pub struct DialectPackInput {
    pub dialect_id: String,
    pub apd_bytes: Vec<u8>,
    pub lower_abc_bytes: Option<Vec<u8>>,
    pub cte_budget: BTreeMap<String, u64>,
}

/// Embedded `compiler.dialect/v1` verification summary reported by `inspect_apepkg_file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DialectEmbeddedInfo {
    pub dialect_id: String,
    pub grammar_id: String,
    pub schema_version: u16,
    pub profile: String,
    pub apd_sha256: String,
    pub apd_blake3: String,
    pub grammar_sha256: String,
    pub grammar_blake3: String,
    pub has_lower_abc: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lower_abc_blake3: Option<String>,
    pub grammar_binding_ok: bool,
}

/// Parsed / resolved plugin metadata for generating an `ape.plugin/v2` `.apepkg`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackMetadata {
    pub id: String,
    pub version: String,
    pub language: String,
    pub suffixes: Vec<String>,
    pub host: String,
    pub host_api: String,
    pub publisher: Option<String>,
}

/// Options controlling `auto-parser pack`.
#[derive(Debug, Clone)]
pub struct PackOptions<'a> {
    pub grammar_dir: &'a Path,
    pub out_path: Option<&'a Path>,
    pub id: Option<&'a str>,
    pub version: Option<&'a str>,
    pub language: Option<&'a str>,
    pub suffixes: Option<&'a [String]>,
    pub host: Option<&'a str>,
    pub host_api: Option<&'a str>,
    pub publisher: Option<&'a str>,
    pub sign_key: Option<&'a Path>,
    pub embed_apg: bool,
    pub profile: Option<&'a str>,
}

/// Summary of one contribution embedded into a packed `.apepkg`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PackContributionSummary {
    pub id: String,
    pub point: String,
    pub file: String,
    pub bytes: usize,
    pub digest: String,
}

/// Output summary emitted after packing a grammar directory into `.apepkg`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PackSummary {
    pub id: String,
    pub version: String,
    pub language: String,
    pub suffixes: Vec<String>,
    pub host: String,
    pub host_api: String,
    pub output_path: String,
    pub output_bytes: u64,
    pub digest: String,
    pub grammar_name: String,
    pub grammar_id: String,
    pub grammar_blake3: String,
    pub embedded_apg: bool,
    pub has_injections: bool,
    pub has_outline: bool,
    pub signed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    pub contributions: Vec<PackContributionSummary>,
}

/// Embedded `.apg` metadata inspected inside a `.apepkg` archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApgEmbeddedInfo {
    pub grammar_name: String,
    pub grammar_id: String,
    pub revision: u64,
    pub blake3: String,
    pub has_highlights: bool,
    pub has_folds: bool,
    pub has_injections: bool,
    pub has_outline: bool,
    pub has_symbols: bool,
    pub abi: AbiVersions,
}

/// Inspection report returned by `inspect_apepkg_file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PkgInspectReport {
    pub schema: String,
    pub id: String,
    pub version: String,
    pub host: Option<String>,
    pub host_api: Option<String>,
    pub language: String,
    pub suffixes: Vec<String>,
    pub digest: String,
    pub signed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    pub entries: Vec<String>,
    pub has_embedded_apg: bool,
    pub has_injections: bool,
    pub has_outline: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apg_info: Option<ApgEmbeddedInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialect_info: Option<DialectEmbeddedInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editor_parser: Option<EditorParserEmbeddedInfo>,
    pub contributions: Vec<PackContributionSummary>,
}

/// Options controlling `auto-parser pack-all`.
#[derive(Debug, Clone)]
pub struct PackAllOptions<'a> {
    pub grammars_dir: &'a Path,
    pub out_dir: &'a Path,
    pub host: Option<&'a str>,
    pub host_api: Option<&'a str>,
    pub publisher: Option<&'a str>,
    pub sign_key: Option<&'a Path>,
    pub embed_apg: bool,
    pub profile: Option<&'a str>,
}

/// Single grammar artifact entry written into `manifest.json` by `pack_all_grammars`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackDistEntry {
    pub file: String,
    pub id: String,
    pub version: String,
    pub language: String,
    pub suffixes: Vec<String>,
    pub host: String,
    pub host_api: String,
    pub bytes: u64,
    pub digest: String,
    pub file_blake3: String,
    pub grammar_id: String,
    pub has_highlights: bool,
    pub has_folds: bool,
    pub has_injections: bool,
    pub has_outline: bool,
    pub signed: bool,
    pub abi: AbiVersions,
}

/// Summary and `manifest.json` schema emitted by `pack_all_grammars`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackAllReport {
    pub schema: String,
    pub out_dir: String,
    pub manifest_path: String,
    pub package_count: usize,
    pub packages: Vec<PackDistEntry>,
}

/// Single verified package status returned by `verify_pack_dist`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DistVerifyEntry {
    pub file: String,
    pub id: String,
    pub version: String,
    pub language: String,
    pub ok: bool,
    pub signed: bool,
    pub digest: String,
}

/// Aggregate verification report returned by `verify_pack_dist`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DistVerifyReport {
    pub schema: String,
    pub manifest_path: String,
    pub package_count: usize,
    pub verified: usize,
    pub entries: Vec<DistVerifyEntry>,
}

#[derive(Debug, Default)]
struct PackFileOverride {
    id: Option<String>,
    version: Option<String>,
    language: Option<String>,
    suffixes: Option<Vec<String>>,
    host: Option<String>,
    host_api: Option<String>,
    publisher: Option<String>,
}

#[derive(Debug, Serialize)]
struct SyntaxWordWire {
    word: String,
    category: &'static str,
}

#[derive(Debug, Serialize)]
struct BlockCommentWire {
    start: String,
    end: String,
}

#[derive(Debug, Serialize)]
struct ViewportSyntaxRulesWire {
    words: Vec<SyntaxWordWire>,
    line_comments: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    block_comment: Option<BlockCommentWire>,
    string_delimiters: Vec<char>,
    highlight_numbers: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ignore_case: bool,
}

#[derive(Debug, Serialize)]
struct OutlineRuleWire {
    prefix: String,
    level: u8,
    strip_prefix: bool,
}

/// Compiles a grammar pack directory (`grammar.at` + optional `highlights.at`, `folds.at`, `pack.at`)
/// into a validated APE `ape.plugin/v2` `.apepkg` distribution.
pub fn pack_grammar_dir(opts: &PackOptions<'_>) -> Result<PackSummary> {
    pack_grammar_dir_with_dialect(opts, &[], None)
}

/// Compiles a grammar pack directory with optional ordered overlays and an optional
/// Layer-A validated `compiler.dialect/v1` (`APD1` + optional `lower.abc`) contribution.
pub fn pack_grammar_dir_with_dialect(
    opts: &PackOptions<'_>,
    overlay_paths: &[std::path::PathBuf],
    dialect_input: Option<&DialectPackInput>,
) -> Result<PackSummary> {
    let grammar_path = opts.grammar_dir.join("grammar.at");
    if !grammar_path.exists() {
        return Err(CoreError::InvalidInput(format!(
            "missing `{}` (expected a grammar pack directory containing grammar.at)",
            grammar_path.display()
        )));
    }
    let grammar_src = fs::read_to_string(&grammar_path)
        .map_err(|e| CoreError::io(grammar_path.display().to_string(), e))?;
    let (program, overlay_manifest) = if overlay_paths.is_empty() {
        (compile_grammar(&grammar_src, opts.profile)?, None)
    } else {
        let mut ov_sources = Vec::with_capacity(overlay_paths.len());
        for op in overlay_paths {
            ov_sources.push(
                fs::read_to_string(op).map_err(|e| CoreError::io(op.display().to_string(), e))?,
            );
        }
        let ov_refs: Vec<&str> = ov_sources.iter().map(String::as_str).collect();
        let (prog, man) = compile_grammar_with_overlays(&grammar_src, opts.profile, &ov_refs)?;
        (prog, man)
    };

    let highlights_path = opts.grammar_dir.join("highlights.at");
    let highlights_prog = if highlights_path.exists() {
        let hsrc = fs::read_to_string(&highlights_path)
            .map_err(|e| CoreError::io(highlights_path.display().to_string(), e))?;
        Some(compile_highlights(&hsrc, &program)?)
    } else {
        None
    };

    let folds_path = opts.grammar_dir.join("folds.at");
    let folds_prog = if folds_path.exists() {
        let fsrc = fs::read_to_string(&folds_path)
            .map_err(|e| CoreError::io(folds_path.display().to_string(), e))?;
        Some(compile_folds(&fsrc, &program)?)
    } else {
        None
    };

    let injections_path = opts.grammar_dir.join("injections.at");
    let injections_pair = if injections_path.exists() {
        let isrc = fs::read_to_string(&injections_path)
            .map_err(|e| CoreError::io(injections_path.display().to_string(), e))?;
        let compiled = compile_injections(&isrc, &program)?;
        Some((isrc, compiled))
    } else {
        None
    };

    let outline_path = opts.grammar_dir.join("outline.at");
    let outline_prog = if outline_path.exists() {
        let osrc = fs::read_to_string(&outline_path)
            .map_err(|e| CoreError::io(outline_path.display().to_string(), e))?;
        Some(compile_outline(&osrc, &program)?)
    } else {
        None
    };

    let symbols_path = opts.grammar_dir.join("symbols.at");
    let symbols_prog = if symbols_path.exists() {
        let ssrc = fs::read_to_string(&symbols_path)
            .map_err(|e| CoreError::io(symbols_path.display().to_string(), e))?;
        Some(compile_symbols(&ssrc, &program)?)
    } else {
        None
    };

    let pack_at_path = opts.grammar_dir.join("pack.at");
    let pack_override = if pack_at_path.exists() {
        let psrc = fs::read_to_string(&pack_at_path)
            .map_err(|e| CoreError::io(pack_at_path.display().to_string(), e))?;
        parse_pack_at(&psrc)?
    } else {
        PackFileOverride::default()
    };

    let meta = resolve_metadata(&program, &pack_override, opts)?;
    validate_metadata(&meta)?;

    let syntax_json = project_syntax_v2_json(&program, highlights_prog.as_ref())?;
    let folding_json = project_folding_v1_json(&program, folds_prog.as_ref())?;
    let outline_json = project_outline_v1_json(&program, outline_prog.as_ref())?;

    let hl_payload = highlights_prog
        .as_ref()
        .map(|hp| hp.encode_canonical())
        .transpose()?;
    let fold_payload = folds_prog
        .as_ref()
        .map(|fp| fp.encode_canonical())
        .transpose()?;
    let inj_payload = injections_pair
        .as_ref()
        .map(|(_, ip)| ip.encode_canonical())
        .transpose()?;
    let has_outline = outline_prog.is_some();
    let out_payload = outline_prog
        .as_ref()
        .map(|op| op.encode_canonical())
        .transpose()?;
    let sym_payload = symbols_prog
        .as_ref()
        .map(|sp| sp.encode_canonical())
        .transpose()?;

    let mut artifact = ApgArtifact::new(
        program.clone(),
        opts.profile.map(str::to_string),
        hl_payload,
        fold_payload,
    )
    .with_injection_payload(inj_payload)
    .with_outline_payload(out_payload)
    .with_symbols_payload(sym_payload.clone());
    if let Some(man) = overlay_manifest {
        artifact = artifact.with_overlay_manifest(Some(man));
    }
    let encoded_apg = artifact.encode()?;
    let grammar_blake3 = blake3::hash(&encoded_apg).to_hex().to_string();
    let apg_bytes = (opts.embed_apg || dialect_input.is_some()).then_some(encoded_apg.clone());

    let out_path = opts
        .out_path
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| opts.grammar_dir.join(format!("{}-{}.apepkg", meta.id, meta.version)));
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| CoreError::io(parent.display().to_string(), e))?;
        }
    }

    let stage = TempDir::new().map_err(|e| CoreError::io(None, e))?;
    let pac_path = stage.path().join("pac.at");
    let payload_dir = stage.path().join("payload");
    fs::create_dir_all(&payload_dir)
        .map_err(|e| CoreError::io(payload_dir.display().to_string(), e))?;

    let mut contrib_specs = Vec::new();
    let syntax_rel = "syntax_v2.json";
    fs::write(payload_dir.join(syntax_rel), &syntax_json)
        .map_err(|e| CoreError::io(Some(syntax_rel.into()), e))?;
    contrib_specs.push(("syntax-v2", SYNTAX_V2_POINT, syntax_rel));

    let folding_rel = "folding.json";
    fs::write(payload_dir.join(folding_rel), &folding_json)
        .map_err(|e| CoreError::io(Some(folding_rel.into()), e))?;
    contrib_specs.push(("folding", FOLDING_POINT, folding_rel));

    let outline_rel = "outline.json";
    if let Some(ref outline_bytes) = outline_json {
        fs::write(payload_dir.join(outline_rel), outline_bytes)
            .map_err(|e| CoreError::io(Some(outline_rel.into()), e))?;
        contrib_specs.push(("outline", OUTLINE_POINT, outline_rel));
    }

    if opts.embed_apg {
        fs::write(payload_dir.join(EMBEDDED_APG_ENTRY), &encoded_apg)
            .map_err(|e| CoreError::io(Some(EMBEDDED_APG_ENTRY.into()), e))?;
        let (symbols_entry, symbols_sha256, symbols_blake3) = if let Some(ref sym_bytes) = sym_payload {
            fs::write(payload_dir.join(EMBEDDED_SYMBOLS_ENTRY), sym_bytes)
                .map_err(|e| CoreError::io(Some(EMBEDDED_SYMBOLS_ENTRY.into()), e))?;
            (
                Some(EMBEDDED_SYMBOLS_ENTRY.to_string()),
                Some(sha256_hex(sym_bytes)),
                Some(blake3::hash(sym_bytes).to_hex().to_string()),
            )
        } else {
            (None, None, None)
        };
        let parser_manifest = EditorParserManifest {
            schema: EDITOR_PARSER_SCHEMA.to_string(),
            grammar_id: program.grammar_id().to_string(),
            grammar_entry: EMBEDDED_APG_ENTRY.to_string(),
            grammar_sha256: sha256_hex(&encoded_apg),
            grammar_blake3: grammar_blake3.clone(),
            container_version: artifact.header.container_version,
            scanner_abi: parse_abi_num(&artifact.header.abi.scanner_abi_version),
            parser_abi: parse_abi_num(&artifact.header.abi.parser_abi_version),
            symbols_entry,
            symbols_sha256,
            symbols_blake3,
        };
        let pm_bytes = serde_json::to_vec_pretty(&parser_manifest).map_err(|e| {
            CoreError::InvalidInput(format!("failed to encode editor parser manifest JSON: {e}"))
        })?;
        fs::write(payload_dir.join(EMBEDDED_PARSER_MANIFEST_ENTRY), &pm_bytes)
            .map_err(|e| CoreError::io(Some(EMBEDDED_PARSER_MANIFEST_ENTRY.into()), e))?;
        contrib_specs.push((
            "editor-parser",
            EDITOR_PARSER_POINT,
            EMBEDDED_PARSER_MANIFEST_ENTRY,
        ));
    }

    if let Some(di) = dialect_input {
        let apd = ApdArtifact::decode(&di.apd_bytes)?;
        apd.verify_against_grammar_id(&program.grammar_id().to_string())?;
        if apd.has_lower_abc() != di.lower_abc_bytes.is_some() {
            return Err(CoreError::InvalidContainer(
                "APD1 has_lower_abc flag does not match provided lower.abc bytes".into(),
            ));
        }
        fs::write(payload_dir.join(EMBEDDED_APG_ENTRY), &encoded_apg)
            .map_err(|e| CoreError::io(Some(EMBEDDED_APG_ENTRY.into()), e))?;
        fs::write(payload_dir.join(EMBEDDED_APD_ENTRY), &di.apd_bytes)
            .map_err(|e| CoreError::io(Some(EMBEDDED_APD_ENTRY.into()), e))?;
        let (lower_abc_entry, lower_abc_sha256, lower_abc_blake3) =
            if let Some(ref abc) = di.lower_abc_bytes {
                fs::write(payload_dir.join(EMBEDDED_LOWER_ABC_ENTRY), abc)
                    .map_err(|e| CoreError::io(Some(EMBEDDED_LOWER_ABC_ENTRY.into()), e))?;
                (
                    Some(EMBEDDED_LOWER_ABC_ENTRY.to_string()),
                    Some(sha256_hex(abc)),
                    Some(blake3::hash(abc).to_hex().to_string()),
                )
            } else {
                (None, None, None)
            };
        let manifest = CompilerDialectManifest {
            schema: COMPILER_DIALECT_SCHEMA.to_string(),
            dialect_id: di.dialect_id.clone(),
            grammar_id: program.grammar_id().to_string(),
            grammar_entry: EMBEDDED_APG_ENTRY.to_string(),
            grammar_sha256: sha256_hex(&encoded_apg),
            grammar_blake3: grammar_blake3.clone(),
            apd_entry: EMBEDDED_APD_ENTRY.to_string(),
            apd_sha256: sha256_hex(&di.apd_bytes),
            apd_blake3: blake3::hash(&di.apd_bytes).to_hex().to_string(),
            lower_abc_entry,
            lower_abc_sha256,
            lower_abc_blake3,
            cte_budget: di.cte_budget.clone(),
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| {
            CoreError::InvalidInput(format!("failed to encode dialect manifest JSON: {e}"))
        })?;
        fs::write(payload_dir.join(EMBEDDED_DIALECT_MANIFEST_ENTRY), &manifest_bytes)
            .map_err(|e| CoreError::io(Some(EMBEDDED_DIALECT_MANIFEST_ENTRY.into()), e))?;
        contrib_specs.push((
            "compiler-dialect",
            COMPILER_DIALECT_POINT,
            EMBEDDED_DIALECT_MANIFEST_ENTRY,
        ));
    }

    let pac_at_src = render_pac_at(&meta, &contrib_specs);
    fs::write(&pac_path, pac_at_src).map_err(|e| CoreError::io(pac_path.display().to_string(), e))?;

    pack_apepkg(&pac_path, &payload_dir, &out_path).map_err(map_ape_error)?;

    let wrote_apg_via_manifest = opts.embed_apg || dialect_input.is_some();
    if (apg_bytes.is_some() && !wrote_apg_via_manifest) || injections_pair.is_some() {
        let mut entries = read_apepkg(&out_path).map_err(map_ape_error)?;
        if let Some(apg) = apg_bytes {
            entries.entry(EMBEDDED_APG_ENTRY.to_string()).or_insert(apg);
        }
        if let Some((inj_src, _)) = injections_pair {
            entries.insert(EMBEDDED_INJECTIONS_ENTRY.to_string(), inj_src.into_bytes());
        }
        write_apepkg(&entries, &out_path).map_err(map_ape_error)?;
    }

    if let Some(key_path) = opts.sign_key {
        let publisher = meta.publisher.as_deref().ok_or_else(|| {
            CoreError::InvalidInput(
                "`--sign-key` requires a publisher (`--publisher <id>` or `publisher` in pack.at)".into(),
            )
        })?;
        let key = KeyPairFile::load(key_path).map_err(map_ape_error)?;
        sign_apepkg(&key, publisher, &out_path).map_err(map_ape_error)?;
    }

    // Close the verification loop against auto-ape directly on the emitted archive.
    let pkg = inspect_apepkg(&out_path).map_err(map_ape_error)?;
    let entries = read_apepkg(&out_path).map_err(map_ape_error)?;
    let output_bytes = fs::metadata(&out_path)
        .map_err(|e| CoreError::io(out_path.display().to_string(), e))?
        .len();

    let contributions = summarize_contributions(&pkg, &entries);
    Ok(PackSummary {
        id: pkg.id().to_string(),
        version: pkg.version().to_string(),
        language: meta.language,
        suffixes: meta.suffixes,
        host: pkg.host().unwrap_or(&meta.host).to_string(),
        host_api: pkg.host_api().unwrap_or(&meta.host_api).to_string(),
        output_path: out_path.display().to_string(),
        output_bytes,
        digest: pkg.digest().to_string(),
        grammar_name: program.name.clone(),
        grammar_id: program.grammar_id().to_string(),
        grammar_blake3,
        embedded_apg: entries.contains_key(EMBEDDED_APG_ENTRY),
        has_injections: entries.contains_key(EMBEDDED_INJECTIONS_ENTRY),
        has_outline,
        signed: pkg.signature().is_some(),
        publisher: pkg.publisher().map(str::to_string),
        key_id: pkg.key_id().map(str::to_string),
        contributions,
    })
}

/// Validates and inspects a `.apepkg` archive using `auto-ape` plus embedded `grammar.apg` checks.
pub fn inspect_apepkg_file(path: &Path) -> Result<PkgInspectReport> {
    let pkg = inspect_apepkg(path).map_err(map_ape_error)?;
    let entries = read_apepkg(path).map_err(map_ape_error)?;
    let entry_names: Vec<String> = entries.keys().cloned().collect();
    let contributions = summarize_contributions(&pkg, &entries);

    let first_contrib = pkg.contributions().into_iter().next();
    let language = if !pkg.language().is_empty() {
        pkg.language().to_string()
    } else {
        first_contrib
            .as_ref()
            .and_then(|c| c.language.clone())
            .unwrap_or_default()
    };
    let suffixes = first_contrib
        .map(|c| c.suffixes)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            let s = pkg.suffix();
            if s.is_empty() { Vec::new() } else { vec![s.to_string()] }
        });

    let apg_info = if let Some(apg_bytes) = entries.get(EMBEDDED_APG_ENTRY) {
        let artifact = ApgArtifact::decode(apg_bytes)?;
        if let Some(inj_raw) = entries.get(EMBEDDED_INJECTIONS_ENTRY) {
            let inj_str = std::str::from_utf8(inj_raw).map_err(|e| {
                CoreError::InvalidContainer(format!("invalid UTF-8 in embedded injections.at: {e}"))
            })?;
            compile_injections(inj_str, &artifact.program)?;
        }
        Some(ApgEmbeddedInfo {
            grammar_name: artifact.program.name.clone(),
            grammar_id: artifact.program.grammar_id().to_string(),
            revision: artifact.program.revision,
            blake3: blake3::hash(apg_bytes).to_hex().to_string(),
            has_highlights: artifact.highlight_payload.is_some(),
            has_folds: artifact.fold_payload.is_some(),
            has_injections: artifact.injection_payload.is_some(),
            has_outline: artifact.outline_payload.is_some(),
            has_symbols: artifact.symbols_payload.is_some(),
            abi: artifact.header.abi,
        })
    } else {
        None
    };

    let dialect_info = if let Some(dc) = pkg
        .contributions()
        .into_iter()
        .find(|c| c.point == COMPILER_DIALECT_POINT)
    {
        let man_bytes = entries.get(&dc.file).ok_or_else(|| {
            CoreError::InvalidContainer(format!("apepkg missing dialect manifest `{}`", dc.file))
        })?;
        let manifest = parse_compiler_dialect_manifest(man_bytes).map_err(map_ape_error)?;
        let g_bytes = entries.get(&manifest.grammar_entry).ok_or_else(|| {
            CoreError::InvalidContainer(format!(
                "apepkg missing grammar entry `{}`",
                manifest.grammar_entry
            ))
        })?;
        let g_b3 = blake3::hash(g_bytes).to_hex().to_string();
        if sha256_hex(g_bytes) != manifest.grammar_sha256 || g_b3 != manifest.grammar_blake3 {
            return Err(CoreError::InvalidContainer(
                "dialect manifest grammar digest mismatch".into(),
            ));
        }
        let g_art = ApgArtifact::decode(g_bytes)?;
        let a_bytes = entries.get(&manifest.apd_entry).ok_or_else(|| {
            CoreError::InvalidContainer(format!("apepkg missing apd entry `{}`", manifest.apd_entry))
        })?;
        let a_b3 = blake3::hash(a_bytes).to_hex().to_string();
        if sha256_hex(a_bytes) != manifest.apd_sha256 || a_b3 != manifest.apd_blake3 {
            return Err(CoreError::InvalidContainer(
                "dialect manifest apd digest mismatch".into(),
            ));
        }
        let apd = ApdArtifact::decode(a_bytes)?;
        let apg_gid = g_art.program.grammar_id().to_string();
        apd.verify_against_grammar_id(&manifest.grammar_id)?;
        apd.verify_against_grammar_id(&apg_gid)?;
        let (has_lower_abc, lower_abc_blake3) = if let (Some(ae), Some(as256), Some(ab3)) = (
            &manifest.lower_abc_entry,
            &manifest.lower_abc_sha256,
            &manifest.lower_abc_blake3,
        ) {
            let l_bytes = entries.get(ae).ok_or_else(|| {
                CoreError::InvalidContainer(format!("apepkg missing lower_abc entry `{ae}`"))
            })?;
            let actual_b3 = blake3::hash(l_bytes).to_hex().to_string();
            if sha256_hex(l_bytes) != *as256 || actual_b3 != *ab3 {
                return Err(CoreError::InvalidContainer(
                    "dialect manifest lower_abc digest mismatch".into(),
                ));
            }
            (true, Some(actual_b3))
        } else {
            (false, None)
        };
        Some(DialectEmbeddedInfo {
            dialect_id: manifest.dialect_id,
            grammar_id: manifest.grammar_id,
            schema_version: apd.schema_version,
            profile: apd.profile,
            apd_sha256: manifest.apd_sha256,
            apd_blake3: a_b3,
            grammar_sha256: manifest.grammar_sha256,
            grammar_blake3: g_b3,
            has_lower_abc,
            lower_abc_blake3,
            grammar_binding_ok: true,
        })
    } else {
        None
    };

    let editor_parser = if let Some(pc) = pkg
        .contributions()
        .into_iter()
        .find(|c| c.point == EDITOR_PARSER_POINT)
    {
        let man_bytes = entries.get(&pc.file).ok_or_else(|| {
            CoreError::InvalidContainer(format!(
                "apepkg missing editor parser manifest `{}`",
                pc.file
            ))
        })?;
        let manifest = parse_editor_parser_manifest(man_bytes).map_err(map_ape_error)?;
        let g_bytes = entries.get(&manifest.grammar_entry).ok_or_else(|| {
            CoreError::InvalidContainer(format!(
                "apepkg missing grammar entry `{}`",
                manifest.grammar_entry
            ))
        })?;
        let g_sha = sha256_hex(g_bytes);
        let g_b3 = blake3::hash(g_bytes).to_hex().to_string();
        if g_sha != manifest.grammar_sha256 || g_b3 != manifest.grammar_blake3 {
            return Err(CoreError::InvalidContainer(
                "editor parser manifest grammar digest mismatch".into(),
            ));
        }
        let g_art = ApgArtifact::decode(g_bytes)?;
        let apg_gid = g_art.program.grammar_id().to_string();
        let binding_ok = apg_gid == manifest.grammar_id
            && g_art.header.container_version == manifest.container_version
            && parse_abi_num(&g_art.header.abi.scanner_abi_version) == manifest.scanner_abi
            && parse_abi_num(&g_art.header.abi.parser_abi_version) == manifest.parser_abi;
        if !binding_ok {
            return Err(CoreError::InvalidContainer(format!(
                "editor parser manifest metadata mismatch against `{}`",
                manifest.grammar_entry
            )));
        }
        let symbols_binding_ok = match (
            &manifest.symbols_entry,
            &manifest.symbols_sha256,
            &manifest.symbols_blake3,
        ) {
            (Some(sym_entry), Some(sym_sha), Some(sym_b3)) => {
                let s_bytes = entries.get(sym_entry).ok_or_else(|| {
                    CoreError::InvalidContainer(format!(
                        "apepkg missing symbols entry `{sym_entry}`"
                    ))
                })?;
                if sha256_hex(s_bytes) != *sym_sha
                    || blake3::hash(s_bytes).to_hex().to_string() != *sym_b3
                {
                    return Err(CoreError::InvalidContainer(
                        "editor parser manifest symbols digest mismatch".into(),
                    ));
                }
                let _ = SymbolProgram::decode_canonical(s_bytes, &g_art.program)?;
                Some(true)
            }
            _ => None,
        };
        Some(EditorParserEmbeddedInfo {
            grammar_id: manifest.grammar_id,
            container_version: manifest.container_version,
            scanner_abi: manifest.scanner_abi,
            parser_abi: manifest.parser_abi,
            grammar_sha256: g_sha,
            grammar_blake3: g_b3,
            grammar_binding_ok: true,
            symbols_binding_ok,
        })
    } else {
        None
    };

    let has_injections = entries.contains_key(EMBEDDED_INJECTIONS_ENTRY)
        || apg_info.as_ref().is_some_and(|i| i.has_injections);
    let has_outline = apg_info.as_ref().is_some_and(|i| i.has_outline);

    Ok(PkgInspectReport {
        schema: pkg.schema().to_string(),
        id: pkg.id().to_string(),
        version: pkg.version().to_string(),
        host: pkg.host().map(str::to_string),
        host_api: pkg.host_api().map(str::to_string),
        language,
        suffixes,
        digest: pkg.digest().to_string(),
        signed: pkg.signature().is_some(),
        publisher: pkg.publisher().map(str::to_string),
        key_id: pkg.key_id().map(str::to_string),
        entries: entry_names,
        has_embedded_apg: apg_info.is_some(),
        has_injections,
        has_outline,
        apg_info,
        dialect_info,
        editor_parser,
        contributions,
    })
}

/// Extracts and validates an embedded `InjectionProgram` (from `injections.at` or `grammar.apg`) inside `.apepkg`.
pub fn extract_injections_from_apepkg(path: &Path) -> Result<InjectionProgram> {
    inspect_apepkg(path).map_err(map_ape_error)?;
    let entries = read_apepkg(path).map_err(map_ape_error)?;
    let apg_bytes = entries.get(EMBEDDED_APG_ENTRY).ok_or_else(|| {
        CoreError::InvalidContainer(format!(
            "`{}` requires embedded `{EMBEDDED_APG_ENTRY}` to verify `injections.at`",
            path.display()
        ))
    })?;
    let artifact = ApgArtifact::decode(apg_bytes)?;
    if let Some(inj_bytes) = entries.get(EMBEDDED_INJECTIONS_ENTRY) {
        let src = std::str::from_utf8(inj_bytes).map_err(|e| {
            CoreError::InvalidContainer(format!("invalid UTF-8 in embedded injections.at: {e}"))
        })?;
        return compile_injections(src, &artifact.program);
    }
    artifact.decode_injections()?.ok_or_else(|| {
        CoreError::InvalidContainer(format!(
            "`{}` does not contain embedded injection rules",
            path.display()
        ))
    })
}

/// Reads and verifies an embedded `grammar.apg` artifact from a `.apepkg` archive.
pub fn extract_apg_from_apepkg(path: &Path) -> Result<ApgArtifact> {
    inspect_apepkg(path).map_err(map_ape_error)?;
    let entries = read_apepkg(path).map_err(map_ape_error)?;
    let apg_bytes = entries.get(EMBEDDED_APG_ENTRY).ok_or_else(|| {
        CoreError::InvalidContainer(format!(
            "`{}` does not contain an embedded `{EMBEDDED_APG_ENTRY}` entry",
            path.display()
        ))
    })?;
    ApgArtifact::decode(apg_bytes)
}

fn summarize_contributions(
    pkg: &Package,
    entries: &BTreeMap<String, Vec<u8>>,
) -> Vec<PackContributionSummary> {
    pkg.contributions()
        .into_iter()
        .map(|c: Contribution| {
            let bytes = entries.get(&c.file).map_or(0, Vec::len);
            PackContributionSummary {
                id: c.id,
                point: c.point,
                file: c.file,
                bytes,
                digest: c.digest,
            }
        })
        .collect()
}

fn resolve_metadata(
    program: &GrammarProgram,
    override_file: &PackFileOverride,
    opts: &PackOptions<'_>,
) -> Result<PackMetadata> {
    let default_lang = sanitize_ape_key_segment(&program.name);
    let language = opts
        .language
        .map(str::to_string)
        .or_else(|| override_file.language.clone())
        .unwrap_or_else(|| default_lang.clone());
    let id = opts
        .id
        .map(str::to_string)
        .or_else(|| override_file.id.clone())
        .unwrap_or_else(|| format!("auto.lang.{language}"));
    let version = opts
        .version
        .map(str::to_string)
        .or_else(|| override_file.version.clone())
        .unwrap_or_else(|| "0.1.0".to_string());
    let suffixes = opts
        .suffixes
        .map(|s| s.to_vec())
        .or_else(|| override_file.suffixes.clone())
        .unwrap_or_else(|| vec![format!(".{language}")]);
    let host = opts
        .host
        .map(str::to_string)
        .or_else(|| override_file.host.clone())
        .unwrap_or_else(|| "autoedit".to_string());
    let host_api = opts
        .host_api
        .map(str::to_string)
        .or_else(|| override_file.host_api.clone())
        .unwrap_or_else(|| "1.0.0".to_string());
    let publisher = opts
        .publisher
        .map(str::to_string)
        .or_else(|| override_file.publisher.clone());

    Ok(PackMetadata {
        id,
        version,
        language,
        suffixes,
        host,
        host_api,
        publisher,
    })
}

fn validate_metadata(meta: &PackMetadata) -> Result<()> {
    if !valid_ape_key(&meta.id) {
        return Err(CoreError::InvalidInput(format!(
            "invalid APE package id `{}` (must be 1..=64 chars of [a-z0-9-_.], starting alphanumeric)",
            meta.id
        )));
    }
    if !valid_ape_key(&meta.language) {
        return Err(CoreError::InvalidInput(format!(
            "invalid APE language key `{}`",
            meta.language
        )));
    }
    if meta.version.trim().is_empty() {
        return Err(CoreError::InvalidInput("package `version` cannot be empty".into()));
    }
    if meta.suffixes.is_empty() {
        return Err(CoreError::InvalidInput(
            "package `suffixes` must include at least one `.ext` entry".into(),
        ));
    }
    for sfx in &meta.suffixes {
        if !valid_suffix(sfx) {
            return Err(CoreError::InvalidInput(format!(
                "invalid file suffix `{sfx}` (must start with `.` followed by lowercase ASCII key)"
            )));
        }
    }
    if !valid_ape_key(&meta.host) {
        return Err(CoreError::InvalidInput(format!(
            "invalid host key `{}`",
            meta.host
        )));
    }
    if let Some(ref pub_id) = meta.publisher {
        if !valid_ape_key(pub_id) {
            return Err(CoreError::InvalidInput(format!(
                "invalid publisher key `{pub_id}`"
            )));
        }
    }
    Ok(())
}

fn parse_pack_at(src: &str) -> Result<PackFileOverride> {
    let parsed = AtomParser::parse(src).map_err(|e| CoreError::Compile {
        diags: vec![Diagnostic {
            severity: "error",
            message: format!("failed to parse pack.at Atom document: {e:?}"),
            path: Some("pack.at".into()),
            start: None,
            end: None,
            line: None,
            col: None,
        }],
    })?;
    let AtomDoc::Node(root) = parsed else {
        return Err(CoreError::Compile {
            diags: vec![Diagnostic {
                severity: "error",
                message: "pack.at must be a `pack(...)` Atom node".into(),
                path: Some("pack.at".into()),
                start: None,
                end: None,
                line: None,
                col: None,
            }],
        });
    };
    if root.name.as_str() != "pack" {
        return Err(CoreError::Compile {
            diags: vec![Diagnostic {
                severity: "error",
                message: format!("pack.at root node must be `pack`, found `{}`", root.name),
                path: Some("pack.at".into()),
                start: None,
                end: None,
                line: None,
                col: None,
            }],
        });
    }

    Ok(PackFileOverride {
        id: node_prop_str(&root, "id"),
        version: node_prop_str(&root, "version"),
        language: node_prop_str(&root, "language"),
        suffixes: node_prop_str_list(&root, "suffixes")?,
        host: node_prop_str(&root, "host"),
        host_api: node_prop_str(&root, "host_api")
            .or_else(|| node_prop_str(&root, "host-api")),
        publisher: node_prop_str(&root, "publisher"),
    })
}

fn node_prop_str(node: &AtomNode, key: &str) -> Option<String> {
    match node.get_prop_of(key) {
        Value::Str(s) => Some(s.to_string()),
        _ => None,
    }
}

fn node_prop_str_list(node: &AtomNode, key: &str) -> Result<Option<Vec<String>>> {
    let val = node.get_prop_of(key);
    match &val {
        Value::Nil => Ok(None),
        Value::Str(s) => Ok(Some(vec![s.to_string()])),
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.values.len());
            for item in &arr.values {
                if let Value::Str(s) = item {
                    out.push(s.to_string());
                } else {
                    return Err(CoreError::InvalidInput(format!(
                        "pack.at `{key}` array must contain only strings"
                    )));
                }
            }
            Ok(Some(out))
        }
        _ => Err(CoreError::InvalidInput(format!(
            "pack.at `{key}` must be a string list"
        ))),
    }
}

fn render_pac_at(meta: &PackMetadata, contribs: &[(&str, &str, &str)]) -> String {
    let suffixes_literal = meta
        .suffixes
        .iter()
        .map(|s| format!("\"{}\"", escape_atom_str(s)))
        .collect::<Vec<_>>()
        .join(", ");
    let contribs_block = contribs
        .iter()
        .map(|(cid, point, file)| {
            format!(
                "    {{ id: \"{}\", point: \"{}\", language: \"{}\", suffixes: [{}], payload: \"resource\", file: \"{}\" }}",
                escape_atom_str(cid),
                escape_atom_str(point),
                escape_atom_str(&meta.language),
                suffixes_literal,
                escape_atom_str(file),
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        "{{\n  schema: \"ape.plugin/v2\"\n  id: \"{}\"\n  version: \"{}\"\n  host: \"{}\"\n  host_api: \"{}\"\n  contributes: [\n{}\n  ]\n}}\n",
        escape_atom_str(&meta.id),
        escape_atom_str(&meta.version),
        escape_atom_str(&meta.host),
        escape_atom_str(&meta.host_api),
        contribs_block,
    )
}

fn escape_atom_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn project_syntax_v2_json(
    program: &GrammarProgram,
    highlights: Option<&HighlightProgram>,
) -> Result<Vec<u8>> {
    let mut token_capture: HashMap<u32, HighlightKind> = HashMap::new();
    let mut has_number_capture = false;
    if let Some(hp) = highlights {
        for r in &hp.rules {
            if r.capture == HighlightKind::Number {
                has_number_capture = true;
            }
            if let HighlightMatcher::Token(tid) = r.matcher {
                token_capture.entry(tid).or_insert(r.capture);
            }
        }
    }

    let mut word_map: BTreeMap<String, &'static str> = BTreeMap::new();
    let mut line_comments: Vec<String> = Vec::new();
    let mut block_comment: Option<BlockCommentWire> = None;
    let mut string_delimiters: Vec<char> = Vec::new();
    let mut has_number_token = false;
    let mut has_ignore_case = false;

    for scan in &program.scanner.rules {
        let is_comment_token =
            scan.trivia || token_capture.get(&scan.token) == Some(&HighlightKind::Comment);
        match &scan.matcher {
            Matcher::LineComment(prefix) => {
                if is_comment_token
                    && !prefix.is_empty()
                    && prefix.len() <= 16
                    && !has_control_chars(prefix)
                    && !line_comments.contains(prefix)
                    && line_comments.len() < MAX_APE_LINE_COMMENTS
                {
                    line_comments.push(prefix.clone());
                }
            }
            Matcher::LineText { .. } => {}
            Matcher::BlockComment { start, end, .. } => {
                if block_comment.is_none()
                    && !start.is_empty()
                    && !end.is_empty()
                    && start.len() <= 16
                    && end.len() <= 16
                    && !has_control_chars(start)
                    && !has_control_chars(end)
                {
                    block_comment = Some(BlockCommentWire {
                        start: start.clone(),
                        end: end.clone(),
                    });
                }
            }
            Matcher::StringLit { quote, .. } => {
                let ch = char::from(*quote);
                if !string_delimiters.contains(&ch)
                    && string_delimiters.len() < MAX_APE_STRING_DELIMITERS
                {
                    string_delimiters.push(ch);
                }
            }
            Matcher::DelimitedString { start, end, .. } => {
                if start == end && start.len() == 1 {
                    if let Some(ch) = start.chars().next() {
                        if !string_delimiters.contains(&ch)
                            && string_delimiters.len() < MAX_APE_STRING_DELIMITERS
                        {
                            string_delimiters.push(ch);
                        }
                    }
                }
            }
            Matcher::Charset { .. } => {
                let tname = program.token_name(scan.token);
                if tname.contains("number") || tname.contains("num") || tname.contains("int") {
                    has_number_token = true;
                }
            }
            Matcher::Literal(lit) | Matcher::LiteralIgnoreCase(lit) => {
                let lit_ignore_case = matches!(&scan.matcher, Matcher::LiteralIgnoreCase(_));
                if !lit.is_empty()
                    && lit.len() <= 64
                    && lit.chars().all(is_ape_word_char)
                    && lit.chars().any(char::is_alphanumeric)
                {
                    let category = if let Some(kind) = token_capture.get(&scan.token) {
                        highlight_to_ape_category(*kind)
                    } else {
                        let tname = program.token_name(scan.token);
                        if matches!(lit.as_str(), "true" | "false" | "null" | "TRUE" | "FALSE" | "NULL") {
                            "constant"
                        } else if tname.starts_with("kw-") {
                            "keyword"
                        } else {
                            continue;
                        }
                    };
                    if lit_ignore_case {
                        has_ignore_case = true;
                    }
                    if word_map.len() < MAX_APE_SYNTAX_WORDS || word_map.contains_key(lit) {
                        word_map.entry(lit.clone()).or_insert(category);
                    }
                }
            }
        }
    }

    let words = if has_ignore_case {
        let mut ci_map: BTreeMap<String, &'static str> = BTreeMap::new();
        for (word, category) in word_map {
            ci_map.entry(word.to_ascii_lowercase()).or_insert(category);
        }
        ci_map
            .into_iter()
            .map(|(word, category)| SyntaxWordWire { word, category })
            .collect()
    } else {
        word_map
            .into_iter()
            .map(|(word, category)| SyntaxWordWire { word, category })
            .collect()
    };

    let wire = ViewportSyntaxRulesWire {
        words,
        line_comments,
        block_comment,
        string_delimiters,
        highlight_numbers: has_number_capture || has_number_token,
        ignore_case: has_ignore_case,
    };

    let json = serde_json::to_vec_pretty(&wire)
        .map_err(|e| CoreError::Runtime(format!("failed to serialize syntax_v2.json: {e}")))?;
    ViewportSyntaxRules::parse(&json).map_err(map_ape_error)?;
    Ok(json)
}

fn project_folding_v1_json(
    program: &GrammarProgram,
    folds: Option<&FoldProgram>,
) -> Result<Vec<u8>> {
    let literal_of_token: HashMap<u32, String> = program
        .scanner
        .rules
        .iter()
        .filter_map(|r| match &r.matcher {
            Matcher::Literal(s) | Matcher::LiteralIgnoreCase(s) => Some((r.token, s.clone())),
            _ => None,
        })
        .collect();

    let block_comment_of_token: HashMap<u32, (String, String)> = program
        .scanner
        .rules
        .iter()
        .filter_map(|r| match &r.matcher {
            Matcher::BlockComment { start, end, .. } => Some((r.token, (start.clone(), end.clone()))),
            _ => None,
        })
        .collect();

    let delim_string_of_token: HashMap<u32, (String, String)> = program
        .scanner
        .rules
        .iter()
        .filter_map(|r| match &r.matcher {
            Matcher::DelimitedString { start, end, .. } if !start.is_empty() && !end.is_empty() && start != end => {
                Some((r.token, (start.clone(), end.clone())))
            }
            _ => None,
        })
        .collect();

    let line_comments: Vec<String> = program
        .scanner
        .rules
        .iter()
        .filter_map(|r| match &r.matcher {
            Matcher::LineComment(p)
                if r.trivia
                    && !p.is_empty()
                    && p.len() <= 16
                    && !has_control_chars(p) =>
            {
                Some(p.clone())
            }
            _ => None,
        })
        .take(MAX_APE_LINE_COMMENTS)
        .collect();

    let mut rules: Vec<FoldingRule> = Vec::new();
    let mut seen_delims: HashSet<(String, String)> = HashSet::new();

    if let Some(fp) = folds {
        for r in &fp.rules {
            let ape_kind = fold_to_ape_kind(r.kind);
            match r.matcher {
                FoldMatcher::Token(tid) => {
                    if let Some((open, close)) = block_comment_of_token.get(&tid) {
                        push_delim_rule(
                            &mut rules,
                            &mut seen_delims,
                            open,
                            close,
                            FoldingKind::Comment,
                        );
                    } else if let Some((open, close)) = delim_string_of_token.get(&tid) {
                        push_delim_rule(
                            &mut rules,
                            &mut seen_delims,
                            open,
                            close,
                            ape_kind,
                        );
                    }
                }
                FoldMatcher::Rule(rid) | FoldMatcher::Section(rid) => {
                    if let Some(rule_spec) = program.rules.get(rid as usize) {
                        for alt in &rule_spec.alts {
                            let lits: Vec<&str> = alt
                                .steps
                                .iter()
                                .filter_map(|step| match step.atom {
                                    Atom::Tok(tid) | Atom::TokAdjacent(tid) => {
                                        literal_of_token.get(&tid).map(String::as_str)
                                    }
                                    _ => None,
                                })
                                .collect();
                            for (open, close) in extract_paired_delimiters(&lits) {
                                push_delim_rule(
                                    &mut rules,
                                    &mut seen_delims,
                                    open,
                                    close,
                                    ape_kind,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    if program.indent.is_some() && rules.len() < MAX_APE_FOLDING_RULES {
        rules.push(FoldingRule::IndentBlock {
            min_indent_step: 2,
            ignore_blank_lines: true,
            comment_prefixes: line_comments.clone(),
            kind: FoldingKind::Block,
        });
    }

    if rules.is_empty() {
        let scanner_lits: HashSet<&str> = literal_of_token.values().map(String::as_str).collect();
        for &(open, close) in &[("{", "}"), ("[", "]"), ("(", ")")] {
            if scanner_lits.contains(open) && scanner_lits.contains(close) {
                push_delim_rule(&mut rules, &mut seen_delims, open, close, FoldingKind::Block);
            }
        }
        for (open, close) in block_comment_of_token.values() {
            push_delim_rule(
                &mut rules,
                &mut seen_delims,
                open,
                close,
                FoldingKind::Comment,
            );
        }
    }

    if rules.is_empty() {
        rules.push(FoldingRule::IndentBlock {
            min_indent_step: 2,
            ignore_blank_lines: true,
            comment_prefixes: line_comments,
            kind: FoldingKind::Block,
        });
    }

    if rules.len() > MAX_APE_FOLDING_RULES {
        rules.truncate(MAX_APE_FOLDING_RULES);
    }

    let json = serde_json::to_vec_pretty(&rules)
        .map_err(|e| CoreError::Runtime(format!("failed to serialize folding.json: {e}")))?;
    FoldingRules::parse(&json).map_err(map_ape_error)?;
    Ok(json)
}

fn extract_paired_delimiters<'a>(lits: &[&'a str]) -> Vec<(&'a str, &'a str)> {
    const KNOWN_PAIRS: &[(&str, &str)] = &[
        ("{", "}"),
        ("[", "]"),
        ("(", ")"),
        ("<", ">"),
    ];
    let mut pairs = Vec::new();
    for &(open, close) in KNOWN_PAIRS {
        if let Some(pos_open) = lits.iter().position(|&l| l == open) {
            if lits[pos_open + 1..].contains(&close) {
                pairs.push((open, close));
            }
        }
    }
    if pairs.is_empty() && lits.len() >= 2 {
        let first = lits[0];
        let last = lits[lits.len() - 1];
        if first != last && !first.is_empty() && !last.is_empty() && first.len() <= 16 && last.len() <= 16 {
            pairs.push((first, last));
        }
    }
    pairs
}

fn push_delim_rule(
    rules: &mut Vec<FoldingRule>,
    seen: &mut HashSet<(String, String)>,
    open: &str,
    close: &str,
    kind: FoldingKind,
) {
    if open.is_empty()
        || close.is_empty()
        || open.len() > 16
        || close.len() > 16
        || has_control_chars(open)
        || has_control_chars(close)
    {
        return;
    }
    if seen.insert((open.to_string(), close.to_string())) && rules.len() < MAX_APE_FOLDING_RULES {
        rules.push(FoldingRule::DelimiterPair {
            open: open.to_string(),
            close: close.to_string(),
            kind,
        });
    }
}

fn project_outline_v1_json(
    program: &GrammarProgram,
    outline: Option<&OutlineProgram>,
) -> Result<Option<Vec<u8>>> {
    let literal_of_token: HashMap<u32, String> = program
        .scanner
        .rules
        .iter()
        .filter_map(|r| match &r.matcher {
            Matcher::Literal(s) | Matcher::LiteralIgnoreCase(s) => Some((r.token, s.clone())),
            _ => None,
        })
        .collect();

    let line_prefix_of_token: HashMap<u32, String> = program
        .scanner
        .rules
        .iter()
        .filter_map(|r| match &r.matcher {
            Matcher::LineComment(s) if !r.trivia => Some((r.token, s.clone())),
            _ => None,
        })
        .collect();

    let mut prefixes: Vec<(String, u8)> = Vec::new();
    if let Some(op) = outline {
        for r in &op.rules {
            let mut sub_prefixes = Vec::new();
            let mut visited = HashSet::new();
            if let NameSelector::Field(fid) = r.name {
                collect_outline_prefixes(
                    program,
                    &literal_of_token,
                    &line_prefix_of_token,
                    r.rule_id,
                    fid,
                    &[],
                    0,
                    &mut visited,
                    &mut sub_prefixes,
                );
            }
            for (pref, auto_lvl) in sub_prefixes {
                let lvl = match r.level {
                    LevelSpec::Fixed(n) => n,
                    LevelSpec::PrefixChar(ch) => {
                        let count = pref.trim_start().bytes().take_while(|&b| b == ch).count();
                        if count > 0 {
                            count.clamp(1, 6) as u8
                        } else {
                            auto_lvl
                        }
                    }
                    _ => auto_lvl,
                };
                prefixes.push((pref, lvl));
            }
        }
    }

    if prefixes.is_empty() {
        if let Some(spec) = &program.outline {
            if let (Some(decl_rule_id), Some(name_field_id)) = (
                program
                    .rules
                    .iter()
                    .position(|r| r.name == spec.decl_rule)
                    .map(|i| i as RuleId),
                program.field_id(&spec.name_field),
            ) {
                let mut visited = HashSet::new();
                collect_outline_prefixes(
                    program,
                    &literal_of_token,
                    &line_prefix_of_token,
                    decl_rule_id,
                    name_field_id,
                    &[],
                    0,
                    &mut visited,
                    &mut prefixes,
                );
            }
        }
    }

    if prefixes.is_empty() {
        return Ok(None);
    }

    let mut dedup: BTreeMap<String, u8> = BTreeMap::new();
    for (prefix, level) in prefixes {
        if !prefix.is_empty() && prefix.len() <= 32 {
            dedup.entry(prefix).or_insert(level);
        }
    }

    let mut rules: Vec<OutlineRuleWire> = dedup
        .into_iter()
        .map(|(prefix, level)| {
            let strip_prefix = prefix.ends_with(char::is_whitespace);
            OutlineRuleWire {
                prefix,
                level: level.clamp(1, 6),
                strip_prefix,
            }
        })
        .collect();
    rules.sort_by(|a, b| {
        b.prefix
            .len()
            .cmp(&a.prefix.len())
            .then_with(|| a.prefix.cmp(&b.prefix))
    });
    rules.truncate(MAX_APE_OUTLINE_RULES);

    if rules.is_empty() {
        return Ok(None);
    }

    let json = serde_json::to_vec_pretty(&rules)
        .map_err(|e| CoreError::Runtime(format!("failed to serialize outline.json: {e}")))?;
    OutlineRules::parse(&json).map_err(map_ape_error)?;
    Ok(Some(json))
}

#[allow(clippy::too_many_arguments)]
fn collect_outline_prefixes(
    program: &GrammarProgram,
    literal_of_token: &HashMap<u32, String>,
    line_prefix_of_token: &HashMap<u32, String>,
    rule_id: RuleId,
    name_field_id: u32,
    leading: &[String],
    depth: usize,
    visited: &mut HashSet<RuleId>,
    out: &mut Vec<(String, u8)>,
) {
    if depth > 4 || !visited.insert(rule_id) {
        return;
    }
    let Some(rule) = program.rules.get(rule_id as usize) else {
        visited.remove(&rule_id);
        return;
    };

    for alt in &rule.alts {
        let mut prefix_tokens: Vec<String> = leading.to_vec();
        let mut hit_name_directly = false;
        let mut line_prefix_hit: Option<String> = None;
        let mut first_subrule: Option<RuleId> = None;

        for step in &alt.steps {
            if step.field == Some(name_field_id) {
                hit_name_directly = true;
                if prefix_tokens.is_empty() {
                    if let Atom::Tok(tid) | Atom::TokAdjacent(tid) = step.atom {
                        line_prefix_hit = line_prefix_of_token.get(&tid).cloned();
                    }
                }
                break;
            }
            match step.atom {
                Atom::Tok(tid) | Atom::TokAdjacent(tid) => {
                    if let Some(lit) = literal_of_token.get(&tid) {
                        prefix_tokens.push(lit.clone());
                    } else {
                        break;
                    }
                }
                Atom::Rule(sub_id) => {
                    if prefix_tokens.is_empty() {
                        first_subrule = Some(sub_id);
                    }
                    break;
                }
                _ => break,
            }
        }

        if hit_name_directly {
            if !prefix_tokens.is_empty() {
                let prefix = join_outline_prefix(&prefix_tokens);
                let level = if prefix == "[[" { 2 } else { 1 };
                out.push((prefix, level));
            } else if let Some(lp) = line_prefix_hit {
                out.push((lp, 1));
            }
        } else if let Some(sub_id) = first_subrule {
            collect_outline_prefixes(
                program,
                literal_of_token,
                line_prefix_of_token,
                sub_id,
                name_field_id,
                &prefix_tokens,
                depth + 1,
                visited,
                out,
            );
        }
    }

    visited.remove(&rule_id);
}

fn join_outline_prefix(tokens: &[String]) -> String {
    if tokens.is_empty() {
        return String::new();
    }
    let all_punct = tokens
        .iter()
        .all(|t| t.chars().all(|c| !c.is_alphanumeric() && !c.is_whitespace()));
    if all_punct {
        tokens.concat()
    } else {
        let mut joined = tokens.join(" ");
        joined.push(' ');
        joined
    }
}

fn highlight_to_ape_category(kind: HighlightKind) -> &'static str {
    match kind {
        HighlightKind::Keyword => "keyword",
        HighlightKind::Constant => "constant",
        HighlightKind::Number => "number",
        HighlightKind::String => "string",
        HighlightKind::Comment => "comment",
        HighlightKind::Function => "function",
        HighlightKind::Type => "type",
        HighlightKind::Property | HighlightKind::Variable => "variable",
        HighlightKind::Operator | HighlightKind::Punctuation | HighlightKind::Error => {
            "punctuation"
        }
    }
}

fn fold_to_ape_kind(kind: FoldKind) -> FoldingKind {
    match kind {
        FoldKind::Region => FoldingKind::Region,
        FoldKind::Comment => FoldingKind::Comment,
        FoldKind::Imports => FoldingKind::Imports,
    }
}

fn is_ape_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

fn has_control_chars(s: &str) -> bool {
    s.bytes().any(|b| b < 0x20 || b == 0x7f)
}

fn valid_ape_key(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && s.bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.'))
}

fn sanitize_ape_key_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            let lc = c.to_ascii_lowercase();
            if matches!(lc, 'a'..='z' | '0'..='9' | '-' | '_') {
                lc
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c| c == '-' || c == '_');
    if trimmed.is_empty() {
        "lang".to_string()
    } else if trimmed.len() > 48 {
        trimmed[..48].to_string()
    } else {
        trimmed.to_string()
    }
}

fn map_ape_error(err: auto_ape::Error) -> CoreError {
    match err {
        auto_ape::Error::Io(io_err) => CoreError::io(None, io_err),
        auto_ape::Error::Integrity => CoreError::IntegrityMismatch,
        auto_ape::Error::Trust(msg) => CoreError::InvalidContainer(format!("ape trust error: {msg}")),
        other => CoreError::InvalidInput(other.to_string()),
    }
}

const DIST_MANIFEST_SCHEMA: &str = "auto-parser.dist/v1";

/// Batch-packages every grammar directory containing `grammar.at` under `opts.grammars_dir`,
/// emitting `<language>.apepkg` files plus a deterministic `manifest.json` in `opts.out_dir`.
pub fn pack_all_grammars(opts: &PackAllOptions<'_>) -> Result<PackAllReport> {
    if !opts.grammars_dir.is_dir() {
        return Err(CoreError::InvalidInput(format!(
            "`{}` is not a grammar root directory",
            opts.grammars_dir.display()
        )));
    }
    let mut subdirs: Vec<std::path::PathBuf> = fs::read_dir(opts.grammars_dir)
        .map_err(|e| CoreError::io(opts.grammars_dir.display().to_string(), e))?
        .filter_map(|e| e.ok().map(|ent| ent.path()))
        .filter(|p| p.is_dir() && p.join("grammar.at").is_file())
        .collect();
    subdirs.sort();
    if subdirs.is_empty() {
        return Err(CoreError::InvalidInput(format!(
            "no grammar subdirectories containing `grammar.at` found under `{}`",
            opts.grammars_dir.display()
        )));
    }

    fs::create_dir_all(opts.out_dir)
        .map_err(|e| CoreError::io(opts.out_dir.display().to_string(), e))?;

    let mut packages = Vec::with_capacity(subdirs.len());
    for gdir in subdirs {
        let dir_slug = gdir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("lang");
        let tmp_out = opts.out_dir.join(format!("{dir_slug}.apepkg"));
        let summary = pack_grammar_dir(&PackOptions {
            grammar_dir: &gdir,
            out_path: Some(&tmp_out),
            id: None,
            version: None,
            language: None,
            suffixes: None,
            host: opts.host,
            host_api: opts.host_api,
            publisher: opts.publisher,
            sign_key: opts.sign_key,
            embed_apg: opts.embed_apg,
            profile: opts.profile,
        })?;
        let final_name = format!("{}.apepkg", summary.language);
        let final_path = opts.out_dir.join(&final_name);
        if final_path != tmp_out {
            fs::rename(&tmp_out, &final_path)
                .map_err(|e| CoreError::io(final_path.display().to_string(), e))?;
        }
        let raw_bytes = fs::read(&final_path)
            .map_err(|e| CoreError::io(final_path.display().to_string(), e))?;
        let file_blake3 = blake3::hash(&raw_bytes).to_hex().to_string();
        let inspected = inspect_apepkg_file(&final_path)?;
        let abi = inspected
            .apg_info
            .as_ref()
            .map(|a| a.abi.clone())
            .unwrap_or_else(AbiVersions::v1);
        let has_hl = inspected.apg_info.as_ref().is_some_and(|a| a.has_highlights);
        let has_fld = inspected.apg_info.as_ref().is_some_and(|a| a.has_folds);

        packages.push(PackDistEntry {
            file: final_name,
            id: summary.id,
            version: summary.version,
            language: summary.language,
            suffixes: summary.suffixes,
            host: summary.host,
            host_api: summary.host_api,
            bytes: raw_bytes.len() as u64,
            digest: summary.digest,
            file_blake3,
            grammar_id: summary.grammar_id,
            has_highlights: has_hl,
            has_folds: has_fld,
            has_injections: summary.has_injections,
            has_outline: summary.has_outline,
            signed: summary.signed,
            abi,
        });
    }

    let manifest_path = opts.out_dir.join("manifest.json");
    let report = PackAllReport {
        schema: DIST_MANIFEST_SCHEMA.to_string(),
        out_dir: opts.out_dir.display().to_string(),
        manifest_path: manifest_path.display().to_string(),
        package_count: packages.len(),
        packages,
    };
    let manifest_json = serde_json::to_string_pretty(&report)
        .map_err(|e| CoreError::Runtime(format!("failed to serialize dist manifest: {e}")))?;
    fs::write(&manifest_path, manifest_json)
        .map_err(|e| CoreError::io(manifest_path.display().to_string(), e))?;
    Ok(report)
}

/// Validates a distribution directory (containing `manifest.json`) or manifest file directly,
/// verifying file lengths, BLAKE3 hashes, and `inspect_apepkg_file` integrity on every `.apepkg`.
pub fn verify_pack_dist(manifest_or_dir: &Path) -> Result<DistVerifyReport> {
    let manifest_path = if manifest_or_dir.is_dir() {
        manifest_or_dir.join("manifest.json")
    } else {
        manifest_or_dir.to_path_buf()
    };
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|e| CoreError::io(manifest_path.display().to_string(), e))?;
    let report: PackAllReport = serde_json::from_str(&raw).map_err(|e| {
        CoreError::InvalidContainer(format!("invalid dist manifest `{}`: {e}", manifest_path.display()))
    })?;
    if report.schema != DIST_MANIFEST_SCHEMA {
        return Err(CoreError::InvalidContainer(format!(
            "unsupported dist manifest schema `{}` (expected `{DIST_MANIFEST_SCHEMA}`)",
            report.schema
        )));
    }
    let base_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let mut entries = Vec::with_capacity(report.packages.len());
    for pkg_entry in &report.packages {
        let pkg_path = base_dir.join(&pkg_entry.file);
        if !pkg_path.is_file() {
            return Err(CoreError::InvalidInput(format!(
                "missing distribution package `{}` referenced by manifest",
                pkg_path.display()
            )));
        }
        let raw_bytes = fs::read(&pkg_path)
            .map_err(|e| CoreError::io(pkg_path.display().to_string(), e))?;
        if raw_bytes.len() as u64 != pkg_entry.bytes {
            return Err(CoreError::IntegrityMismatch);
        }
        let actual_blake3 = blake3::hash(&raw_bytes).to_hex().to_string();
        if actual_blake3 != pkg_entry.file_blake3 {
            return Err(CoreError::IntegrityMismatch);
        }
        let inspected = inspect_apepkg_file(&pkg_path)?;
        if inspected.digest != pkg_entry.digest
            || inspected.id != pkg_entry.id
            || inspected.version != pkg_entry.version
            || inspected.signed != pkg_entry.signed
        {
            return Err(CoreError::IntegrityMismatch);
        }
        entries.push(DistVerifyEntry {
            file: pkg_entry.file.clone(),
            id: pkg_entry.id.clone(),
            version: pkg_entry.version.clone(),
            language: pkg_entry.language.clone(),
            ok: true,
            signed: inspected.signed,
            digest: inspected.digest,
        });
    }

    Ok(DistVerifyReport {
        schema: report.schema,
        manifest_path: manifest_path.display().to_string(),
        package_count: report.packages.len(),
        verified: entries.len(),
        entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn test_grammar_dir(tmp: &Path, with_pack_at: bool) -> PathBuf {
        let dir = tmp.join("mini-sql");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("grammar.at"),
            r#"grammar(name: "mini-sql", revision: 1, newline: false, stmt-end: ["semi"], sync: ["semi"]) {
    tokens {
        ws(trivia: true) { charset: " \t\r\n" }
        line-comment(trivia: true) { line-comment: "--" }
        block-comment(trivia: true) { block-comment: "/*", close: "*/", nested: false }
        kw-create { literal: "CREATE" }
        kw-table { literal: "TABLE" }
        kw-select { literal: "SELECT" }
        kw-true { literal: "TRUE" }
        lparen { literal: "(" }
        rparen { literal: ")" }
        semi { literal: ";" }
        string { quote: "'", escape: true }
        number { charset: "0-9", cont: "0-9." }
        ident { charset: "a-zA-Z_", cont: "a-zA-Z0-9_" }
    }
    rules {
        program { list { ref(of: "stmt") } }
        stmt {
            alt {
                tok(of: "kw-create")
                tok(of: "kw-table")
                tok(of: "ident", field: "name")
                tok(of: "lparen")
                tok(of: "ident")
                tok(of: "rparen")
            }
            alt {
                tok(of: "kw-select")
                tok(of: "ident")
            }
        }
    }
    outline {
        decl-rule: "stmt"
        name-field: "name"
    }
}
"#,
        )
        .unwrap();
        fs::write(
            dir.join("highlights.at"),
            r#"highlights(version: 1) {
    token(of: "kw-create", capture: "keyword")
    token(of: "kw-table", capture: "keyword")
    token(of: "kw-select", capture: "keyword")
    token(of: "kw-true", capture: "constant")
    token(of: "line-comment", capture: "comment")
    token(of: "block-comment", capture: "comment")
    token(of: "string", capture: "string")
    token(of: "number", capture: "number")
}
"#,
        )
        .unwrap();
        fs::write(
            dir.join("folds.at"),
            r#"folds(version: 1) {
    rule(of: "stmt", kind: "region", min-lines: 2)
    token(of: "block-comment", kind: "comment", min-lines: 2)
}
"#,
        )
        .unwrap();
        if with_pack_at {
            fs::write(
                dir.join("pack.at"),
                "pack(id: \"auto.lang.mini-sql\", version: \"0.2.0\", language: \"mini-sql\", suffixes: [\".msql\"], host: \"autoedit\", host_api: \"1.0.0\")\n",
            )
            .unwrap();
        }
        dir
    }

    #[test]
    fn pack_defaults_and_inspect_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let gdir = test_grammar_dir(tmp.path(), false);
        let out_pkg = tmp.path().join("mini-sql.apepkg");

        let summary = pack_grammar_dir(&PackOptions {
            grammar_dir: &gdir,
            out_path: Some(&out_pkg),
            id: None,
            version: None,
            language: None,
            suffixes: None,
            host: None,
            host_api: None,
            publisher: None,
            sign_key: None,
            embed_apg: true,
            profile: None,
        })
        .unwrap();

        assert_eq!(summary.id, "auto.lang.mini-sql");
        assert_eq!(summary.version, "0.1.0");
        assert!(summary.embedded_apg);
        assert!(!summary.signed);
        assert_eq!(summary.contributions.len(), 4);

        let report = inspect_apepkg_file(&out_pkg).unwrap();
        assert!(report.has_embedded_apg);
        let apg_info = report.apg_info.unwrap();
        assert!(apg_info.has_highlights);
        assert!(apg_info.has_folds);

        let artifact = extract_apg_from_apepkg(&out_pkg).unwrap();
        assert_eq!(artifact.program.name, "mini-sql");
    }

    #[test]
    fn pack_with_pack_at_and_signature_and_tamper_detection() {
        let tmp = TempDir::new().unwrap();
        let gdir = test_grammar_dir(tmp.path(), true);
        let out_pkg = tmp.path().join("signed.apepkg");
        let key_path = tmp.path().join("test-key.json");
        let kp = KeyPairFile::generate("auto-test-key").unwrap();
        kp.save(&key_path).unwrap();

        let summary = pack_grammar_dir(&PackOptions {
            grammar_dir: &gdir,
            out_path: Some(&out_pkg),
            id: None,
            version: None,
            language: None,
            suffixes: None,
            host: None,
            host_api: None,
            publisher: Some("auto-stack"),
            sign_key: Some(&key_path),
            embed_apg: true,
            profile: None,
        })
        .unwrap();

        assert_eq!(summary.version, "0.2.0");
        assert!(summary.signed);
        assert_eq!(summary.publisher.as_deref(), Some("auto-stack"));
        assert_eq!(summary.suffixes, vec![".msql"]);

        let mut bytes = fs::read(&out_pkg).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0x01;
        fs::write(&out_pkg, &bytes).unwrap();

        assert!(inspect_apepkg_file(&out_pkg).is_err());
    }
}
