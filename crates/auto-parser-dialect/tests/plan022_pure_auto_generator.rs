//! PLAN-022 (M7 B1): Pure Auto native-compiled direct grammar + overlay reader & deterministic
//! 5-module emitter, plus regression verification for `D-M4-1455-AUTOPARSER-1436-EOF` and
//! `age-h0` contextual-slot diagnostic parity.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::Instant;

use ace_a2x_core::SemanticView;
use ace_a2x_rust::{
    assemble_language_file_set, canonical_execution_config, lower_language_program,
};
use ace_core::source::adapter::{compile_program_parts, RUNTIME_TEXT_CAPABILITY};
use ace_core::source::packages::{PackageModuleInput, PACKAGES_CAPABILITY};
use ace_core::source::{parse_program_with, SourceProfile};
use ace_core::verify::verify_auto_language;
use ace_syntax_runtime::lexer::CompiledScanner;
use ace_syntax_runtime::parse::{parse_snapshot_with_ctx, CtxTokenText};
use ace_syntax_runtime::program::Budget as SyntaxBudget;
use ace_syntax_runtime::snapshot::{PageStore, Snapshot};
use auto_parser_core::compile_grammar_with_overlays;
use auto_parser_dialect::{
    compile_aace_frontend_modules_on_av, compile_package_modules_on_av,
    default_aace_domain_map_for_program, generate_aace_frontend, run_aace_frontend_on_av,
    sha256_hex, AaceFrontendBundle, AACE_FRONTEND_FILES, AACE_MAX_VERIFY_ANALYSIS_BYTES,
};

const EIGHT_CONFIGS: [(&str, &str, Option<&str>); 8] = [
    ("scalar", "scalar", None),
    ("auto", "auto", Some("auto-file-mode")),
    ("auto-plain", "auto", None),
    ("aac", "aac", None),
    ("config-document", "config-document", Some("auto-config")),
    ("age-h0", "age-h0", Some("auto-age")),
    ("age-component", "age-component", Some("auto-ui-component")),
    ("age-package", "age-package", Some("auto-ui-component")),
];

fn run_on_big_stack<F: FnOnce() + Send + 'static>(f: F) {
    let handle = std::thread::Builder::new()
        .name("plan022-big-stack".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(f)
        .expect("spawn big-stack thread");
    handle.join().expect("big-stack thread panicked");
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("auto-parser root")
        .to_path_buf()
}

fn auto_lang_root() -> PathBuf {
    repo_root()
        .parent()
        .expect("worktree group root")
        .join("auto-lang")
}

fn read_generator_source() -> String {
    let path = repo_root().join("bootstrap/auto-parser-auto/grammar_frontend_gen.at");
    let src =
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {} failed: {e}", path.display()));
    assert!(
        !src.contains('\r'),
        "grammar_frontend_gen.at must be LF-only"
    );
    assert!(
        !src.contains("use std."),
        "grammar_frontend_gen.at must have zero std.* imports"
    );
    src
}

fn build_request(profile: &str, grammar_src: &str, overlays: &[&str]) -> String {
    let mut req = format!("PROFILE:{profile}\n---GRAMMAR---\n{grammar_src}");
    for ov in overlays {
        req.push_str("\n---OVERLAY---\n");
        req.push_str(ov);
    }
    req
}

