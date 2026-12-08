use std::fmt;

use ace_syntax_runtime::program::RtError;
use serde::Serialize;

/// Unified diagnostic item emitted across compile, lex, and parse phases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub severity: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub col: Option<u64>,
}

/// Core error type for `auto-parser-core`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    Io {
        path: Option<String>,
        message: String,
    },
    Compile {
        diags: Vec<Diagnostic>,
    },
    InvalidContainer(String),
    AbiMismatch {
        field: String,
        expected: String,
        actual: String,
    },
    IntegrityMismatch,
    Runtime(String),
    InvalidEdit(String),
    InvalidInput(String),
}

pub type Result<T> = std::result::Result<T, CoreError>;

impl CoreError {
    pub fn io(path: impl Into<Option<String>>, err: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            message: err.to_string(),
        }
    }

    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        match self {
            Self::Compile { diags } => diags.clone(),
            other => vec![Diagnostic {
                severity: "error",
                message: other.to_string(),
                path: None,
                start: None,
                end: None,
                line: None,
                col: None,
            }],
        }
    }
}

impl From<RtError> for CoreError {
    fn from(err: RtError) -> Self {
        match err {
            RtError::BadEdit(msg) => Self::InvalidEdit(msg),
            other => Self::Runtime(other.to_string()),
        }
    }
}

impl fmt::Display for CoreError {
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
            Self::Compile { diags } => {
                write!(f, "grammar compilation failed with {} error(s)", diags.len())?;
                for d in diags {
                    if let Some(path) = &d.path {
                        write!(f, "\n  - [{path}] {}", d.message)?;
                    } else {
                        write!(f, "\n  - {}", d.message)?;
                    }
                }
                Ok(())
            }
            Self::InvalidContainer(msg) => write!(f, "invalid .apg container: {msg}"),
            Self::AbiMismatch {
                field,
                expected,
                actual,
            } => write!(
                f,
                ".apg ABI mismatch for `{field}`: expected `{expected}`, found `{actual}`"
            ),
            Self::IntegrityMismatch => {
                write!(f, ".apg integrity check failed: BLAKE3 checksum mismatch")
            }
            Self::Runtime(msg) => write!(f, "parser runtime error: {msg}"),
            Self::InvalidEdit(msg) => write!(f, "invalid edit specification: {msg}"),
            Self::InvalidInput(msg) => write!(f, "invalid input: {msg}"),
        }
    }
}

impl std::error::Error for CoreError {}
