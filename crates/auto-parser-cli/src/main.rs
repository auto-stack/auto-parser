#[cfg(feature = "dialect")]
mod dialect_cmd;

use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process;

use auto_parser_core::{
    check_grammar_file_with_overlays, compile_folds, compile_grammar,
    compile_grammar_file_with_overlays, compile_grammar_with_overlays, compile_highlights,
    compile_injections, compile_outline, discover_and_run_corpus_with_queries, fold_session,
    highlight_injected_session, highlight_session, init_project, inspect_apepkg_file,
    outline_tree_session, pack_all_grammars, pack_grammar_dir_with_dialect,
    render_ansi_highlights,
    render_ansi_joint_highlights, render_injected_parse_output, render_outline_tree_text,
    render_parse_output, verify_pack_dist, ApgArtifact, CoreError, FoldRegion, GrammarProgram,
    HighlightProgram, HighlightSpan, InjectionProgram, InjectionSession, JointHighlightSpan,
    LanguageRegistry, LineRange, OutlineNode, OutlineProgram, OutputFormat, PackAllOptions,
    PackOptions, ParserSession, RenderOptions, Result, TextEditSpec,
};
use serde::Serialize;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let json_requested = args.iter().any(|a| a == "--json");

    match run(&args) {
        Ok(()) => {}
        Err(err) => {
            if json_requested {
                let payload = JsonErrorEnvelope {
                    ok: false,
                    error: err.to_string(),
                    diagnostics: err.diagnostics(),
                };
                match serde_json::to_string_pretty(&payload) {
                    Ok(s) => eprintln!("{s}"),
                    Err(_) => eprintln!("error: {err}"),
                }
            } else {
                eprintln!("error: {err}");
            }
            process::exit(1);
        }
    }
}

#[derive(Serialize)]
struct JsonErrorEnvelope {
    ok: bool,
    error: String,
    diagnostics: Vec<auto_parser_core::Diagnostic>,
}

#[derive(Serialize)]
struct JsonOutlineEnvelope {
    grammar: String,
    grammar_id: String,
    items: Vec<auto_parser_core::OutlineEntry>,
}

#[derive(Serialize)]
struct JsonOutlineTreeEnvelope {
    grammar: String,
    grammar_id: String,
    items: Vec<OutlineNode>,
}

#[derive(Serialize)]
struct JsonHighlightEnvelope {
    grammar: String,
    grammar_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    lines: Option<LineRange>,
    span_count: usize,
    spans: Vec<HighlightSpan>,
}

#[derive(Serialize)]
struct JsonJointHighlightEnvelope {
    grammar: String,
    grammar_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    lines: Option<LineRange>,
    span_count: usize,
    spans: Vec<JointHighlightSpan>,
}

#[derive(Serialize)]
struct JsonFoldEnvelope {
    grammar: String,
    grammar_id: String,
    region_count: usize,
    regions: Vec<FoldRegion>,
}

fn run(args: &[String]) -> Result<()> {
    let Some(first) = args.first() else {
        print_help();
        return Ok(());
    };

    match first.as_str() {
        "-h" | "--help" | "help" => {
            print_help();
            Ok(())
        }
        "-V" | "--version" | "version" => {
            println!("auto-parser {VERSION}");
            Ok(())
        }
        "init" => cmd_init(&args[1..]),
        "check" => cmd_check(&args[1..]),
        "compile" => cmd_compile(&args[1..]),
        "parse" => cmd_parse(&args[1..]),
        "outline" => cmd_outline(&args[1..]),
        "test" => cmd_test(&args[1..]),
        "bench" => cmd_bench(&args[1..]),
        "highlight" => cmd_highlight(&args[1..]),
        "fold" => cmd_fold(&args[1..]),
        "pack" => cmd_pack(&args[1..]),
        "pack-all" => cmd_pack_all(&args[1..]),
        "verify-dist" => cmd_verify_dist(&args[1..]),
        "inspect-pkg" => cmd_inspect_pkg(&args[1..]),
        #[cfg(feature = "dialect")]
        "dialect" => dialect_cmd::cmd_dialect(&args[1..]),
        #[cfg(feature = "dialect")]
        "codegen" => dialect_cmd::cmd_codegen(&args[1..]),
        #[cfg(feature = "dialect")]
        "codegen-bundle" => dialect_cmd::cmd_codegen_bundle(&args[1..]),
        #[cfg(feature = "dialect")]
        "bootstrap-verify" => dialect_cmd::cmd_bootstrap_verify(&args[1..]),
        other => Err(CoreError::InvalidInput(format!(
            "unknown subcommand `{other}` (run `auto-parser --help`)"
        ))),
    }
}

fn cmd_init(args: &[String]) -> Result<()> {
    let mut positional: Option<String> = None;
    let mut dir: Option<PathBuf> = None;
    let mut name: Option<String> = None;
    let mut force = false;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: auto-parser init [<name_or_dir>] [--dir <path>] [--name <grammar-name>] [--force] [--json]"
                );
                return Ok(());
            }
            "--dir" => {
                i += 1;
                dir = Some(PathBuf::from(require_value(args, i, "--dir")?));
            }
            "--name" => {
                i += 1;
                name = Some(require_value(args, i, "--name")?);
            }
            "--force" => force = true,
            "--json" => json = true,
            flag if flag.starts_with('-') => {
                return Err(CoreError::InvalidInput(format!("unknown flag `{flag}` for `init`")));
            }
            pos => {
                if positional.is_some() {
                    return Err(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `init`"
                    )));
                }
                positional = Some(pos.to_string());
            }
        }
        i += 1;
    }

    let (target_dir, resolved_name) = match (dir, positional, name) {
        (Some(d), Some(pos), None) => (d, Some(pos)),
        (Some(d), None, explicit) => (d, explicit),
        (Some(d), Some(_pos), Some(explicit)) => (d, Some(explicit)),
        (None, Some(pos), explicit) => (PathBuf::from(pos), explicit),
        (None, None, explicit) => (PathBuf::from("."), explicit),
    };
    let report = init_project(&target_dir, resolved_name.as_deref(), force)?;
    if json {
        print_json(&report)?;
    } else {
        println!(
            "Initialized grammar `{}` in `{}`:",
            report.grammar_name,
            report.directory.display()
        );
        println!("  {}", report.grammar_file.display());
        println!("  {}", report.sample_file.display());
        println!("  {}", report.corpus_file.display());
        println!("  {}", report.readme_file.display());
    }
    Ok(())
}

