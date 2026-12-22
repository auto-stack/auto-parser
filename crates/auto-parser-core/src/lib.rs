pub mod apd;
pub mod apg;
pub mod bench;
pub mod corpus;
pub mod error;
pub mod fold;
pub mod format;
pub mod highlight;
pub mod injection;
pub mod outline;
pub mod pack;
pub mod scaffold;
pub mod session;
pub mod symbols;
pub mod workspace_index;

use std::fs;
use std::path::{Path, PathBuf};

use ace_syntax_grammar::{
    compile as ace_compile, compile_profile as ace_compile_profile,
    compile_profile_overlay as ace_compile_profile_overlay, inspect_overlay_header, CompileDiag,
};
use serde::Serialize;

pub use ace_syntax_runtime::cst::{FLAG_ERROR, FLAG_MISSING};
pub use ace_syntax_runtime::program::GrammarProgram;
pub use crate::apd::{
    ApdArtifact, APD_FLAG_HAS_LOWER_ABC, APD_MAGIC, MAX_APD_PAYLOAD_BYTES,
};
pub use crate::apg::{
    AbiVersions, ApgArtifact, ApgHeader, OverlayManifest, OverlayManifestEntry,
    APG_CONTAINER_VERSION, APG_CONTAINER_VERSION_V2, APG_MAGIC,
};
pub use crate::bench::{run_benchmark, BenchReport};
pub use crate::corpus::{
    discover_and_run_corpus, discover_and_run_corpus_with_queries, format_corpus, parse_corpus,
    run_corpus_file, run_corpus_file_with_queries, CaseOutcome, CorpusCase, CorpusFile,
    CorpusRunSummary, FileRunReport, HeaderStyle, PackRunReport,
};
pub use crate::error::{CoreError, Diagnostic, Result};
pub use crate::fold::{compile_folds, fold_session, FoldKind, FoldProgram, FoldRegion, FoldRule};
pub use crate::format::{
    format_sexpr_diff, normalize_sexpr, render_parse_output, render_structural_sexpr,
    safe_kind_name, OutputFormat, RenderOptions,
};
pub use crate::highlight::{
    compile_highlights, highlight_session, render_ansi_highlights, HighlightKind,
    HighlightProgram, HighlightRule, HighlightSpan, LineRange,
};
pub use crate::injection::{
    compile_injections, highlight_injected_session, render_ansi_joint_highlights,
    render_injected_parse_output, EmbeddedParse, InjectionEditStats, InjectionLangSource,
    InjectionMatcher, InjectionProgram, InjectionRegion, InjectionRule, InjectionSession,
    JointHighlightSpan, LanguageRegistry, LoadedLanguage,
};
pub use crate::outline::{
    compile_outline, extract_outline_tree, flatten_outline_tree, outline_tree_session,
    render_outline_tree_text, LevelSpec, NameSelector, OutlineKind, OutlineNode, OutlineProgram,
    OutlineRule, OutlineRuleMode,
};
pub use crate::pack::{
    extract_apg_from_apepkg, extract_injections_from_apepkg, inspect_apepkg_file,
    pack_all_grammars, pack_grammar_dir, pack_grammar_dir_with_dialect, verify_pack_dist,
    ApgEmbeddedInfo, DialectEmbeddedInfo, DialectPackInput, DistVerifyEntry, DistVerifyReport,
    EditorParserEmbeddedInfo, PackAllOptions, PackAllReport, PackContributionSummary,
    PackDistEntry, PackMetadata, PackOptions, PackSummary, PkgInspectReport,
    EMBEDDED_SYMBOLS_ENTRY,
};
pub use crate::scaffold::{init_project, starter_grammar_source, starter_sample_source, InitReport};
pub use crate::session::{
    AppliedEdit, IncrementalStats, OutlineEntry, ParserSession, TextEditSpec,
};
pub use crate::symbols::{
    compile_symbols, extract_file_symbols, extract_file_symbols_from_cst,
    extract_file_symbols_from_text, FileSymbolTable, ImportEntry, SymbolDeclRule, SymbolEntry,
    SymbolFieldSelector, SymbolImportRule, SymbolKind, SymbolOccurrence, SymbolProgram,
    MAX_FILE_REFERENCES, SYM_MAGIC, SYM_VERSION,
};
pub use crate::workspace_index::{
    HoverSummary, NavLocation, ScanReport, WorkspaceIndexBudget, WorkspaceIndexStats,
    WorkspaceSymbolIndex, WorkspaceSymbolMatch, WorkspaceUpdateOutcome,
};

