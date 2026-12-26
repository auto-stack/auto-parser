//! Explicit preparation tool for PLAN-022 (M7 B1):
//! Compiles the 10-module pure Auto generator under `bootstrap/auto-parser-auto/`
//! into a standalone native binary `<out-dir>/auto-parser-auto-native` + source-bound
//! `<out-dir>/manifest.json`.
//!
//! Daily tests in `plan022_pure_auto_generator.rs` never invoke `rustc` or `cargo`;
//! they validate `manifest.json` against the live `.at` sources and execute this
//! prebuilt binary directly.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

use ace_a2x_core::SemanticView;
use ace_a2x_rust::{
    assemble_language_file_set, canonical_execution_config, lower_language_program,
};
use ace_core::source::adapter::{emit_resolved_packages_parts_profile, RUNTIME_TEXT_CAPABILITY};
use ace_core::source::cst::FrontBudget;
use ace_core::source::packages::{bind_packages_auto, PackageModuleInput, PACKAGES_CAPABILITY};
use ace_core::source::resolve::resolve_with;
use ace_core::source::typecheck::typecheck_with;
use ace_core::source::SourceProfile;
use ace_core::verify::verify_auto_language;
use auto_parser_dialect::sha256_hex;

const MODULE_FILES: [&str; 10] = [
    "gx_tpl_rt.at",
    "gx_tpl_lex.at",
    "gx_tpl_par.at",
    "gx_tpl_ast.at",
    "gx_crypto.at",
    "gx_atom.at",
    "gx_emit_tables.at",
    "gx_emit_modules.at",
    "gx_compile.at",
    "grammar_frontend_gen.at",
];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("auto-parser root")
        .to_path_buf()
}

fn default_out_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("AUTO_PLAN_ARTIFACTS") {
        return PathBuf::from(p).join("plan022-gen-bin");
    }
    repo_root().join("target/plan022-gen-bin")
}

fn parse_out_dir() -> PathBuf {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--out" {
            if i + 1 < args.len() {
                return PathBuf::from(&args[i + 1]);
            }
            eprintln!("error: --out requires a directory path");
            std::process::exit(2);
        }
        if args[i] == "--help" || args[i] == "-h" {
            println!("usage: prepare_plan022_generator [--out <dir>]");
            std::process::exit(0);
        }
        i += 1;
    }
    default_out_dir()
}

fn run_prepare(out_dir: PathBuf) -> Result<(), String> {
    let total_t0 = Instant::now();
    let src_root = repo_root().join("bootstrap/auto-parser-auto");
    let mut inputs = Vec::with_capacity(MODULE_FILES.len() + 1);
    let mut source_hashes: BTreeMap<String, String> = BTreeMap::new();
    let mut combined = String::new();

    for file in MODULE_FILES {
        let path = src_root.join(file);
        let src = fs::read_to_string(&path)
            .map_err(|e| format!("read {} failed: {e}", path.display()))?;
        if src.contains('\r') {
            return Err(format!("{file} must be LF-only"));
        }
        if src.contains("use std.") {
            return Err(format!("{file} must have zero std.* imports"));
        }
        let digest = sha256_hex(src.as_bytes());
        combined.push_str(file);
        combined.push(':');
        combined.push_str(&digest);
        combined.push('\n');
        source_hashes.insert(file.to_string(), digest);

        let id = file.strip_suffix(".at").unwrap_or(file).to_string();
        inputs.push(PackageModuleInput {
            package: "app".to_string(),
            version: "0.1.0".to_string(),
            id,
            source: src,
            provider: None,
        });
    }

    let combined_source_sha256 = sha256_hex(combined.as_bytes());
    let exe_path = out_dir.join("auto-parser-auto-native");
    let manifest_path = out_dir.join("manifest.json");

    // Skip rebuild if existing manifest matches live source hashes and binary digest.
    if exe_path.is_file() && manifest_path.is_file() {
        if let Ok(raw) = fs::read_to_string(&manifest_path) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                let same_src = val.get("combined_source_sha256").and_then(|v| v.as_str())
                    == Some(combined_source_sha256.as_str());
                let want_bin = val.get("binary_sha256").and_then(|v| v.as_str());
                if same_src {
                    if let Ok(bytes) = fs::read(&exe_path) {
                        if want_bin == Some(sha256_hex(&bytes).as_str()) {
                            println!(
                                "plan022 generator up-to-date: {} (source_sha256={})",
                                exe_path.display(),
                                &combined_source_sha256[..16]
                            );
                            return Ok(());
                        }
                    }
                }
            }
        }
    }

    let anchor_src = "\
use app.grammar_frontend_gen.inspect_grammar_and_overlays
use app.grammar_frontend_gen.generate_aace_frontend_from_sources
use app.grammar_frontend_gen.gx_sha256_str
use app.grammar_frontend_gen.gx_blake3_str