fn cmd_check(args: &[String]) -> Result<()> {
    let mut grammar_path: Option<PathBuf> = None;
    let mut overlay_paths: Vec<PathBuf> = Vec::new();
    let mut highlights_path: Option<PathBuf> = None;
    let mut folds_path: Option<PathBuf> = None;
    let mut injections_path: Option<PathBuf> = None;
    let mut outline_path: Option<PathBuf> = None;
    let mut profile: Option<String> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: auto-parser check <grammar.at> [--overlay <ov.at>]... [--highlights <h.at>] [--folds <f.at>] [--injections <i.at>] [--outline <o.at>] [--profile <name>] [--json]"
                );
                return Ok(());
            }
            "--overlay" => {
                i += 1;
                overlay_paths.push(PathBuf::from(require_value(args, i, "--overlay")?));
            }
            "--highlights" => {
                i += 1;
                highlights_path = Some(PathBuf::from(require_value(args, i, "--highlights")?));
            }
            "--folds" => {
                i += 1;
                folds_path = Some(PathBuf::from(require_value(args, i, "--folds")?));
            }
            "--injections" => {
                i += 1;
                injections_path = Some(PathBuf::from(require_value(args, i, "--injections")?));
            }
            "--outline" => {
                i += 1;
                outline_path = Some(PathBuf::from(require_value(args, i, "--outline")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(require_value(args, i, "--profile")?);
            }
            "--json" => json = true,
            flag if flag.starts_with('-') => {
                return Err(CoreError::InvalidInput(format!("unknown flag `{flag}` for `check`")));
            }
            pos => {
                if grammar_path.is_some() {
                    return Err(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `check`"
                    )));
                }
                grammar_path = Some(PathBuf::from(pos));
            }
        }
        i += 1;
    }

    let path = grammar_path.ok_or_else(|| {
        CoreError::InvalidInput("missing required `<grammar.at>` argument for `check`".into())
    })?;
    let summary = check_grammar_file_with_overlays(
        &path,
        profile.as_deref(),
        &overlay_paths,
        highlights_path.as_deref(),
        folds_path.as_deref(),
        injections_path.as_deref(),
        outline_path.as_deref(),
    )?;
    if json {
        print_json(&summary)?;
    } else if let Some(ref ov) = summary.overlay_manifest {
        let names: Vec<&str> = ov.overlays.iter().map(|e| e.name.as_str()).collect();
        println!(
            "ok: grammar `{}` (id: {}, tokens: {}, rules: {}, pratt: {}, overlays: [{}], highlights: {}, folds: {}, injections: {}, outline: {})",
            summary.grammar_name,
            summary.grammar_id,
            summary.token_count,
            summary.rule_count,
            summary.pratt_count,
            names.join(","),
            summary.has_highlights,
            summary.has_folds,
            summary.has_injections,
            summary.has_outline
        );
    } else {
        println!(
            "ok: grammar `{}` (id: {}, tokens: {}, rules: {}, pratt: {}, highlights: {}, folds: {}, injections: {}, outline: {})",
            summary.grammar_name,
            summary.grammar_id,
            summary.token_count,
            summary.rule_count,
            summary.pratt_count,
            summary.has_highlights,
            summary.has_folds,
            summary.has_injections,
            summary.has_outline
        );
    }
    Ok(())
}

fn cmd_compile(args: &[String]) -> Result<()> {
    let mut grammar_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut overlay_paths: Vec<PathBuf> = Vec::new();
    let mut highlights_path: Option<PathBuf> = None;
    let mut folds_path: Option<PathBuf> = None;
    let mut injections_path: Option<PathBuf> = None;
    let mut outline_path: Option<PathBuf> = None;
    let mut profile: Option<String> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: auto-parser compile <grammar.at> [-o <out.apg>] [--overlay <ov.at>]... [--highlights <h.at>] [--folds <f.at>] [--injections <i.at>] [--outline <o.at>] [--profile <name>] [--json]"
                );
                return Ok(());
            }
            "-o" | "--out" => {
                i += 1;
                out_path = Some(PathBuf::from(require_value(args, i, "-o/--out")?));
            }
            "--overlay" => {
                i += 1;
                overlay_paths.push(PathBuf::from(require_value(args, i, "--overlay")?));
            }
            "--highlights" => {
                i += 1;
                highlights_path = Some(PathBuf::from(require_value(args, i, "--highlights")?));
            }
            "--folds" => {
                i += 1;
                folds_path = Some(PathBuf::from(require_value(args, i, "--folds")?));
            }
            "--injections" => {
                i += 1;
                injections_path = Some(PathBuf::from(require_value(args, i, "--injections")?));
            }
            "--outline" => {
                i += 1;
                outline_path = Some(PathBuf::from(require_value(args, i, "--outline")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(require_value(args, i, "--profile")?);
            }
            "--json" => json = true,
            flag if flag.starts_with('-') => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown flag `{flag}` for `compile`"
                )));
            }
            pos => {
                if grammar_path.is_some() {
                    return Err(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `compile`"
                    )));
                }
                grammar_path = Some(PathBuf::from(pos));
            }
        }
        i += 1;
    }

    let gpath = grammar_path.ok_or_else(|| {
        CoreError::InvalidInput("missing required `<grammar.at>` argument for `compile`".into())
    })?;
    let resolved_out = out_path.unwrap_or_else(|| default_apg_output(&gpath, profile.as_deref()));
    let summary = compile_grammar_file_with_overlays(
        &gpath,
        &resolved_out,
        profile.as_deref(),
        &overlay_paths,
        highlights_path.as_deref(),
        folds_path.as_deref(),
        injections_path.as_deref(),
        outline_path.as_deref(),
    )?;
    if json {
        print_json(&summary)?;
    } else if let Some(ref ov) = summary.overlay_manifest {
        let names: Vec<&str> = ov.overlays.iter().map(|e| e.name.as_str()).collect();
        println!(
            "compiled `{}` -> `{}` ({} bytes, grammar_id={}, blake3={}, overlays=[{}], highlights={}, folds={}, injections={}, outline={})",
            summary.grammar_name,
            summary.output_path,
            summary.output_bytes,
            summary.grammar_id,
            &summary.blake3[..16],
            names.join(","),
            summary.has_highlights,
            summary.has_folds,
            summary.has_injections,
            summary.has_outline
        );
    } else {
        println!(
            "compiled `{}` -> `{}` ({} bytes, grammar_id={}, blake3={}, highlights={}, folds={}, injections={}, outline={})",
            summary.grammar_name,
            summary.output_path,
            summary.output_bytes,
            summary.grammar_id,
            &summary.blake3[..16],
            summary.has_highlights,
            summary.has_folds,
            summary.has_injections,
            summary.has_outline
        );
    }
    Ok(())
}