/// Compile `bootstrap/auto-parser-auto/grammar_frontend_gen.at` into a native Spark ARM64 binary
/// (pure Auto -> ace-core -> ace-a2x-rust -> rustc), cached by content hash under `target/`.
/// If `AUTO_PARSER_AUTO_NATIVE_BIN` is set to an existing executable, uses it directly with zero build.
fn native_generator_bin() -> PathBuf {
    if let Some(p) = std::env::var_os("AUTO_PARSER_AUTO_NATIVE_BIN") {
        let pb = PathBuf::from(p);
        assert!(
            pb.is_file(),
            "AUTO_PARSER_AUTO_NATIVE_BIN does not exist: {}",
            pb.display()
        );
        return pb;
    }
    let gen_src = read_generator_source();
    let mut single_src = String::with_capacity(gen_src.len() + 256);
    for line in gen_src.lines() {
        if let Some(rest) = line.strip_prefix("pub fn ") {
            single_src.push_str("fn ");
            single_src.push_str(rest);
        } else {
            single_src.push_str(line);
        }
        single_src.push('\n');
    }
    single_src.push_str(
        "fn __anchor() Str {\n    return inspect_grammar_and_overlays(\"\") + generate_aace_frontend_from_sources(\"\")\n}\n",
    );

    let key = sha256_hex(single_src.as_bytes());
    let cache_dir = repo_root()
        .join("target/plan022-native-gen")
        .join(&key[..16]);
    let exe = cache_dir.join("auto-parser-auto-native");
    if exe.is_file() {
        return exe;
    }
    fs::create_dir_all(&cache_dir).expect("create native cache dir");
    let lock = cache_dir.join("building.lock");
    let entered = loop {
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock)
        {
            Ok(_) => break true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if exe.is_file() {
                    break false;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => panic!("native cache lock: {e}"),
        }
    };
    if !entered {
        return exe;
    }

    let build_res = (|| -> Result<(), String> {
        let prog = parse_program_with(&single_src, SourceProfile::Auto)
            .map_err(|d| format!("parse generator: {}", d.message))?;
        let caps = vec![
            PACKAGES_CAPABILITY.to_string(),
            RUNTIME_TEXT_CAPABILITY.to_string(),
        ];
        let parts = compile_program_parts(
            &prog,
            &single_src,
            "auto_parser_auto_gen",
            &caps,
            SourceProfile::Auto,
        )
        .map_err(|ds| format!("compile generator: {:?}", ds))?;
        let checked = verify_auto_language(parts.bundle)
            .map_err(|ds| format!("verify generator: {:?}", ds))?;
        let view =
            SemanticView::from_checked(&checked).map_err(|e| format!("SemanticView: {e}"))?;
        let rust_prog = lower_language_program(&view, "__anchor")
            .map_err(|e| format!("lower_language_program: {e}"))?;
        let exec_cfg = canonical_execution_config("release", 64 * 1024 * 1024, None, false, false);
        let fileset = assemble_language_file_set(
            &view,
            &rust_prog,
            &parts.input_hash,
            &key,
            &exec_cfg,
            "__anchor",
        );
        let src_dir = cache_dir.join("src");
        fs::create_dir_all(&src_dir).map_err(|e| e.to_string())?;
        let mut inspect_sym = String::new();
        let mut emit_sym = String::new();
        for (name, body) in &fileset.files {
            if name == "main.rs" {
                continue;
            }
            if name == "generated.rs" {
                for line in body.lines() {
                    if let Some(rest) = line.strip_prefix("pub fn ") {
                        if let Some((sym_raw, _)) = rest.split_once('(') {
                            let sym = sym_raw.split('<').next().unwrap_or(sym_raw);
                            if sym.contains("inspect_grammar_and_overlays") {
                                inspect_sym = sym.to_string();
                            } else if sym.contains("generate_aace_frontend_from_sources") {
                                emit_sym = sym.to_string();
                            }
                        }
                    }
                }
            }
            fs::write(src_dir.join(name), body).map_err(|e| e.to_string())?;
        }
        if inspect_sym.is_empty() || emit_sym.is_empty() {
            return Err(format!(
                "missing lowered symbols: inspect=`{inspect_sym}` emit=`{emit_sym}`"
            ));
        }
        let main_rs = format!(
            r#"mod a2x_runtime;
mod generated;

fn main() {{
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {{
        eprintln!("usage: auto-parser-auto-native <inspect|emit> <request-file>");
        std::process::exit(2);
    }}
    let req = std::fs::read_to_string(&args[2]).unwrap_or_else(|e| {{
        eprintln!("read request failed: {{e}}");
        std::process::exit(2);
    }});
    let res = match args[1].as_str() {{
        "inspect" => generated::{inspect_sym}(&req),
        "emit" => generated::{emit_sym}(&req),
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
        fs::write(src_dir.join("main.rs"), main_rs).map_err(|e| e.to_string())?;
        let part = cache_dir.join("auto-parser-auto-native.part");
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let out = Command::new(rustc)
            .args(["--edition", "2021", "-C", "opt-level=2", "main.rs", "-o"])
            .arg(&part)
            .current_dir(&src_dir)
            .output()
            .map_err(|e| format!("spawn rustc: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "rustc failed: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        fs::rename(&part, &exe).map_err(|e| e.to_string())?;
        Ok(())
    })();
    let _ = fs::remove_file(&lock);
    build_res.unwrap_or_else(|e| panic!("build native pure Auto generator failed: {e}"));
    exe
}

fn run_native_gen(bin: &Path, mode: &str, req: &str) -> String {
    let tmp = tempfile::NamedTempFile::new().expect("temp request file");
    fs::write(tmp.path(), req.as_bytes()).expect("write request");
    let out = Command::new(bin)
        .env("A2X_RT_BUDGET", "536870912")
        .arg(mode)
        .arg(tmp.path())
        .output()
        .expect("spawn native generator");
    assert!(
        out.status.success(),
        "native generator {mode} failed (code {:?}): {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("UTF-8 output")
}

fn compile_gen_entry_av(entry_fn: &str) -> ace_av_core::abc_verify::LoadedModule {
    let gen_src = read_generator_source();
    let caller = format!(
        "use app.grammar_frontend_gen.{entry_fn}\n\npub fn main(req str) Str {{\n    return {entry_fn}(req)\n}}\n"
    );
    let inputs = vec![
        PackageModuleInput {
            package: "app".to_string(),
            version: "0.1.0".to_string(),
            id: "grammar_frontend_gen".to_string(),
            source: gen_src,
            provider: None,
        },
        PackageModuleInput {
            package: "app".to_string(),
            version: "0.1.0".to_string(),
            id: "main".to_string(),
            source: caller,
            provider: None,
        },
    ];
    let (loaded, stats) = compile_package_modules_on_av(&inputs, "app::main", "main")
        .expect("grammar_frontend_gen.at must compile cleanly on AV");
    assert!(
        stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES,
        "MIR analysis budget exceeded: {}",
        stats.analysis_bytes
    );
    loaded
}

fn parse_kv(output: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for line in output.lines() {
        if let Some((k, v)) = line.split_once(' ') {
            map.insert(k.to_string(), v.to_string());
        }
    }
    map
}

fn parse_emitted_modules(output: &str) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    let mut cur_name: Option<String> = None;
    let mut cur_buf = String::new();
    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("=== MODULE ") {
            let name = rest.strip_suffix(" ===").expect("module start marker");
            assert!(cur_name.is_none(), "nested module start");
            cur_name = Some(name.to_string());
            cur_buf.clear();
        } else if let Some(rest) = line.strip_prefix("=== END MODULE ") {
            let name = rest.strip_suffix(" ===").expect("module end marker");
            let active = cur_name.take().expect("module end without start");
            assert_eq!(active, name, "mismatched module end marker");
            files.insert(active, cur_buf.clone());
            cur_buf.clear();
        } else if cur_name.is_some() {
            cur_buf.push_str(line);
            cur_buf.push('\n');
        }
    }
    assert!(cur_name.is_none(), "unclosed module section");
    files
}

fn compute_rust_domain_hash(
    program: &ace_syntax_runtime::program::GrammarProgram,
) -> (usize, String) {
    let dm = default_aace_domain_map_for_program(program);
    let mut role_set = std::collections::BTreeSet::new();
    let mut pairs: Vec<(usize, String)> = Vec::new();
    for entry in &dm.roles {
        let rid = program
            .rules
            .iter()
            .position(|r| r.name == entry.rule)
            .expect("rule present");
        role_set.insert(entry.role.clone());
        pairs.push((rid, entry.role.clone()));
    }
    pairs.sort_by_key(|(rid, _)| *rid);
    let mut hbuf = String::from("aace-domain-roles/1\n");
    for (rid, role) in &pairs {
        hbuf.push_str(&format!("R {} {role}\n", program.rules[*rid].name));
    }
    (role_set.len(), sha256_hex(hbuf.as_bytes()))
}

struct SliceText<'a>(&'a [u8]);
impl CtxTokenText for SliceText<'_> {
    fn token_equals(&self, start: u64, end: u64, want: &str) -> bool {
        self.0
            .get(start as usize..end as usize)
            .is_some_and(|b| b == want.as_bytes())
    }
}

fn normalize_cst(canon: &str) -> String {
    canon
        .replace("4294967295", "-1")
        .replace("n4294967294", "n-1")
        .replace("n4294967293", "n-2")
        .replace("n4294967292", "n-3")
        .replace("n4294967291", "n-4")
}

#[test]
fn v01_pure_auto_sha256_matches_fips_180_4_and_negative_controls_fail_closed() {
    let started = Instant::now();
    run_on_big_stack(move || {
        let sha_mod = compile_gen_entry_av("gx_sha256_str");
        for sample in [
            "",
            "abc",
            "auto-source/age-h0+auto-age",
            "中文 UTF-8 😀 overlay-reader-parity",
            &"a".repeat(256),
        ] {
            let got = run_aace_frontend_on_av(&sha_mod, sample).expect("sha256 run");
            let want = sha256_hex(sample.as_bytes());
            assert_eq!(got, want, "pure Auto SHA-256 mismatch for {sample:?}");
        }

        let inspect_mod = compile_gen_entry_av("inspect_grammar_and_overlays");
        let mini_grammar = r#"grammar(name: "mini-lang", revision: 1) {
    profiles(version: 1) {
        profile(name: "base") {}
        profile(name: "full", includes: [base]) {}
    }
    tokens {
        ws(trivia: true) { charset: " \t\r\n" }
        ident { charset: "a-z" }
    }
    rules {
        program { list { item() {} } }
        item {
            alt { slot-ext() {} }
            alt { ident(field: "name") }
        }
        slot-ext(slot: true) {}
    }
}"#;
        let req_bad_prof = build_request("no-such-profile", mini_grammar, &[]);
        let out = run_aace_frontend_on_av(&inspect_mod, &req_bad_prof).expect("run");
        assert!(
            out.starts_with("ERR ERR_UNKNOWN_PROFILE:no-such-profile"),
            "got: {out}"
        );

        let bad_ov = r#"grammar(name: "bad-ov", revision: 1, extends: "wrong-base") { rules { x { ident() } } }"#;
        let req_bad_ov = build_request("base", mini_grammar, &[bad_ov]);
        let out = run_aace_frontend_on_av(&inspect_mod, &req_bad_ov).expect("run");
        assert!(
            out.starts_with("ERR ERR_WRONG_BASE:wrong-base"),
            "got: {out}"
        );

        let bad_slot = r#"grammar(name: "bad-slot", revision: 1, extends: "mini-lang") { extend(slot: "missing-slot") { x { ident() } } }"#;
        let req_bad_slot = build_request("base", mini_grammar, &[bad_slot]);
        let out = run_aace_frontend_on_av(&inspect_mod, &req_bad_slot).expect("run");
        assert!(
            out.starts_with("ERR ERR_UNKNOWN_SLOT:missing-slot"),
            "got: {out}"
        );

        let bad_str = "grammar(name: \"unclosed) {}";
        let req_bad_str = build_request("base", bad_str, &[]);
        let out = run_aace_frontend_on_av(&inspect_mod, &req_bad_str).expect("run");
        assert!(out.starts_with("ERR ERR_UNCLOSED_STRING:"), "got: {out}");

        println!(
            "PLAN-022 V-01 [pure Auto SHA-256 + fail-closed controls]: PASS ({:.3}s)",
            started.elapsed().as_secs_f64()
        );
    });
}

#[test]
fn v02_pure_auto_native_direct_reader_matches_rust_across_all_8_configs_and_4_overlays() {
    let started = Instant::now();
    run_on_big_stack(move || {
        let bin = native_generator_bin();
        let lang_root = auto_lang_root();
        let grammar_src = fs::read_to_string(lang_root.join("grammars/auto-source.at"))
            .expect("read auto-source.at");

        for (config, profile, overlay) in EIGHT_CONFIGS {
            let mut ov_sources: Vec<String> = Vec::new();
            if let Some(ov_name) = overlay {
                let ov_path = lang_root
                    .join("grammars/overlays")
                    .join(format!("{ov_name}.at"));
                ov_sources.push(fs::read_to_string(&ov_path).expect("read overlay"));
            }
            let ov_refs: Vec<&str> = ov_sources.iter().map(String::as_str).collect();
            let req = build_request(profile, &grammar_src, &ov_refs);

            // Pure Auto native binary direct read (ZERO Rust grammar parser reading grammar source).
            let out = run_native_gen(&bin, "inspect", &req);
            assert!(
                out.starts_with("OK\n"),
                "{config}: pure Auto failed:\n{out}"
            );
            let kv = parse_kv(&out);

            // Independent Rust reference compiler.
            let (rust_prog, _) =
                compile_grammar_with_overlays(&grammar_src, Some(profile), &ov_refs)
                    .unwrap_or_else(|e| panic!("{config}: rust compile failed: {e}"));
            let (rust_n_roles, rust_domain_hash) = compute_rust_domain_hash(&rust_prog);

            assert_eq!(kv["GRAMMAR"], rust_prog.name, "{config}: grammar_name");
            assert_eq!(
                kv["N_TOKENS"].parse::<usize>().unwrap(),
                rust_prog.tokens.len(),
                "{config}: n_tokens"
            );
            assert_eq!(
                kv["N_RULES"].parse::<usize>().unwrap(),
                rust_prog.rules.len(),
                "{config}: n_rules"
            );
            assert_eq!(
                kv["N_FIELDS"].parse::<usize>().unwrap(),
                rust_prog.field_names.len(),
                "{config}: n_fields"
            );
            assert_eq!(
                kv["N_SCAN"].parse::<usize>().unwrap(),
                rust_prog.scanner.rules.len(),
                "{config}: n_scan"
            );
            assert_eq!(
                kv["N_PRATT"].parse::<usize>().unwrap(),
                rust_prog.pratt.len(),
                "{config}: n_pratt"
            );
            assert_eq!(
                kv["N_CTX"].parse::<usize>().unwrap(),
                rust_prog.ctx_names.len(),
                "{config}: n_ctx"
            );
            assert_eq!(
                kv["N_DOMAIN_ROLES"].parse::<usize>().unwrap(),
                rust_n_roles,
                "{config}: n_domain_roles"
            );
            assert_eq!(kv["DOMAIN_HASH"], rust_domain_hash, "{config}: domain_hash");
            assert_eq!(
                kv["OVERLAY_COUNT"].parse::<usize>().unwrap(),
                ov_refs.len(),
                "{config}: overlay_count"
            );
        }

        println!(
            "PLAN-022 V-02 [8 configs + 4 overlays pure Auto native vs Rust parity]: PASS ({:.3}s)",
            started.elapsed().as_secs_f64()
        );
    });
}

#[test]
fn v03_pure_auto_native_dual_emission_5_modules_deterministic_tamper_sensitive_and_executable() {
    let started = Instant::now();
    run_on_big_stack(move || {
        let bin = native_generator_bin();
        let lang_root = auto_lang_root();
        let grammar_src = fs::read_to_string(lang_root.join("grammars/auto-source.at"))
            .expect("read auto-source.at");

        for (config, profile, overlay) in EIGHT_CONFIGS {
            let mut ov_sources: Vec<String> = Vec::new();
            if let Some(ov_name) = overlay {
                let ov_path = lang_root
                    .join("grammars/overlays")
                    .join(format!("{ov_name}.at"));
                ov_sources.push(fs::read_to_string(&ov_path).expect("read overlay"));
            }
            let ov_refs: Vec<&str> = ov_sources.iter().map(String::as_str).collect();
            let req = build_request(profile, &grammar_src, &ov_refs);

            // Dual emission via pure Auto native binary: byte-for-byte identical SHA-256.
            let run1 = run_native_gen(&bin, "emit", &req);
            let run2 = run_native_gen(&bin, "emit", &req);
            assert_eq!(run1, run2, "{config}: dual emission must be byte-identical");
            assert!(
                !run1.contains('\r'),
                "{config}: emitted modules must be LF-only"
            );

            let mods1 = parse_emitted_modules(&run1);
            let mods2 = parse_emitted_modules(&run2);
            assert_eq!(mods1.len(), 5, "{config}: must emit exactly 5 modules");
            for name in AACE_FRONTEND_FILES {
                let s1 = mods1.get(name).unwrap_or_else(|| panic!("missing {name}"));
                let s2 = mods2.get(name).unwrap_or_else(|| panic!("missing {name}"));
                assert_eq!(
                    sha256_hex(s1.as_bytes()),
                    sha256_hex(s2.as_bytes()),
                    "{config}/{name}: SHA-256 mismatch across dual runs"
                );
            }

            // 1-byte tamper in grammar source changes SHA-256 of all 5 emitted modules.
            let mut tampered_grammar = grammar_src.clone();
            let pos = tampered_grammar
                .find("// auto-source")
                .expect("comment marker");
            tampered_grammar.replace_range(pos + 3..pos + 4, "A");
            let req_tampered = build_request(profile, &tampered_grammar, &ov_refs);
            let run_t = run_native_gen(&bin, "emit", &req_tampered);
            let mods_t = parse_emitted_modules(&run_t);
            for name in AACE_FRONTEND_FILES {
                assert_ne!(
                    sha256_hex(mods1[name].as_bytes()),
                    sha256_hex(mods_t[name].as_bytes()),
                    "{config}/{name}: 1-byte source tamper must change module SHA-256"
                );
            }

            // Compile & execute the emitted 5-module package on AV for representative configs.
            if matches!(config, "scalar" | "age-h0" | "config-document") {
                let bundle = AaceFrontendBundle {
                    grammar_name: config.to_string(),
                    grammar_id: String::new(),
                    codec_version: 6,
                    overlays: vec![],
                    source_hash: String::new(),
                    files: mods1,
                };
                let caller = r#"use app.aace_gen_kinds.n_rules
use app.aace_gen_kinds.n_tokens
use app.aace_gen_kinds.n_fields
use app.aace_gen_kinds.rule_name
use app.aace_gen_kinds.find_rule_kind
use app.aace_gen_parser.parser_eof_root_guard
use app.aace_gen_parser.parser_ctx_slot_diag_enabled
use app.aace_gen_ast.aace_frontend_contract_version

pub fn main(_in str) Str {
    if (aace_frontend_contract_version() != 2) { return "BAD_CONTRACT" }
    if (parser_eof_root_guard() != 1) { return "BAD_EOF_GUARD" }
    if (parser_ctx_slot_diag_enabled() != 1) { return "BAD_CTX_SLOT" }
    if (find_rule_kind(rule_name(0)) != 2097152) { return "BAD_START_RULE" }
    if (n_rules() <= 0 || n_tokens() <= 0 || n_fields() <= 0) { return "BAD_COUNTS" }
    return "OK:" + rule_name(0)
}
"#;
                let (loaded, stats) = compile_aace_frontend_modules_on_av(&bundle, caller, "main")
                    .unwrap_or_else(|e| {
                        panic!("{config}: emitted 5-module bundle failed to compile on AV: {e}")
                    });
                assert!(stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES);
                let res =
                    run_aace_frontend_on_av(&loaded, "").expect("run emitted 5-module bundle");
                assert_eq!(res, "OK:program", "{config}: unexpected execution output");
            }
        }

        println!(
            "PLAN-022 V-03 [all 8 configs dual 5-module emission + 1B tamper + AV execution]: PASS ({:.3}s)",
            started.elapsed().as_secs_f64()
        );
    });
}

#[test]
fn v04a_eof_root_guard_closes_d_m4_1455_byte_for_byte() {
    let started = Instant::now();
    run_on_big_stack(move || {
        let lang_root = auto_lang_root();
        let grammar_src = fs::read_to_string(lang_root.join("grammars/auto-source.at"))
            .expect("read auto-source.at");
        let ov_cfg = fs::read_to_string(lang_root.join("grammars/overlays/auto-config.at"))
            .expect("read auto-config.at");

        let caller = "use app.aace_gen_ast.aace_parse_report\n\npub fn main(src str) Str {\n    return aace_parse_report(src)\n}\n";
        let (cfg_prog, _) = compile_grammar_with_overlays(
            &grammar_src,
            Some("config-document"),
            &[ov_cfg.as_str()],
        )
        .expect("compile config-document");
        let cfg_bundle =
            generate_aace_frontend(&cfg_prog, &["auto-config".to_string()]).expect("codegen cfg");
        let (cfg_mod, _) =
            compile_aace_frontend_modules_on_av(&cfg_bundle, caller, "main").expect("av cfg");
        let cfg_sample = "name: \"auto-calc\"\nversion: \"0.1.0\"\n";
        let av_out = run_aace_frontend_on_av(&cfg_mod, cfg_sample).expect("run cfg");
        let av_cst = av_out
            .split("DIAGS\n")
            .next()
            .unwrap()
            .strip_prefix("CANON\n")
            .unwrap()
            .trim_end();

        let scanner = CompiledScanner::compile(&cfg_prog).expect("scanner");
        let snap = Snapshot::from_text(&Rc::new(PageStore::new()), cfg_sample);
        let ctx = SliceText(cfg_sample.as_bytes());
        let rust_out = parse_snapshot_with_ctx(
            &cfg_prog,
            &scanner,
            &snap,
            &SyntaxBudget::default(),
            Some(&ctx),
        )
        .expect("rust cfg parse");
        let rust_cst = normalize_cst(&rust_out.tree.canonical());
        assert_eq!(
            av_cst,
            rust_cst.trim_end(),
            "D-M4-1455-AUTOPARSER-1436-EOF must be closed: config-document CST must match Rust byte-for-byte!"
        );

        println!(
            "PLAN-022 V-04a [D-M4-1455 EOF root guard 0-diff parity]: PASS ({:.3}s)",
            started.elapsed().as_secs_f64()
        );
    });
}

#[test]
fn v04b_age_h0_contextual_slot_diag_matches_rust_byte_for_byte() {
    let started = Instant::now();
    run_on_big_stack(move || {
        let lang_root = auto_lang_root();
        let grammar_src = fs::read_to_string(lang_root.join("grammars/auto-source.at"))
            .expect("read auto-source.at");
        let ov_age = fs::read_to_string(lang_root.join("grammars/overlays/auto-age.at"))
            .expect("read auto-age.at");

        let caller = "use app.aace_gen_ast.aace_parse_report\n\npub fn main(src str) Str {\n    return aace_parse_report(src)\n}\n";
        let (age_prog, _) =
            compile_grammar_with_overlays(&grammar_src, Some("age-h0"), &[ov_age.as_str()])
                .expect("compile age-h0");
        let age_bundle =
            generate_aace_frontend(&age_prog, &["auto-age".to_string()]).expect("codegen age-h0");
        let (age_mod, _) =
            compile_aace_frontend_modules_on_av(&age_bundle, caller, "main").expect("av age-h0");
        let comp_sample = "node Counter {\n    msg Msg {\n        Add(int)\n    }\n    on {\n        .Add(delta) -> {\n            .count += delta\n        }\n    }\n    model {\n        count int = 0\n    }\n    view {\n        text \"c\" {}\n    }\n}\n";
        let av_age = run_aace_frontend_on_av(&age_mod, comp_sample).expect("run age-h0");
        let av_age_cst = av_age
            .split("DIAGS\n")
            .next()
            .unwrap()
            .strip_prefix("CANON\n")
            .unwrap()
            .trim_end();
        let av_age_diags = av_age
            .split("DIAGS\n")
            .nth(1)
            .unwrap()
            .split("LOSSLESS ")
            .next()
            .unwrap()
            .trim_end();

        let age_scanner = CompiledScanner::compile(&age_prog).expect("age scanner");
        let age_snap = Snapshot::from_text(&Rc::new(PageStore::new()), comp_sample);
        let age_ctx = SliceText(comp_sample.as_bytes());
        let rust_age = parse_snapshot_with_ctx(
            &age_prog,
            &age_scanner,
            &age_snap,
            &SyntaxBudget::default(),
            Some(&age_ctx),
        )
        .expect("rust age-h0 parse");
        let rust_age_cst = normalize_cst(&rust_age.tree.canonical());
        let mut rust_age_diags = String::new();
        for d in &rust_age.tree.diags {
            rust_age_diags.push_str(&format!("{}..{} {}\n", d.start, d.end, d.message));
        }

        assert_eq!(
            av_age_cst,
            rust_age_cst.trim_end(),
            "age-h0 CST must match Rust byte-for-byte"
        );
        assert!(
            av_age_diags.contains("19..22 expected `view` at the declared `view` slot"),
            "age-h0 must emit contextual-slot diagnostic:\n{av_age_diags}"
        );
        assert_eq!(
            av_age_diags,
            rust_age_diags.trim_end(),
            "age-h0 diagnostics must match Rust byte-for-byte!"
        );

        println!(
            "PLAN-022 V-04b [age-h0 contextual-slot 0-diff parity]: PASS ({:.3}s)",
            started.elapsed().as_secs_f64()
        );
    });
}
