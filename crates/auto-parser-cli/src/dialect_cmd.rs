use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process;

use auto_parser_core::{CoreError, Result, TextEditSpec};
use auto_parser_dialect::{
    check_dialect_files_with_overlays, codegen_bundle_from_manifest,
    codegen_from_files_with_options, compile_dialect, emit_target_with_options,
    generate_aace_frontend_from_files_with_domain, load_grammar_any_with_overlays,
    lower_to_hir_with_options, run_av_with_options, run_dialect_test_path,
    run_differential_oracle_with_options, AutoCodegenMode, CodegenLang, CodegenOptions,
    DialectDiagnostic, DialectError, DialectUnitSession, EmitTarget, ExecLimits, OracleOptions,
    RustCodegenTarget,
};
use serde::Serialize;

#[derive(Serialize)]
struct JsonDialectErrorEnvelope {
    ok: bool,
    error: String,
    diagnostics: Vec<DialectDiagnostic>,
}

#[derive(Serialize)]
struct JsonDialectCheckEnvelope {
    ok: bool,
    #[serde(flatten)]
    summary: auto_parser_dialect::DialectCheckSummary,
}

#[derive(Serialize)]
struct JsonDialectHirEnvelope {
    ok: bool,
    grammar: String,
    profile: String,
    module_path: String,
    input_hash: String,
    functions: Vec<auto_parser_dialect::HirFnSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    domain_rows: Vec<auto_parser_dialect::DialectDomainRow>,
    atom_text: String,
}

pub fn cmd_dialect(args: &[String]) -> Result<()> {
    let Some(sub) = args.first() else {
        print_dialect_help();
        return Ok(());
    };
    let json = args.iter().any(|a| a == "--json");

    let res = match sub.as_str() {
        "-h" | "--help" | "help" => {
            print_dialect_help();
            return Ok(());
        }
        "check" => cmd_dialect_check(&args[1..]),
        "hir" => cmd_dialect_hir(&args[1..]),
        "run" => cmd_dialect_run(&args[1..]),
        "emit" => cmd_dialect_emit(&args[1..]),
        "diff" => cmd_dialect_diff(&args[1..]),
        "test" => cmd_dialect_test(&args[1..]),
        "bench" => cmd_dialect_bench(&args[1..]),
        other => {
            return Err(CoreError::InvalidInput(format!(
                "unknown `dialect` subcommand `{other}` (expected `check`, `hir`, `run`, `emit`, `diff`, `test`, or `bench`)"
            )))
        }
    };

    match res {
        Ok(()) => Ok(()),
        Err(err) => {
            if json {
                let payload = JsonDialectErrorEnvelope {
                    ok: false,
                    error: err.to_string(),
                    diagnostics: err.diagnostics(),
                };
                if let Ok(s) = serde_json::to_string_pretty(&payload) {
                    eprintln!("{s}");
                } else {
                    eprintln!("error: {err}");
                }
            } else {
                eprintln!("error: {err}");
            }
            process::exit(1);
        }
    }
}

fn cmd_dialect_check(args: &[String]) -> std::result::Result<(), DialectError> {
    let mut grammar_path: Option<PathBuf> = None;
    let mut overlay_paths: Vec<PathBuf> = Vec::new();
    let mut dialect_path: Option<PathBuf> = None;
    let mut profile: Option<String> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Validate a `dialect.at` mapping against a `.at` or `.apg` grammar.\n\n\
                     USAGE:\n    auto-parser dialect check <grammar.at|.apg> --dialect <dialect.at> [--overlay <ov.at>]... [--profile <p>] [--json]"
                );
                return Ok(());
            }
            "--grammar" | "-g" => {
                i += 1;
                grammar_path = Some(PathBuf::from(req_val(args, i, "--grammar")?));
            }
            "--overlay" => {
                i += 1;
                overlay_paths.push(PathBuf::from(req_val(args, i, "--overlay")?));
            }
            "--dialect" | "-d" => {
                i += 1;
                dialect_path = Some(PathBuf::from(req_val(args, i, "--dialect")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(req_val(args, i, "--profile")?);
            }
            "--json" => json = true,
            arg if arg.starts_with('-') => {
                return Err(DialectError::Core(CoreError::InvalidInput(format!(
                    "unknown flag `{arg}` for `dialect check`"
                ))));
            }
            pos => {
                if grammar_path.is_none() {
                    grammar_path = Some(PathBuf::from(pos));
                } else {
                    return Err(DialectError::Core(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `dialect check`"
                    ))));
                }
            }
        }
        i += 1;
    }

    let gpath = grammar_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "`dialect check` requires `<grammar.at|.apg>`".into(),
        ))
    })?;
    let dpath = dialect_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "`dialect check` requires `--dialect <dialect.at>`".into(),
        ))
    })?;

    let (_grammar, _dialect, summary) =
        check_dialect_files_with_overlays(&gpath, &dpath, profile.as_deref(), &overlay_paths)?;
    if json {
        print_dialect_json(&JsonDialectCheckEnvelope { ok: true, summary })?;
    } else {
        println!(
            "ok: dialect `{}` (v{}, profile={}, entry={}, default_type={}, implicit_var={}, unwrap={}, types={}, binops={}, rules={})",
            summary.grammar_name,
            summary.dialect_version,
            summary.profile,
            summary.entry,
            summary.default_type,
            summary.implicit_var_on_assign,
            summary.unwrap_count,
            summary.type_alias_count,
            summary.binop_count,
            summary.rule_count
        );
    }
    Ok(())
}