fn cmd_parse(args: &[String]) -> Result<()> {
    let mut apg_path: Option<PathBuf> = None;
    let mut grammar_path: Option<PathBuf> = None;
    let mut overlay_paths: Vec<PathBuf> = Vec::new();
    let mut injections_path: Option<PathBuf> = None;
    let mut inject_specs: Vec<String> = Vec::new();
    let mut inject_dirs: Vec<PathBuf> = Vec::new();
    let mut profile: Option<String> = None;
    let mut source_path: Option<String> = None;
    let mut format_explicit: Option<OutputFormat> = None;
    let mut json = false;
    let mut include_trivia = false;
    let mut verify_lossless = false;
    let mut edits = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: auto-parser parse (--apg <file.apg> | --grammar <grammar.at> [--overlay <ov.at>]...) [<source>|-] [--injections <i.at>] [--inject <lang=path>]... [--inject-dir <dir>]... [--profile <name>] [--format sexpr|json|tree] [--trivia] [--verify-lossless] [--edit <start:end=text>]... [--json]"
                );
                return Ok(());
            }
            "--apg" => {
                i += 1;
                apg_path = Some(PathBuf::from(require_value(args, i, "--apg")?));
            }
            "--grammar" => {
                i += 1;
                grammar_path = Some(PathBuf::from(require_value(args, i, "--grammar")?));
            }
            "--overlay" => {
                i += 1;
                overlay_paths.push(PathBuf::from(require_value(args, i, "--overlay")?));
            }
            "--injections" => {
                i += 1;
                injections_path = Some(PathBuf::from(require_value(args, i, "--injections")?));
            }
            "--inject" => {
                i += 1;
                inject_specs.push(require_value(args, i, "--inject")?);
            }
            "--inject-dir" => {
                i += 1;
                inject_dirs.push(PathBuf::from(require_value(args, i, "--inject-dir")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(require_value(args, i, "--profile")?);
            }
            "--format" => {
                i += 1;
                format_explicit = Some(OutputFormat::parse(&require_value(args, i, "--format")?)?);
            }
            "--json" => json = true,
            "--trivia" => include_trivia = true,
            "--verify-lossless" => verify_lossless = true,
            "--edit" => {
                i += 1;
                let spec = TextEditSpec::parse(&require_value(args, i, "--edit")?)?;
                edits.push(spec);
            }
            flag if flag.starts_with('-') && flag != "-" => {
                return Err(CoreError::InvalidInput(format!("unknown flag `{flag}` for `parse`")));
            }
            pos => {
                if source_path.is_some() {
                    return Err(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `parse`"
                    )));
                }
                source_path = Some(pos.to_string());
            }
        }
        i += 1;
    }

    let source = read_source_input(source_path.as_deref())?;
    let format = format_explicit.unwrap_or(if json {
        OutputFormat::Json
    } else {
        OutputFormat::Sexpr
    });

    let use_injections =
        injections_path.is_some() || !inject_specs.is_empty() || !inject_dirs.is_empty();
    if use_injections {
        let (program, artifact_opt) = load_program_with_artifact_and_overlays(
            apg_path.as_deref(),
            grammar_path.as_deref(),
            profile.as_deref(),
            &overlay_paths,
        )?;
        let inj_prog = resolve_injection_program(
            injections_path.as_deref(),
            &program,
            artifact_opt.as_ref(),
            grammar_path.as_deref(),
        )?;
        let registry = build_language_registry(&inject_specs, &inject_dirs)?;
        let mut session = InjectionSession::new(program, None, inj_prog, registry, &source)?;
        let mut last_stats = None;
        for edit in edits {
            last_stats = Some(session.apply_edits(&[edit])?);
        }
        if verify_lossless {
            session.verify_lossless()?;
        }
        let rendered = render_injected_parse_output(
            &session,
            RenderOptions {
                format,
                include_trivia,
                lossless_verified: verify_lossless,
            },
            last_stats,
        )?;
        println!("{rendered}");
        return Ok(());
    }

    let program = load_program_with_overlays(
        apg_path.as_deref(),
        grammar_path.as_deref(),
        profile.as_deref(),
        &overlay_paths,
    )?;
    let mut session = ParserSession::new(program, &source)?;
    let inc_stats = if edits.is_empty() {
        None
    } else {
        let mut applied_all = Vec::with_capacity(edits.len());
        let mut last = None;
        for edit in edits {
            let stats = session.apply_edits_verified(&[edit])?;
            applied_all.extend(stats.applied_edits.clone());
            last = Some(stats);
        }
        last.map(|mut s| {
            s.applied_edits = applied_all;
            s
        })
    };

    if verify_lossless {
        session.verify_lossless()?;
    }

    let rendered = render_parse_output(
        &session,
        RenderOptions {
            format,
            include_trivia,
            lossless_verified: verify_lossless,
        },
        inc_stats.clone(),
    )?;
    println!("{rendered}");

    if format != OutputFormat::Json {
        if let Some(stats) = inc_stats {
            let offsets: Vec<String> = stats
                .applied_edits
                .iter()
                .map(|e| format!("{}..{}(+{}B)", e.start, e.end, e.inserted_bytes))
                .collect();
            eprintln!(
                "incremental: edits=[{}], reused_decls={}, reparsed_decls={}, rescan_bytes={}, eq_fresh={}",
                offsets.join(","),
                stats.reused_decls,
                stats.reparsed_decls,
                stats.rescan_bytes,
                stats.verified_eq_fresh
            );
        }
        for d in session.diagnostics() {
            let loc = match (d.line, d.col) {
                (Some(l), Some(c)) => format!("{l}:{c}"),
                _ => "?:?".to_string(),
            };
            eprintln!("{} [{loc}]: {}", d.severity, d.message);
        }
    }
    Ok(())
}

fn cmd_outline(args: &[String]) -> Result<()> {
    let mut apg_path: Option<PathBuf> = None;
    let mut grammar_path: Option<PathBuf> = None;
    let mut outline_path: Option<PathBuf> = None;
    let mut profile: Option<String> = None;
    let mut source_path: Option<String> = None;
    let mut tree_mode = false;
    let mut flat_mode = false;
    let mut json = false;
    let mut edits = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: auto-parser outline (--apg <file.apg> | --grammar <grammar.at>) [<source>|-] [--outline <o.at>] [--tree | --flat] [--profile <name>] [--edit <start:end=text>]... [--json]"
                );
                return Ok(());
            }
            "--apg" => {
                i += 1;
                apg_path = Some(PathBuf::from(require_value(args, i, "--apg")?));
            }
            "--grammar" => {
                i += 1;
                grammar_path = Some(PathBuf::from(require_value(args, i, "--grammar")?));
            }
            "--outline" => {
                i += 1;
                outline_path = Some(PathBuf::from(require_value(args, i, "--outline")?));
            }
            "--tree" => tree_mode = true,
            "--flat" => flat_mode = true,
            "--profile" => {
                i += 1;
                profile = Some(require_value(args, i, "--profile")?);
            }
            "--json" => json = true,
            "--edit" => {
                i += 1;
                edits.push(TextEditSpec::parse(&require_value(args, i, "--edit")?)?);
            }
            flag if flag.starts_with('-') && flag != "-" => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown flag `{flag}` for `outline`"
                )));
            }
            pos => {
                if source_path.is_some() {
                    return Err(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `outline`"
                    )));
                }
                source_path = Some(pos.to_string());
            }
        }
        i += 1;
    }

    if tree_mode && flat_mode {
        return Err(CoreError::InvalidInput(
            "pass either `--tree` or `--flat`, not both".into(),
        ));
    }

    let (program, artifact_opt) = load_program_with_artifact(
        apg_path.as_deref(),
        grammar_path.as_deref(),
        profile.as_deref(),
    )?;
    let outline_prog = load_optional_outline(
        outline_path.as_deref(),
        &program,
        artifact_opt.as_ref(),
        grammar_path.as_deref(),
    )?;
    let source = read_source_input(source_path.as_deref())?;
    let mut session = ParserSession::new(program, &source)?;
    for edit in edits {
        session.apply_edits(&[edit])?;
    }

    if (tree_mode || outline_path.is_some()) && !flat_mode {
        let items = outline_tree_session(&session, outline_prog.as_ref())?;
        if json {
            let envelope = JsonOutlineTreeEnvelope {
                grammar: session.program().name.clone(),
                grammar_id: session.program().grammar_id().as_str().to_string(),
                items,
            };
            print_json(&envelope)?;
        } else {
            let rendered = render_outline_tree_text(&items);
            if !rendered.is_empty() {
                print!("{rendered}");
            }
        }
        return Ok(());
    }

    let items = session.outline()?;
    if json {
        let envelope = JsonOutlineEnvelope {
            grammar: session.program().name.clone(),
            grammar_id: session.program().grammar_id().as_str().to_string(),
            items,
        };
        print_json(&envelope)?;
    } else {
        for item in items {
            let params = item.params_text.unwrap_or_default();
            let status = if item.syntax_ok { "ok" } else { "err" };
            println!(
                "{}:{} {}({}) [{}..{}] [{}]",
                item.line, item.col, item.name, params, item.start, item.end, status
            );
        }
    }
    Ok(())
}

