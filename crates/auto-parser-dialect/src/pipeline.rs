use std::fs;
use std::path::Path;

use ace_a2x_c::CTargetProvider;
use ace_a2x_core::target::{Family, FilesetRequest, FragmentText, TargetProvider};
use ace_a2x_core::{semantic_fingerprint, FnFacts, SemanticView, Ty};
use ace_a2x_python::lower::{lower_language_fn_py, print_fragment as print_py_fragment};
use ace_a2x_python::{python_runtime_source, PythonTargetProvider};
use ace_a2x_rust::{
    assemble_language_file_set, canonical_execution_config, lower_language_program,
    RustTargetProvider,
};
use ace_av_core::abc_verify::LoadedModule;
use ace_av_core::contract::{ExecOutcome, Value};
use ace_av_core::{encode_abc, execute, verify_abc_bytes, verify_mir, CancelFlag, ExecLimits};
use ace_core::atom_text::Diagnostic as AceDiagnostic;
use ace_core::hir::HirDomain;
use ace_core::source::adapter::{
    compile_program_parts, complete_auto_signatures, RUNTIME_TEXT_CAPABILITY,
};
use ace_core::source::ast::{Item, Program, TypeRef};
use ace_core::verify::{
    verify_auto_language, verify_collections, verify_record, verify_scalar, verify_text,
    verify_text_record, CheckedModule,
};
use ace_syntax_runtime::program::GrammarProgram;
use auto_parser_core::ParserSession;
use serde::Serialize;

use crate::domain::{apply_domain_desugaring, DialectDomainRow, PluginOverrides};
use crate::error::{DialectDiagnostic, DialectError, Result};
use crate::project::project_cst_with_domain;
use crate::schema::{DialectProfile, DialectProgram};

/// Function summary projected into ACE HIR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HirFnSummary {
    pub name: String,
    pub params: Vec<String>,
    pub ret: String,
}

/// Verified ACE HIR artifact produced by `lower_to_hir`.
#[derive(Debug, Clone)]
pub struct HirArtifact {
    pub grammar_name: String,
    pub profile: String,
    pub module_path: String,
    pub input_hash: String,
    pub atom_text: String,
    pub functions: Vec<HirFnSummary>,
    pub domain_rows: Vec<DialectDomainRow>,
    pub checked: CheckedModule,
}

/// Execution report produced by running a dialect module in the AV VM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AvRunReport {
    pub grammar_name: String,
    pub profile: String,
    pub entry: String,
    pub input_hash: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_i32: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_i64: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_f64_bits: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_bool: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_display: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trap: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub steps: u64,
    pub peak_slot_bytes: u64,
    pub abc_bytes: usize,
}

/// Supported artifact emission targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EmitTarget {
    Rust,
    C,
    Python,
    Abc,
}

impl EmitTarget {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw {
            "rust" | "rs" => Ok(Self::Rust),
            "c" | "c11" => Ok(Self::C),
            "python" | "py" => Ok(Self::Python),
            "abc" => Ok(Self::Abc),
            other => Err(DialectError::Emit(format!(
                "unsupported emit target `{other}` (expected `rust`, `c`, `python`, or `abc`)"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::C => "c",
            Self::Python => "python",
            Self::Abc => "abc",
        }
    }
}

/// File entry recorded by `emit_target`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EmittedFileEntry {
    pub path: String,
    pub bytes: u64,
    pub blake3: String,
}

/// Output summary produced by `emit_target`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EmitReport {
    pub grammar_name: String,
    pub profile: String,
    pub entry: String,
    pub target: String,
    pub input_hash: String,
    pub output_dir: String,
    pub files: Vec<EmittedFileEntry>,
}

/// Parse `source` under `grammar`, project CST to spanned AST per `dialect`,
/// bind HIR under the configured profile, and verify with the corresponding `ace_core::verify` gate.
pub fn lower_to_hir(
    grammar: &GrammarProgram,
    dialect: &DialectProgram,
    source: &str,
    module_path: &str,
) -> Result<HirArtifact> {
    lower_to_hir_with_options(grammar, dialect, source, module_path, None, None)
}