fn cmd_dialect_hir(args: &[String]) -> std::result::Result<(), DialectError> {
    let mut grammar_path: Option<PathBuf> = None;
    let mut overlay_paths: Vec<PathBuf> = Vec::new();
    let mut dialect_path: Option<PathBuf> = None;
    let mut source_path: Option<PathBuf> = None;
    let mut profile: Option<String> = None;
    let mut module_path = String::from("dialect_main");
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Lower a dialect source file to verified ACE Atom HIR.\n\n\
                     USAGE:\n    auto-parser dialect hir --grammar <g.at|.apg> --dialect <d.at> <source> [--overlay <ov.at>]... [--profile <p>] [--module <m>] [--json]"
                );
                return Ok(());
            }
            "--grammar" | "-g" => {
                i += 1;
                grammar_path = Some(PathBuf::from(req_val(args, i, "--grammar")?));
            }
            "--overlay" => {
                i += 1;
                overlay_paths.push(PathBuf::from(req_val(args, i, "--overlay")?));
            }
            "--dialect" | "-d" => {
                i += 1;
                dialect_path = Some(PathBuf::from(req_val(args, i, "--dialect")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(req_val(args, i, "--profile")?);
            }
            "--module" => {
                i += 1;
                module_path = req_val(args, i, "--module")?;
            }
            "--json" => json = true,
            arg if arg.starts_with('-') => {
                return Err(DialectError::Core(CoreError::InvalidInput(format!(
                    "unknown flag `{arg}` for `dialect hir`"
                ))));
            }
            pos => {
                if source_path.is_none() {
                    source_path = Some(PathBuf::from(pos));
                } else {
                    return Err(DialectError::Core(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `dialect hir`"
                    ))));
                }
            }
        }
        i += 1;
    }

    let (grammar, dialect, source, ddir) = load_inputs_with_overlays(
        grammar_path,
        dialect_path,
        source_path,
        profile.as_deref(),
        &overlay_paths,
    )?;
    let artifact = lower_to_hir_with_options(
        &grammar,
        &dialect,
        &source,
        &module_path,
        ddir.as_deref(),
        None,
    )?;

    if json {
        print_dialect_json(&JsonDialectHirEnvelope {
            ok: true,
            grammar: artifact.grammar_name,
            profile: artifact.profile,
            module_path: artifact.module_path,
            input_hash: artifact.input_hash,
            functions: artifact.functions,
            domain_rows: artifact.domain_rows,
            atom_text: artifact.atom_text,
        })?;
    } else {
        print!("{}", artifact.atom_text);
    }
    Ok(())
}

fn cmd_dialect_run(args: &[String]) -> std::result::Result<(), DialectError> {
    let mut grammar_path: Option<PathBuf> = None;
    let mut overlay_paths: Vec<PathBuf> = Vec::new();
    let mut dialect_path: Option<PathBuf> = None;
    let mut source_path: Option<PathBuf> = None;
    let mut profile: Option<String> = None;
    let mut entry: Option<String> = None;
    let mut module_path = String::from("dialect_main");
    let mut max_steps: Option<u64> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Compile a dialect source through verified ACE HIR -> MIR -> ABC and execute on the AV VM.\n\n\
                     USAGE:\n    auto-parser dialect run --grammar <g.at|.apg> --dialect <d.at> <source> [--overlay <ov.at>]... [--entry <fn>] [--max-steps <n>] [--module <m>] [--profile <p>] [--json]"
                );
                return Ok(());
            }
            "--grammar" | "-g" => {
                i += 1;
                grammar_path = Some(PathBuf::from(req_val(args, i, "--grammar")?));
            }
            "--overlay" => {
                i += 1;
                overlay_paths.push(PathBuf::from(req_val(args, i, "--overlay")?));
            }
            "--dialect" | "-d" => {
                i += 1;
                dialect_path = Some(PathBuf::from(req_val(args, i, "--dialect")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(req_val(args, i, "--profile")?);
            }
            "--entry" => {
                i += 1;
                entry = Some(req_val(args, i, "--entry")?);
            }
            "--module" => {
                i += 1;
                module_path = req_val(args, i, "--module")?;
            }
            "--max-steps" => {
                i += 1;
                let raw = req_val(args, i, "--max-steps")?;
                let parsed = raw.parse::<u64>().map_err(|e| {
                    DialectError::Core(CoreError::InvalidInput(format!(
                        "invalid `--max-steps` `{raw}`: {e}"
                    )))
                })?;
                max_steps = Some(parsed);
            }
            "--json" => json = true,
            arg if arg.starts_with('-') => {
                return Err(DialectError::Core(CoreError::InvalidInput(format!(
                    "unknown flag `{arg}` for `dialect run`"
                ))));
            }
            pos => {
                if source_path.is_none() {
                    source_path = Some(PathBuf::from(pos));
                } else {
                    return Err(DialectError::Core(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `dialect run`"
                    ))));
                }
            }
        }
        i += 1;
    }

    let (grammar, dialect, source, ddir) = load_inputs_with_overlays(
        grammar_path,
        dialect_path,
        source_path,
        profile.as_deref(),
        &overlay_paths,
    )?;
    let limits = max_steps.map(|s| {
        let mut l = ExecLimits::default();
        l.max_steps = s;
        l
    });
    let report = run_av_with_options(
        &grammar,
        &dialect,
        &source,
        &module_path,
        entry.as_deref(),
        limits,
        ddir.as_deref(),
        None,
    )?;

    if json {
        print_dialect_json(&report)?;
    } else if report.status == "ok" {
        println!(
            "value: {} (entry={}, steps={}, abc_bytes={}, peak_slot_bytes={})",
            report.value_display.as_deref().unwrap_or("<unit>"),
            report.entry,
            report.steps,
            report.abc_bytes,
            report.peak_slot_bytes
        );
    } else {
        println!(
            "{}: {} (entry={}, abc_bytes={})",
            report.status,
            report.message.as_deref().unwrap_or("unknown"),
            report.entry,
            report.abc_bytes
        );
    }
    Ok(())
}

