pub mod corpus;
pub mod error;
pub mod oracle;
pub mod pipeline;
pub mod project;
pub mod schema;

use std::fs;
use std::path::Path;

use ace_syntax_runtime::program::GrammarProgram;
use auto_parser_core::{compile_grammar, ApgArtifact};

pub use ace_av_core::ExecLimits;
pub use crate::corpus::{
    parse_dialect_corpus, run_dialect_test_file, run_dialect_test_path, DialectCaseReport,
    DialectTestCase, DialectTestSummary, ExpectedOutcome,
};
pub use crate::error::{DialectDiagnostic, DialectError, Result};
pub use crate::oracle::{
    normalize_trap_name, run_differential_oracle, BackendOutcome, DiffOracleReport, NativeCCompiler,
};
pub use crate::pipeline::{
    emit_target, lower_to_hir, run_av, AvRunReport, EmitReport, EmitTarget, EmittedFileEntry,
    HirArtifact, HirFnSummary,
};
pub use crate::project::project_cst_to_ast;
pub use crate::schema::{compile_dialect, DialectCheckSummary, DialectProfile, DialectProgram};

/// Load a `GrammarProgram` from either an Atom `.at` grammar file or a compiled `.apg` bundle.
pub fn load_grammar_any(path: &Path, profile: Option<&str>) -> Result<GrammarProgram> {
    let is_apg = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("apg"));
    if is_apg {
        let artifact = ApgArtifact::read_from_file(path)?;
        Ok(artifact.program)
    } else {
        let source =
            fs::read_to_string(path).map_err(|e| DialectError::io(path.display().to_string(), e))?;
        compile_grammar(&source, profile).map_err(DialectError::from)
    }
}

/// Compile and statically validate a `dialect.at` file on disk against a `.at` or `.apg` grammar.
pub fn check_dialect_files(
    grammar_path: &Path,
    dialect_path: &Path,
    profile: Option<&str>,
) -> Result<(GrammarProgram, DialectProgram, DialectCheckSummary)> {
    let grammar = load_grammar_any(grammar_path, profile)?;
    let dialect_src = fs::read_to_string(dialect_path)
        .map_err(|e| DialectError::io(dialect_path.display().to_string(), e))?;
    let dialect = compile_dialect(&dialect_src, &grammar)?;
    let summary = dialect.check_summary();
    Ok((grammar, dialect, summary))
}