fn cmd_test(args: &[String]) -> Result<()> {
    let mut target: Option<PathBuf> = None;
    let mut grammar_path: Option<PathBuf> = None;
    let mut apg_path: Option<PathBuf> = None;
    let mut highlights_path: Option<PathBuf> = None;
    let mut folds_path: Option<PathBuf> = None;
    let mut profile: Option<String> = None;
    let mut filter: Option<String> = None;
    let mut update = false;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: auto-parser test [<path>] [--grammar <g.at> | --apg <p.apg>] [--highlights <h.at>] [--folds <f.at>] [--profile <name>] [--filter <substr>] [--update] [--json]"
                );
                return Ok(());
            }
            "--grammar" => {
                i += 1;
                grammar_path = Some(PathBuf::from(require_value(args, i, "--grammar")?));
            }
            "--apg" => {
                i += 1;
                apg_path = Some(PathBuf::from(require_value(args, i, "--apg")?));
            }
            "--highlights" => {
                i += 1;
                highlights_path = Some(PathBuf::from(require_value(args, i, "--highlights")?));
            }
            "--folds" => {
                i += 1;
                folds_path = Some(PathBuf::from(require_value(args, i, "--folds")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(require_value(args, i, "--profile")?);
            }
            "--filter" => {
                i += 1;
                filter = Some(require_value(args, i, "--filter")?);
            }
            "--update" => update = true,
            "--json" => json = true,
            flag if flag.starts_with('-') => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown flag `{flag}` for `test`"
                )));
            }
            pos => {
                if target.is_some() {
                    return Err(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `test`"
                    )));
                }
                target = Some(PathBuf::from(pos));
            }
        }
        i += 1;
    }

    let resolved_target = target.unwrap_or_else(|| PathBuf::from("."));
    let summary = discover_and_run_corpus_with_queries(
        &resolved_target,
        grammar_path.as_deref(),
        apg_path.as_deref(),
        highlights_path.as_deref(),
        folds_path.as_deref(),
        profile.as_deref(),
        filter.as_deref(),
        update,
    )?;

    if json {
        print_json(&summary)?;
    } else {
        for pack in &summary.packs {
            println!(
                "pack `{}` ({}): {} passed, {} failed{}",
                pack.grammar_name,
                pack.root_path,
                pack.passed,
                pack.failed,
                if pack.updated > 0 {
                    format!(", {} updated", pack.updated)
                } else {
                    String::new()
                }
            );
            for file in &pack.files {
                for case in &file.cases {
                    let status = if case.passed {
                        if case.updated {
                            "UPDATE"
                        } else {
                            "PASS"
                        }
                    } else {
                        "FAIL"
                    };
                    println!("  [{status}] {}", case.title);
                    if !case.passed {
                        if let Some(msg) = &case.message {
                            println!("         {msg}");
                        }
                        if let Some(diff) = &case.diff {
                            for line in diff.lines() {
                                println!("         {line}");
                            }
                        }
                    }
                }
            }
        }
        println!(
            "summary: {} pack(s), {} total, {} passed, {} failed{}",
            summary.total_packs,
            summary.total_cases,
            summary.passed,
            summary.failed,
            if summary.updated > 0 {
                format!(", {} updated", summary.updated)
            } else {
                String::new()
            }
        );
    }

    if summary.total_cases == 0 {
        return Err(CoreError::InvalidInput(
            "no corpus test cases matched".into(),
        ));
    }
    if summary.failed > 0 {
        process::exit(1);
    }
    Ok(())
}

fn cmd_bench(args: &[String]) -> Result<()> {
    let mut grammar_path: Option<PathBuf> = None;
    let mut apg_path: Option<PathBuf> = None;
    let mut profile: Option<String> = None;
    let mut source_path: Option<String> = None;
    let mut edits: usize = 20;
    let mut warmup: usize = 1;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: auto-parser bench (--grammar <g.at> | --apg <p.apg>) <source-file> [--profile <name>] [--edits <N>] [--warmup <W>] [--json]"
                );
                return Ok(());
            }
            "--grammar" => {
                i += 1;
                grammar_path = Some(PathBuf::from(require_value(args, i, "--grammar")?));
            }
            "--apg" => {
                i += 1;
                apg_path = Some(PathBuf::from(require_value(args, i, "--apg")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(require_value(args, i, "--profile")?);
            }
            "--edits" => {
                i += 1;
                let raw = require_value(args, i, "--edits")?;
                edits = raw.parse::<usize>().map_err(|e| {
                    CoreError::InvalidInput(format!("invalid `--edits` value `{raw}`: {e}"))
                })?;
            }
            "--warmup" => {
                i += 1;
                let raw = require_value(args, i, "--warmup")?;
                warmup = raw.parse::<usize>().map_err(|e| {
                    CoreError::InvalidInput(format!("invalid `--warmup` value `{raw}`: {e}"))
                })?;
            }
            "--json" => json = true,
            flag if flag.starts_with('-') && flag != "-" => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown flag `{flag}` for `bench`"
                )));
            }
            pos => {
                if source_path.is_some() {
                    return Err(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `bench`"
                    )));
                }
                source_path = Some(pos.to_string());
            }
        }
        i += 1;
    }

    let grammar_source = match &grammar_path {
        Some(p) => Some(
            fs::read_to_string(p).map_err(|e| CoreError::io(p.display().to_string(), e))?,
        ),
        None => None,
    };
    let apg_bytes = match &apg_path {
        Some(p) => Some(fs::read(p).map_err(|e| CoreError::io(p.display().to_string(), e))?),
        None => None,
    };
    let src_path = source_path.ok_or_else(|| {
        CoreError::InvalidInput("missing required `<source-file>` argument for `bench`".into())
    })?;
    let source_text = read_source_input(Some(&src_path))?;

    let report = auto_parser_core::run_benchmark(
        grammar_source.as_deref(),
        apg_bytes.as_deref(),
        profile.as_deref(),
        &source_text,
        edits,
        warmup,
    )?;

    if json {
        print_json(&report)?;
    } else {
        println!(
            "bench `{}` ({} bytes):",
            report.grammar_name, report.input_bytes
        );
        if let Some(c_us) = report.compile_us {
            println!("  compile:       {} us", c_us);
        }
        println!("  load:          {} us", report.load_us);
        println!(
            "  full parse:    mean {} us, min {} us ({:.2} MB/s across {} runs)",
            report.full_parse_mean_us,
            report.full_parse_min_us,
            report.throughput_mb_per_sec,
            report.full_parse_runs
        );
        println!(
            "  edits ({}):    mean {} us, p50 {} us, p95 {} us, max {} us",
            report.edit_count,
            report.edit_mean_us,
            report.edit_p50_us,
            report.edit_p95_us,
            report.edit_max_us
        );
        println!(
            "  reuse:         {:.1}% decls ({:.1} reused / {:.1} reparsed), avg_rescan {:.1} B, fallbacks={}, lossless={}, eq_fresh={}",
            report.decl_reuse_ratio * 100.0,
            report.avg_reused_decls,
            report.avg_reparsed_decls,
            report.avg_rescan_bytes,
            report.fallback_count,
            report.final_lossless_verified,
            report.final_eq_fresh_verified
        );
    }
    Ok(())
}