fn cmd_dialect_emit(args: &[String]) -> std::result::Result<(), DialectError> {
    let mut grammar_path: Option<PathBuf> = None;
    let mut overlay_paths: Vec<PathBuf> = Vec::new();
    let mut dialect_path: Option<PathBuf> = None;
    let mut source_path: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut target_raw: Option<String> = None;
    let mut profile: Option<String> = None;
    let mut entry: Option<String> = None;
    let mut module_path = String::from("dialect_main");
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Emit verified Rust, C11, Python 3, or ABC artifacts from a dialect source.\n\n\
                     USAGE:\n    auto-parser dialect emit --grammar <g.at|.apg> --dialect <d.at> --target rust|c|python|abc <source> -o <out_dir> [--overlay <ov.at>]... [--entry <fn>] [--module <m>] [--profile <p>] [--json]"
                );
                return Ok(());
            }
            "--grammar" | "-g" => {
                i += 1;
                grammar_path = Some(PathBuf::from(req_val(args, i, "--grammar")?));
            }
            "--overlay" => {
                i += 1;
                overlay_paths.push(PathBuf::from(req_val(args, i, "--overlay")?));
            }
            "--dialect" | "-d" => {
                i += 1;
                dialect_path = Some(PathBuf::from(req_val(args, i, "--dialect")?));
            }
            "--target" | "-t" => {
                i += 1;
                target_raw = Some(req_val(args, i, "--target")?);
            }
            "-o" | "--out" | "--out-dir" => {
                i += 1;
                out_dir = Some(PathBuf::from(req_val(args, i, "-o")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(req_val(args, i, "--profile")?);
            }
            "--entry" => {
                i += 1;
                entry = Some(req_val(args, i, "--entry")?);
            }
            "--module" => {
                i += 1;
                module_path = req_val(args, i, "--module")?;
            }
            "--json" => json = true,
            arg if arg.starts_with('-') => {
                return Err(DialectError::Core(CoreError::InvalidInput(format!(
                    "unknown flag `{arg}` for `dialect emit`"
                ))));
            }
            pos => {
                if source_path.is_none() {
                    source_path = Some(PathBuf::from(pos));
                } else {
                    return Err(DialectError::Core(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `dialect emit`"
                    ))));
                }
            }
        }
        i += 1;
    }

    let target = EmitTarget::parse(target_raw.as_deref().ok_or_else(|| {
        DialectError::Emit("`dialect emit` requires `--target rust|c|python|abc`".into())
    })?)?;
    let out_dir = out_dir.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "`dialect emit` requires `-o <out_dir>`".into(),
        ))
    })?;
    let (grammar, dialect, source, ddir) = load_inputs_with_overlays(
        grammar_path,
        dialect_path,
        source_path,
        profile.as_deref(),
        &overlay_paths,
    )?;
    let report = emit_target_with_options(
        &grammar,
        &dialect,
        &source,
        &module_path,
        entry.as_deref(),
        target,
        &out_dir,
        ddir.as_deref(),
        None,
    )?;

    if json {
        print_dialect_json(&report)?;
    } else {
        println!(
            "emitted `{}` target for `{}` (entry={}) into {} ({} file(s))",
            report.target,
            report.grammar_name,
            report.entry,
            report.output_dir,
            report.files.len()
        );
        for f in &report.files {
            println!("  - {} ({} bytes)", f.path, f.bytes);
        }
    }
    Ok(())
}

fn cmd_dialect_diff(args: &[String]) -> std::result::Result<(), DialectError> {
    let mut grammar_path: Option<PathBuf> = None;
    let mut overlay_paths: Vec<PathBuf> = Vec::new();
    let mut dialect_path: Option<PathBuf> = None;
    let mut source_path: Option<PathBuf> = None;
    let mut profile: Option<String> = None;
    let mut entry: Option<String> = None;
    let mut module_path = String::from("dialect_main");
    let mut require_c = false;
    let mut require_python = false;
    let mut require_ac_native = false;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Run 4-way differential oracle (AV VM vs AC Native vs rustc Rust vs A2PY Python, + optional C11).\n\n\
                     USAGE:\n    auto-parser dialect diff --grammar <g.at|.apg> --dialect <d.at> <source> [--overlay <ov.at>]... [--entry <fn>] [--module <m>] [--profile <p>] [--require-c] [--require-python] [--require-ac-native] [--json]"
                );
                return Ok(());
            }
            "--grammar" | "-g" => {
                i += 1;
                grammar_path = Some(PathBuf::from(req_val(args, i, "--grammar")?));
            }
            "--overlay" => {
                i += 1;
                overlay_paths.push(PathBuf::from(req_val(args, i, "--overlay")?));
            }
            "--dialect" | "-d" => {
                i += 1;
                dialect_path = Some(PathBuf::from(req_val(args, i, "--dialect")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(req_val(args, i, "--profile")?);
            }
            "--entry" => {
                i += 1;
                entry = Some(req_val(args, i, "--entry")?);
            }
            "--module" => {
                i += 1;
                module_path = req_val(args, i, "--module")?;
            }
            "--require-c" => require_c = true,
            "--require-python" => require_python = true,
            "--require-ac-native" => require_ac_native = true,
            "--json" => json = true,
            arg if arg.starts_with('-') => {
                return Err(DialectError::Core(CoreError::InvalidInput(format!(
                    "unknown flag `{arg}` for `dialect diff`"
                ))));
            }
            pos => {
                if source_path.is_none() {
                    source_path = Some(PathBuf::from(pos));
                } else {
                    return Err(DialectError::Core(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `dialect diff`"
                    ))));
                }
            }
        }
        i += 1;
    }

    let (grammar, dialect, source, ddir) = load_inputs_with_overlays(
        grammar_path,
        dialect_path,
        source_path,
        profile.as_deref(),
        &overlay_paths,
    )?;
    let report = run_differential_oracle_with_options(
        &grammar,
        &dialect,
        &source,
        &module_path,
        entry.as_deref(),
        OracleOptions {
            require_c,
            require_python,
            require_ac_native,
            dialect_base_dir: ddir.as_deref(),
            plugin_overrides: None,
        },
    )?;

    if json {
        print_dialect_json(&report)?;
    } else {
        println!(
            "diff: entry={} profile={} matched={}{}",
            report.entry,
            report.profile,
            report.matched,
            report
                .mismatch_reason
                .as_deref()
                .map(|r| format!(" reason={r}"))
                .unwrap_or_default()
        );
        println!("  av:        {}", format_backend_outcome(&report.av));
        println!("  rust:      {}", format_backend_outcome(&report.rust));
        if let Some(ac) = &report.ac_native {
            println!("  ac-native: {}", format_backend_outcome(ac));
        } else if let Some(reason) = &report.ac_native_excluded_reason {
            println!("  ac-native: excluded ({reason})");
        }
        if let Some(py) = &report.python {
            println!(
                "  python({}): {}",
                report.python_runtime.as_deref().unwrap_or("py"),
                format_backend_outcome(py)
            );
        } else if let Some(reason) = &report.python_excluded_reason {
            println!("  python:    excluded ({reason})");
        }
        if let Some(c) = &report.c {
            println!(
                "  c({}): {}",
                report.c_compiler.as_deref().unwrap_or("native"),
                format_backend_outcome(c)
            );
        } else {
            println!("  c:         skipped");
        }
    }
    if !report.matched {
        let _ = std::io::stdout().flush();
        process::exit(1);
    }
    Ok(())
}

