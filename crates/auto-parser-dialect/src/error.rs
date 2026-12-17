use std::fmt;
use std::rc::Rc;

use ace_syntax_runtime::position::LineIndex;
use ace_syntax_runtime::snapshot::{PageStore, Snapshot};
use auto_parser_core::{CoreError, Diagnostic as CoreDiagnostic};
use serde::Serialize;

/// Unified diagnostic emitted across dialect schema validation, CST projection,
/// ACE HIR resolve/typecheck/verify, MIR lowering, AV execution, and target emission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DialectDiagnostic {
    pub code: String,
    pub stage: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub col: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_col: Option<u64>,
}

impl DialectDiagnostic {
    pub fn unspanned(
        code: impl Into<String>,
        stage: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            stage: stage.into(),
            message: message.into(),
            start: None,
            end: None,
            line: None,
            col: None,
            end_line: None,
            end_col: None,
        }
    }

    pub fn spanned(
        code: impl Into<String>,
        stage: impl Into<String>,
        message: impl Into<String>,
        snap: &Snapshot,
        index: &LineIndex,
        start: u64,
        end: u64,
    ) -> Self {
        let len = snap.len();
        let cs = start.min(len);
        let ce = end.max(cs).min(len);
        let (line, col) = index.line_col_utf8(snap, cs);
        let (end_line, end_col) = index.line_col_utf8(snap, ce);
        Self {
            code: code.into(),
            stage: stage.into(),
            message: message.into(),
            start: Some(start),
            end: Some(end),
            line: Some(line),
            col: Some(col),
            end_line: Some(end_line),
            end_col: Some(end_col),
        }
    }

    pub fn from_source_span(
        code: impl Into<String>,
        stage: impl Into<String>,
        message: impl Into<String>,
        source: &str,
        start: u64,
        end: u64,
    ) -> Self {
        let store = Rc::new(PageStore::new());
        let snap = Snapshot::from_text(&store, source);
        let index = LineIndex::build(&snap);
        Self::spanned(code, stage, message, &snap, &index, start, end)
    }

    pub fn to_core_diagnostic(&self) -> CoreDiagnostic {
        CoreDiagnostic {
            severity: "error",
            message: format!("[{}:{}] {}", self.stage, self.code, self.message),
            path: None,
            start: self.start,
            end: self.end,
            line: self.line,
            col: self.col,
        }
    }
}

/// Result alias for `auto-parser-dialect`.
pub type Result<T> = std::result::Result<T, DialectError>;

/// Error type covering every stage of the Layer B dialect toolchain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialectError {
    Io {
        path: Option<String>,
        message: String,
    },
    Core(CoreError),
    Schema(Vec<DialectDiagnostic>),
    Syntax(Vec<DialectDiagnostic>),
    Project(Vec<DialectDiagnostic>),
    Hir(Vec<DialectDiagnostic>),
    Lower(String),
    Av(String),
    Emit(String),
}

impl DialectError {
    pub fn io(path: impl Into<Option<String>>, err: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            message: err.to_string(),
        }
    }

    pub fn diagnostics(&self) -> Vec<DialectDiagnostic> {
        match self {
            Self::Io { .. } => {
                vec![DialectDiagnostic::unspanned("dialect.io", "io", self.to_string())]
            }
            Self::Core(err) => err
                .diagnostics()
                .into_iter()
                .map(|d| DialectDiagnostic {
                    code: "dialect.core".to_string(),
                    stage: "syntax".to_string(),
                    message: d.message,
                    start: d.start,
                    end: d.end,
                    line: d.line,
                    col: d.col,
                    end_line: None,
                    end_col: None,
                })
                .collect(),
            Self::Schema(ds) | Self::Syntax(ds) | Self::Project(ds) | Self::Hir(ds) => ds.clone(),
            Self::Lower(msg) => vec![DialectDiagnostic::unspanned("dialect.lower", "lower", msg)],
            Self::Av(msg) => vec![DialectDiagnostic::unspanned("dialect.av", "av", msg)],
            Self::Emit(msg) => vec![DialectDiagnostic::unspanned("dialect.emit", "emit", msg)],
        }
    }

    pub fn to_core_diagnostics(&self) -> Vec<CoreDiagnostic> {
        self.diagnostics()
            .into_iter()
            .map(|d| d.to_core_diagnostic())
            .collect()
    }
}

impl From<CoreError> for DialectError {
    fn from(err: CoreError) -> Self {
        Self::Core(err)
    }
}

fn format_diag_list(f: &mut fmt::Formatter<'_>, label: &str, ds: &[DialectDiagnostic]) -> fmt::Result {
    write!(f, "{label} failed with {} error(s)", ds.len())?;
    for d in ds {
        match (d.line, d.col) {
            (Some(l), Some(c)) => write!(f, "\n  - [{}:{}:{}] ({}) {}", d.stage, l, c, d.code, d.message)?,
            _ => write!(f, "\n  - [{}] ({}) {}", d.stage, d.code, d.message)?,
        }
    }
    Ok(())
}

impl fmt::Display for DialectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io {
                path: Some(p),
                message,
            } => write!(f, "I/O error on `{p}`: {message}"),
            Self::Io {
                path: None,
                message,
            } => write!(f, "I/O error: {message}"),
            Self::Core(err) => write!(f, "{err}"),
            Self::Schema(ds) => format_diag_list(f, "dialect schema validation", ds),
            Self::Syntax(ds) => format_diag_list(f, "dialect syntax parse", ds),
            Self::Project(ds) => format_diag_list(f, "dialect CST projection", ds),
            Self::Hir(ds) => format_diag_list(f, "ACE HIR compilation/verification", ds),
            Self::Lower(msg) => write!(f, "MIR lowering failed: {msg}"),
            Self::Av(msg) => write!(f, "AV VM error: {msg}"),
            Self::Emit(msg) => write!(f, "target emission failed: {msg}"),
        }
    }
}

impl std::error::Error for DialectError {}