fn cmd_highlight(args: &[String]) -> Result<()> {
    let mut apg_path: Option<PathBuf> = None;
    let mut grammar_path: Option<PathBuf> = None;
    let mut highlights_path: Option<PathBuf> = None;
    let mut injections_path: Option<PathBuf> = None;
    let mut inject_specs: Vec<String> = Vec::new();
    let mut inject_dirs: Vec<PathBuf> = Vec::new();
    let mut profile: Option<String> = None;
    let mut source_path: Option<String> = None;
    let mut lines: Option<LineRange> = None;
    let mut format: Option<String> = None;
    let mut json = false;
    let mut edits = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: auto-parser highlight (--apg <file.apg> | --grammar <grammar.at>) [<source>|-] [--highlights <h.at>] [--injections <i.at>] [--inject <lang=path>]... [--inject-dir <dir>]... [--profile <name>] [--lines <start..end>] [--edit <start:end=text>]... [--format ansi|json] [--json]"
                );
                return Ok(());
            }
            "--apg" => {
                i += 1;
                apg_path = Some(PathBuf::from(require_value(args, i, "--apg")?));
            }
            "--grammar" => {
                i += 1;
                grammar_path = Some(PathBuf::from(require_value(args, i, "--grammar")?));
            }
            "--highlights" => {
                i += 1;
                highlights_path = Some(PathBuf::from(require_value(args, i, "--highlights")?));
            }
            "--injections" => {
                i += 1;
                injections_path = Some(PathBuf::from(require_value(args, i, "--injections")?));
            }
            "--inject" => {
                i += 1;
                inject_specs.push(require_value(args, i, "--inject")?);
            }
            "--inject-dir" => {
                i += 1;
                inject_dirs.push(PathBuf::from(require_value(args, i, "--inject-dir")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(require_value(args, i, "--profile")?);
            }
            "--lines" => {
                i += 1;
                lines = Some(LineRange::parse(&require_value(args, i, "--lines")?)?);
            }
            "--format" => {
                i += 1;
                let fmt = require_value(args, i, "--format")?;
                if fmt != "ansi" && fmt != "json" {
                    return Err(CoreError::InvalidInput(format!(
                        "unsupported highlight `--format` `{fmt}` (expected `ansi` or `json`)"
                    )));
                }
                format = Some(fmt);
            }
            "--json" => json = true,
            "--edit" => {
                i += 1;
                edits.push(TextEditSpec::parse(&require_value(args, i, "--edit")?)?);
            }
            flag if flag.starts_with('-') && flag != "-" => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown flag `{flag}` for `highlight`"
                )));
            }
            pos => {
                if source_path.is_some() {
                    return Err(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `highlight`"
                    )));
                }
                source_path = Some(pos.to_string());
            }
        }
        i += 1;
    }

    let (program, artifact_opt) = load_program_with_artifact(
        apg_path.as_deref(),
        grammar_path.as_deref(),
        profile.as_deref(),
    )?;
    let use_injections =
        injections_path.is_some() || !inject_specs.is_empty() || !inject_dirs.is_empty();
    let emit_json = format.as_deref() == Some("json") || (format.is_none() && json);
    let source = read_source_input(source_path.as_deref())?;

    if use_injections {
        let parent_hl = load_optional_parent_highlights(
            highlights_path.as_deref(),
            &program,
            artifact_opt.as_ref(),
            grammar_path.as_deref(),
        )?;
        let inj_prog = resolve_injection_program(
            injections_path.as_deref(),
            &program,
            artifact_opt.as_ref(),
            grammar_path.as_deref(),
        )?;
        let registry = build_language_registry(&inject_specs, &inject_dirs)?;
        let mut session =
            InjectionSession::new(program, parent_hl, inj_prog, registry, &source)?;
        for edit in edits {
            session.apply_edits(&[edit])?;
        }
        let final_source = session.source_text()?;
        let spans = highlight_injected_session(&session, lines)?;
        if emit_json {
            let envelope = JsonJointHighlightEnvelope {
                grammar: session.parent().program().name.clone(),
                grammar_id: session.parent().program().grammar_id().as_str().to_string(),
                lines,
                span_count: spans.len(),
                spans,
            };
            print_json(&envelope)?;
        } else {
            print!("{}", render_ansi_joint_highlights(&final_source, &spans, lines));
        }
        return Ok(());
    }

    let hl_prog = load_optional_parent_highlights(
        highlights_path.as_deref(),
        &program,
        artifact_opt.as_ref(),
        grammar_path.as_deref(),
    )?
    .ok_or_else(|| {
        CoreError::InvalidInput(
            "no highlight rules found (pass `--highlights <h.at>` or embed highlights into `.apg`)"
                .into(),
        )
    })?;

    let mut session = ParserSession::new(program, &source)?;
    for edit in edits {
        session.apply_edits_verified(&[edit])?;
    }
    let final_source = session.source_text()?;
    let spans = highlight_session(&session, &hl_prog, lines)?;

    if emit_json {
        let envelope = JsonHighlightEnvelope {
            grammar: session.program().name.clone(),
            grammar_id: session.program().grammar_id().as_str().to_string(),
            lines,
            span_count: spans.len(),
            spans,
        };
        print_json(&envelope)?;
    } else {
        print!("{}", render_ansi_highlights(&final_source, &spans, lines));
    }
    Ok(())
}

fn cmd_fold(args: &[String]) -> Result<()> {
    let mut apg_path: Option<PathBuf> = None;
    let mut grammar_path: Option<PathBuf> = None;
    let mut folds_path: Option<PathBuf> = None;
    let mut profile: Option<String> = None;
    let mut source_path: Option<String> = None;
    let mut json = false;
    let mut edits = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: auto-parser fold (--apg <file.apg> | --grammar <grammar.at>) [<source>|-] [--folds <f.at>] [--profile <name>] [--edit <start:end=text>]... [--json]"
                );
                return Ok(());
            }
            "--apg" => {
                i += 1;
                apg_path = Some(PathBuf::from(require_value(args, i, "--apg")?));
            }
            "--grammar" => {
                i += 1;
                grammar_path = Some(PathBuf::from(require_value(args, i, "--grammar")?));
            }
            "--folds" => {
                i += 1;
                folds_path = Some(PathBuf::from(require_value(args, i, "--folds")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(require_value(args, i, "--profile")?);
            }
            "--json" => json = true,
            "--edit" => {
                i += 1;
                edits.push(TextEditSpec::parse(&require_value(args, i, "--edit")?)?);
            }
            flag if flag.starts_with('-') && flag != "-" => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown flag `{flag}` for `fold`"
                )));
            }
            pos => {
                if source_path.is_some() {
                    return Err(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `fold`"
                    )));
                }
                source_path = Some(pos.to_string());
            }
        }
        i += 1;
    }

    let (program, artifact_opt) = load_program_with_artifact(
        apg_path.as_deref(),
        grammar_path.as_deref(),
        profile.as_deref(),
    )?;

    let fld_prog = if let Some(fp) = &folds_path {
        let fsrc =
            fs::read_to_string(fp).map_err(|e| CoreError::io(fp.display().to_string(), e))?;
        compile_folds(&fsrc, &program)?
    } else if let Some(art) = &artifact_opt {
        art.decode_folds()?.ok_or_else(|| {
            CoreError::InvalidInput(
                "`.apg` bundle has no embedded fold query (pass `--folds <f.at>`)"
                    .into(),
            )
        })?
    } else if let Some(sibling) = grammar_path
        .as_deref()
        .and_then(|g| g.parent())
        .map(|d| d.join("folds.at"))
        .filter(|p| p.is_file())
    {
        let fsrc = fs::read_to_string(&sibling)
            .map_err(|e| CoreError::io(sibling.display().to_string(), e))?;
        compile_folds(&fsrc, &program)?
    } else {
        return Err(CoreError::InvalidInput(
            "no fold rules found (pass `--folds <f.at>` or embed folds into `.apg`)".into(),
        ));
    };

    let source = read_source_input(source_path.as_deref())?;
    let mut session = ParserSession::new(program, &source)?;
    for edit in edits {
        session.apply_edits_verified(&[edit])?;
    }
    let regions = fold_session(&session, &fld_prog)?;

    if json {
        let envelope = JsonFoldEnvelope {
            grammar: session.program().name.clone(),
            grammar_id: session.program().grammar_id().as_str().to_string(),
            region_count: regions.len(),
            regions,
        };
        print_json(&envelope)?;
    } else {
        for r in regions {
            println!(
                "{}..{} [{}] ({})",
                r.start_line,
                r.end_line,
                r.kind.as_str(),
                r.rule
            );
        }
    }
    Ok(())
}