fn format_backend_outcome(o: &auto_parser_dialect::BackendOutcome) -> String {
    match o.status.as_str() {
        "value" => format!("value={}", o.value_i32.unwrap_or_default()),
        "trap" => format!("trap={}", o.trap.as_deref().unwrap_or("unknown")),
        _ => format!("{} ({})", o.status, o.raw_output.trim()),
    }
}

fn cmd_dialect_test(args: &[String]) -> std::result::Result<(), DialectError> {
    let mut target_path: Option<PathBuf> = None;
    let mut grammar_path: Option<PathBuf> = None;
    let mut overlay_paths: Vec<PathBuf> = Vec::new();
    let mut dialect_path: Option<PathBuf> = None;
    let mut profile: Option<String> = None;
    let mut run_diff = false;
    let mut require_c = false;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Execute `.dtest` dialect corpus tests.\n\n\
                     USAGE:\n    auto-parser dialect test <file.dtest|dir> --grammar <g.at|.apg> --dialect <d.at> [--overlay <ov.at>]... [--profile <p>] [--diff] [--require-c] [--json]"
                );
                return Ok(());
            }
            "--grammar" | "-g" => {
                i += 1;
                grammar_path = Some(PathBuf::from(req_val(args, i, "--grammar")?));
            }
            "--overlay" => {
                i += 1;
                overlay_paths.push(PathBuf::from(req_val(args, i, "--overlay")?));
            }
            "--dialect" | "-d" => {
                i += 1;
                dialect_path = Some(PathBuf::from(req_val(args, i, "--dialect")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(req_val(args, i, "--profile")?);
            }
            "--diff" => run_diff = true,
            "--require-c" => {
                run_diff = true;
                require_c = true;
            }
            "--json" => json = true,
            arg if arg.starts_with('-') => {
                return Err(DialectError::Core(CoreError::InvalidInput(format!(
                    "unknown flag `{arg}` for `dialect test`"
                ))));
            }
            pos => {
                if target_path.is_none() {
                    target_path = Some(PathBuf::from(pos));
                } else {
                    return Err(DialectError::Core(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `dialect test`"
                    ))));
                }
            }
        }
        i += 1;
    }

    let tpath = target_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "missing required `<file.dtest|dir>` path".into(),
        ))
    })?;
    let gpath = grammar_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "missing required `--grammar <g.at|.apg>`".into(),
        ))
    })?;
    let dpath = dialect_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "missing required `--dialect <dialect.at>`".into(),
        ))
    })?;

    let grammar = load_grammar_any_with_overlays(&gpath, profile.as_deref(), &overlay_paths)?;
    let dialect_src = fs::read_to_string(&dpath)
        .map_err(|e| DialectError::io(dpath.display().to_string(), e))?;
    let dialect = compile_dialect(&dialect_src, &grammar)?;

    let summary = run_dialect_test_path(&tpath, &grammar, &dialect, run_diff, require_c)?;

    if json {
        print_dialect_json(&summary)?;
    } else {
        println!(
            "dialect test: total={} passed={} failed={} diff_checked={}",
            summary.total, summary.passed, summary.failed, summary.diff_checked
        );
        for case in &summary.cases {
            let status = if case.passed { "PASS" } else { "FAIL" };
            println!(
                "  [{status}] {} :: {} -> {}",
                case.file, case.title, case.detail
            );
        }
    }
    if summary.failed > 0 {
        let _ = std::io::stdout().flush();
        process::exit(1);
    }
    Ok(())
}

fn load_inputs_with_overlays(
    grammar_path: Option<PathBuf>,
    dialect_path: Option<PathBuf>,
    source_path: Option<PathBuf>,
    profile: Option<&str>,
    overlay_paths: &[PathBuf],
) -> std::result::Result<
    (
        auto_parser_core::GrammarProgram,
        auto_parser_dialect::DialectProgram,
        String,
        Option<PathBuf>,
    ),
    DialectError,
> {
    let gpath = grammar_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "missing required `--grammar <g.at|.apg>`".into(),
        ))
    })?;
    let dpath = dialect_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "missing required `--dialect <dialect.at>`".into(),
        ))
    })?;
    let spath = source_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "missing required `<source>` file path".into(),
        ))
    })?;

    let grammar = load_grammar_any_with_overlays(&gpath, profile, overlay_paths)?;
    let dialect_src = fs::read_to_string(&dpath)
        .map_err(|e| DialectError::io(dpath.display().to_string(), e))?;
    let dialect = compile_dialect(&dialect_src, &grammar)?;
    let source = fs::read_to_string(&spath)
        .map_err(|e| DialectError::io(spath.display().to_string(), e))?;
    let ddir = dpath.parent().map(PathBuf::from);
    Ok((grammar, dialect, source, ddir))
}

fn req_val(args: &[String], idx: usize, flag: &str) -> std::result::Result<String, DialectError> {
    args.get(idx).cloned().ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(format!(
            "flag `{flag}` requires a value"
        )))
    })
}

fn print_dialect_json<T: Serialize>(val: &T) -> std::result::Result<(), DialectError> {
    let s = serde_json::to_string_pretty(val).map_err(|e| DialectError::Emit(e.to_string()))?;
    println!("{s}");
    Ok(())
}

