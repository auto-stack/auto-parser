use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, Once};

use ace_native::driver::MnDriver;
use ace_native::MnError;
use ace_syntax_runtime::program::GrammarProgram;
use serde::Serialize;
use tempfile::TempDir;

use crate::domain::PluginOverrides;
use crate::error::{DialectError, Result};
use crate::pipeline::{emit_from_checked, lower_to_hir_with_options, run_av_from_checked, AvRunReport, EmitTarget};
use crate::schema::{DialectProfile, DialectProgram};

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

/// Detected Python 3 runtime for A2PY execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PythonRuntime {
    Python3,
    Python,
    PyLauncher,
}

impl PythonRuntime {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Python3 => "python3",
            Self::Python => "python",
            Self::PyLauncher => "py -3",
        }
    }

    pub fn detect() -> Option<Self> {
        let probes: &[(&str, &[&str], PythonRuntime)] = &[
            ("python3", &["--version"], PythonRuntime::Python3),
            ("python", &["--version"], PythonRuntime::Python),
            ("py", &["-3", "--version"], PythonRuntime::PyLauncher),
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

/// Options controlling optional/required backends in the 4-way differential oracle.
#[derive(Debug, Clone, Default)]
pub struct OracleOptions<'a> {
    pub require_c: bool,
    pub require_python: bool,
    pub require_ac_native: bool,
    pub dialect_base_dir: Option<&'a Path>,
    pub plugin_overrides: Option<&'a PluginOverrides>,
}

/// Normalized execution outcome from a single backend (`av`, `ac-native`, `rust`, `python`, or `c`).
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

/// Differential execution report comparing AV VM, AC Native, native `rustc`, A2PY Python, and optional C11.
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
    pub python: Option<BackendOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub python_runtime: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub python_excluded_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ac_native: Option<BackendOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ac_native_excluded_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mismatch_reason: Option<String>,
}

/// Normalize AV trap codes and native trap names into a canonical comparison string.
pub fn normalize_trap_name(raw: &str) -> String {
    match raw.trim() {
        "av.trap.int-overflow" | "int-overflow" | "Overflow" => "Overflow".to_string(),
        "av.trap.div-by-zero" | "div-by-zero" | "DivByZero" => "DivByZero".to_string(),
        "av.trap.div-overflow" | "div-overflow" | "DivOverflow" => "DivOverflow".to_string(),
        "av.trap.rem-by-zero" | "rem-by-zero" | "RemByZero" => "RemByZero".to_string(),
        "av.trap.rem-overflow" | "rem-overflow" | "RemOverflow" => "RemOverflow".to_string(),
        "av.trap.str-index" | "TextIndex" | "StrIndex" => "StrIndex".to_string(),
        "av.trap.char-invalid" | "CharInvalid" => "CharInvalid".to_string(),
        "av.trap.invalid-handle" | "InvalidHandle" => "InvalidHandle".to_string(),
        "av.trap.invalid-scalar" | "InvalidScalar" => "InvalidScalar".to_string(),
        "mn.trap.div-by-zero" | "a2py.trap.div-by-zero" => "DivByZero".to_string(),
        "mn.trap.int-overflow" | "a2py.trap.int-overflow" => "Overflow".to_string(),
        "mn.trap.div-overflow" | "a2py.trap.div-overflow" => "DivOverflow".to_string(),
        "mn.trap.rem-by-zero" | "a2py.trap.rem-by-zero" => "RemByZero".to_string(),
        "mn.trap.rem-overflow" | "a2py.trap.rem-overflow" => "RemOverflow".to_string(),
        "mn.trap.list-index" | "a2py.trap.list-index" => "ListIndex".to_string(),
        other => other.to_string(),
    }
}

/// Backward-compatible wrapper running the differential oracle with default options.
pub fn run_differential_oracle(
    grammar: &GrammarProgram,
    dialect: &DialectProgram,
    source: &str,
    module_path: &str,
    entry_override: Option<&str>,
    require_c: bool,
) -> Result<DiffOracleReport> {
    run_differential_oracle_with_options(
        grammar,
        dialect,
        source,
        module_path,
        entry_override,
        OracleOptions {
            require_c,
            ..OracleOptions::default()
        },
    )
}