fn cmd_pack(args: &[String]) -> Result<()> {
    let mut grammar_dir: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut id: Option<String> = None;
    let mut version: Option<String> = None;
    let mut language: Option<String> = None;
    let mut suffixes: Vec<String> = Vec::new();
    let mut has_suffix_flag = false;
    let mut host: Option<String> = None;
    let mut host_api: Option<String> = None;
    let mut publisher: Option<String> = None;
    let mut sign_key: Option<PathBuf> = None;
    let mut profile: Option<String> = None;
    let mut overlay_paths: Vec<PathBuf> = Vec::new();
    let mut embed_apg = true;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: auto-parser pack <pack-dir> [-o <out.apepkg>] [--id <id>] [--version <ver>] [--language <lang>] [--suffix <ext>[,<ext>...]] [--host <host>] [--host-api <ver>] [--publisher <id>] [--sign-key <key.json>] [--profile <name>] [--no-apg] [--json]"
                );
                return Ok(());
            }
            "-o" | "--out" => {
                i += 1;
                out_path = Some(PathBuf::from(require_value(args, i, "--out")?));
            }
            "--id" => {
                i += 1;
                id = Some(require_value(args, i, "--id")?);
            }
            "--version" => {
                i += 1;
                version = Some(require_value(args, i, "--version")?);
            }
            "--language" => {
                i += 1;
                language = Some(require_value(args, i, "--language")?);
            }
            "--suffix" | "--suffixes" => {
                i += 1;
                has_suffix_flag = true;
                let raw = require_value(args, i, "--suffix")?;
                for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    suffixes.push(part.to_string());
                }
            }
            "--host" => {
                i += 1;
                host = Some(require_value(args, i, "--host")?);
            }
            "--host-api" => {
                i += 1;
                host_api = Some(require_value(args, i, "--host-api")?);
            }
            "--publisher" => {
                i += 1;
                publisher = Some(require_value(args, i, "--publisher")?);
            }
            "--sign-key" => {
                i += 1;
                sign_key = Some(PathBuf::from(require_value(args, i, "--sign-key")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(require_value(args, i, "--profile")?);
            }
            "--overlay" => {
                i += 1;
                overlay_paths.push(PathBuf::from(require_value(args, i, "--overlay")?));
            }
            "--no-apg" => embed_apg = false,
            "--json" => json = true,
            flag if flag.starts_with('-') => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown flag `{flag}` for `pack`"
                )));
            }
            pos => {
                if grammar_dir.is_some() {
                    return Err(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `pack`"
                    )));
                }
                grammar_dir = Some(PathBuf::from(pos));
            }
        }
        i += 1;
    }

    let gdir = grammar_dir.ok_or_else(|| {
        CoreError::InvalidInput("missing required `<pack-dir>` argument for `pack`".into())
    })?;
    let pack_opts = PackOptions {
        grammar_dir: &gdir,
        out_path: out_path.as_deref(),
        id: id.as_deref(),
        version: version.as_deref(),
        language: language.as_deref(),
        suffixes: has_suffix_flag.then_some(suffixes.as_slice()),
        host: host.as_deref(),
        host_api: host_api.as_deref(),
        publisher: publisher.as_deref(),
        sign_key: sign_key.as_deref(),
        embed_apg,
        profile: profile.as_deref(),
    };
    #[cfg(feature = "dialect")]
    let summary = {
        let dialect_input = auto_parser_dialect::prepare_dialect_pack_input(
            &gdir,
            profile.as_deref(),
            &overlay_paths,
            language.as_deref(),
        )
        .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
        pack_grammar_dir_with_dialect(&pack_opts, &overlay_paths, dialect_input.as_ref())?
    };
    #[cfg(not(feature = "dialect"))]
    let summary = {
        if !overlay_paths.is_empty() {
            pack_grammar_dir_with_dialect(&pack_opts, &overlay_paths, None)?
        } else {
            auto_parser_core::pack_grammar_dir(&pack_opts)?
        }
    };

    if json {
        print_json(&summary)?;
    } else {
        println!(
            "packed {} {} ({}) -> {} ({} bytes, digest={}{}{})",
            summary.id,
            summary.version,
            summary.language,
            summary.output_path,
            summary.output_bytes,
            summary.digest,
            if summary.embedded_apg { ", apg=yes" } else { ", apg=no" },
            if summary.signed { ", signed=yes" } else { "" },
        );
        for c in &summary.contributions {
            println!("  + {} [{}] -> {} ({} bytes)", c.id, c.point, c.file, c.bytes);
        }
    }
    Ok(())
}

fn cmd_inspect_pkg(args: &[String]) -> Result<()> {
    let mut pkg_path: Option<PathBuf> = None;
    let mut json = false;

    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("Usage: auto-parser inspect-pkg <file.apepkg> [--json]");
                return Ok(());
            }
            "--json" => json = true,
            flag if flag.starts_with('-') => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown flag `{flag}` for `inspect-pkg`"
                )));
            }
            pos => {
                if pkg_path.is_some() {
                    return Err(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `inspect-pkg`"
                    )));
                }
                pkg_path = Some(PathBuf::from(pos));
            }
        }
    }

    let path = pkg_path.ok_or_else(|| {
        CoreError::InvalidInput(
            "missing required `<file.apepkg>` argument for `inspect-pkg`".into(),
        )
    })?;
    let report = inspect_apepkg_file(&path)?;
    if json {
        print_json(&report)?;
    } else {
        println!(
            "package {} {} [schema={}] language={} suffixes={:?} host={:?} signed={} digest={}",
            report.id,
            report.version,
            report.schema,
            report.language,
            report.suffixes,
            report.host,
            report.signed,
            report.digest
        );
        if let Some(ref apg) = report.apg_info {
            println!(
                "  embedded grammar.apg: {} id={} rev={} highlights={} folds={} outline={} blake3={}",
                apg.grammar_name,
                apg.grammar_id,
                apg.revision,
                apg.has_highlights,
                apg.has_folds,
                apg.has_outline,
                apg.blake3
            );
        }
        if let Some(ref d) = report.dialect_info {
            println!(
                "  embedded compiler.dialect/v1: {} (grammar_id={}, schema=v{}, profile={}, binding={}, apd_blake3={}, lower_abc={})",
                d.dialect_id,
                d.grammar_id,
                d.schema_version,
                d.profile,
                if d.grammar_binding_ok { "ok" } else { "mismatch" },
                d.apd_blake3,
                d.has_lower_abc
            );
        }
        for c in &report.contributions {
            println!("  contrib {} [{}] {} ({} bytes)", c.id, c.point, c.file, c.bytes);
        }
    }
    Ok(())
}

