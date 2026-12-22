pub mod aace_codegen;
pub mod bootstrap;
pub mod codegen;
pub mod corpus;
pub mod domain;
pub mod error;
pub mod oracle;
pub mod pipeline;
pub mod plugin_host;
pub mod project;
pub mod schema;
pub mod units;

use std::fs;
use std::path::{Path, PathBuf};

use ace_syntax_runtime::program::GrammarProgram;
use auto_parser_core::{compile_grammar, compile_grammar_with_overlays, ApgArtifact};

pub use ace_av_core::ExecLimits;
pub use crate::aace_codegen::{
    assemble_aace_frontend_av_bundle, compile_aace_frontend_modules_on_av,
    compile_aace_frontend_on_av, compile_package_modules_on_av, compute_aace_source_hash,
    emit_aace_frontend_rust_fileset,
    compute_aace_source_hash_with_domain, default_aace_domain_map_for_program,
    detect_codec_version, generate_aace_frontend, generate_aace_frontend_from_files,
    generate_aace_frontend_from_files_with_domain, generate_aace_frontend_with_domain,
    load_aace_domain_map_from_dialect, load_aace_domain_map_from_file, run_aace_frontend_on_av,
    run_aace_frontend_on_av_with_limits, run_aace_frontend_on_av_with_steps,
    AaceAvVerifyStats, AaceDomainRoleEntry, AaceDomainRoleMap, AaceFrontendBundle,
    AaceFrontendCodegenReport, AaceFrontendFileDigest, AACE_DOMAIN_MAP_SCHEMA, AACE_FILE_AST,
    AACE_FILE_KINDS, AACE_FILE_LEXER, AACE_FILE_PARSER, AACE_FILE_RT,
    AACE_FRONTEND_CONTRACT_VERSION, AACE_FRONTEND_FILES, AACE_HOST_PAGE_ELEMS,
    AACE_INTERNAL_PAGE_ELEMS, AACE_MAX_SOURCE_BYTES, AACE_MAX_VERIFY_ANALYSIS_BYTES,
};
pub use crate::bootstrap::{
    encode_apir1_wire, load_bootstrap_specs_from_manifest, run_bootstrap_fixed_point, sha256_hex,
    validate_apir1_wire, Apir1Summary, BootstrapDialectReceipt, BootstrapFixedPointReport,
    BootstrapInputSpec, FROZEN_APG_CONTAINER_VERSION, FROZEN_BOOTSTRAP_WIRE_MAGIC,
    FROZEN_CODEGEN_IR_VERSION, FROZEN_DIALECT_SCHEMA_VERSION, FROZEN_GRAMMAR_SCHEMA_VERSION,
};
pub use crate::codegen::{
    codegen_bundle_from_manifest, codegen_from_files, codegen_from_files_with_options,
    compile_and_run_auto_projector_on_av, compile_and_run_auto_str_entry_on_av,
    compile_auto_projector_entry, compile_auto_str_entry, compute_codegen_source_hash,
    compute_codegen_source_hash_with_options, compute_rust_wire_parity, emit_auto,
    emit_auto_ast_structs, emit_auto_with_options, emit_rust, emit_rust_host_crate,
    emit_rust_with_options, encode_cst_wire, run_loaded_projector_on_av,
    run_loaded_str_entry_on_av, runtime_project_for_parity, AutoCodegenMode, BundleCodegenReport,
    BundleModuleReport, CodegenIr, CodegenLang, CodegenOptions, CodegenReport, RustCodegenTarget,
    WireParitySummary, GENERATOR_VERSION,
};
pub use crate::corpus::{
    parse_dialect_corpus, run_dialect_test_file, run_dialect_test_path, DialectCaseReport,
    DialectTestCase, DialectTestSummary, ExpectedOutcome,
};
pub use crate::domain::{
    compile_cte_plugin_abc, load_and_verify_cte_plugin, remap_program_spans, DialectDomainRow,
    DomainBinding, DomainDesugarTask, PluginOverrides,
};
pub use crate::error::{DialectDiagnostic, DialectError, Result};
pub use crate::oracle::{
    normalize_trap_name, run_differential_oracle, run_differential_oracle_with_options,
    BackendOutcome, DiffOracleReport, NativeCCompiler, OracleOptions, PythonRuntime,
};
pub use crate::pipeline::{
    emit_target, emit_target_with_options, lower_to_hir, lower_to_hir_with_options, run_av,
    run_av_with_options, AvRunReport, EmitReport, EmitTarget, EmittedFileEntry, HirArtifact,
    HirFnSummary,
};
pub use crate::plugin_host::{
    compile_dialect_to_apd, prepare_dialect_pack_input, DialectCacheKey, DialectExecReport,
    DialectGenerationHandle, DialectPluginHost, LoadedDialectGeneration,
    DEFAULT_DIALECT_CTE_MAX_FUEL, DEFAULT_DIALECT_CTE_MAX_MEM_BYTES,
    DEFAULT_DIALECT_CTE_MAX_OUTPUT_NODES,
};
pub use crate::project::{project_cst_to_ast, project_cst_with_domain};
pub use crate::schema::{
    compile_dialect, DeclAttrMapping, DiagRuleSpec, DialectCheckSummary, DialectProfile,
    DialectProgram, DialectUnitKind, ExtDeclMapping, SpecDeclMapping, TypeAliasMapping,
    UnitDeclSpec, UseDeclMapping, Wave1DeclsMapping,
};
pub use crate::units::{
    content_hash, extract_item_tree, project_unit_body_by_key, shift_domain_row_spans,
    DialectItemTree, DialectUnitKey, DialectUnitSession, ItemTreeEntry, ProjectionMeter,
    SealedUnit, UnitCatalogSnapshot, UnitChangeEvent, UnitEditOutcome, UnitEntry,
};

