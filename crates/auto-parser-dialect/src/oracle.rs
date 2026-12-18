use std::path::Path;
use std::process::Command;

use ace_syntax_runtime::program::GrammarProgram;
use serde::Serialize;
use tempfile::TempDir;

use crate::error::{DialectError, Result};
use crate::pipeline::{emit_target, run_av, AvRunReport, EmitTarget};
use crate::schema::DialectProgram;

/// Detected native C11 compiler toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeCCompiler {
    Clang,
    Gcc,
    Cc,
    ZigCc,
}

impl NativeCCompiler {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clang => "clang",
            Self::Gcc => "gcc",
            Self::Cc => "cc",
            Self::ZigCc => "zig cc",
        }
    }

    /// Detect an available C11 compiler on PATH (`clang`, `gcc`, `cc`, or `zig cc`).
    pub fn detect() -> Option<Self> {
        let probes: &[(&str, &[&str], NativeCCompiler)] = &[
            ("clang", &["--version"], NativeCCompiler::Clang),
            ("gcc", &["--version"], NativeCCompiler::Gcc),
            ("cc", &["--version"], NativeCCompiler::Cc),
            ("zig", &["cc", "--version"], NativeCCompiler::ZigCc),
        ];
        for &(bin, args, kind) in probes {
            if Command::new(bin)
                .args(args)
                .output()
                .is_ok_and(|out| out.status.success())
            {
                return Some(kind);
            }
        }
        None
    }
}

/// Normalized execution outcome from a single backend (`av`, `rust`, or `c`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackendOutcome {
    pub backend: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_i32: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trap: Option<String>,
    pub raw_output: String,
}

/// Differential execution report comparing AV VM, native `rustc`, and native C11.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffOracleReport {
    pub grammar_name: String,
    pub profile: String,
    pub entry: String,
    pub matched: bool,
    pub av: BackendOutcome,
    pub rust: BackendOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub c: Option<BackendOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub c_compiler: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mismatch_reason: Option<String>,
}

/// Normalize AV trap codes and native trap names into a canonical comparison string.
pub fn normalize_trap_name(raw: &str) -> String {
    match raw.trim() {
        "av.trap.int-overflow" | "Overflow" => "Overflow".to_string(),
        "av.trap.div-by-zero" | "DivByZero" => "DivByZero".to_string(),
        "av.trap.div-overflow" | "DivOverflow" => "DivOverflow".to_string(),
        "av.trap.rem-by-zero" | "RemByZero" => "RemByZero".to_string(),
        "av.trap.rem-overflow" | "RemOverflow" => "RemOverflow".to_string(),
        "av.trap.str-index" | "StrIndex" => "StrIndex".to_string(),
        "av.trap.char-invalid" | "CharInvalid" => "CharInvalid".to_string(),
        "av.trap.invalid-handle" | "InvalidHandle" => "InvalidHandle".to_string(),
        "av.trap.invalid-scalar" | "InvalidScalar" => "InvalidScalar".to_string(),
        other => other.to_string(),
    }
}

/// Run the program through AV VM, native `rustc` compilation/execution, and (when available or required) native C11 compilation/execution.
pub fn run_differential_oracle(
    grammar: &GrammarProgram,
    dialect: &DialectProgram,
    source: &str,
    module_path: &str,
    entry_override: Option<&str>,
    require_c: bool,
) -> Result<DiffOracleReport> {
    let entry = entry_override.unwrap_or(&dialect.entry);
    let av_report = run_av(grammar, dialect, source, module_path, Some(entry), None)?;
    let av = outcome_from_av(&av_report);

    let tmp = TempDir::new().map_err(|e| DialectError::io(None, e))?;
    let rust_dir = tmp.path().join("rust");
    emit_target(
        grammar,
        dialect,
        source,
        module_path,
        Some(entry),
        EmitTarget::Rust,
        &rust_dir,
    )?;
    let rust = compile_and_run_rust(&rust_dir)?;

    let compiler = NativeCCompiler::detect();
    if require_c && compiler.is_none() {
        return Err(DialectError::Emit(
            "native C11 compiler not found (`clang`, `gcc`, `cc`, or `zig cc`) while `--require-c` was requested".into(),
        ));
    }

    let (c, c_compiler) = match compiler {
        Some(cc) => {
            let c_dir = tmp.path().join("c");
            emit_target(
                grammar,
                dialect,
                source,
                module_path,
                Some(entry),
                EmitTarget::C,
                &c_dir,
            )?;
            let out = compile_and_run_c(&c_dir, cc)?;
            (Some(out), Some(cc.as_str().to_string()))
        }
        None => (None, None),
    };

    let mismatch_reason = check_parity(&av, &rust, c.as_ref());
    let matched = mismatch_reason.is_none();

    Ok(DiffOracleReport {
        grammar_name: grammar.name.clone(),
        profile: dialect.profile.clone(),
        entry: entry.to_string(),
        matched,
        av,
        rust,
        c,
        c_compiler,
        mismatch_reason,
    })
}