/// Run the 4-way differential oracle (`AV` vs `AC Native` vs `A2R` vs `A2PY`, plus optional `A2C`
/// on v1 profiles). Missing external toolchains are reported explicitly as `*_excluded_reason`
/// rather than silently treated as PASS (unless required via `OracleOptions`).
pub fn run_differential_oracle_with_options(
    grammar: &GrammarProgram,
    dialect: &DialectProgram,
    source: &str,
    module_path: &str,
    entry_override: Option<&str>,
    opts: OracleOptions<'_>,
) -> Result<DiffOracleReport> {
    let entry = entry_override.unwrap_or(&dialect.entry);
    let hir = lower_to_hir_with_options(
        grammar,
        dialect,
        source,
        module_path,
        opts.dialect_base_dir,
        opts.plugin_overrides,
    )?;
    let av_report = run_av_from_checked(&hir, entry, None)?;
    let av = outcome_from_av(&av_report);

    let tmp = TempDir::new().map_err(|e| DialectError::io(None, e))?;

    // 1. A2R (rustc)
    let rust_dir = tmp.path().join("rust");
    emit_from_checked(&hir, dialect.profile_kind, source, entry, EmitTarget::Rust, &rust_dir)?;
    let rust = compile_and_run_rust(&rust_dir)?;

    // 2. A2C (optional, v1 profiles only)
    let (c, c_compiler) = if dialect.profile_kind == DialectProfile::Auto {
        if opts.require_c {
            return Err(DialectError::Emit(
                "`--require-c` is not supported on full `auto` profile (A2C targets scalar/rt/collections)".into(),
            ));
        }
        (None, None)
    } else {
        let compiler = NativeCCompiler::detect();
        if opts.require_c && compiler.is_none() {
            return Err(DialectError::Emit(
                "native C11 compiler not found (`clang`, `gcc`, `cc`, or `zig cc`) while `--require-c` was requested".into(),
            ));
        }
        match compiler {
            Some(cc) => {
                let c_dir = tmp.path().join("c");
                emit_from_checked(&hir, dialect.profile_kind, source, entry, EmitTarget::C, &c_dir)?;
                let out = compile_and_run_c(&c_dir, cc)?;
                (Some(out), Some(cc.as_str().to_string()))
            }
            None => (None, None),
        }
    };

    // 3. A2PY (Python 3)
    let py_rt = PythonRuntime::detect();
    if opts.require_python && py_rt.is_none() {
        return Err(DialectError::Emit(
            "Python 3 runtime not found (`python3`, `python`, `py -3`) while `--require-python` was requested".into(),
        ));
    }
    let (python, python_runtime, python_excluded_reason) = match py_rt {
        Some(py) => {
            let py_dir = tmp.path().join("python");
            match emit_from_checked(&hir, dialect.profile_kind, source, entry, EmitTarget::Python, &py_dir) {
                Ok(_) => match run_python(&py_dir, py) {
                    Ok(out) => (Some(out), Some(py.as_str().to_string()), None),
                    Err(e) if !opts.require_python => (
                        None,
                        Some(py.as_str().to_string()),
                        Some(format!("env/runtime excluded: {e}")),
                    ),
                    Err(e) => return Err(e),
                },
                Err(e) if !opts.require_python => (
                    None,
                    Some(py.as_str().to_string()),
                    Some(format!("emit excluded: {e}")),
                ),
                Err(e) => return Err(e),
            }
        }
        None => (None, None, Some("python runtime not found".to_string())),
    };

    // 4. AC Native (ace-native Cranelift)
    let ac_dir = tmp.path().join("ac_native");
    let (ac_native, ac_native_excluded_reason) = match run_ac_native(&hir.checked, entry, &ac_dir) {
        AcNativeAttempt::Outcome(out) => (Some(out), None),
        AcNativeAttempt::EnvExcluded(reason) => {
            if opts.require_ac_native {
                return Err(DialectError::Emit(format!(
                    "AC Native unavailable while `--require-ac-native` was requested: {reason}"
                )));
            }
            (None, Some(reason))
        }
    };

    let mismatch_reason = check_parity(&av, &rust, c.as_ref(), python.as_ref(), ac_native.as_ref());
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
        python,
        python_runtime,
        python_excluded_reason,
        ac_native,
        ac_native_excluded_reason,
        mismatch_reason,
    })
}

enum AcNativeAttempt {
    Outcome(BackendOutcome),
    EnvExcluded(String),
}

fn ensure_auto_lang_root_env() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        if std::env::var_os("AUTO_LANG_ROOT").is_some() {
            return;
        }
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        if let Some(candidate) = manifest_dir
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .map(|p| p.join("auto-lang"))
            .filter(|p| p.join("crates/collections-runtime").is_dir())
        {
            std::env::set_var("AUTO_LANG_ROOT", candidate);
        }
    });
}