/// Summary returned after validating a `.at` grammar source (and optional queries).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckSummary {
    pub grammar_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub grammar_id: String,
    pub token_count: usize,
    pub rule_count: usize,
    pub pratt_count: usize,
    pub has_highlights: bool,
    pub has_folds: bool,
    pub has_injections: bool,
    pub has_outline: bool,
    pub abi: AbiVersions,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlay_manifest: Option<OverlayManifest>,
}

/// Summary returned after compiling a `.at` grammar source into a `.apg` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompileSummary {
    pub grammar_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub grammar_id: String,
    pub output_path: String,
    pub output_bytes: u64,
    pub blake3: String,
    pub has_highlights: bool,
    pub has_folds: bool,
    pub has_injections: bool,
    pub has_outline: bool,
    pub abi: AbiVersions,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlay_manifest: Option<OverlayManifest>,
}

/// Compiles an Atom `grammar-contract v1` source string into a validated `GrammarProgram`.
pub fn compile_grammar(source: &str, profile: Option<&str>) -> Result<GrammarProgram> {
    let result = match profile {
        Some(p) => ace_compile_profile(source, p),
        None => ace_compile(source),
    };
    let program = result.map_err(|diags| CoreError::Compile {
        diags: diags.into_iter().map(map_compile_diag).collect(),
    })?;
    program.validate_references()?;
    Ok(program)
}

/// Compiles a base Atom grammar with zero or more ordered overlay sources.
///
/// When `overlay_sources` is empty, delegates directly to `compile_grammar` and returns `None`
/// for the manifest so existing `APG1` outputs remain byte-identical.
pub fn compile_grammar_with_overlays(
    base_source: &str,
    profile: Option<&str>,
    overlay_sources: &[&str],
) -> Result<(GrammarProgram, Option<OverlayManifest>)> {
    if overlay_sources.is_empty() {
        return Ok((compile_grammar(base_source, profile)?, None));
    }
    let program = ace_compile_profile_overlay(base_source, profile, overlay_sources).map_err(
        |diags| CoreError::Compile {
            diags: diags.into_iter().map(map_compile_diag).collect(),
        },
    )?;
    program.validate_references()?;

    let mut overlays = Vec::with_capacity(overlay_sources.len());
    let mut base_name = String::new();
    for src in overlay_sources {
        let hdr = inspect_overlay_header(src).map_err(|diags| CoreError::Compile {
            diags: diags.into_iter().map(map_compile_diag).collect(),
        })?;
        if base_name.is_empty() {
            base_name = hdr.extends.clone();
        }
        overlays.push(OverlayManifestEntry {
            name: hdr.name,
            revision: hdr.revision,
            blake3: blake3::hash(src.as_bytes()).to_hex().to_string(),
        });
    }
    let manifest = OverlayManifest {
        base_name,
        base_blake3: blake3::hash(base_source.as_bytes()).to_hex().to_string(),
        overlays,
    };
    Ok((program, Some(manifest)))
}

/// Validates an Atom grammar file on disk without emitting a binary artifact.
pub fn check_grammar_file(path: &Path, profile: Option<&str>) -> Result<CheckSummary> {
    check_grammar_file_with_queries(path, profile, None, None)
}

/// Validates a grammar file plus optional `highlights.at` / `folds.at` query files.
pub fn check_grammar_file_with_queries(
    path: &Path,
    profile: Option<&str>,
    highlights_path: Option<&Path>,
    folds_path: Option<&Path>,
) -> Result<CheckSummary> {
    check_grammar_file_full(path, profile, highlights_path, folds_path, None)
}

/// Validates a grammar file plus optional `highlights.at`, `folds.at`, and `injections.at` files.
pub fn check_grammar_file_full(
    path: &Path,
    profile: Option<&str>,
    highlights_path: Option<&Path>,
    folds_path: Option<&Path>,
    injections_path: Option<&Path>,
) -> Result<CheckSummary> {
    check_grammar_file_all(
        path,
        profile,
        highlights_path,
        folds_path,
        injections_path,
        None,
    )
}