/// Parse `source`, apply optional Level 1 / Level 2 domain desugaring (resolving plugins
/// relative to `dialect_base_dir` or via `plugin_overrides`), and verify through the single
/// `ace_core::verify` gate.
pub fn lower_to_hir_with_options(
    grammar: &GrammarProgram,
    dialect: &DialectProgram,
    source: &str,
    module_path: &str,
    dialect_base_dir: Option<&Path>,
    plugin_overrides: Option<&PluginOverrides>,
) -> Result<HirArtifact> {
    let session = ParserSession::new(grammar.clone(), source)?;
    let (program, domain_rows, domain_tasks) =
        project_cst_with_domain(&session, source, dialect)?;

    lower_program_to_hir(
        grammar,
        dialect,
        program,
        domain_rows,
        domain_tasks,
        source,
        module_path,
        dialect_base_dir,
        plugin_overrides,
    )
}

/// Lower an already-projected AST (e.g. from `DialectUnitSession` or `UnitCatalogSnapshot`)
/// through optional domain desugaring and the single `ace_core::verify` gate.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lower_program_to_hir(
    grammar: &GrammarProgram,
    dialect: &DialectProgram,
    mut program: Program,
    mut domain_rows: Vec<DialectDomainRow>,
    domain_tasks: Vec<crate::domain::DomainDesugarTask>,
    source: &str,
    module_path: &str,
    dialect_base_dir: Option<&Path>,
    plugin_overrides: Option<&PluginOverrides>,
) -> Result<HirArtifact> {
    if let Some(ref dom) = dialect.domain {
        apply_domain_desugaring(
            &mut program,
            &mut domain_rows,
            &domain_tasks,
            &dom.desugars,
            &dom.hidden_prefix,
            source,
            dialect_base_dir,
            plugin_overrides,
        )?;
    }

    if dialect.profile_kind == DialectProfile::Auto {
        complete_auto_signatures(&mut program)
            .map_err(|ds| DialectError::Hir(map_ace_diags(source, ds)))?;
    }

    let functions = summarize_ast_functions(&program);

    let mut capabilities = Vec::new();
    if dialect.profile_kind.allows_text() {
        capabilities.push(RUNTIME_TEXT_CAPABILITY.to_string());
    }
    let parts = compile_program_parts(
        &program,
        source,
        module_path,
        &capabilities,
        dialect.profile_kind.source_profile(),
    )
    .map_err(|ds| DialectError::Hir(map_ace_diags(source, ds)))?;

    let checked = match dialect.profile_kind {
        DialectProfile::ScalarI32 => verify_scalar(parts.bundle),
        DialectProfile::Text => verify_text(parts.bundle),
        DialectProfile::Record => verify_record(parts.bundle),
        DialectProfile::TextRecord => verify_text_record(parts.bundle),
        DialectProfile::Collections => verify_collections(parts.bundle),
        DialectProfile::Auto => verify_auto_language(parts.bundle),
    }
    .map_err(|ds| DialectError::Hir(map_ace_diags(source, ds)))?;

    Ok(HirArtifact {
        grammar_name: grammar.name.clone(),
        profile: dialect.profile.clone(),
        module_path: module_path.to_string(),
        input_hash: parts.input_hash,
        atom_text: parts.atom_text,
        functions,
        domain_rows,
        checked,
    })
}