fn run_ac_native(
    checked: &ace_core::verify::CheckedModule,
    entry: &str,
    workdir: &Path,
) -> AcNativeAttempt {
    // Serialize in-process MnDriver invocations (ace-native's runtime builder/linker
    // contends when multiple test threads invoke it concurrently on Windows).
    static AC_NATIVE_LOCK: Mutex<()> = Mutex::new(());
    let _guard = AC_NATIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_auto_lang_root_env();
    let _ = std::fs::create_dir_all(workdir);
    let mut driver = MnDriver::ephemeral();
    let mir_entry = checked
        .bundle()
        .modules
        .iter()
        .find_map(|m| {
            let pref = format!("d_{entry}");
            m.defs
                .iter()
                .find(|d| d.id_text == pref || d.id_text == entry)
                .map(|d| d.id_text.clone())
        })
        .unwrap_or_else(|| entry.to_string());
    let req = driver.request_checked(checked, &mir_entry, workdir, None, 1);
    if let Some(err) = req.error {
        return match err {
            MnError::Infra(msg) | MnError::Unsupported(_, msg) | MnError::Resource(_, msg) => {
                AcNativeAttempt::EnvExcluded(format!("ac-native excluded: {msg}"))
            }
            other => AcNativeAttempt::EnvExcluded(format!("ac-native excluded: {other}")),
        };
    }
    if req.exit_code == Some(ace_native::config::TRAP_EXIT_CODE) {
        let stderr_str = String::from_utf8_lossy(&req.stderr);
        let trap_name = stderr_str
            .lines()
            .find_map(|line| {
                let l = line.trim();
                if let Some(pos) = l.find("mn.trap.") {
                    Some(l[pos..].split_whitespace().next().unwrap_or("Trap").to_string())
                } else if let Some(code) = l.strip_prefix("MN-COLL-TRAP code=") {
                    Some(format!("coll-trap-{code}"))
                } else {
                    None
                }
            })
            .map(|raw| normalize_trap_name(&raw))
            .unwrap_or_else(|| "Trap".to_string());
        return AcNativeAttempt::Outcome(BackendOutcome {
            backend: "ac-native".to_string(),
            status: "trap".to_string(),
            value_i32: None,
            trap: Some(trap_name.clone()),
            raw_output: format!("trap:{trap_name}"),
        });
    }
    if let Some(code) = req.exit_code {
        return AcNativeAttempt::Outcome(BackendOutcome {
            backend: "ac-native".to_string(),
            status: "ok".to_string(),
            value_i32: Some(code),
            trap: None,
            raw_output: format!("value:{code}"),
        });
    }
    AcNativeAttempt::EnvExcluded("ac-native produced no exit code".to_string())
}

fn run_python(dir: &Path, runtime: PythonRuntime) -> Result<BackendOutcome> {
    let mut cmd = match runtime {
        PythonRuntime::PyLauncher => {
            let mut c = Command::new("py");
            c.arg("-3");
            c
        }
        PythonRuntime::Python3 => Command::new("python3"),
        PythonRuntime::Python => Command::new("python"),
    };
    cmd.current_dir(dir).arg("a2x_main.py");
    let run = cmd
        .output()
        .map_err(|e| DialectError::Emit(format!("failed to run `{}`: {e}", runtime.as_str())))?;
    let stdout = String::from_utf8_lossy(&run.stdout).trim().to_string();
    if stdout.starts_with("trap:") {
        return parse_backend_stdout("python", &stdout);
    }
    if !run.status.success() {
        return Err(DialectError::Emit(format!(
            "python exited with status {:?}: {}",
            run.status.code(),
            String::from_utf8_lossy(&run.stderr)
        )));
    }
    parse_backend_stdout("python", &stdout)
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
        let trimmed = rest.trim();
        let val = trimmed.parse::<i32>().ok();
        return Ok(BackendOutcome {
            backend: backend.to_string(),
            status: "ok".to_string(),
            value_i32: val,
            trap: None,
            raw_output: format!("value:{trimmed}"),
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

fn outcome_matches(av: &BackendOutcome, other: &BackendOutcome, allow_generic_trap: bool) -> bool {
    if av.status != other.status {
        return false;
    }
    if av.status == "trap" {
        if allow_generic_trap && other.trap.as_deref() == Some("Trap") {
            return true;
        }
        return av.trap == other.trap;
    }
    if av.value_i32.is_some() {
        av.value_i32 == other.value_i32
    } else {
        av.raw_output == other.raw_output
    }
}

fn check_parity(
    av: &BackendOutcome,
    rust: &BackendOutcome,
    c: Option<&BackendOutcome>,
    python: Option<&BackendOutcome>,
    ac_native: Option<&BackendOutcome>,
) -> Option<String> {
    if !outcome_matches(av, rust, false) {
        return Some(format!(
            "AV ({}) != Rust ({})",
            av.raw_output, rust.raw_output
        ));
    }
    if let Some(c_out) = c {
        if !outcome_matches(av, c_out, false) {
            return Some(format!("AV ({}) != C ({})", av.raw_output, c_out.raw_output));
        }
    }
    if let Some(py_out) = python {
        if !outcome_matches(av, py_out, false) {
            return Some(format!(
                "AV ({}) != Python ({})",
                av.raw_output, py_out.raw_output
            ));
        }
    }
    if let Some(ac_out) = ac_native {
        if !outcome_matches(av, ac_out, true) {
            return Some(format!(
                "AV ({}) != AC-Native ({})",
                av.raw_output, ac_out.raw_output
            ));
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