/// Validates a grammar file plus optional `highlights.at`, `folds.at`, `injections.at`, and `outline.at` files.
pub fn check_grammar_file_all(
    path: &Path,
    profile: Option<&str>,
    highlights_path: Option<&Path>,
    folds_path: Option<&Path>,
    injections_path: Option<&Path>,
    outline_path: Option<&Path>,
) -> Result<CheckSummary> {
    check_grammar_file_with_overlays(
        path,
        profile,
        &[],
        highlights_path,
        folds_path,
        injections_path,
        outline_path,
    )
}

/// Validates a grammar file plus ordered overlays and optional query files.
pub fn check_grammar_file_with_overlays(
    path: &Path,
    profile: Option<&str>,
    overlay_paths: &[PathBuf],
    highlights_path: Option<&Path>,
    folds_path: Option<&Path>,
    injections_path: Option<&Path>,
    outline_path: Option<&Path>,
) -> Result<CheckSummary> {
    let source = fs::read_to_string(path).map_err(|e| CoreError::io(path.display().to_string(), e))?;
    let mut overlay_sources = Vec::with_capacity(overlay_paths.len());
    for op in overlay_paths {
        overlay_sources.push(
            fs::read_to_string(op).map_err(|e| CoreError::io(op.display().to_string(), e))?,
        );
    }
    let overlay_refs: Vec<&str> = overlay_sources.iter().map(String::as_str).collect();
    let (program, overlay_manifest) =
        compile_grammar_with_overlays(&source, profile, &overlay_refs)?;
    let has_highlights = if let Some(hp) = highlights_path {
        let hsrc = fs::read_to_string(hp).map_err(|e| CoreError::io(hp.display().to_string(), e))?;
        compile_highlights(&hsrc, &program)?;
        true
    } else {
        false
    };
    let has_folds = if let Some(fp) = folds_path {
        let fsrc = fs::read_to_string(fp).map_err(|e| CoreError::io(fp.display().to_string(), e))?;
        compile_folds(&fsrc, &program)?;
        true
    } else {
        false
    };
    let has_injections = if let Some(ip) = injections_path {
        let isrc = fs::read_to_string(ip).map_err(|e| CoreError::io(ip.display().to_string(), e))?;
        compile_injections(&isrc, &program)?;
        true
    } else {
        false
    };
    let has_outline = if let Some(op) = outline_path {
        let osrc = fs::read_to_string(op).map_err(|e| CoreError::io(op.display().to_string(), e))?;
        compile_outline(&osrc, &program)?;
        true
    } else {
        false
    };

    Ok(CheckSummary {
        grammar_name: program.name.clone(),
        profile: profile.map(str::to_string),
        grammar_id: program.grammar_id().as_str().to_string(),
        token_count: program.tokens.len(),
        rule_count: program.rules.len(),
        pratt_count: program.pratt.len(),
        has_highlights,
        has_folds,
        has_injections,
        has_outline,
        abi: AbiVersions::for_program(&program),
        overlay_manifest,
    })
}

/// Compiles a `.at` grammar file and writes the `.apg` artifact to `out_path`.
pub fn compile_grammar_file(
    grammar_path: &Path,
    out_path: &Path,
    profile: Option<&str>,
) -> Result<CompileSummary> {
    compile_grammar_file_full(grammar_path, out_path, profile, None, None, None)
}

/// Compiles a `.at` grammar file with optional `highlights.at` and `folds.at` payloads.
pub fn compile_grammar_file_with_queries(
    grammar_path: &Path,
    out_path: &Path,
    profile: Option<&str>,
    highlights_path: Option<&Path>,
    folds_path: Option<&Path>,
) -> Result<CompileSummary> {
    compile_grammar_file_full(
        grammar_path,
        out_path,
        profile,
        highlights_path,
        folds_path,
        None,
    )
}

/// Compiles a `.at` grammar file with optional `highlights.at`, `folds.at`, and `injections.at` payloads.
pub fn compile_grammar_file_full(
    grammar_path: &Path,
    out_path: &Path,
    profile: Option<&str>,
    highlights_path: Option<&Path>,
    folds_path: Option<&Path>,
    injections_path: Option<&Path>,
) -> Result<CompileSummary> {
    compile_grammar_file_all(
        grammar_path,
        out_path,
        profile,
        highlights_path,
        folds_path,
        injections_path,
        None,
    )
}