/// Lower verified HIR to MIR -> ABC, verify ABC, and execute in the sandboxed AV VM.
pub fn run_av(
    grammar: &GrammarProgram,
    dialect: &DialectProgram,
    source: &str,
    module_path: &str,
    entry_override: Option<&str>,
    limits: Option<ExecLimits>,
) -> Result<AvRunReport> {
    run_av_with_options(
        grammar,
        dialect,
        source,
        module_path,
        entry_override,
        limits,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn run_av_with_options(
    grammar: &GrammarProgram,
    dialect: &DialectProgram,
    source: &str,
    module_path: &str,
    entry_override: Option<&str>,
    limits: Option<ExecLimits>,
    dialect_base_dir: Option<&Path>,
    plugin_overrides: Option<&PluginOverrides>,
) -> Result<AvRunReport> {
    let hir = lower_to_hir_with_options(
        grammar,
        dialect,
        source,
        module_path,
        dialect_base_dir,
        plugin_overrides,
    )?;
    run_av_from_checked(&hir, entry_override.unwrap_or(&dialect.entry), limits)
}

pub(crate) fn run_av_from_checked(
    hir: &HirArtifact,
    entry: &str,
    limits: Option<ExecLimits>,
) -> Result<AvRunReport> {
    let (abc_bytes, loaded) = compile_to_verified_abc(&hir.checked, entry)?;

    let cancel = CancelFlag::new(false);
    let limits = limits.unwrap_or_default();
    let (outcome, trace) = execute(&loaded, &limits, &cancel);

    let mut report = AvRunReport {
        grammar_name: hir.grammar_name.clone(),
        profile: hir.profile.clone(),
        entry: entry.to_string(),
        input_hash: hir.input_hash.clone(),
        status: String::new(),
        value_i32: None,
        value_i64: None,
        value_f64_bits: None,
        value_bool: None,
        value_display: None,
        trap: None,
        message: None,
        steps: 0,
        peak_slot_bytes: trace.peak_slot_bytes,
        abc_bytes: abc_bytes.len(),
    };

    match outcome {
        ExecOutcome::Success { value, steps } => {
            report.status = "ok".to_string();
            report.steps = steps;
            match value {
                Value::I32(v) => {
                    report.value_i32 = Some(v);
                    report.value_display = Some(v.to_string());
                }
                Value::I64(v) => {
                    report.value_i64 = Some(v);
                    report.value_display = Some(v.to_string());
                }
                Value::U64(v) => {
                    report.value_display = Some(v.to_string());
                }
                Value::U32(v) => {
                    report.value_display = Some(v.to_string());
                }
                Value::I8(v) => {
                    report.value_display = Some(v.to_string());
                }
                Value::U8(v) => {
                    report.value_display = Some(v.to_string());
                }
                Value::F32(v) => {
                    report.value_f64_bits = Some((v as f64).to_bits());
                    report.value_display = Some(v.to_string());
                }
                Value::F64(v) => {
                    report.value_f64_bits = Some(v.to_bits());
                    report.value_display = Some(v.to_string());
                }
                Value::Bool(b) => {
                    report.value_bool = Some(b);
                    report.value_display = Some(b.to_string());
                }
                Value::Str(h) => {
                    let s = String::from_utf8_lossy(h.bytes()).to_string();
                    report.value_display = Some(s);
                }
                Value::Unit => {
                    report.value_display = Some("()".to_string());
                }
                other => {
                    report.value_display = Some(format!("{other:?}"));
                }
            }
        }
        ExecOutcome::Trap { kind, .. } => {
            report.status = "trap".to_string();
            let code = kind.code().to_string();
            report.trap = Some(code.clone());
            report.message = Some(format!("AV trap: {code}"));
        }
        ExecOutcome::Resource { kind, message } => {
            report.status = "resource".to_string();
            report.trap = Some(kind.code().to_string());
            report.message = Some(message);
        }
        ExecOutcome::Cancelled => {
            report.status = "cancelled".to_string();
            report.message = Some("AV execution cancelled".to_string());
        }
        ExecOutcome::Error { message, .. } => {
            report.status = "error".to_string();
            report.message = Some(message);
        }
        ExecOutcome::Infra(msg) => {
            report.status = "infra".to_string();
            report.message = Some(msg);
        }
        ExecOutcome::Exit { code } => {
            report.status = "exit".to_string();
            report.value_i32 = Some(code);
            report.value_display = Some(code.to_string());
        }
    }

    Ok(report)
}

/// Emit Rust (`ace-a2x-rust`), C11 (`ace-a2x-c`), or verified `.abc` fileset into `out_dir`.
pub fn emit_target(
    grammar: &GrammarProgram,
    dialect: &DialectProgram,
    source: &str,
    module_path: &str,
    entry_override: Option<&str>,
    target: EmitTarget,
    out_dir: &Path,
) -> Result<EmitReport> {
    emit_target_with_options(
        grammar,
        dialect,
        source,
        module_path,
        entry_override,
        target,
        out_dir,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn emit_target_with_options(
    grammar: &GrammarProgram,
    dialect: &DialectProgram,
    source: &str,
    module_path: &str,
    entry_override: Option<&str>,
    target: EmitTarget,
    out_dir: &Path,
    dialect_base_dir: Option<&Path>,
    plugin_overrides: Option<&PluginOverrides>,
) -> Result<EmitReport> {
    let hir = lower_to_hir_with_options(
        grammar,
        dialect,
        source,
        module_path,
        dialect_base_dir,
        plugin_overrides,
    )?;
    let entry = entry_override.unwrap_or(&dialect.entry);
    emit_from_checked(&hir, dialect.profile_kind, source, entry, target, out_dir)
}

pub(crate) fn emit_from_checked(
    hir: &HirArtifact,
    profile_kind: DialectProfile,
    source: &str,
    entry: &str,
    target: EmitTarget,
    out_dir: &Path,
) -> Result<EmitReport> {
    fs::create_dir_all(out_dir)
        .map_err(|e| DialectError::io(out_dir.display().to_string(), e))?;

    let family = profile_kind.a2x_family();
    let mut written = Vec::new();
    match target {
        EmitTarget::Abc => {
            let (abc_bytes, _loaded) = compile_to_verified_abc(&hir.checked, entry)?;

            let abc_name = format!("{entry}.abc");
            let abc_hash = blake3::hash(&abc_bytes).to_hex().to_string();
            written.push(write_emitted_file(out_dir, &abc_name, &abc_bytes)?);

            let manifest = serde_json::json!({
                "schema": "auto-parser.dialect.abc/1",
                "grammar": hir.grammar_name,
                "profile": hir.profile,
                "entry": entry,
                "input_hash": hir.input_hash,
                "abc_file": abc_name,
                "abc_blake3": abc_hash,
                "abc_bytes": abc_bytes.len(),
            });
            let manifest_bytes = serde_json::to_string_pretty(&manifest)
                .map_err(|e| DialectError::Emit(e.to_string()))?;
            written.push(write_emitted_file(
                out_dir,
                "manifest.json",
                manifest_bytes.as_bytes(),
            )?);
        }
        EmitTarget::Rust => {
            if hir.checked.domain() == HirDomain::Closures {
                let view = SemanticView::from_checked(&hir.checked)
                    .map_err(|e| DialectError::Emit(e.to_string()))?;
                let rust_prog = lower_language_program(&view, entry)
                    .map_err(|e| DialectError::Emit(e.to_string()))?;
                let src_sha = ace_a2x_core::sha256::sha256_hex(source.as_bytes());
                let exec_cfg = canonical_execution_config("debug", 16_777_216, None, false, false);
                let fileset = assemble_language_file_set(
                    &view,
                    &rust_prog,
                    &hir.input_hash,
                    &src_sha,
                    &exec_cfg,
                    entry,
                );
                let mut out_files = Vec::with_capacity(fileset.files.len() + 1);
                for (name, body) in &fileset.files {
                    out_files.push(write_emitted_file(out_dir, name, body.as_bytes())?);
                }
                out_files.push(write_emitted_file(
                    out_dir,
                    "manifest.json",
                    fileset.manifest.as_bytes(),
                )?);
                written = out_files;
            } else {
                written = emit_with_provider(
                    &RustTargetProvider::v1(),
                    hir,
                    source,
                    family,
                    entry,
                    out_dir,
                )?;
            }
        }
        EmitTarget::Python => {
            if hir.checked.domain() == HirDomain::Closures {
                written = emit_python_language(hir, entry, out_dir)?;
            } else {
                written = emit_with_provider(
                    &PythonTargetProvider,
                    hir,
                    source,
                    family,
                    entry,
                    out_dir,
                )?;
            }
        }
        EmitTarget::C => {
            if hir.checked.domain() == HirDomain::Closures {
                return Err(DialectError::Emit(
                    "A2C target does not support full `auto` / closures profile (use `rust`, `python`, or `abc`)".into(),
                ));
            }
            written = emit_with_provider(
                &CTargetProvider::v1(),
                hir,
                source,
                family,
                entry,
                out_dir,
            )?;
        }
    }

    Ok(EmitReport {
        grammar_name: hir.grammar_name.clone(),
        profile: hir.profile.clone(),
        entry: entry.to_string(),
        target: target.as_str().to_string(),
        input_hash: hir.input_hash.clone(),
        output_dir: out_dir.display().to_string(),
        files: written,
    })
}

fn emit_python_language(
    hir: &HirArtifact,
    entry: &str,
    out_dir: &Path,
) -> Result<Vec<EmittedFileEntry>> {
    let view =
        SemanticView::from_checked(&hir.checked).map_err(|e| DialectError::Emit(e.to_string()))?;
    let mut fragments_owned = Vec::new();
    for f in view.functions() {
        let py_fn = lower_language_fn_py(&view, f)
            .map_err(|e| DialectError::Emit(e.to_string()))?;
        let text = print_py_fragment(&py_fn);
        fragments_owned.push((f.def_index, f.source_name, text));
    }
    let fragments: Vec<FragmentText<'_>> = fragments_owned
        .iter()
        .map(|(def_index, source_name, text)| FragmentText {
            def_index: *def_index,
            source_name,
            sem_fp: "",
            text: text.as_str(),
        })
        .collect();
    let provider = PythonTargetProvider;
    let runtime = provider
        .runtime_source(&view, Family::Collections)
        .unwrap_or_else(|_| python_runtime_source(&["hir.test.mark_a", "hir.test.mark_b"]));
    let fileset = provider
        .assemble_fileset(FilesetRequest {
            entry,
            input_hash: &hir.input_hash,
            family: Family::Collections,
            fragments: &fragments,
            view: Some(&view),
            runtime: &runtime,
            prelude_seed: None,
            origins: None,
            source_sha256: None,
        })
        .map_err(|e| DialectError::Emit(e.to_string()))?;

    let mut written = Vec::with_capacity(fileset.files.len() + 1);
    for (name, body) in &fileset.files {
        written.push(write_emitted_file(out_dir, name, body.as_bytes())?);
    }
    written.push(write_emitted_file(
        out_dir,
        "manifest.json",
        fileset.manifest.as_bytes(),
    )?);
    Ok(written)
}

fn emit_with_provider<P: TargetProvider>(
    provider: &P,
    hir: &HirArtifact,
    source: &str,
    family: Family,
    entry: &str,
    out_dir: &Path,
) -> Result<Vec<EmittedFileEntry>> {
    let view =
        SemanticView::from_checked(&hir.checked).map_err(|e| DialectError::Emit(e.to_string()))?;
    let fileset = assemble_a2x_fileset(provider, &view, family, source, entry, &hir.input_hash)?;
    let mut written = Vec::with_capacity(fileset.files.len() + 1);
    for (name, body) in &fileset.files {
        written.push(write_emitted_file(out_dir, name, body.as_bytes())?);
    }
    written.push(write_emitted_file(
        out_dir,
        "manifest.json",
        fileset.manifest.as_bytes(),
    )?);
    Ok(written)
}

fn compile_to_verified_abc(
    checked: &CheckedModule,
    entry: &str,
) -> Result<(Vec<u8>, LoadedModule)> {
    let mir_entry = resolve_mir_entry_name(checked, entry);
    let mir = match checked.domain() {
        HirDomain::Scalar | HirDomain::Core | HirDomain::EntryUnit => {
            ace_lowering::lower_checked(checked, &mir_entry, 1)
        }
        HirDomain::Record => ace_lowering::lower_checked_data(checked, &mir_entry, 1),
        HirDomain::Text | HirDomain::TextRecord => {
            ace_lowering::lower_checked_owned(checked, &mir_entry, 1)
        }
        HirDomain::Collections => ace_lowering::lower_checked_collections(checked, &mir_entry, 1),
        HirDomain::Closures => ace_lowering::lower_checked_auto_language(checked, &mir_entry, 1),
        other => {
            return Err(DialectError::Lower(format!(
                "unsupported HIR domain `{}`",
                other.as_str()
            )));
        }
    }
    .map_err(|e| DialectError::Lower(format!("{e:?}")))?;
    let checked_mir = verify_mir(&mir).map_err(|e| DialectError::Av(format!("{e:?}")))?;
    let abc = encode_abc(checked_mir.module()).map_err(|e| DialectError::Av(format!("{e:?}")))?;
    let flat = abc.to_flat();
    let loaded = verify_abc_bytes(&flat, &checked_mir.module().owner)
        .map_err(|e| DialectError::Av(format!("{e:?}")))?;
    Ok((flat, loaded))
}

fn resolve_mir_entry_name(checked: &CheckedModule, entry: &str) -> String {
    if let Some(m) = checked.bundle().modules.first() {
        let prefixed = format!("d_{entry}");
        if m.defs.iter().any(|d| d.id_text == prefixed) {
            return prefixed;
        }
    }
    entry.to_string()
}

fn assemble_a2x_fileset<P: TargetProvider>(
    provider: &P,
    view: &SemanticView<'_>,
    family: Family,
    source: &str,
    entry: &str,
    input_hash: &str,
) -> Result<ace_a2x_core::FileSet> {
    provider
        .validate_view(view)
        .map_err(|e| DialectError::Emit(e.to_string()))?;
    let runtime = provider
        .runtime_source(view, family)
        .map_err(|e| DialectError::Emit(e.to_string()))?;
    let prelude_seed = provider
        .capture_prelude_seed(view, family)
        .map_err(|e| DialectError::Emit(e.to_string()))?;
    let fns: Vec<&FnFacts<'_>> = view.functions().iter().collect();
    if !fns
        .iter()
        .any(|f| f.source_name == entry && f.params.is_empty() && f.result == Ty::I32)
    {
        return Err(DialectError::Emit(format!(
            "entry function `{entry}() -> i32` not found (A2X entry observation protocol requires zero-parameter i32 entry)"
        )));
    }
    let texts = provider
        .produce_fragments(view, &fns, family)
        .map_err(|e| DialectError::Emit(e.to_string()))?;
    let mut sem_fps = Vec::with_capacity(fns.len());
    for f in &fns {
        sem_fps.push(
            semantic_fingerprint(view, f).map_err(|e| DialectError::Emit(e.to_string()))?,
        );
    }
    let fragments: Vec<FragmentText<'_>> = fns
        .iter()
        .zip(texts.iter())
        .zip(sem_fps.iter())
        .map(|((f, text), sem_fp)| FragmentText {
            def_index: f.def_index,
            source_name: f.source_name,
            sem_fp: sem_fp.as_str(),
            text: text.as_str(),
        })
        .collect();
    let src_sha = (family == Family::Collections)
        .then(|| ace_a2x_core::sha256::sha256_hex(source.as_bytes()));
    provider
        .assemble_fileset(FilesetRequest {
            entry,
            input_hash,
            family,
            fragments: &fragments,
            view: Some(view),
            runtime: &runtime,
            prelude_seed: prelude_seed.as_deref(),
            origins: None,
            source_sha256: src_sha.as_deref(),
        })
        .map_err(|e| DialectError::Emit(e.to_string()))
}

fn write_emitted_file(dir: &Path, name: &str, bytes: &[u8]) -> Result<EmittedFileEntry> {
    let full = dir.join(name);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| DialectError::io(parent.display().to_string(), e))?;
    }
    fs::write(&full, bytes).map_err(|e| DialectError::io(full.display().to_string(), e))?;
    Ok(EmittedFileEntry {
        path: full.display().to_string(),
        bytes: bytes.len() as u64,
        blake3: blake3::hash(bytes).to_hex().to_string(),
    })
}

fn summarize_ast_functions(program: &Program) -> Vec<HirFnSummary> {
    program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Fn(f) => Some(HirFnSummary {
                name: f.name.name.clone(),
                params: f
                    .params
                    .iter()
                    .map(|p| format!("{}: {}", p.name.name, format_typeref(&p.ty.kind)))
                    .collect(),
                ret: format_typeref(&f.ret.kind),
            }),
            _ => None,
        })
        .collect()
}

fn format_typeref(tr: &TypeRef) -> String {
    match tr {
        TypeRef::Builtin(w) => format!("{w:?}").to_lowercase(),
        other => format!("{other:?}"),
    }
}

fn map_ace_diags(source: &str, diags: Vec<AceDiagnostic>) -> Vec<DialectDiagnostic> {
    diags
        .into_iter()
        .map(|d| {
            DialectDiagnostic::from_source_span(
                d.code,
                format!("hir.{}", d.stage.as_str()),
                d.message,
                source,
                d.span.start as u64,
                d.span.end as u64,
            )
        })
        .collect()
}