#[derive(Serialize)]
struct JsonDialectBenchEnvelope {
    ok: bool,
    grammar: String,
    profile: String,
    source_bytes: usize,
    total_units: usize,
    cold_ms: f64,
    noop_ms: f64,
    single_body_edit_ms: f64,
    sig_edit_ms: f64,
    single_body_produced: usize,
    single_body_reused: usize,
    single_body_body_projections: usize,
    reuse_ratio: f64,
    whole_file_fallback: bool,
    rollback_discarded_units: usize,
}

fn generate_synthetic_auto_mini_source(target_kb: usize) -> String {
    let target_bytes = target_kb.max(1) * 1024;
    let mut out = String::with_capacity(target_bytes + 512);
    let mut i = 0usize;
    while out.len() < target_bytes {
        out.push_str(&format!(
            "fn work_{i}(a: int, b: int) -> int {{\n    let x: int = a + b + {i};\n    let y: int = x * 2;\n    return y - {i};\n}}\n\n"
        ));
        i += 1;
    }
    out
}

fn cmd_dialect_bench(args: &[String]) -> std::result::Result<(), DialectError> {
    let mut grammar_path: Option<PathBuf> = None;
    let mut overlay_paths: Vec<PathBuf> = Vec::new();
    let mut dialect_path: Option<PathBuf> = None;
    let mut source_path: Option<PathBuf> = None;
    let mut synthetic_kb: usize = 110;
    let mut profile: Option<String> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--grammar" => {
                i += 1;
                grammar_path = Some(PathBuf::from(req_val(args, i, "--grammar")?));
            }
            "--overlay" => {
                i += 1;
                overlay_paths.push(PathBuf::from(req_val(args, i, "--overlay")?));
            }
            "--dialect" => {
                i += 1;
                dialect_path = Some(PathBuf::from(req_val(args, i, "--dialect")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(req_val(args, i, "--profile")?);
            }
            "--synthetic-kb" => {
                i += 1;
                let raw = req_val(args, i, "--synthetic-kb")?;
                synthetic_kb = raw.parse::<usize>().map_err(|e| {
                    DialectError::Core(CoreError::InvalidInput(format!(
                        "invalid `--synthetic-kb` value `{raw}`: {e}"
                    )))
                })?;
            }
            "--json" => json = true,
            flag if flag.starts_with('-') => {
                return Err(DialectError::Core(CoreError::InvalidInput(format!(
                    "unknown flag `{flag}` for `dialect bench`"
                ))));
            }
            pos => {
                source_path = Some(PathBuf::from(pos));
            }
        }
        i += 1;
    }

    let gpath = grammar_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "missing required `--grammar <path>`".into(),
        ))
    })?;
    let dpath = dialect_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "missing required `--dialect <path>`".into(),
        ))
    })?;
    let grammar = load_grammar_any_with_overlays(&gpath, profile.as_deref(), &overlay_paths)?;
    let dialect_src = fs::read_to_string(&dpath)
        .map_err(|e| DialectError::io(dpath.display().to_string(), e))?;
    let dialect = compile_dialect(&dialect_src, &grammar)?;

    let (source, module_path) = match source_path {
        Some(p) => {
            let s = fs::read_to_string(&p)
                .map_err(|e| DialectError::io(p.display().to_string(), e))?;
            (s, p.display().to_string())
        }
        None => (
            generate_synthetic_auto_mini_source(synthetic_kb),
            format!("synthetic_{synthetic_kb}kb.am"),
        ),
    };
    let source_bytes = source.len();

    let t_cold = std::time::Instant::now();
    let (mut sess, _cold_meter) =
        DialectUnitSession::new(grammar.clone(), dialect.clone(), &source, &module_path)?;
    let cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0;
    let total_units = sess.snapshot().entries.len();

    let t_noop = std::time::Instant::now();
    let _noop = sess.apply_edits(&[TextEditSpec {
        start: 0,
        end: 0,
        insert: String::new(),
    }])?;
    let noop_ms = t_noop.elapsed().as_secs_f64() * 1000.0;

    let needle = "let y: int = x * 2;";
    let (single_body_edit_ms, single_body_produced, single_body_reused, single_body_body_projections, whole_file_fallback) =
        if let Some(pos) = sess.snapshot().source.find(needle) {
            let repl = "let y: int = x * 3; // 热编辑";
            let t_body = std::time::Instant::now();
            let out = sess.apply_edits(&[TextEditSpec {
                start: pos as u64,
                end: (pos + needle.len()) as u64,
                insert: repl.to_string(),
            }])?;
            let ms = t_body.elapsed().as_secs_f64() * 1000.0;
            (
                ms,
                out.meter.produced_units,
                out.meter.reused_units,
                out.meter.body_projections,
                out.meter.whole_file_fallback,
            )
        } else {
            (0.0, total_units, 0, total_units, sess.snapshot().whole_file_fallback)
        };

    let sig_needle = "b: int)";
    let sig_edit_ms = if let Some(pos) = sess.snapshot().source.find(sig_needle) {
        let t_sig = std::time::Instant::now();
        let _out = sess.apply_edits(&[TextEditSpec {
            start: pos as u64,
            end: (pos + sig_needle.len()) as u64,
            insert: "b: i64)".to_string(),
        }])?;
        t_sig.elapsed().as_secs_f64() * 1000.0
    } else {
        0.0
    };

    // Transactional rollback probe: syntax error must not corrupt snapshot.
    let _ = sess.apply_edits(&[TextEditSpec {
        start: 0,
        end: 0,
        insert: "fn broken( { !!! ".to_string(),
    }]);
    let rollback_discarded_units = sess.last_discarded_units();
    let denom = (single_body_produced + single_body_reused).max(1) as f64;
    let reuse_ratio = single_body_reused as f64 / denom;

    let env = JsonDialectBenchEnvelope {
        ok: true,
        grammar: grammar.name,
        profile: dialect.profile,
        source_bytes,
        total_units,
        cold_ms,
        noop_ms,
        single_body_edit_ms,
        sig_edit_ms,
        single_body_produced,
        single_body_reused,
        single_body_body_projections,
        reuse_ratio,
        whole_file_fallback,
        rollback_discarded_units,
    };

    if json {
        print_dialect_json(&env)?;
    } else {
        println!(
            "dialect bench: {} ({} bytes, {} units)\n  cold={:.2}ms noop={:.2}ms single_body={:.2}ms (produced={} reused={} body_proj={} reuse={:.1}%) sig_edit={:.2}ms fallback={} rollback_discarded={}",
            env.grammar,
            env.source_bytes,
            env.total_units,
            env.cold_ms,
            env.noop_ms,
            env.single_body_edit_ms,
            env.single_body_produced,
            env.single_body_reused,
            env.single_body_body_projections,
            env.reuse_ratio * 100.0,
            env.sig_edit_ms,
            env.whole_file_fallback,
            env.rollback_discarded_units
        );
    }
    Ok(())
}

