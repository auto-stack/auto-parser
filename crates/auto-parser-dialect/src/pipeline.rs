use std::fs;
use std::path::Path;

use ace_a2x_c::CTargetProvider;
use ace_a2x_core::target::{Family, FilesetRequest, FragmentText, TargetProvider};
use ace_a2x_core::{semantic_fingerprint, FnFacts, SemanticView, Ty};
use ace_a2x_rust::RustTargetProvider;
use ace_av_core::abc_verify::LoadedModule;
use ace_av_core::contract::{ExecOutcome, Value};
use ace_av_core::{encode_abc, execute, verify_abc_bytes, verify_mir, CancelFlag, ExecLimits};
use ace_core::atom_text::Diagnostic as AceDiagnostic;
use ace_core::source::adapter::compile_program_parts;
use ace_core::source::ast::{Item, Program, TypeRef};
use ace_core::source::SourceProfile;
use ace_core::verify::{verify_scalar, CheckedModule};
use ace_syntax_runtime::program::GrammarProgram;
use auto_parser_core::ParserSession;
use serde::Serialize;

use crate::error::{DialectDiagnostic, DialectError, Result};
use crate::project::project_cst_to_ast;
use crate::schema::DialectProgram;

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
    Abc,
}

impl EmitTarget {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw {
            "rust" | "rs" => Ok(Self::Rust),
            "c" | "c11" => Ok(Self::C),
            "abc" => Ok(Self::Abc),
            other => Err(DialectError::Emit(format!(
                "unsupported emit target `{other}` (expected `rust`, `c`, or `abc`)"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::C => "c",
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
/// bind HIR under `SourceProfile::Scalar`, and verify with `ace_core::verify::verify_scalar`.
pub fn lower_to_hir(
    grammar: &GrammarProgram,
    dialect: &DialectProgram,
    source: &str,
    module_path: &str,
) -> Result<HirArtifact> {
    let session = ParserSession::new(grammar.clone(), source)?;
    let program = project_cst_to_ast(&session, source, dialect)?;
    let functions = summarize_ast_functions(&program);

    let parts = compile_program_parts(&program, source, module_path, &[], SourceProfile::Scalar)
        .map_err(|ds| DialectError::Hir(map_ace_diags(source, ds)))?;

    let checked = verify_scalar(parts.bundle)
        .map_err(|ds| DialectError::Hir(map_ace_diags(source, ds)))?;

    Ok(HirArtifact {
        grammar_name: grammar.name.clone(),
        profile: dialect.profile.clone(),
        module_path: module_path.to_string(),
        input_hash: parts.input_hash,
        atom_text: parts.atom_text,
        functions,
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
    let hir = lower_to_hir(grammar, dialect, source, module_path)?;
    let entry = entry_override.unwrap_or(&dialect.entry);
    let (abc_bytes, loaded) = compile_to_verified_abc(&hir.checked, entry)?;

    let cancel = CancelFlag::new(false);
    let limits = limits.unwrap_or_default();
    let (outcome, trace) = execute(&loaded, &limits, &cancel);

    let mut report = AvRunReport {
        grammar_name: grammar.name.clone(),
        profile: dialect.profile.clone(),
        entry: entry.to_string(),
        input_hash: hir.input_hash,
        status: String::new(),
        value_i32: None,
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
                Value::Bool(b) => {
                    report.value_bool = Some(b);
                    report.value_display = Some(b.to_string());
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
    let hir = lower_to_hir(grammar, dialect, source, module_path)?;
    let entry = entry_override.unwrap_or(&dialect.entry);

    fs::create_dir_all(out_dir)
        .map_err(|e| DialectError::io(out_dir.display().to_string(), e))?;

    let mut written = Vec::new();
    match target {
        EmitTarget::Abc => {
            let (abc_bytes, _loaded) = compile_to_verified_abc(&hir.checked, entry)?;

            let abc_name = format!("{entry}.abc");
            let abc_hash = blake3::hash(&abc_bytes).to_hex().to_string();
            written.push(write_emitted_file(out_dir, &abc_name, &abc_bytes)?);

            let manifest = serde_json::json!({
                "schema": "auto-parser.dialect.abc/1",
                "grammar": grammar.name,
                "profile": dialect.profile,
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
            let view = SemanticView::from_checked(&hir.checked)
                .map_err(|e| DialectError::Emit(e.to_string()))?;
            let fileset = assemble_a2x_fileset(&RustTargetProvider::v1(), &view, entry, &hir.input_hash)?;
            for (name, body) in &fileset.files {
                written.push(write_emitted_file(out_dir, name, body.as_bytes())?);
            }
            written.push(write_emitted_file(
                out_dir,
                "manifest.json",
                fileset.manifest.as_bytes(),
            )?);
        }
        EmitTarget::C => {
            let view = SemanticView::from_checked(&hir.checked)
                .map_err(|e| DialectError::Emit(e.to_string()))?;
            let fileset = assemble_a2x_fileset(&CTargetProvider::v1(), &view, entry, &hir.input_hash)?;
            for (name, body) in &fileset.files {
                written.push(write_emitted_file(out_dir, name, body.as_bytes())?);
            }
            written.push(write_emitted_file(
                out_dir,
                "manifest.json",
                fileset.manifest.as_bytes(),
            )?);
        }
    }

    Ok(EmitReport {
        grammar_name: grammar.name.clone(),
        profile: dialect.profile.clone(),
        entry: entry.to_string(),
        target: target.as_str().to_string(),
        input_hash: hir.input_hash,
        output_dir: out_dir.display().to_string(),
        files: written,
    })
}

fn compile_to_verified_abc(
    checked: &CheckedModule,
    entry: &str,
) -> Result<(Vec<u8>, LoadedModule)> {
    let mir_entry = resolve_mir_entry_name(checked, entry);
    let mir = ace_lowering::lower_checked(checked, &mir_entry, 1)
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
    entry: &str,
    input_hash: &str,
) -> Result<ace_a2x_core::FileSet> {
    provider
        .validate_view(view)
        .map_err(|e| DialectError::Emit(e.to_string()))?;
    let runtime = provider
        .runtime_source(view, Family::Scalar)
        .map_err(|e| DialectError::Emit(e.to_string()))?;
    let fns: Vec<&FnFacts<'_>> = view.functions().iter().collect();
    if !fns.iter().any(|f| f.source_name == entry && f.params.is_empty() && f.result == Ty::I32) {
        return Err(DialectError::Emit(format!(
            "entry function `{entry}() -> i32` not found (scalar A2X requires zero-parameter i32 entry)"
        )));
    }
    let texts = provider
        .produce_fragments(view, &fns, Family::Scalar)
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
    provider
        .assemble_fileset(FilesetRequest {
            entry,
            input_hash,
            family: Family::Scalar,
            fragments: &fragments,
            view: Some(view),
            runtime: &runtime,
            prelude_seed: None,
            origins: None,
            source_sha256: None,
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