fn outcome_from_av(report: &AvRunReport) -> BackendOutcome {
    let trap = report.trap.as_deref().map(normalize_trap_name);
    let raw_output = match report.status.as_str() {
        "ok" => format!("value:{}", report.value_display.as_deref().unwrap_or("")),
        "trap" => format!("trap:{}", trap.as_deref().unwrap_or("Unknown")),
        other => format!(
            "{other}:{}",
            report.message.as_deref().unwrap_or("")
        ),
    };
    BackendOutcome {
        backend: "av".to_string(),
        status: report.status.clone(),
        value_i32: report.value_i32,
        trap,
        raw_output,
    }
}

fn compile_and_run_rust(dir: &Path) -> Result<BackendOutcome> {
    let exe = dir.join(exe_filename("a2x_rust_bin"));
    let mut cmd = Command::new("rustc");
    cmd.current_dir(dir)
        .args(["--edition", "2021", "main.rs", "-o"])
        .arg(&exe);
    compile_and_exec("rustc", cmd, &exe, "rust")
}

fn compile_and_run_c(dir: &Path, compiler: NativeCCompiler) -> Result<BackendOutcome> {
    let exe = dir.join(exe_filename("a2x_c_bin"));
    let mut cmd = match compiler {
        NativeCCompiler::ZigCc => {
            let mut c = Command::new("zig");
            c.arg("cc");
            c
        }
        NativeCCompiler::Clang => Command::new("clang"),
        NativeCCompiler::Gcc => Command::new("gcc"),
        NativeCCompiler::Cc => Command::new("cc"),
    };
    cmd.current_dir(dir).arg("-std=c11");
    if matches!(compiler, NativeCCompiler::ZigCc | NativeCCompiler::Clang) {
        cmd.arg("-Wno-implicitly-unsigned-literal");
    }
    cmd.args(["main.c", "generated.c", "-o"]).arg(&exe);
    compile_and_exec(compiler.as_str(), cmd, &exe, "c")
}

fn compile_and_exec(
    tool: &str,
    mut cmd: Command,
    exe: &Path,
    backend: &str,
) -> Result<BackendOutcome> {
    let compile = cmd
        .output()
        .map_err(|e| DialectError::Emit(format!("failed to spawn `{tool}`: {e}")))?;
    if !compile.status.success() {
        return Err(DialectError::Emit(format!(
            "`{tool}` compilation failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&compile.stdout),
            String::from_utf8_lossy(&compile.stderr)
        )));
    }
    let run = Command::new(exe)
        .output()
        .map_err(|e| DialectError::Emit(format!("failed to run `{backend}` binary: {e}")))?;
    if !run.status.success() {
        return Err(DialectError::Emit(format!(
            "`{backend}` binary exited with status {:?}: {}",
            run.status.code(),
            String::from_utf8_lossy(&run.stderr)
        )));
    }
    let stdout = String::from_utf8_lossy(&run.stdout).trim().to_string();
    parse_backend_stdout(backend, &stdout)
}

fn parse_backend_stdout(backend: &str, stdout: &str) -> Result<BackendOutcome> {
    if let Some(rest) = stdout.strip_prefix("value:") {
        let val = rest.trim().parse::<i32>().map_err(|e| {
            DialectError::Emit(format!(
                "failed to parse `{backend}` output `{stdout}` as i32: {e}"
            ))
        })?;
        return Ok(BackendOutcome {
            backend: backend.to_string(),
            status: "ok".to_string(),
            value_i32: Some(val),
            trap: None,
            raw_output: stdout.to_string(),
        });
    }
    if let Some(rest) = stdout.strip_prefix("trap:") {
        return Ok(BackendOutcome {
            backend: backend.to_string(),
            status: "trap".to_string(),
            value_i32: None,
            trap: Some(normalize_trap_name(rest)),
            raw_output: stdout.to_string(),
        });
    }
    Err(DialectError::Emit(format!(
        "unexpected `{backend}` stdout format (expected `value:<n>` or `trap:<Name>`): `{stdout}`"
    )))
}

fn check_parity(
    av: &BackendOutcome,
    rust: &BackendOutcome,
    c: Option<&BackendOutcome>,
) -> Option<String> {
    if av.status != rust.status || av.value_i32 != rust.value_i32 || av.trap != rust.trap {
        return Some(format!(
            "AV ({}) != Rust ({})",
            av.raw_output, rust.raw_output
        ));
    }
    if let Some(c_out) = c {
        if av.status != c_out.status
            || av.value_i32 != c_out.value_i32
            || av.trap != c_out.trap
        {
            return Some(format!("AV ({}) != C ({})", av.raw_output, c_out.raw_output));
        }
    }
    None
}

fn exe_filename(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_string()
    }
}