pub fn cmd_codegen(args: &[String]) -> Result<()> {
    let json = args.iter().any(|a| a == "--json");
    match cmd_codegen_inner(args, json) {
        Ok(()) => Ok(()),
        Err(err) => {
            if json {
                let payload = JsonDialectErrorEnvelope {
                    ok: false,
                    error: err.to_string(),
                    diagnostics: err.diagnostics(),
                };
                if let Ok(s) = serde_json::to_string_pretty(&payload) {
                    eprintln!("{s}");
                } else {
                    eprintln!("error: {err}");
                }
            } else {
                eprintln!("error: {err}");
            }
            process::exit(1);
        }
    }
}

fn cmd_codegen_inner(args: &[String], json: bool) -> std::result::Result<(), DialectError> {
    let mut grammar_path: Option<PathBuf> = None;
    let mut overlay_paths: Vec<PathBuf> = Vec::new();
    let mut dialect_path: Option<PathBuf> = None;
    let mut domain_map_path: Option<PathBuf> = None;
    let mut profile: Option<String> = None;
    let mut lang_raw: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut check_only = false;
    let mut aace_frontend = false;
    let mut target_seen: Option<String> = None;
    let mut dialect_only_flag: Option<&'static str> = None;
    let mut options = CodegenOptions::default();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Generate deterministic AOT Rust or Auto projector code from `grammar.at + dialect.at`, or a full pure-Auto AACE frontend bundle.\n\n\
                     USAGE:\n    \
                         auto-parser codegen --grammar <g.at> [--overlay <o.at>...] [--profile <p>] --dialect <d.at> --lang rust|auto -o <out-file> [--target default|host-crate] [--ast-crate <path>] [--emit-shadow-diff] [--auto-mode wire-parity|ast] [--check] [--json]\n    \
                         auto-parser codegen --grammar <g.at|.apg> [--overlay <o.at>...] [--profile <p>] [--domain-map <roles.json> | --dialect <d.at>] --target aace-frontend -o <out-dir> [--lang auto] [--check] [--json]"
                );
                return Ok(());
            }
            "--grammar" | "-g" => {
                i += 1;
                grammar_path = Some(PathBuf::from(req_val(args, i, "--grammar")?));
            }
            "--overlay" => {
                i += 1;
                overlay_paths.push(PathBuf::from(req_val(args, i, "--overlay")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(req_val(args, i, "--profile")?);
            }
            "--dialect" | "-d" => {
                i += 1;
                dialect_path = Some(PathBuf::from(req_val(args, i, "--dialect")?));
            }
            "--domain-map" => {
                i += 1;
                domain_map_path = Some(PathBuf::from(req_val(args, i, "--domain-map")?));
            }
            "--lang" => {
                i += 1;
                lang_raw = Some(req_val(args, i, "--lang")?);
            }
            "--target" => {
                i += 1;
                let raw = req_val(args, i, "--target")?;
                if let Some(prev) = &target_seen {
                    return Err(DialectError::Core(CoreError::InvalidInput(format!(
                        "duplicate `--target` flag (got `{prev}` then `{raw}`)"
                    ))));
                }
                target_seen = Some(raw.clone());
                if raw == "aace-frontend" {
                    aace_frontend = true;
                } else {
                    options.rust_target = RustCodegenTarget::parse(&raw).ok_or_else(|| {
                        DialectError::Core(CoreError::InvalidInput(format!(
                            "unsupported `--target {raw}` (expected `default`, `host-crate`, or `aace-frontend`)"
                        )))
                    })?;
                }
            }
            "--ast-crate" => {
                i += 1;
                dialect_only_flag = Some("--ast-crate");
                options.ast_crate = req_val(args, i, "--ast-crate")?;
            }
            "--emit-shadow-diff" => {
                dialect_only_flag = Some("--emit-shadow-diff");
                options.emit_shadow_diff = true;
            }
            "--auto-mode" => {
                i += 1;
                dialect_only_flag = Some("--auto-mode");
                let raw = req_val(args, i, "--auto-mode")?;
                options.auto_mode = AutoCodegenMode::parse(&raw).ok_or_else(|| {
                    DialectError::Core(CoreError::InvalidInput(format!(
                        "unsupported `--auto-mode {raw}` (expected `wire-parity` or `ast`)"
                    )))
                })?;
            }
            "-o" | "--out" | "--output" => {
                i += 1;
                out_path = Some(PathBuf::from(req_val(args, i, "-o")?));
            }
            "--check" => check_only = true,
            "--json" => {}
            arg if arg.starts_with('-') => {
                return Err(DialectError::Core(CoreError::InvalidInput(format!(
                    "unknown flag `{arg}` for `codegen`"
                ))));
            }
            pos => {
                return Err(DialectError::Core(CoreError::InvalidInput(format!(
                    "unexpected positional argument `{pos}` for `codegen`"
                ))));
            }
        }
        i += 1;
    }

    let gpath = grammar_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "`codegen` requires `--grammar <g.at>`".into(),
        ))
    })?;
    let opath = out_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "`codegen` requires `-o <out-file|out-dir>`".into(),
        ))
    })?;

    if aace_frontend {
        if let Some(ref lang_s) = lang_raw {
            match CodegenLang::parse(lang_s) {
                Some(CodegenLang::Auto) => {}
                _ => {
                    return Err(DialectError::Core(CoreError::InvalidInput(format!(
                        "`--target aace-frontend` only emits pure Auto (got `--lang {lang_s}`)"
                    ))));
                }
            }
        }
        if let Some(flag) = dialect_only_flag {
            return Err(DialectError::Core(CoreError::InvalidInput(format!(
                "`{flag}` is only valid for `--dialect` codegen, not `--target aace-frontend`"
            ))));
        }
        let g_clone = gpath.clone();
        let ov_clone = overlay_paths.clone();
        let prof_clone = profile.clone();
        let dm_clone = domain_map_path.clone();
        let dp_clone = dialect_path.clone();
        let out_clone = opath.clone();
        let handle = std::thread::Builder::new()
            .name("aace-frontend-codegen".into())
            .stack_size(32 * 1024 * 1024)
            .spawn(move || {
                generate_aace_frontend_from_files_with_domain(
                    &g_clone,
                    &ov_clone,
                    prof_clone.as_deref(),
                    dm_clone.as_deref(),
                    dp_clone.as_deref(),
                    &out_clone,
                    check_only,
                )
            })
            .map_err(|e| DialectError::io("spawn aace-frontend-codegen thread".to_string(), e))?;
        let report = handle.join().map_err(|_| {
            DialectError::Core(CoreError::InvalidInput(
                "aace-frontend codegen worker thread panicked".into(),
            ))
        })??;

        #[derive(Serialize)]
        struct JsonAaceCodegenEnvelope {
            ok: bool,
            #[serde(flatten)]
            report: auto_parser_dialect::AaceFrontendCodegenReport,
        }
        if json {
            print_dialect_json(&JsonAaceCodegenEnvelope { ok: true, report })?;
        } else if report.checked {
            println!(
                "ok: `{}` matches generated aace-frontend ({} files, {} bytes, codec=v{}, source_hash={})",
                report.output_dir,
                report.files.len(),
                report.total_bytes,
                report.codec_version,
                report.source_hash
            );
        } else {
            println!(
                "generated `{}` (aace-frontend, {} files, {} bytes, codec=v{}, source_hash={})",
                report.output_dir,
                report.files.len(),
                report.total_bytes,
                report.codec_version,
                report.source_hash
            );
        }
        return Ok(());
    }

    if domain_map_path.is_some() {
        return Err(DialectError::Core(CoreError::InvalidInput(
            "`--domain-map` is only valid with `--target aace-frontend`".into(),
        )));
    }

    let dpath = dialect_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "`codegen` requires `--dialect <d.at>`".into(),
        ))
    })?;
    let lang_s = lang_raw.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "`codegen` requires `--lang rust|auto`".into(),
        ))
    })?;
    let lang = CodegenLang::parse(&lang_s).ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(format!(
            "unsupported `--lang {lang_s}` (expected `rust` or `auto`)"
        )))
    })?;

    let report = codegen_from_files_with_options(
        &gpath,
        &overlay_paths,
        profile.as_deref(),
        &dpath,
        lang,
        &opath,
        check_only,
        &options,
    )?;

    #[derive(Serialize)]
    struct JsonCodegenEnvelope {
        ok: bool,
        #[serde(flatten)]
        report: auto_parser_dialect::CodegenReport,
    }

    if json {
        print_dialect_json(&JsonCodegenEnvelope { ok: true, report })?;
    } else if report.checked {
        println!(
            "ok: `{}` matches generated {} ({}, {} bytes, source_hash={})",
            report.output_path, report.lang, report.mode, report.bytes, report.source_hash
        );
    } else {
        println!(
            "generated `{}` ({}, {}, {} bytes, source_hash={})",
            report.output_path, report.lang, report.mode, report.bytes, report.source_hash
        );
    }
    Ok(())
}

