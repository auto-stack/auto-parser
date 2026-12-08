pub mod apg;
pub mod bench;
pub mod corpus;
pub mod error;
pub mod format;
pub mod scaffold;
pub mod session;

use std::fs;
use std::path::Path;

use ace_syntax_grammar::{compile as ace_compile, compile_profile as ace_compile_profile, CompileDiag};
use serde::Serialize;

pub use ace_syntax_runtime::program::GrammarProgram;
pub use crate::apg::{AbiVersions, ApgArtifact, ApgHeader, APG_CONTAINER_VERSION, APG_MAGIC};
pub use crate::bench::{run_benchmark, BenchReport};
pub use crate::corpus::{
    discover_and_run_corpus, format_corpus, parse_corpus, run_corpus_file, CaseOutcome,
    CorpusCase, CorpusFile, CorpusRunSummary, FileRunReport, HeaderStyle, PackRunReport,
};
pub use crate::error::{CoreError, Diagnostic, Result};
pub use crate::format::{
    format_sexpr_diff, normalize_sexpr, render_parse_output, render_structural_sexpr,
    safe_kind_name, OutputFormat, RenderOptions,
};
pub use crate::scaffold::{init_project, starter_grammar_source, starter_sample_source, InitReport};
pub use crate::session::{
    AppliedEdit, IncrementalStats, OutlineEntry, ParserSession, TextEditSpec,
};

/// Summary returned after validating a `.at` grammar source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckSummary {
    pub grammar_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub grammar_id: String,
    pub token_count: usize,
    pub rule_count: usize,
    pub pratt_count: usize,
    pub abi: AbiVersions,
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
    pub abi: AbiVersions,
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

/// Validates an Atom grammar file on disk without emitting a binary artifact.
pub fn check_grammar_file(path: &Path, profile: Option<&str>) -> Result<CheckSummary> {
    let source = fs::read_to_string(path).map_err(|e| CoreError::io(path.display().to_string(), e))?;
    let program = compile_grammar(&source, profile)?;
    Ok(CheckSummary {
        grammar_name: program.name.clone(),
        profile: profile.map(str::to_string),
        grammar_id: program.grammar_id().as_str().to_string(),
        token_count: program.tokens.len(),
        rule_count: program.rules.len(),
        pratt_count: program.pratt.len(),
        abi: AbiVersions::current(),
    })
}

/// Compiles a `.at` grammar file and writes the `.apg` artifact to `out_path`.
pub fn compile_grammar_file(
    grammar_path: &Path,
    out_path: &Path,
    profile: Option<&str>,
) -> Result<CompileSummary> {
    let source = fs::read_to_string(grammar_path)
        .map_err(|e| CoreError::io(grammar_path.display().to_string(), e))?;
    let program = compile_grammar(&source, profile)?;
    let artifact = ApgArtifact::new(program, profile.map(str::to_string), None, None);
    let encoded = artifact.encode()?;
    artifact.write_to_file(out_path)?;
    Ok(CompileSummary {
        grammar_name: artifact.header.grammar_name.clone(),
        profile: artifact.header.profile.clone(),
        grammar_id: artifact.header.grammar_id.clone(),
        output_path: out_path.display().to_string(),
        output_bytes: encoded.len() as u64,
        blake3: artifact.content_blake3_hex()?,
        abi: artifact.header.abi.clone(),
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