fn cmd_pack_all(args: &[String]) -> Result<()> {
    let mut grammars_dir: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut host: Option<String> = None;
    let mut host_api: Option<String> = None;
    let mut publisher: Option<String> = None;
    let mut sign_key: Option<PathBuf> = None;
    let mut profile: Option<String> = None;
    let mut embed_apg = true;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: auto-parser pack-all <grammars-dir> [-o <dist-dir>] [--host <host>] [--host-api <range>] [--publisher <pub>] [--sign-key <key>] [--profile <name>] [--no-apg] [--json]"
                );
                return Ok(());
            }
            "-o" | "--out" => {
                i += 1;
                out_dir = Some(PathBuf::from(require_value(args, i, "-o/--out")?));
            }
            "--host" => {
                i += 1;
                host = Some(require_value(args, i, "--host")?);
            }
            "--host-api" => {
                i += 1;
                host_api = Some(require_value(args, i, "--host-api")?);
            }
            "--publisher" => {
                i += 1;
                publisher = Some(require_value(args, i, "--publisher")?);
            }
            "--sign-key" => {
                i += 1;
                sign_key = Some(PathBuf::from(require_value(args, i, "--sign-key")?));
            }
            "--profile" => {
                i += 1;
                profile = Some(require_value(args, i, "--profile")?);
            }
            "--no-apg" => embed_apg = false,
            "--json" => json = true,
            flag if flag.starts_with('-') => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown flag `{flag}` for `pack-all`"
                )));
            }
            pos => {
                if grammars_dir.is_some() {
                    return Err(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `pack-all`"
                    )));
                }
                grammars_dir = Some(PathBuf::from(pos));
            }
        }
        i += 1;
    }

    let gdir = grammars_dir.unwrap_or_else(|| PathBuf::from("grammars"));
    let resolved_out = out_dir.unwrap_or_else(|| PathBuf::from("dist"));
    let report = pack_all_grammars(&PackAllOptions {
        grammars_dir: &gdir,
        out_dir: &resolved_out,
        host: host.as_deref(),
        host_api: host_api.as_deref(),
        publisher: publisher.as_deref(),
        sign_key: sign_key.as_deref(),
        embed_apg,
        profile: profile.as_deref(),
    })?;

    if json {
        print_json(&report)?;
    } else {
        println!(
            "packed {} grammar(s) into `{}` (manifest: `{}`)",
            report.package_count,
            report.out_dir,
            report.manifest_path
        );
        for pkg in &report.packages {
            println!(
                "  + {} {} ({}) -> {} ({} bytes, blake3={}..{}, outline={}, injections={})",
                pkg.id,
                pkg.version,
                pkg.language,
                pkg.file,
                pkg.bytes,
                &pkg.file_blake3[..12],
                &pkg.file_blake3[pkg.file_blake3.len().saturating_sub(6)..],
                pkg.has_outline,
                pkg.has_injections
            );
        }
    }
    Ok(())
}

fn cmd_verify_dist(args: &[String]) -> Result<()> {
    let mut target: Option<PathBuf> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!("Usage: auto-parser verify-dist [<dist-dir>|<manifest.json>] [--json]");
                return Ok(());
            }
            "--json" => json = true,
            flag if flag.starts_with('-') => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown flag `{flag}` for `verify-dist`"
                )));
            }
            pos => {
                if target.is_some() {
                    return Err(CoreError::InvalidInput(format!(
                        "unexpected positional argument `{pos}` for `verify-dist`"
                    )));
                }
                target = Some(PathBuf::from(pos));
            }
        }
        i += 1;
    }

    let resolved = target.unwrap_or_else(|| PathBuf::from("dist"));
    let report = verify_pack_dist(&resolved)?;
    if json {
        print_json(&report)?;
    } else {
        println!(
            "verified dist `{}` ({} package(s), verified={})",
            report.manifest_path, report.package_count, report.verified
        );
        for entry in &report.entries {
            let status = if entry.ok { "OK" } else { "FAIL" };
            println!(
                "  [{status}] {} {} ({}) signed={} digest={}",
                entry.id, entry.version, entry.file, entry.signed, entry.digest
            );
        }
    }
    Ok(())
}

fn load_program_with_artifact(
    apg_path: Option<&Path>,
    grammar_path: Option<&Path>,
    profile: Option<&str>,
) -> Result<(GrammarProgram, Option<ApgArtifact>)> {
    match (apg_path, grammar_path) {
        (Some(_), Some(_)) => Err(CoreError::InvalidInput(
            "pass either `--apg` or `--grammar`, not both".into(),
        )),
        (None, None) => Err(CoreError::InvalidInput(
            "missing grammar input: pass `--apg <file.apg>` or `--grammar <grammar.at>`".into(),
        )),
        (Some(apg), None) => {
            if profile.is_some() {
                return Err(CoreError::InvalidInput(
                    "`--profile` cannot be combined with `--apg` (profile is already baked into the .apg artifact)".into(),
                ));
            }
            let art = ApgArtifact::read_from_file(apg)?;
            let prog = art.program.clone();
            Ok((prog, Some(art)))
        }
        (None, Some(gpath)) => {
            let src = fs::read_to_string(gpath)
                .map_err(|e| CoreError::io(gpath.display().to_string(), e))?;
            Ok((compile_grammar(&src, profile)?, None))
        }
    }
}

fn load_program_with_artifact_and_overlays(
    apg_path: Option<&Path>,
    grammar_path: Option<&Path>,
    profile: Option<&str>,
    overlay_paths: &[PathBuf],
) -> Result<(GrammarProgram, Option<ApgArtifact>)> {
    match (apg_path, grammar_path) {
        (Some(_), Some(_)) => Err(CoreError::InvalidInput(
            "pass either `--apg` or `--grammar`, not both".into(),
        )),
        (None, None) => Err(CoreError::InvalidInput(
            "missing grammar input: pass `--apg <file.apg>` or `--grammar <grammar.at>`".into(),
        )),
        (Some(apg), None) => {
            if profile.is_some() {
                return Err(CoreError::InvalidInput(
                    "`--profile` cannot be combined with `--apg` (profile is already baked into the .apg artifact)".into(),
                ));
            }
            if !overlay_paths.is_empty() {
                return Err(CoreError::InvalidInput(
                    "`--overlay` cannot be combined with `--apg` (overlays are already baked into the .apg artifact)".into(),
                ));
            }
            let art = ApgArtifact::read_from_file(apg)?;
            let prog = art.program.clone();
            Ok((prog, Some(art)))
        }
        (None, Some(gpath)) => {
            let src = fs::read_to_string(gpath)
                .map_err(|e| CoreError::io(gpath.display().to_string(), e))?;
            if overlay_paths.is_empty() {
                return Ok((compile_grammar(&src, profile)?, None));
            }
            let mut ov_sources = Vec::with_capacity(overlay_paths.len());
            for op in overlay_paths {
                ov_sources.push(
                    fs::read_to_string(op)
                        .map_err(|e| CoreError::io(op.display().to_string(), e))?,
                );
            }
            let ov_refs: Vec<&str> = ov_sources.iter().map(String::as_str).collect();
            let (prog, _) = compile_grammar_with_overlays(&src, profile, &ov_refs)?;
            Ok((prog, None))
        }
    }
}