pub fn cmd_codegen_bundle(args: &[String]) -> Result<()> {
    let json = args.iter().any(|a| a == "--json");
    match cmd_codegen_bundle_inner(args, json) {
        Ok(()) => Ok(()),
        Err(err) => {
            if json {
                let payload = JsonDialectErrorEnvelope {
                    ok: false,
                    error: err.to_string(),
                    diagnostics: err.diagnostics(),
                };
                if let Ok(s) = serde_json::to_string_pretty(&payload) {
                    eprintln!("{s}");
                } else {
                    eprintln!("error: {err}");
                }
            } else {
                eprintln!("error: {err}");
            }
            process::exit(1);
        }
    }
}

fn cmd_codegen_bundle_inner(args: &[String], json: bool) -> std::result::Result<(), DialectError> {
    let mut manifest_path: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut check_only = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Generate all modules declared in an Atom `codegen-bundle` manifest.\n\n\
                     USAGE:\n    \
                         auto-parser codegen-bundle --manifest <bundle.at> -o <out-dir> [--check] [--json]"
                );
                return Ok(());
            }
            "--manifest" | "-m" => {
                i += 1;
                manifest_path = Some(PathBuf::from(req_val(args, i, "--manifest")?));
            }
            "-o" | "--out" | "--output" => {
                i += 1;
                out_dir = Some(PathBuf::from(req_val(args, i, "-o")?));
            }
            "--check" => check_only = true,
            "--json" => {}
            arg if arg.starts_with('-') => {
                return Err(DialectError::Core(CoreError::InvalidInput(format!(
                    "unknown flag `{arg}` for `codegen-bundle`"
                ))));
            }
            pos => {
                return Err(DialectError::Core(CoreError::InvalidInput(format!(
                    "unexpected positional argument `{pos}` for `codegen-bundle`"
                ))));
            }
        }
        i += 1;
    }

    let mpath = manifest_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "`codegen-bundle` requires `--manifest <bundle.at>`".into(),
        ))
    })?;
    let odir = out_dir.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "`codegen-bundle` requires `-o <out-dir>`".into(),
        ))
    })?;

    let report = codegen_bundle_from_manifest(&mpath, &odir, check_only)?;

    #[derive(Serialize)]
    struct JsonBundleEnvelope {
        ok: bool,
        #[serde(flatten)]
        report: auto_parser_dialect::BundleCodegenReport,
    }

    if json {
        print_dialect_json(&JsonBundleEnvelope { ok: true, report })?;
    } else if report.checked {
        println!(
            "ok: bundle `{}` matches {} generated modules ({})",
            report.out_dir, report.module_count, report.lock_path
        );
    } else {
        println!(
            "generated {} modules in `{}` (lock={})",
            report.module_count, report.out_dir, report.lock_path
        );
    }
    Ok(())
}