/// Load a `GrammarProgram` from either an Atom `.at` grammar file or a compiled `.apg` bundle.
pub fn load_grammar_any(path: &Path, profile: Option<&str>) -> Result<GrammarProgram> {
    load_grammar_any_with_overlays(path, profile, &[])
}

/// Load a `GrammarProgram` from `.at` (+ optional ordered overlays) or `.apg`.
pub fn load_grammar_any_with_overlays(
    path: &Path,
    profile: Option<&str>,
    overlay_paths: &[PathBuf],
) -> Result<GrammarProgram> {
    let is_apg = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("apg"));
    if is_apg {
        if !overlay_paths.is_empty() {
            return Err(DialectError::Core(auto_parser_core::CoreError::InvalidInput(
                "`--overlay` cannot be combined with `.apg` (overlays are already baked into `.apg`)".into(),
            )));
        }
        let artifact = ApgArtifact::read_from_file(path)?;
        Ok(artifact.program)
    } else {
        let source =
            fs::read_to_string(path).map_err(|e| DialectError::io(path.display().to_string(), e))?;
        if overlay_paths.is_empty() {
            compile_grammar(&source, profile).map_err(DialectError::from)
        } else {
            let mut ov_sources = Vec::with_capacity(overlay_paths.len());
            for op in overlay_paths {
                ov_sources.push(
                    fs::read_to_string(op)
                        .map_err(|e| DialectError::io(op.display().to_string(), e))?,
                );
            }
            let ov_refs: Vec<&str> = ov_sources.iter().map(String::as_str).collect();
            let (prog, _) = compile_grammar_with_overlays(&source, profile, &ov_refs)
                .map_err(DialectError::from)?;
            Ok(prog)
        }
    }
}

/// Compile and statically validate a `dialect.at` file on disk against a `.at` or `.apg` grammar.
pub fn check_dialect_files(
    grammar_path: &Path,
    dialect_path: &Path,
    profile: Option<&str>,
) -> Result<(GrammarProgram, DialectProgram, DialectCheckSummary)> {
    check_dialect_files_with_overlays(grammar_path, dialect_path, profile, &[])
}

/// Compile and statically validate a `dialect.at` file against a `.at` (+ overlays) or `.apg` grammar.
pub fn check_dialect_files_with_overlays(
    grammar_path: &Path,
    dialect_path: &Path,
    profile: Option<&str>,
    overlay_paths: &[PathBuf],
) -> Result<(GrammarProgram, DialectProgram, DialectCheckSummary)> {
    let grammar = load_grammar_any_with_overlays(grammar_path, profile, overlay_paths)?;
    let dialect_src = fs::read_to_string(dialect_path)
        .map_err(|e| DialectError::io(dialect_path.display().to_string(), e))?;
    let dialect = compile_dialect(&dialect_src, &grammar)?;
    let summary = dialect.check_summary();
    Ok((grammar, dialect, summary))
}