fn load_program_with_overlays(
    apg_path: Option<&Path>,
    grammar_path: Option<&Path>,
    profile: Option<&str>,
    overlay_paths: &[PathBuf],
) -> Result<GrammarProgram> {
    Ok(load_program_with_artifact_and_overlays(
        apg_path,
        grammar_path,
        profile,
        overlay_paths,
    )?
    .0)
}

fn read_source_input(source_path: Option<&str>) -> Result<String> {
    match source_path {
        None | Some("-") => {
            let mut buf = String::new();
            io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| CoreError::io("<stdin>".to_string(), e))?;
            Ok(buf)
        }
        Some(path) => {
            fs::read_to_string(path).map_err(|e| CoreError::io(path.to_string(), e))
        }
    }
}

fn load_optional_parent_highlights(
    highlights_path: Option<&Path>,
    program: &GrammarProgram,
    artifact_opt: Option<&ApgArtifact>,
    grammar_path: Option<&Path>,
) -> Result<Option<HighlightProgram>> {
    if let Some(hp) = highlights_path {
        let hsrc =
            fs::read_to_string(hp).map_err(|e| CoreError::io(hp.display().to_string(), e))?;
        return Ok(Some(compile_highlights(&hsrc, program)?));
    }
    if let Some(art) = artifact_opt {
        if let Some(hl) = art.decode_highlights()? {
            return Ok(Some(hl));
        }
    }
    if let Some(sibling) = grammar_path
        .and_then(|g| g.parent())
        .map(|d| d.join("highlights.at"))
        .filter(|p| p.is_file())
    {
        let hsrc = fs::read_to_string(&sibling)
            .map_err(|e| CoreError::io(sibling.display().to_string(), e))?;
        return Ok(Some(compile_highlights(&hsrc, program)?));
    }
    Ok(None)
}

fn load_optional_outline(
    outline_path: Option<&Path>,
    program: &GrammarProgram,
    artifact_opt: Option<&ApgArtifact>,
    grammar_path: Option<&Path>,
) -> Result<Option<OutlineProgram>> {
    if let Some(op) = outline_path {
        let osrc =
            fs::read_to_string(op).map_err(|e| CoreError::io(op.display().to_string(), e))?;
        return Ok(Some(compile_outline(&osrc, program)?));
    }
    if let Some(art) = artifact_opt {
        if let Some(out) = art.decode_outline()? {
            return Ok(Some(out));
        }
    }
    if let Some(sibling) = grammar_path
        .and_then(|g| g.parent())
        .map(|d| d.join("outline.at"))
        .filter(|p| p.is_file())
    {
        let osrc = fs::read_to_string(&sibling)
            .map_err(|e| CoreError::io(sibling.display().to_string(), e))?;
        return Ok(Some(compile_outline(&osrc, program)?));
    }
    Ok(None)
}

fn resolve_injection_program(
    injections_path: Option<&Path>,
    program: &GrammarProgram,
    artifact_opt: Option<&ApgArtifact>,
    grammar_path: Option<&Path>,
) -> Result<InjectionProgram> {
    if let Some(ip) = injections_path {
        let isrc =
            fs::read_to_string(ip).map_err(|e| CoreError::io(ip.display().to_string(), e))?;
        return compile_injections(&isrc, program);
    }
    if let Some(art) = artifact_opt {
        if let Some(inj) = art.decode_injections()? {
            return Ok(inj);
        }
    }
    if let Some(sibling) = grammar_path
        .and_then(|g| g.parent())
        .map(|d| d.join("injections.at"))
        .filter(|p| p.is_file())
    {
        let isrc = fs::read_to_string(&sibling)
            .map_err(|e| CoreError::io(sibling.display().to_string(), e))?;
        return compile_injections(&isrc, program);
    }
    Err(CoreError::InvalidInput(
        "no injection rules found (pass `--injections <file.at>` or embed injections into `.apg`)"
            .into(),
    ))
}

fn build_language_registry(
    inject_specs: &[String],
    inject_dirs: &[PathBuf],
) -> Result<LanguageRegistry> {
    let mut registry = LanguageRegistry::new();
    for dir in inject_dirs {
        registry.load_directory(dir)?;
    }
    for spec in inject_specs {
        registry.register_cli_spec(spec)?;
    }
    Ok(registry)
}

fn default_apg_output(grammar_path: &Path, profile: Option<&str>) -> PathBuf {
    let stem = grammar_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("grammar");
    let filename = match profile {
        Some(p) => format!("{stem}.{p}.apg"),
        None => format!("{stem}.apg"),
    };
    match grammar_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(filename),
        _ => PathBuf::from(filename),
    }
}

fn require_value(args: &[String], idx: usize, flag: &str) -> Result<String> {
    args.get(idx).cloned().ok_or_else(|| {
        CoreError::InvalidInput(format!("flag `{flag}` requires a value"))
    })
}

fn print_json<T: Serialize>(value: &T) -> Result<()> {
    let serialized = serde_json::to_string_pretty(value)
        .map_err(|e| CoreError::Runtime(format!("JSON serialization failed: {e}")))?;
    println!("{serialized}");
    Ok(())
}

fn print_help() {
    println!(
        "auto-parser {VERSION} - standalone grammar toolchain and incremental lossless parser CLI\n\n\
        USAGE:\n    \
            auto-parser <SUBCOMMAND> [OPTIONS]\n\n\
        SUBCOMMANDS:\n    \
            init       Scaffold a minimal grammar project (`grammar.at` + sample)\n    \
            check      Validate an Atom grammar source without emitting `.apg`\n    \
            compile    Compile a `.at` grammar into a BLAKE3-verified `.apg` artifact\n    \
            parse      Parse a source file or stdin using a `.apg` or `.at` grammar\n    \
            outline    Extract structural outline entries defined by the grammar\n    \
            test       Run declarative corpus regression tests (`corpus/*.txt`)\n    \
            bench      Measure compile, full parse throughput, and incremental edit P95\n    \
            highlight    Apply declarative highlight queries (`--format ansi|json`, `--lines`)\n    \
            fold         Extract declarative multiline code folding regions\n    \
            pack         Compile & package a grammar directory into an APE `.apepkg`\n    \
            pack-all     Batch package all grammar packs into a dist directory + `manifest.json`\n    \
            verify-dist  Verify sizes, BLAKE3 digests, signatures, and integrity of a dist manifest\n    \
            inspect-pkg  Verify and inspect an APE `.apepkg` archive\n    \
            dialect      Project, check HIR, run on AV, and emit Rust/C/ABC from `dialect.at`\n    \
            codegen      Generate deterministic AOT Rust or Auto projector code (`--lang rust|auto`)\n    \
    codegen-bundle  Generate multiple modules deterministically from an Atom bundle manifest\n    \
    bootstrap-verify  Verify Stage B auto-parser-auto Gen1==Gen2==Gen3 0-Byte-Diff fixed point\n\n\
        OPTIONS:\n    \
            -h, --help       Print help information\n    \
            -V, --version    Print version information"
    );
}