pub fn cmd_bootstrap_verify(args: &[String]) -> Result<()> {
    let json = args.iter().any(|a| a == "--json");
    match cmd_bootstrap_verify_inner(args, json) {
        Ok(()) => Ok(()),
        Err(err) => {
            if json {
                let payload = JsonDialectErrorEnvelope {
                    ok: false,
                    error: err.to_string(),
                    diagnostics: err.diagnostics(),
                };
                if let Ok(s) = serde_json::to_string_pretty(&payload) {
                    eprintln!("{s}");
                } else {
                    eprintln!("error: {err}");
                }
            } else {
                eprintln!("error: {err}");
            }
            process::exit(1);
        }
    }
}

fn cmd_bootstrap_verify_inner(
    args: &[String],
    json: bool,
) -> std::result::Result<(), DialectError> {
    let mut auto_compiler: Option<PathBuf> = None;
    let mut manifest_path: Option<PathBuf> = None;
    let mut receipt_path: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Verify Stage B `auto-parser-auto` Gen1 == Gen2 == Gen3 0-Byte-Diff fixed point.\n\n\
                     USAGE:\n    \
                         auto-parser bootstrap-verify --auto-compiler <auto_parser_auto.at> --manifest <bundle.at> [--receipt <out.json>] [--json]"
                );
                return Ok(());
            }
            "--auto-compiler" => {
                i += 1;
                auto_compiler = Some(PathBuf::from(req_val(args, i, "--auto-compiler")?));
            }
            "--manifest" | "-m" => {
                i += 1;
                manifest_path = Some(PathBuf::from(req_val(args, i, "--manifest")?));
            }
            "--receipt" | "-o" => {
                i += 1;
                receipt_path = Some(PathBuf::from(req_val(args, i, "--receipt")?));
            }
            "--json" => {}
            arg if arg.starts_with('-') => {
                return Err(DialectError::Core(CoreError::InvalidInput(format!(
                    "unknown flag `{arg}` for `bootstrap-verify`"
                ))));
            }
            pos => {
                return Err(DialectError::Core(CoreError::InvalidInput(format!(
                    "unexpected positional argument `{pos}` for `bootstrap-verify`"
                ))));
            }
        }
        i += 1;
    }

    let compiler_path = auto_compiler.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "`bootstrap-verify` requires `--auto-compiler <auto_parser_auto.at>`".into(),
        ))
    })?;
    let mpath = manifest_path.ok_or_else(|| {
        DialectError::Core(CoreError::InvalidInput(
            "`bootstrap-verify` requires `--manifest <bundle.at>`".into(),
        ))
    })?;

    let specs = auto_parser_dialect::load_bootstrap_specs_from_manifest(&mpath)?;
    let report = std::thread::Builder::new()
        .name("bootstrap-verify".to_string())
        .stack_size(32 * 1024 * 1024)
        .spawn(move || auto_parser_dialect::run_bootstrap_fixed_point(&compiler_path, &specs))
        .map_err(|e| DialectError::io("bootstrap-verify thread".to_string(), e))?
        .join()
        .map_err(|_| {
            DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "bootstrap.thread-panic",
                "bootstrap",
                "bootstrap-verify worker thread panicked",
            )])
        })??;

    if let Some(rpath) = receipt_path {
        if let Some(parent) = rpath.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| DialectError::io(parent.display().to_string(), e))?;
            }
        }
        let body = serde_json::to_string_pretty(&report).map_err(|e| {
            DialectError::Schema(vec![DialectDiagnostic::unspanned(
                "bootstrap.receipt-encode",
                "bootstrap",
                format!("failed to encode bootstrap receipt JSON: {e}"),
            )])
        })? + "\n";
        fs::write(&rpath, body.as_bytes())
            .map_err(|e| DialectError::io(rpath.display().to_string(), e))?;
    }

    #[derive(Serialize)]
    struct JsonBootstrapEnvelope {
        ok: bool,
        #[serde(flatten)]
        report: auto_parser_dialect::BootstrapFixedPointReport,
    }

    if json {
        print_dialect_json(&JsonBootstrapEnvelope {
            ok: report.all_fixed_points_match,
            report,
        })?;
    } else {
        println!(
            "ok: bootstrap fixed point verified for {} dialects (all_match={}, auto_parser_auto_sha256={})",
            report.dialects.len(),
            report.all_fixed_points_match,
            report.auto_parser_auto_sha256
        );
        for d in &report.dialects {
            println!(
                "  {} [{}] {}B gen1=gen2=gen3={} av_exec={}",
                d.name,
                d.profile,
                d.bytes,
                &d.gen1_sha256[..16],
                d.gen2_av_exec_ok
            );
        }
    }
    Ok(())
}

fn print_dialect_help() {
    println!(
        "auto-parser dialect - Layer B CST -> ACE HIR / AV / AC Native / Rust / Python / C11 toolchain\n\n\
         SUBCOMMANDS:\n    \
             check    Validate `dialect.at` (v1/v2) against a `.at` (+ optional `--overlay`) or `.apg` grammar\n    \
             hir      Lower dialect source through verified ACE HIR (with optional `domain_rows`)\n    \
             run      Lower and execute dialect source in the AV VM\n    \
             emit     Emit verified Rust (`--target rust`), C11 (`--target c`), Python 3 (`--target python`), or `.abc` (`--target abc`)\n    \
             diff     Run 4-way differential oracle (AV VM vs AC Native vs rustc Rust vs A2PY Python, + optional C11)\n    \
             test     Execute `.dtest` dialect corpus tests\n    \
             bench    Measure Tier B DialectUnitSession cold/noop/single-body/signature incremental projection"
    );
}