fn main() Str {
    return inspect_grammar_and_overlays(\"\") + generate_aace_frontend_from_sources(\"\") + gx_sha256_str(\"\") + gx_blake3_str(\"\")
}
";
    inputs.push(PackageModuleInput {
        package: "app".to_string(),
        version: "0.1.0".to_string(),
        id: "main".to_string(),
        source: anchor_src.to_string(),
        provider: None,
    });

    let caps = vec![
        PACKAGES_CAPABILITY.to_string(),
        RUNTIME_TEXT_CAPABILITY.to_string(),
    ];

    let step = Instant::now();
    let bound = bind_packages_auto(&inputs, "app::main", &caps, FrontBudget::WORK_OWNED_64MIB)
        .map_err(|d| {
            format!(
                "bind_packages_auto failed in {}: {} {} @{}..{}",
                d.module,
                d.diagnostic.code,
                d.diagnostic.message,
                d.diagnostic.span.start,
                d.diagnostic.span.end
            )
        })?;
    eprintln!("[prep] bind: {:.2}s", step.elapsed().as_secs_f64());

    let step = Instant::now();
    let resolved = resolve_with(&bound.program, &caps, SourceProfile::Auto).map_err(|ds| {
        ds.into_iter()
            .take(10)
            .map(|d| {
                format!(
                    "resolve {} {} @{}..{}",
                    d.code, d.message, d.span.start, d.span.end
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    eprintln!("[prep] resolve: {:.2}s", step.elapsed().as_secs_f64());

    let step = Instant::now();
    typecheck_with(&resolved, SourceProfile::Auto).map_err(|ds| {
        ds.into_iter()
            .take(10)
            .map(|d| {
                format!(
                    "typecheck {} {} @{}..{}",
                    d.code, d.message, d.span.start, d.span.end
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    eprintln!("[prep] typecheck: {:.2}s", step.elapsed().as_secs_f64());

    let step = Instant::now();
    let parts = emit_resolved_packages_parts_profile(
        &resolved,
        &bound,
        "auto_parser_auto_gen",
        SourceProfile::Auto,
    )
    .map_err(|ds| {
        ds.into_iter()
            .take(10)
            .map(|d| {
                format!(
                    "emit {} {} @{}..{}",
                    d.code, d.message, d.span.start, d.span.end
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    eprintln!("[prep] hir-emit: {:.2}s", step.elapsed().as_secs_f64());

    let step = Instant::now();
    let checked = verify_auto_language(parts.bundle).map_err(|ds| {
        ds.into_iter()
            .take(10)
            .map(|d| format!("verify {} {}", d.code, d.message))
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    eprintln!("[prep] verify: {:.2}s", step.elapsed().as_secs_f64());

    let step = Instant::now();
    let view = SemanticView::from_checked(&checked).map_err(|e| format!("SemanticView: {e}"))?;
    let rust_prog = lower_language_program(&view, "main")
        .map_err(|e| format!("lower_language_program: {e}"))?;
    let exec_cfg = canonical_execution_config("release", 536_870_912, None, false, false);
    let fileset = assemble_language_file_set(
        &view,
        &rust_prog,
        &parts.input_hash,
        &combined_source_sha256,
        &exec_cfg,
        "main",
    );
    eprintln!("[prep] a2r-lower: {:.2}s", step.elapsed().as_secs_f64());

    let src_dir = out_dir.join("src");
    fs::create_dir_all(&src_dir).map_err(|e| format!("mkdir {}: {e}", src_dir.display()))?;

    let mut inspect_sym = String::new();
    let mut emit_sym = String::new();
    let mut sha256_sym = String::new();
    let mut blake3_sym = String::new();

    for (name, body) in &fileset.files {
        if name == "main.rs" {
            continue;
        }
        if name == "generated.rs" {
            for line in body.lines() {
                if let Some(rest) = line.strip_prefix("pub fn ") {
                    if let Some((sym_raw, _)) = rest.split_once('(') {
                        let sym = sym_raw.split('<').next().unwrap_or(sym_raw);
                        if sym.ends_with("inspect_grammar_and_overlays")
                            || sym.contains("grammar_frontend_gen__inspect_grammar_and_overlays")
                        {
                            inspect_sym = sym.to_string();
                        } else if sym.ends_with("generate_aace_frontend_from_sources")
                            || sym.contains(
                                "grammar_frontend_gen__generate_aace_frontend_from_sources",
                            )
                        {
                            emit_sym = sym.to_string();
                        } else if sym.ends_with("gx_sha256_str")
                            || sym.contains("grammar_frontend_gen__gx_sha256_str")
                        {
                            if sha256_sym.is_empty() || sym.contains("grammar_frontend_gen") {
                                sha256_sym = sym.to_string();
                            }
                        } else if sym.ends_with("gx_blake3_str")
                            || sym.contains("grammar_frontend_gen__gx_blake3_str")
                        {
                            if blake3_sym.is_empty() || sym.contains("grammar_frontend_gen") {
                                blake3_sym = sym.to_string();
                            }
                        }
                    }
                }
            }
        }
        fs::write(src_dir.join(name), body).map_err(|e| format!("write {name}: {e}"))?;
    }

    if inspect_sym.is_empty()
        || emit_sym.is_empty()
        || sha256_sym.is_empty()
        || blake3_sym.is_empty()
    {
        return Err(format!(
            "missing lowered symbols: inspect=`{inspect_sym}` emit=`{emit_sym}` sha256=`{sha256_sym}` blake3=`{blake3_sym}`"
        ));
    }

    let main_rs = format!(
        r#"mod a2x_runtime;
mod generated;

fn main() {{
    if std::env::var_os("A2X_RT_BUDGET").is_none() {{
        std::env::set_var("A2X_RT_BUDGET", "536870912");
    }}
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {{
        eprintln!("usage: auto-parser-auto-native <inspect|emit|sha256|blake3> <input-file>");
        std::process::exit(2);
    }}
    let input = std::fs::read_to_string(&args[2]).unwrap_or_else(|e| {{
        eprintln!("read input failed: {{e}}");
        std::process::exit(2);
    }});
    let res = match args[1].as_str() {{
        "inspect" => generated::{inspect_sym}(&input),
        "emit" => generated::{emit_sym}(&input),
        "sha256" => generated::{sha256_sym}(&input),
        "blake3" => generated::{blake3_sym}(&input),
        other => {{
            eprintln!("unknown mode: {{other}}");
            std::process::exit(2);
        }}
    }};
    match res {{
        Ok(out) => print!("{{}}", out.as_str()),
        Err(trap) => {{
            eprintln!("trap:{{trap:?}}");
            std::process::exit(1);
        }}
    }}
}}
"#
    );
    fs::write(src_dir.join("main.rs"), main_rs).map_err(|e| format!("write main.rs: {e}"))?;

    let step = Instant::now();
    let part = out_dir.join("auto-parser-auto-native.part");
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let out = Command::new(rustc)
        .args(["--edition", "2021", "-C", "opt-level=1", "main.rs", "-o"])
        .arg(&part)
        .current_dir(&src_dir)
        .output()
        .map_err(|e| format!("spawn rustc: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "rustc failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    fs::rename(&part, &exe_path).map_err(|e| format!("publish binary: {e}"))?;
    eprintln!("[prep] rustc: {:.2}s", step.elapsed().as_secs_f64());

    let bin_bytes = fs::read(&exe_path).map_err(|e| format!("read binary: {e}"))?;
    let binary_sha256 = sha256_hex(&bin_bytes);

    let manifest = serde_json::json!({
        "schema": "plan022-pure-auto-generator-v1",
        "binary": "auto-parser-auto-native",
        "binary_sha256": binary_sha256,
        "combined_source_sha256": combined_source_sha256,
        "sources": source_hashes,
        "symbols": {
            "inspect": inspect_sym,
            "emit": emit_sym,
            "sha256": sha256_sym,
            "blake3": blake3_sym,
        }
    });
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).expect("serialize manifest") + "\n",
    )
    .map_err(|e| format!("write manifest: {e}"))?;

    println!(
        "prepared {} ({} bytes, source_sha256={}, total {:.2}s)",
        exe_path.display(),
        bin_bytes.len(),
        &combined_source_sha256[..16],
        total_t0.elapsed().as_secs_f64()
    );
    Ok(())
}

fn main() {
    let out_dir = parse_out_dir();
    let handle = std::thread::Builder::new()
        .name("prepare-plan022".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(move || run_prepare(out_dir))
        .expect("spawn prep thread");
    match handle.join().expect("prep thread panicked") {
        Ok(()) => {}
        Err(e) => {
            eprintln!("ERROR: {e}");
            std::process::exit(1);
        }
    }
}