/// Compiles a `.at` grammar file with optional `highlights.at`, `folds.at`, `injections.at`, and `outline.at` payloads.
pub fn compile_grammar_file_all(
    grammar_path: &Path,
    out_path: &Path,
    profile: Option<&str>,
    highlights_path: Option<&Path>,
    folds_path: Option<&Path>,
    injections_path: Option<&Path>,
    outline_path: Option<&Path>,
) -> Result<CompileSummary> {
    compile_grammar_file_with_overlays(
        grammar_path,
        out_path,
        profile,
        &[],
        highlights_path,
        folds_path,
        injections_path,
        outline_path,
    )
}

/// Compiles a `.at` grammar file plus ordered overlays and optional query payloads into `.apg` (`APG1`/`APG2`).
pub fn compile_grammar_file_with_overlays(
    grammar_path: &Path,
    out_path: &Path,
    profile: Option<&str>,
    overlay_paths: &[PathBuf],
    highlights_path: Option<&Path>,
    folds_path: Option<&Path>,
    injections_path: Option<&Path>,
    outline_path: Option<&Path>,
) -> Result<CompileSummary> {
    let source = fs::read_to_string(grammar_path)
        .map_err(|e| CoreError::io(grammar_path.display().to_string(), e))?;
    let mut overlay_sources = Vec::with_capacity(overlay_paths.len());
    for op in overlay_paths {
        overlay_sources.push(
            fs::read_to_string(op).map_err(|e| CoreError::io(op.display().to_string(), e))?,
        );
    }
    let overlay_refs: Vec<&str> = overlay_sources.iter().map(String::as_str).collect();
    let (program, overlay_manifest) =
        compile_grammar_with_overlays(&source, profile, &overlay_refs)?;
    let hl_bytes = if let Some(hp) = highlights_path {
        let hsrc = fs::read_to_string(hp).map_err(|e| CoreError::io(hp.display().to_string(), e))?;
        Some(compile_highlights(&hsrc, &program)?.encode_canonical()?)
    } else {
        None
    };
    let fld_bytes = if let Some(fp) = folds_path {
        let fsrc = fs::read_to_string(fp).map_err(|e| CoreError::io(fp.display().to_string(), e))?;
        Some(compile_folds(&fsrc, &program)?.encode_canonical()?)
    } else {
        None
    };
    let inj_bytes = if let Some(ip) = injections_path {
        let isrc = fs::read_to_string(ip).map_err(|e| CoreError::io(ip.display().to_string(), e))?;
        Some(compile_injections(&isrc, &program)?.encode_canonical()?)
    } else {
        None
    };
    let out_bytes = if let Some(op) = outline_path {
        let osrc = fs::read_to_string(op).map_err(|e| CoreError::io(op.display().to_string(), e))?;
        Some(compile_outline(&osrc, &program)?.encode_canonical()?)
    } else {
        None
    };

    let artifact = ApgArtifact::new(program, profile.map(str::to_string), hl_bytes, fld_bytes)
        .with_injection_payload(inj_bytes)
        .with_outline_payload(out_bytes)
        .with_overlay_manifest(overlay_manifest.clone());
    let encoded = artifact.encode()?;
    artifact.write_to_file(out_path)?;
    Ok(CompileSummary {
        grammar_name: artifact.header.grammar_name.clone(),
        profile: artifact.header.profile.clone(),
        grammar_id: artifact.header.grammar_id.clone(),
        output_path: out_path.display().to_string(),
        output_bytes: encoded.len() as u64,
        blake3: artifact.content_blake3_hex()?,
        has_highlights: artifact.highlight_payload.is_some(),
        has_folds: artifact.fold_payload.is_some(),
        has_injections: artifact.injection_payload.is_some(),
        has_outline: artifact.outline_payload.is_some(),
        abi: artifact.header.abi.clone(),
        overlay_manifest,
    })
}

fn map_compile_diag(d: CompileDiag) -> Diagnostic {
    Diagnostic {
        severity: "compile-error",
        message: d.message,
        path: Some(d.path),
        start: None,
        end: None,
        line: None,
        col: None,
    }
}
