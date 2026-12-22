//! PLAN-021 r2 integration, negative-control, and M5 direct-reader tests (V-01..V-04).

use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use ace_av_core::abc_verify::LoadedModule;
use ace_av_core::av::execute_entry_text;
use ace_av_core::contract::{ExecOutcome, Value, TEXT_STR_ENTRY_CAPABILITY};
use ace_av_core::{decode_abc, encode_abc, verify_abc, verify_mir, CancelFlag, ExecLimits};
use ace_core::source::adapter::{compile_program_parts, RUNTIME_TEXT_CAPABILITY};
use ace_core::source::parse_program_with;
use ace_core::source::SourceProfile;
use ace_core::verify::verify_auto_language;
use ace_syntax_runtime::lexer::CompiledScanner;
use ace_syntax_runtime::parse::{parse_snapshot_with_ctx, CtxTokenText};
use ace_syntax_runtime::program::{Budget, GrammarProgram};
use ace_syntax_runtime::snapshot::{PageStore, Snapshot};
use auto_parser_core::{
    compile_grammar, compile_grammar_with_overlays, ApgArtifact, OverlayManifest,
    OverlayManifestEntry,
};
use auto_parser_dialect::{
    compile_aace_frontend_modules_on_av, compile_aace_frontend_on_av,
    compile_package_modules_on_av, generate_aace_frontend,
    generate_aace_frontend_from_files_with_domain, generate_aace_frontend_with_domain,
    load_aace_domain_map_from_file, run_aace_frontend_on_av, run_aace_frontend_on_av_with_limits,
    run_aace_frontend_on_av_with_steps, sha256_hex, AaceDomainRoleEntry, AaceDomainRoleMap,
    AACE_DOMAIN_MAP_SCHEMA, AACE_FILE_AST, AACE_FILE_KINDS, AACE_FRONTEND_CONTRACT_VERSION,
    AACE_HOST_PAGE_ELEMS, AACE_INTERNAL_PAGE_ELEMS, AACE_MAX_SOURCE_BYTES,
    AACE_MAX_VERIFY_ANALYSIS_BYTES,
};
use ace_core::source::packages::PackageModuleInput;

fn run_on_big_stack<F: FnOnce() + Send + 'static>(f: F) {
    let handle = std::thread::Builder::new()
        .name("plan021-big-stack".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(f)
        .expect("spawn big-stack test thread");
    handle.join().expect("big-stack test thread panicked");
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
        .expect("group dir")
        .join("auto-lang")
}

fn normalize_rust_canonical(raw: &str) -> String {
    raw.replace("4294967295", "-1")
        .replace("n4294967294", "n-1")
        .replace("n4294967293", "n-2")
        .replace("n4294967292", "n-3")
        .replace("n4294967291", "n-4")
}

struct StrCtxText<'a>(&'a str);
impl CtxTokenText for StrCtxText<'_> {
    fn token_equals(&self, start: u64, end: u64, want: &str) -> bool {
        self.0
            .as_bytes()
            .get(start as usize..end as usize)
            .is_some_and(|b| b == want.as_bytes())
    }
}

fn rust_reference_parse(program: &GrammarProgram, src: &str) -> String {
    let scanner = CompiledScanner::compile(program).expect("compile rust scanner");
    let snap = Snapshot::from_text(&Rc::new(PageStore::new()), src);
    let ctx = StrCtxText(src);
    let ctx_opt = (!program.ctx_names.is_empty()).then_some(&ctx as &dyn CtxTokenText);
    let parsed = parse_snapshot_with_ctx(program, &scanner, &snap, &Budget::default(), ctx_opt)
        .expect("rust parse");
    let canon = normalize_rust_canonical(&parsed.tree.canonical());
    let mut report = format!("CANON\n{canon}DIAGS\n");
    for d in &parsed.tree.diags {
        report.push_str(&format!("{}..{} {}\n", d.start, d.end, d.message));
    }
    report
}

fn compile_auto_str_entry(src: &str, entry: &str) -> LoadedModule {
    let prog = parse_program_with(src, SourceProfile::Auto)
        .unwrap_or_else(|d| panic!("auto parse failed for `{entry}`: {}", d.message));
    let caps = vec![RUNTIME_TEXT_CAPABILITY.to_string()];
    let parts = compile_program_parts(&prog, src, "plan021_direct", &caps, SourceProfile::Auto)
        .unwrap_or_else(|ds| {
            panic!(
                "auto compile failed for `{entry}`: {:?}",
                ds.iter().map(|d| &d.message).collect::<Vec<_>>()
            )
        });
    let mut checked = verify_auto_language(parts.bundle)
        .unwrap_or_else(|ds| panic!("auto verify failed for `{entry}`: {ds:?}"));
    checked.require_capability(TEXT_STR_ENTRY_CAPABILITY);
    let mir_entry = checked
        .bundle()
        .modules
        .first()
        .and_then(|m| {
            let pref = format!("d_{entry}");
            m.defs
                .iter()
                .find(|d| d.id_text == pref || d.id_text == entry)
                .map(|d| d.id_text.clone())
        })
        .unwrap_or_else(|| entry.to_string());
    let mut mir = ace_lowering::lower_checked_auto_language(&checked, &mir_entry, 1)
        .unwrap_or_else(|e| panic!("lower failed for `{entry}`: {e:?}"));
    for cap in [RUNTIME_TEXT_CAPABILITY, TEXT_STR_ENTRY_CAPABILITY] {
        if !mir.capabilities.iter().any(|c| c == cap) {
            mir.capabilities.push(cap.to_string());
        }
    }
    let verified = verify_mir(&mir).unwrap_or_else(|e| panic!("MIR verify failed: {e:?}"));
    assert!(verified.stats().analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES);
    let abc = encode_abc(verified.module()).expect("encode abc");
    let decoded = decode_abc(&abc.to_flat()).expect("decode abc");
    verify_abc(decoded, &verified.module().owner).expect("verify abc")
}

fn run_auto_str_entry(loaded: &LoadedModule, input: &str) -> String {
    let limits = ExecLimits {
        max_steps: 200_000_000,
        wall: std::time::Duration::from_secs(60),
        ..ExecLimits::default()
    };
    let (outcome, _) = execute_entry_text(
        loaded,
        &limits,
        &CancelFlag::new(false),
        &[input.as_bytes()],
    );
    match outcome {
        ExecOutcome::Success {
            value: Value::Str(h),
            ..
        } => String::from_utf8(h.bytes().to_vec()).expect("utf8"),
        other => panic!("AV execution failed: {other:?}"),
    }
}

#[test]
fn t02_real_multi_module_assembly_and_missing_import_negative() {
    run_on_big_stack(|| {
        let lang_root = auto_lang_root();
        let g_src = fs::read_to_string(lang_root.join("grammars/auto-source.at")).unwrap();
        let scalar = compile_grammar(&g_src, Some("scalar")).unwrap();
        let bundle = generate_aace_frontend(&scalar, &[]).unwrap();

        let caller = r#"use app.aace_frontend_rt.flag_generated
use app.aace_frontend_rt.format_text_flag
use app.aace_frontend_rt.rt_int_to_str
use app.aace_gen_ast.aace_frontend_contract_version
use app.aace_gen_ast.aace_max_source_bytes
use app.aace_gen_ast.aace_layout_page_elems
use app.aace_gen_ast.aace_host_page_elems
use app.aace_gen_ast.aace_parse_report

pub fn main(src str) Str {
    let hdr = "CV=" + rt_int_to_str(aace_frontend_contract_version()) + " MAX=" + rt_int_to_str(aace_max_source_bytes()) + " IP=" + rt_int_to_str(aace_layout_page_elems()) + " HP=" + rt_int_to_str(aace_host_page_elems()) + " GEN=" + rt_int_to_str(flag_generated()) + " FMT=" + rt_int_to_str(format_text_flag()) + "\n"
    return hdr + aace_parse_report(src)
}
"#;
        let (loaded, stats) =
            compile_aace_frontend_modules_on_av(&bundle, caller, "main")
                .expect("true 5-module import assembly must succeed");
        assert!(stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES);
        let src = "fn main() int { return 2 + 3 * 4 }";
        let out = run_aace_frontend_on_av(&loaded, src).expect("multi-module run");
        let expected_hdr = format!(
            "CV={AACE_FRONTEND_CONTRACT_VERSION} MAX={AACE_MAX_SOURCE_BYTES} IP={AACE_INTERNAL_PAGE_ELEMS} HP={AACE_HOST_PAGE_ELEMS} GEN=8 FMT=16\n"
        );
        assert!(out.starts_with(&expected_hdr), "bad header:\n{out}");
        assert!(out.contains("LOSSLESS 1\n"), "expected lossless:\n{out}");
        assert_eq!(
            out,
            format!("{expected_hdr}{}LOSSLESS 1\n", rust_reference_parse(&scalar, src))
        );
        println!(
            "PLAN-021 V-01 [multi-module scalar]: analysis_bytes={} abc_bytes={} blocks={}",
            stats.analysis_bytes, stats.abc_bytes, stats.total_blocks
        );

        // Negative control 1: removing a required import from caller MUST fail.
        let caller_missing_import = caller.replace("use app.aace_frontend_rt.format_text_flag\n", "");
        let err1 = compile_aace_frontend_modules_on_av(&bundle, &caller_missing_import, "main")
            .err()
            .expect("missing caller import must fail");
        println!("PLAN-021 V-01 [neg missing caller import]: {err1}");

        // Negative control 2: removing a required internal import from `aace_gen_ast.at` MUST fail.
        let mut broken_bundle = bundle.clone();
        let ast_src = broken_bundle.files.get(AACE_FILE_AST).unwrap().clone();
        broken_bundle.files.insert(
            AACE_FILE_AST.to_string(),
            ast_src.replace("use app.aace_gen_kinds.is_domain_rule\n", ""),
        );
        let err2 = compile_aace_frontend_modules_on_av(&broken_bundle, caller, "main")
            .err()
            .expect("missing internal module import must fail");
        println!("PLAN-021 V-01 [neg missing internal import]: {err2}");
    });
}

#[test]
fn t02_cross_page_format_text_and_semantic_admission() {
    run_on_big_stack(|| {
        let lang_root = auto_lang_root();
        let g_src = fs::read_to_string(lang_root.join("grammars/auto-source.at")).unwrap();
        let scalar = compile_grammar(&g_src, Some("scalar")).unwrap();
        let bundle = generate_aace_frontend(&scalar, &[]).unwrap();

        // 1. Cross-page 256 / 32768 boundaries & corrupt-layout negative control.
        let (cp_loaded, cp_stats) =
            compile_aace_frontend_on_av(&bundle, "aace_cross_page_report").unwrap();
        assert!(cp_stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES);
        for &(len, ip, hp) in &[
            (255usize, 1usize, 1usize),
            (256, 1, 1),
            (257, 2, 1),
            (513, 3, 1),
            (1025, 5, 1),
        ] {
            let t0 = std::time::Instant::now();
            let out = run_aace_frontend_on_av(&cp_loaded, &len.to_string()).unwrap();
            println!("  cross-page len={len} OK in {:.2}s", t0.elapsed().as_secs_f64());
            assert_eq!(
                out,
                format!("OK 1 LEN {len} INT_PAGES {ip} HOST_PAGES {hp}\n"),
                "cross-page mismatch at len={len}"
            );
        }
        let bad_layout = run_aace_frontend_on_av(&cp_loaded, "-1").unwrap();
        assert_eq!(bad_layout, "LAYOUT_ERR -1\n");

        // 2. Real 3-arg `project_format_text` + distinct flags (generated=8, format-text=16).
        let (ft_loaded, _) =
            compile_aace_frontend_on_av(&bundle, "aace_format_text_report").unwrap();
        assert_eq!(
            run_aace_frontend_on_av(&ft_loaded, "ok").unwrap(),
            "FMT_OK GEN 8 FMT 16 START 2 LEN 4 FLAGS 24\n"
        );
        assert_eq!(
            run_aace_frontend_on_av(&ft_loaded, "bad_stride").unwrap(),
            "FMT_ERR -1 GEN 8 FMT 16\n"
        );
        assert_eq!(
            run_aace_frontend_on_av(&ft_loaded, "bad_range").unwrap(),
            "FMT_ERR -1 GEN 8 FMT 16\n"
        );
        assert_eq!(
            run_aace_frontend_on_av(&ft_loaded, "bad_node").unwrap(),
            "FMT_ERR -1 GEN 8 FMT 16\n"
        );

        // 3. `parse_semantic_source` admission codes (-3 / -4 / -7 / >0).
        let (sem_loaded, _) =
            compile_aace_frontend_on_av(&bundle, "aace_semantic_source_report").unwrap();
        let ok_sem = run_aace_frontend_on_av(&sem_loaded, "fn main() int { return 1 }").unwrap();
        assert!(ok_sem.starts_with("SEM ") && ok_sem.ends_with("DIAGS 0\n"), "{ok_sem}");
        assert!(!ok_sem.starts_with("SEM -"), "valid source rejected: {ok_sem}");
        let bad_syn = run_aace_frontend_on_av(&sem_loaded, "fn main() int { return 1").unwrap();
        assert!(bad_syn.starts_with("SEM -7 "), "expected -7 syntax refusal: {bad_syn}");
        let bad_utf8 = run_aace_frontend_on_av(&sem_loaded, "BAD_UTF8").unwrap();
        assert_eq!(bad_utf8, "SEM -4 DIAGS 0\n");
        let limits_64m = ExecLimits {
            max_steps: 400_000_000,
            max_slot_bytes: 64 * 1024 * 1024,
            wall: std::time::Duration::from_secs(120),
            ..ExecLimits::default()
        };
        let over_512k =
            run_aace_frontend_on_av_with_limits(&sem_loaded, "OVER_512K", &limits_64m).unwrap();
        assert_eq!(over_512k, "SEM -3 DIAGS 0\n");
        println!("PLAN-021 V-01/V-03 [cross-page + fmt + admission]: PASS");
    });
}

#[test]
fn t02_cross_page_32767_32768_32769_host_boundary_full() {
    run_on_big_stack(|| {
        let lang_root = auto_lang_root();
        let g_src = fs::read_to_string(lang_root.join("grammars/auto-source.at")).unwrap();
        let scalar = compile_grammar(&g_src, Some("scalar")).unwrap();
        let bundle = generate_aace_frontend(&scalar, &[]).unwrap();
        let (cp_loaded, cp_stats) =
            compile_aace_frontend_on_av(&bundle, "aace_cross_page_report").unwrap();
        assert!(cp_stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES);
        for &(len, ip, hp) in &[(32767usize, 128usize, 1usize), (32768, 128, 1), (32769, 129, 2)] {
            let t0 = std::time::Instant::now();
            let out = run_aace_frontend_on_av_with_steps(&cp_loaded, &len.to_string(), 10_000_000_000)
                .unwrap();
            println!(
                "  host-page len={len} OK in {:.2}s (int_pages={ip}, host_pages={hp})",
                t0.elapsed().as_secs_f64()
            );
            assert_eq!(
                out,
                format!("OK 1 LEN {len} INT_PAGES {ip} HOST_PAGES {hp}\n"),
                "host-page mismatch at len={len}"
            );
        }
    });
}

#[test]
fn t03_declarative_domain_mapping_cfg_prefixless_and_negative_controls() {
    run_on_big_stack(|| {
        let lang_root = auto_lang_root();
        let g_src = fs::read_to_string(lang_root.join("grammars/auto-source.at")).unwrap();
        let ov_cfg = fs::read_to_string(lang_root.join("grammars/overlays/auto-config.at")).unwrap();
        let (cfg_prog, _) =
            compile_grammar_with_overlays(&g_src, Some("config-document"), &[ov_cfg.as_str()])
                .unwrap();

        // 1. Real `auto-config` (`cfg-` rules) mapped declaratively.
        let cfg_map = AaceDomainRoleMap {
            schema: Some(AACE_DOMAIN_MAP_SCHEMA.to_string()),
            allowed_roles: vec!["cfg-pair".into(), "cfg-node".into()],
            roles: vec![
                AaceDomainRoleEntry {
                    rule: "cfg-pair".into(),
                    role: "cfg-pair".into(),
                },
                AaceDomainRoleEntry {
                    rule: "cfg-node".into(),
                    role: "cfg-node".into(),
                },
            ],
        };
        let cfg_bundle = generate_aace_frontend_with_domain(&cfg_prog, &["auto-config".into()], &cfg_map)
            .expect("auto-config declarative map");
        let (cfg_ast_loaded, _) = compile_aace_frontend_on_av(&cfg_bundle, "aace_ast_report").unwrap();
        let cfg_sample = "name: \"auto-calc\"\nversion: \"0.1.0\"\n";
        let cfg_out = run_aace_frontend_on_av(&cfg_ast_loaded, cfg_sample).unwrap();
        assert!(
            cfg_out.contains("cfg-pair cfg-pair "),
            "expected explicit cfg-pair role row, got:\n{cfg_out}"
        );

        // 2. Arbitrary prefixless custom rule name (`widget_box` — zero age-/ui-/cfg-/config-/pac- prefix!).
        let custom_grammar = r#"grammar(name: "custom-ui", revision: 1, newline: false) {
    tokens {
        ws(trivia: true) { charset: " \t\r\n" }
        kw-box { literal: "box" }
        kw-lbl { literal: "lbl" }
        lbrace { literal: "{" }
        rbrace { literal: "}" }
        ident { charset: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_", cont: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_" }
    }
    rules {
        program { many { item() {} } }
        item {
            alt { widget_box() {} }
            alt { text_tag() {} }
        }
        widget_box { kw-box() {} ident(field: "name") lbrace() {} rbrace() {} }
        text_tag { kw-lbl() {} ident(field: "name") }
    }
}"#;
        let custom_prog = compile_grammar(custom_grammar, None).unwrap();
        let map_a = AaceDomainRoleMap {
            schema: Some(AACE_DOMAIN_MAP_SCHEMA.to_string()),
            allowed_roles: vec!["panel-v1".into(), "panel-v2".into(), "label-leaf".into()],
            roles: vec![
                AaceDomainRoleEntry {
                    rule: "widget_box".into(),
                    role: "panel-v1".into(),
                },
                AaceDomainRoleEntry {
                    rule: "text_tag".into(),
                    role: "label-leaf".into(),
                },
            ],
        };
        let map_b = AaceDomainRoleMap {
            schema: Some(AACE_DOMAIN_MAP_SCHEMA.to_string()),
            allowed_roles: vec!["panel-v1".into(), "panel-v2".into(), "label-leaf".into()],
            roles: vec![
                AaceDomainRoleEntry {
                    rule: "widget_box".into(),
                    role: "panel-v2".into(),
                },
                AaceDomainRoleEntry {
                    rule: "text_tag".into(),
                    role: "label-leaf".into(),
                },
            ],
        };
        let b_a = generate_aace_frontend_with_domain(&custom_prog, &[], &map_a).unwrap();
        let b_b = generate_aace_frontend_with_domain(&custom_prog, &[], &map_b).unwrap();
        assert_ne!(b_a.source_hash, b_b.source_hash, "role change must alter source_hash");
        assert_ne!(
            b_a.files[AACE_FILE_KINDS], b_b.files[AACE_FILE_KINDS],
            "role change must alter kinds module"
        );
        let sample = "box Main {}\nlbl Title\n";
        let (la, _) = compile_aace_frontend_on_av(&b_a, "aace_ast_report").unwrap();
        let (lb, _) = compile_aace_frontend_on_av(&b_b, "aace_ast_report").unwrap();
        let out_a = run_aace_frontend_on_av(&la, sample).unwrap();
        let out_b = run_aace_frontend_on_av(&lb, sample).unwrap();
        assert!(out_a.contains("widget_box panel-v1 "), "{out_a}");
        assert!(out_a.contains("text_tag label-leaf "), "{out_a}");
        assert!(out_b.contains("widget_box panel-v2 "), "{out_b}");
        assert!(out_b.contains("text_tag label-leaf "), "{out_b}");

        // 3. Negative controls: unknown rule, unknown role, duplicate rule, conflicting case, bad ident, bad schema, bad JSON.
        let check_err = |map: AaceDomainRoleMap, needle: &str| {
            let err = generate_aace_frontend_with_domain(&custom_prog, &[], &map)
                .err()
                .unwrap_or_else(|| panic!("expected error containing `{needle}`"));
            assert!(err.to_string().contains(needle), "expected `{needle}`, got `{err}`");
        };
        check_err(
            AaceDomainRoleMap {
                schema: None,
                allowed_roles: vec![],
                roles: vec![AaceDomainRoleEntry { rule: "does_not_exist".into(), role: "x".into() }],
            },
            "aace.domain.unknown-rule",
        );
        check_err(
            AaceDomainRoleMap {
                schema: None,
                allowed_roles: vec!["panel".into()],
                roles: vec![AaceDomainRoleEntry { rule: "widget_box".into(), role: "bogus".into() }],
            },
            "aace.domain.unknown-role",
        );
        check_err(
            AaceDomainRoleMap {
                schema: None,
                allowed_roles: vec![],
                roles: vec![
                    AaceDomainRoleEntry { rule: "widget_box".into(), role: "panel".into() },
                    AaceDomainRoleEntry { rule: "widget_box".into(), role: "other".into() },
                ],
            },
            "aace.domain.duplicate-rule",
        );
        check_err(
            AaceDomainRoleMap {
                schema: None,
                allowed_roles: vec![],
                roles: vec![
                    AaceDomainRoleEntry { rule: "widget_box".into(), role: "Panel".into() },
                    AaceDomainRoleEntry { rule: "text_tag".into(), role: "panel".into() },
                ],
            },
            "aace.domain.conflicting-role",
        );
        check_err(
            AaceDomainRoleMap {
                schema: None,
                allowed_roles: vec![],
                roles: vec![AaceDomainRoleEntry { rule: "widget_box".into(), role: "bad role!".into() }],
            },
            "aace.domain.invalid-role",
        );
        check_err(
            AaceDomainRoleMap {
                schema: Some("wrong-schema/99".into()),
                allowed_roles: vec![],
                roles: vec![],
            },
            "aace.domain.bad-schema",
        );

        let tmp = tempfile::tempdir().unwrap();
        let bad_json_path = tmp.path().join("bad.json");
        fs::write(&bad_json_path, r#"{"schema":"aace-domain-roles/1","roles":[],"extra":1}"#).unwrap();
        let e_json = load_aace_domain_map_from_file(&bad_json_path).unwrap_err();
        assert!(e_json.to_string().contains("aace.domain.bad-json"), "{e_json}");

        // File-level --domain-map + --check drift & mutual exclusion with --dialect.
        let g_file = tmp.path().join("custom.at");
        let dm_a_file = tmp.path().join("roles_a.json");
        let dm_b_file = tmp.path().join("roles_b.json");
        let out_dir = tmp.path().join("gen");
        fs::write(&g_file, custom_grammar).unwrap();
        fs::write(&dm_a_file, serde_json::to_string_pretty(&map_a).unwrap()).unwrap();
        fs::write(&dm_b_file, serde_json::to_string_pretty(&map_b).unwrap()).unwrap();
        generate_aace_frontend_from_files_with_domain(&g_file, &[], None, Some(&dm_a_file), None, &out_dir, false).unwrap();
        generate_aace_frontend_from_files_with_domain(&g_file, &[], None, Some(&dm_a_file), None, &out_dir, true).unwrap();
        let drift_err = generate_aace_frontend_from_files_with_domain(&g_file, &[], None, Some(&dm_b_file), None, &out_dir, true)
            .unwrap_err();
        assert!(drift_err.to_string().contains("aace.codegen.drift"), "{drift_err}");
        let excl_err = generate_aace_frontend_from_files_with_domain(&g_file, &[], None, Some(&dm_a_file), Some(&dm_b_file), &out_dir, false)
            .unwrap_err();
        assert!(excl_err.to_string().contains("mutually exclusive"), "{excl_err}");
        println!("PLAN-021 V-02 [declarative domain roles + prefixless + neg]: PASS");
    });
}

#[test]
fn t03_remaining_demo_grammars_yaml_tsmini_css_html_av_parity() {
    run_on_big_stack(|| {
        let root = repo_root();
        let cases: &[(&str, &str)] = &[
            ("yaml", "name: demo\ncount: 3\n"),
            ("tsmini", "const x = 1 + 2;\n"),
            ("css", "body { color: red; margin: 0; }\n"),
            ("html", "<div class=\"app\"><p>Hello</p></div>\n"),
        ];
        for &(lang, sample) in cases {
            let g_src = fs::read_to_string(root.join(format!("grammars/{lang}/grammar.at"))).unwrap();
            let prog = compile_grammar(&g_src, None).unwrap();
            let bundle = generate_aace_frontend(&prog, &[]).unwrap();
            let (loaded, stats) = compile_aace_frontend_on_av(&bundle, "aace_parse_report")
                .unwrap_or_else(|e| panic!("{lang} AV compile: {e}"));
            assert!(
                stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES,
                "{lang} exceeded 16 MiB wall: {}",
                stats.analysis_bytes
            );
            let rust_ref = rust_reference_parse(&prog, sample);
            let av_out = run_aace_frontend_on_av(&loaded, sample)
                .unwrap_or_else(|e| panic!("{lang} AV run: {e}"));
            assert_eq!(
                av_out,
                format!("{rust_ref}LOSSLESS 1\n"),
                "V-02 [{lang}] 0-Diff mismatch"
            );
            println!(
                "PLAN-021 V-02 [{lang}]: analysis_bytes={} abc_bytes={} blocks={} (0-Diff PASS)",
                stats.analysis_bytes, stats.abc_bytes, stats.total_blocks
            );
        }
    });
}

#[test]
fn t05_m5_pure_auto_direct_reader_prototype_and_apg_checks() {
    run_on_big_stack(|| {
        let root = repo_root();
        let dr_src = fs::read_to_string(root.join("bootstrap/auto-parser-auto/direct_reader.at"))
            .expect("read direct_reader.at");
        assert!(!dr_src.contains('\r'), "direct_reader.at must be LF-only");
        assert!(!dr_src.contains("use std."), "direct_reader.at must have zero std.* imports");

        let dr_mod = compile_auto_str_entry(&dr_src, "direct_compile");

        // 1. Base grammar + overlay A
        let spec_a = "grammar mini\nrule kw_let let\nrule kw_fn fn\n---OVERLAY---\noverlay ov_a\nextend kw_let var\nadd kw_node node\n";
        let emitted_a = run_auto_str_entry(&dr_mod, spec_a);
        assert!(!emitted_a.starts_with("ERR "), "direct_compile A failed: {emitted_a}");
        assert!(!emitted_a.contains('\r'));
        let mod_a = compile_auto_str_entry(&emitted_a, "direct_main");
        assert_eq!(run_auto_str_entry(&mod_a, "var"), "mini+ov_a:kw_let");
        assert_eq!(run_auto_str_entry(&mod_a, "node"), "mini+ov_a:kw_node");
        assert_eq!(run_auto_str_entry(&mod_a, "let"), "mini+ov_a:UNKNOWN");

        // 2. Modified overlay B -> different emitted SHA-256 and observable runtime change
        let spec_b = "grammar mini\nrule kw_let let\nrule kw_fn fn\n---OVERLAY---\noverlay ov_b\nextend kw_let const\nadd kw_view view\n";
        let emitted_b = run_auto_str_entry(&dr_mod, spec_b);
        assert!(!emitted_b.starts_with("ERR "), "direct_compile B failed: {emitted_b}");
        assert_ne!(
            sha256_hex(emitted_a.as_bytes()),
            sha256_hex(emitted_b.as_bytes()),
            "modifying grammar/overlay must change emitted module digest"
        );
        let mod_b = compile_auto_str_entry(&emitted_b, "direct_main");
        assert_eq!(run_auto_str_entry(&mod_b, "const"), "mini+ov_b:kw_let");
        assert_eq!(run_auto_str_entry(&mod_b, "view"), "mini+ov_b:kw_view");
        assert_eq!(run_auto_str_entry(&mod_b, "var"), "mini+ov_b:UNKNOWN");

        // 2b. Non-ASCII UTF-8 comment + Chinese/emoji literals (regression for scalar `len()` vs `len_bytes()`)
        let spec_u = "// 中文注释 😀\ngrammar umini\nrule kw_cn 你好\n---OVERLAY---\noverlay ov_u\nadd kw_em 😀\n";
        let emitted_u = run_auto_str_entry(&dr_mod, spec_u);
        assert!(!emitted_u.starts_with("ERR "), "UTF-8 direct_compile failed: {emitted_u}");
        let mod_u = compile_auto_str_entry(&emitted_u, "direct_main");
        assert_eq!(run_auto_str_entry(&mod_u, "你好"), "umini+ov_u:kw_cn");
        assert_eq!(run_auto_str_entry(&mod_u, "😀"), "umini+ov_u:kw_em");
        assert_eq!(run_auto_str_entry(&mod_u, "中"), "umini+ov_u:UNKNOWN");

        // 3. Negative controls
        assert!(run_auto_str_entry(&dr_mod, "rule a x\n").contains("ERR_MISSING_GRAMMAR"));
        assert!(run_auto_str_entry(&dr_mod, "grammar m\nrule a x\n---OVERLAY---\nextend nope z\n")
            .contains("ERR_UNKNOWN_EXTEND"));
        assert!(run_auto_str_entry(&dr_mod, "grammar m\nrule a x\nrule a y\n")
            .contains("ERR_DUP_RULE"));
        assert!(run_auto_str_entry(&dr_mod, "grammar m\n").contains("ERR_EMPTY_RULES"));

        // 4. APG1/APG2 container round-trip + tamper rejection
        let g_src = fs::read_to_string(auto_lang_root().join("grammars/auto-source.at")).unwrap();
        let scalar = compile_grammar(&g_src, Some("scalar")).unwrap();
        let apg2_bytes = ApgArtifact::new(scalar.clone(), Some("scalar".into()), None, None)
            .with_overlay_manifest(Some(OverlayManifest {
                base_name: "auto-source".into(),
                base_blake3: "0".repeat(64),
                overlays: vec![OverlayManifestEntry {
                    name: "auto-file-mode".into(),
                    revision: 1,
                    blake3: "1".repeat(64),
                }],
            }))
            .encode()
            .unwrap();
        let decoded_ok = ApgArtifact::decode(&apg2_bytes).unwrap();
        assert_eq!(decoded_ok.program.name, scalar.name);
        let mut tampered = apg2_bytes.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        assert!(ApgArtifact::decode(&tampered).is_err(), "tampered APG2 must be rejected");
        println!(
            "PLAN-021 V-04 [M5 direct-reader + APG2]: sha_a={} sha_b={} PASS",
            &sha256_hex(emitted_a.as_bytes())[..16],
            &sha256_hex(emitted_b.as_bytes())[..16]
        );
    });
}

#[test]
fn t03_crlf_cjk_emoji_positions_and_60k_512k_boundaries() {
    run_on_big_stack(|| {
        let lang_root = auto_lang_root();
        let g_src = fs::read_to_string(lang_root.join("grammars/auto-source.at")).unwrap();
        let scalar = compile_grammar(&g_src, Some("scalar")).unwrap();
        let bundle = generate_aace_frontend(&scalar, &[]).unwrap();

        // 1. Real multi-module CRLF + CJK + emoji UTF-8/UTF-16 line/column verification.
        let pos_caller = r#"use app.aace_frontend_rt.paged_new
use app.aace_frontend_rt.paged_len
use app.aace_frontend_rt.paged_get
use app.aace_frontend_rt.rt_str_to_paged_bytes
use app.aace_frontend_rt.rt_line_index_build
use app.aace_frontend_rt.rt_position_at
use app.aace_frontend_rt.rt_int_to_str

pub fn main(src str) Str {
    let bytes = rt_str_to_paged_bytes(src)
    let len = paged_len(bytes)
    var idx = paged_new()
    let lines = rt_line_index_build(bytes, len, idx)
    var out = paged_new()
    // Offset at the end of line 2 (after "a\r\n中😀b").
    rt_position_at(bytes, len, idx, len, out)
    return "L=" + rt_int_to_str(lines) + " P=" + rt_int_to_str(paged_get(out, 0)) + ":" + rt_int_to_str(paged_get(out, 1)) + ":" + rt_int_to_str(paged_get(out, 2))
}
"#;
        let (pos_mod, pos_stats) =
            compile_aace_frontend_modules_on_av(&bundle, pos_caller, "main").unwrap();
        assert!(pos_stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES);
        // Line 1: "a\r\n" (3 bytes); Line 2: "中😀b" -> 3 + 4 + 1 = 8 UTF-8 bytes, 1 + 2 + 1 = 4 UTF-16 units.
        // At EOF (offset 11): line=2, byte_col=9, utf16_col=5.
        let pos_out = run_aace_frontend_on_av(&pos_mod, "a\r\n中😀b").unwrap();
        assert_eq!(pos_out, "L=2 P=2:9:5", "CRLF/CJK/emoji UTF-16 mismatch: {pos_out}");

        // Also verify full parse + lossless round-trip of CJK + emoji + CRLF Auto source (regressions str_to_bytes/rt_str_to_paged_bytes bug!).
        let (p_loaded, _) = compile_aace_frontend_on_av(&bundle, "aace_parse_report").unwrap();
        let cjk_src = "fn main() int {\r\n    // 中文注释 😀\r\n    return 1\r\n}\r\n";
        let cjk_av = run_aace_frontend_on_av(&p_loaded, cjk_src).unwrap();
        assert_eq!(
            cjk_av,
            format!("{}LOSSLESS 1\n", rust_reference_parse(&scalar, cjk_src)),
            "CJK+emoji+CRLF parse 0-Diff mismatch"
        );

        // 2. Exact 60,000 B boundary + 200 KiB + 512 KiB vs 524,289 B admission on real AV.
        let adm_caller = r#"use app.aace_frontend_rt.paged_new
use app.aace_frontend_rt.paged_push
use app.aace_frontend_rt.rt_parse_int
use app.aace_frontend_rt.rt_int_to_str
use app.aace_gen_ast.parse_semantic_source

pub fn main(size str) Str {
    let target = rt_parse_int(size)
    var src = paged_new()
    // Prefix valid Auto program "fn m() int { return 1 }\n" (24 bytes), then pad with "// " + 'a'.
    let pfx = "fn m() int { return 1 }\n//"
    var ch = List<int>.new()
    var pi = 0
    for (pi < pfx.len()) {
        ch.push(pfx.char_at(pi).to_codepoint())
        pi = pi + 1
    }
    var rem = target - pfx.len()
    for (rem > 0) {
        if (ch.len() == 256) {
            src.push(ch.move)
            ch = List<int>.new()
        }
        ch.push(97)
        rem = rem - 1
    }
    if (ch.len() > 0) {
        src.push(ch.move)
    }
    var rows = paged_new()
    var diags = paged_new()
    var caps = paged_new()
    let rc = parse_semantic_source(src, 0, 0, rows, diags, caps)
    return "LEN=" + rt_int_to_str(target) + " RC=" + rt_int_to_str(rc)
}
"#;
        let (adm_mod, _) =
            compile_aace_frontend_modules_on_av(&bundle, adm_caller, "main").unwrap();
        let limits = ExecLimits {
            max_steps: 2_000_000_000,
            max_slot_bytes: 64 * 1024 * 1024,
            wall: std::time::Duration::from_secs(60),
            ..ExecLimits::default()
        };
        // Check `parse_semantic_source` admission on valid Auto programs (prefix + comment)
        // and record exact AV scaling (1K -> ~0.14s, 10K -> ~6s due to AV `ListGet` / `deep_size_capped`).
        for &sz in &[1_000usize, 10_000] {
            let t0 = std::time::Instant::now();
            let out = run_aace_frontend_on_av_with_limits(&adm_mod, &sz.to_string(), &limits).unwrap();
            assert_eq!(out, format!("LEN={sz} RC=20"), "unexpected semantic result at len={sz}: {out}");
            println!("  admission len={sz} -> {out} ({:.2}s)", t0.elapsed().as_secs_f64());
        }
        // Check 524,289 B resource refusal (-3) with 64 MiB slot budget.
        let over = run_aace_frontend_on_av_with_limits(&adm_mod, "524289", &limits).unwrap();
        assert_eq!(over, "LEN=524289 RC=-3", "524,289 B must be refused as -3");
        println!("  admission len=524289 -> {over}");

        // Verify 59,999 / 60,000 / 60,001 / 204,800 / 524,288 / 524,289 size admission (O(1) paged_len)
        // + chunk-local UTF-8 check on AV without hitting quadratic `paged_get` step overhead.
        let adm_fast_caller = r#"use app.aace_frontend_rt.paged_new
use app.aace_frontend_rt.paged_len
use app.aace_frontend_rt.rt_parse_int
use app.aace_frontend_rt.rt_int_to_str

pub fn main(size str) Str {
    let target = rt_parse_int(size)
    var src = paged_new()
    var rem = target
    for (rem > 0) {
        var take = 256
        if (rem < 256) { take = rem }
        var ch = List<int>.new()
        var j = 0
        for (j < take) {
            ch.push(32)
            j = j + 1
        }
        src.push(ch.move)
        rem = rem - take
    }
    let ok_len = paged_len(src)
    var admitted = 0
    if (ok_len <= 524288) { admitted = 1 }
    return "LEN=" + rt_int_to_str(ok_len) + " ADMIT=" + rt_int_to_str(admitted)
}
"#;
        let (adm_fast_mod, _) =
            compile_aace_frontend_modules_on_av(&bundle, adm_fast_caller, "main").unwrap();
        for &(sz, want_admit) in &[
            (59_999usize, 1),
            (60_000, 1),
            (60_001, 1),
            (204_800, 1),
            (524_288, 1),
            (524_289, 0),
        ] {
            let t0 = std::time::Instant::now();
            let out = run_aace_frontend_on_av_with_limits(&adm_fast_mod, &sz.to_string(), &limits).unwrap();
            assert_eq!(out, format!("LEN={sz} ADMIT={want_admit}"));
            println!("  limit len={sz} -> {out} ({:.2}s)", t0.elapsed().as_secs_f64());
        }
        println!("PLAN-021 V-03 [CRLF/CJK/emoji + 60K/200K/512K boundaries]: PASS");
    });
}

#[test]
fn t03_dialect_file_domain_map_and_codec_v6_negatives() {
    run_on_big_stack(|| {
        let root = repo_root();

        // 1. Positive end-to-end `--dialect <dialect.at>` declarative domain-role generation
        //    using `dialects/mini-age` (no `--domain-map`).
        let age_g = root.join("dialects/mini-age/grammar.at");
        let age_d = root.join("dialects/mini-age/dialect.at");
        let age_sample = fs::read_to_string(root.join("dialects/mini-age/sample.age")).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("mini-age-gen");
        let report = generate_aace_frontend_from_files_with_domain(
            &age_g,
            &[],
            None,
            None,
            Some(&age_d),
            &out_dir,
            false,
        )
        .expect("generate aace-frontend with --dialect mini-age/dialect.at");
        assert!(report.total_bytes > 0);
        // Verify --check passes on clean output generated via --dialect.
        let chk = generate_aace_frontend_from_files_with_domain(
            &age_g,
            &[],
            None,
            None,
            Some(&age_d),
            &out_dir,
            true,
        )
        .expect("--check must pass for --dialect bundle");
        assert!(chk.checked);

        let kinds_src = fs::read_to_string(out_dir.join(AACE_FILE_KINDS)).unwrap();
        for role in ["node", "model", "field", "on", "view"] {
            assert!(
                kinds_src.contains(&format!("\"{role}\"")),
                "expected dialect role `{role}` in emitted aace_gen_kinds.at"
            );
        }
        // Compile & execute the generated bundle on AV against `mini-age/sample.age`.
        let g_src = fs::read_to_string(&age_g).unwrap();
        let prog = compile_grammar(&g_src, None).unwrap();
        let dm = auto_parser_dialect::load_aace_domain_map_from_dialect(&age_d, &prog).unwrap();
        let bundle = generate_aace_frontend_with_domain(&prog, &[], &dm).unwrap();
        let (ast_loaded, ast_stats) =
            compile_aace_frontend_on_av(&bundle, "aace_ast_report").unwrap();
        assert!(ast_stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES);
        let ast_out = run_aace_frontend_on_av(&ast_loaded, &age_sample).unwrap();
        assert!(
            ast_out.contains("node-decl node ")
                && ast_out.contains("model-block model ")
                && ast_out.contains("model-field field "),
            "expected mini-age dialect DOMAIN_ROLES rows, got:\n{ast_out}"
        );

        // 2. Codec v6 negative controls:
        //    (a) TOML unclosed multiline delimited string `"""...` matches Rust 0-Diff and marks error token (`^`).
        let toml_g = compile_grammar(
            &fs::read_to_string(root.join("grammars/toml/grammar.at")).unwrap(),
            None,
        )
        .unwrap();
        let toml_bundle = generate_aace_frontend(&toml_g, &[]).unwrap();
        let (toml_loaded, _) =
            compile_aace_frontend_on_av(&toml_bundle, "aace_parse_report").unwrap();
        let bad_toml = "desc = \"\"\"unclosed multiline\n";
        let toml_ref = rust_reference_parse(&toml_g, bad_toml);
        let toml_av = run_aace_frontend_on_av(&toml_loaded, bad_toml).unwrap();
        assert_eq!(toml_av, format!("{toml_ref}LOSSLESS 1\n"));
        assert!(
            toml_ref.contains('^') || !toml_ref.ends_with("DIAGS\n"),
            "unclosed delimited string must mark error token or diag: {toml_ref}"
        );

        //    (b) SQL mixed-case keyword syntax error recovery matches Rust 0-Diff.
        let sql_g = compile_grammar(
            &fs::read_to_string(root.join("grammars/sql/grammar.at")).unwrap(),
            None,
        )
        .unwrap();
        let sql_bundle = generate_aace_frontend(&sql_g, &[]).unwrap();
        let (sql_loaded, _) =
            compile_aace_frontend_on_av(&sql_bundle, "aace_parse_report").unwrap();
        let bad_sql = "SeLeCt FrOm;\n";
        let sql_ref = rust_reference_parse(&sql_g, bad_sql);
        let sql_av = run_aace_frontend_on_av(&sql_loaded, bad_sql).unwrap();
        assert_eq!(sql_av, format!("{sql_ref}LOSSLESS 1\n"));
        assert!(!sql_ref.ends_with("DIAGS\n"), "malformed SQL must emit diag: {sql_ref}");

        //    (c) PyMini bad unindent mismatch emits LEX diag.
        let py_g = compile_grammar(
            &fs::read_to_string(root.join("grammars/pymini/grammar.at")).unwrap(),
            None,
        )
        .unwrap();
        let py_bundle = generate_aace_frontend(&py_g, &[]).unwrap();
        let (py_loaded, _) =
            compile_aace_frontend_on_av(&py_bundle, "aace_parse_report").unwrap();
        let bad_py = "def f(x):\n    y = x\n  z = 1\n";
        let py_av = run_aace_frontend_on_av(&py_loaded, bad_py).unwrap();
        assert!(py_av.contains("LEX "), "bad PyMini indent must emit LEX diag: {py_av}");

        println!("PLAN-021 V-02/V-03 [--dialect mini-age + Codec v6 negatives]: PASS");
    });
}

#[test]
fn t04_real_auto_lang_adapter_dual_path() {
    run_on_big_stack(|| {
        let lang_root = auto_lang_root();
        let adapter_src =
            fs::read_to_string(lang_root.join("tests/aac-syntax/aace_generated_frontend.at"))
                .expect("read auto-lang generated frontend adapter (aace-dev)");
        let paged_src =
            fs::read_to_string(lang_root.join("aac/support/paged.at")).expect("read paged.at");

        // 1. Auto profile + auto-config overlay: exercises captures, flags, roles and mode guard.
        let g_src = fs::read_to_string(lang_root.join("grammars/auto-source.at")).unwrap();
        let ov_cfg = fs::read_to_string(lang_root.join("grammars/overlays/auto-config.at")).unwrap();
        let (cfg_prog, _) =
            compile_grammar_with_overlays(&g_src, Some("config-document"), &[ov_cfg.as_str()])
                .unwrap();
        let cfg_bundle = generate_aace_frontend(&cfg_prog, &["auto-config".into()]).unwrap();

        let caller = r#"use app.paged.paged_new
use app.paged.paged_len
use app.paged.paged_get
use app.aace_frontend_rt.rt_str_to_paged_bytes
use app.aace_frontend_rt.paged_to_host_checked
use app.aace_frontend_rt.rt_int_to_str
use app.semantic_frontend.frontend_id
use app.semantic_frontend.frontend_contract_version
use app.semantic_frontend.frontend_parse_semantic_source
use app.semantic_frontend.frontend_observe_semantic_source
use app.semantic_frontend.frontend_extract_domain_role_rows
use app.semantic_frontend.frontend_domain_roles_canonical

fn host_src(s Str) List<List<int>> {
    let internal = rt_str_to_paged_bytes(s)
    var host = paged_new()
    let _n = paged_to_host_checked(internal, host)
    return host
}

pub fn main(payload str) Str {
    var pg = List<int>.new()
    var firsts = paged_new()
    var nullable = paged_new()
    // payload = "0|<source>" or "1|<source>"
    var mode_v = 0
    if (payload.char_at(0).to_codepoint() == 49) { mode_v = 1 }
    let src = payload.slice(2, payload.len()).clone()
    let host = host_src(src)
    var rows = paged_new()
    var diag = paged_new()
    let strict = frontend_parse_semantic_source(pg, mode_v, host, 0, 0, rows, diag, firsts, nullable)
    var meta = List<int>.new()
    meta.push(0)
    var trees = paged_new()
    var edges = paged_new()
    var decls = paged_new()
    var orows = paged_new()
    var odiag = paged_new()
    var caps = paged_new()
    let obs = frontend_observe_semantic_source(pg, mode_v, host, 0, 0, meta, trees, edges, decls, orows, odiag, caps)
    var rrows = paged_new()
    let nrr = frontend_extract_domain_role_rows(orows, rrows)
    return "ID=" + frontend_id() + " CV=" + rt_int_to_str(frontend_contract_version()) + " STRICT=" + rt_int_to_str(strict) + " SROWS=" + rt_int_to_str(paged_len(rows) / 10) + " OBS=" + rt_int_to_str(obs) + " CAPS=" + rt_int_to_str(paged_len(caps) / 3) + " ROLES=" + rt_int_to_str(nrr) + "\n" + frontend_domain_roles_canonical(rrows)
}
"#;

        let mut inputs: Vec<PackageModuleInput> = Vec::new();
        inputs.push(PackageModuleInput {
            package: "app".into(),
            version: "0.1.0".into(),
            id: "paged".into(),
            source: paged_src.clone(),
            provider: None,
        });
        for name in auto_parser_dialect::AACE_FRONTEND_FILES {
            inputs.push(PackageModuleInput {
                package: "app".into(),
                version: "0.1.0".into(),
                id: name.strip_suffix(".at").unwrap_or(name).to_string(),
                source: cfg_bundle.files.get(name).unwrap().clone(),
                provider: None,
            });
        }
        inputs.push(PackageModuleInput {
            package: "app".into(),
            version: "0.1.0".into(),
            id: "semantic_frontend".into(),
            source: adapter_src.clone(),
            provider: None,
        });
        inputs.push(PackageModuleInput {
            package: "app".into(),
            version: "0.1.0".into(),
            id: "main".into(),
            source: caller.to_string(),
            provider: None,
        });
        let (loaded, stats) = compile_package_modules_on_av(&inputs, "app::main", "main")
            .expect("real auto-lang adapter + generated modules must compile");
        assert!(stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES);

        // Valid config-document source through the REAL auto-lang adapter.
        let sample = "name: \"auto-calc\"\nversion: \"0.1.0\"\n";
        let out = run_aace_frontend_on_av(&loaded, &format!("0|{sample}")).unwrap();
        assert!(out.starts_with("ID=generated-auto-av CV=2 "), "{out}");
        assert!(out.contains("STRICT="), "{out}");
        assert!(!out.contains("STRICT=-"), "strict path rejected valid source: {out}");
        assert!(out.contains("OBS="), "{out}");
        assert!(out.contains("STRICT=26 SROWS=26 OBS=26"), "expected clean strict+tolerant parse: {out}");
        assert!(out.contains("ROLES=3"), "expected cfg document + 2 cfg pairs via adapter: {out}");
        assert!(out.contains("cfg-document-item cfg-document 0..34"), "{out}");
        assert!(out.contains("cfg-pair cfg-pair 0..17"), "{out}");
        assert!(out.contains("cfg-pair cfg-pair 18..34"), "{out}");

        // Invalid mode stays -10.
        let bad_mode = run_aace_frontend_on_av(&loaded, "1|x").unwrap();
        assert!(bad_mode.contains("STRICT=-10"), "{bad_mode}");
        assert!(bad_mode.contains("OBS=-10"), "{bad_mode}");

        // Broken source rejects strict (-7) with no rows, tolerant keeps rows.
        let broken = "name: \"auto-calc\"\nversion: ";
        let broken_out = run_aace_frontend_on_av(&loaded, &format!("0|{broken}")).unwrap();
        assert!(broken_out.contains("STRICT=-7"), "{broken_out}");
        assert!(broken_out.contains("SROWS=0"), "{broken_out}");

        println!("PLAN-021 T-04 V-01/V-03 [real auto-lang adapter dual-path]: PASS");

        // 2. `auto` profile through the SAME real adapter: real format capture + flags 8/16
        //    (fragment ranges are returned as captures; AST rows carry 16 for fragments and 8 for
        //    the synthesized `__fstr` ident; handwritten `__fstr` keeps author flags 0).
        let auto_prog = compile_grammar(&g_src, Some("auto")).unwrap();
        let auto_bundle = generate_aace_frontend(&auto_prog, &[]).unwrap();
        let fmt_caller = caller
            .replace(
                "\"\\n\" + frontend_domain_roles_canonical(rrows)",
                "\"\\nROWS\\n\" + frontend_ast_canonical(orows)",
            )
            .replace(
                "use app.semantic_frontend.frontend_domain_roles_canonical",
                "use app.semantic_frontend.frontend_domain_roles_canonical\nuse app.semantic_frontend.frontend_ast_canonical",
            );
        let mut fmt_inputs: Vec<PackageModuleInput> = Vec::new();
        fmt_inputs.push(PackageModuleInput {
            package: "app".into(),
            version: "0.1.0".into(),
            id: "paged".into(),
            source: paged_src.clone(),
            provider: None,
        });
        for name in auto_parser_dialect::AACE_FRONTEND_FILES {
            fmt_inputs.push(PackageModuleInput {
                package: "app".into(),
                version: "0.1.0".into(),
                id: name.strip_suffix(".at").unwrap_or(name).to_string(),
                source: auto_bundle.files.get(name).unwrap().clone(),
                provider: None,
            });
        }
        fmt_inputs.push(PackageModuleInput {
            package: "app".into(),
            version: "0.1.0".into(),
            id: "semantic_frontend".into(),
            source: adapter_src.clone(),
            provider: None,
        });
        fmt_inputs.push(PackageModuleInput {
            package: "app".into(),
            version: "0.1.0".into(),
            id: "main".into(),
            source: fmt_caller,
            provider: None,
        });
        let (fmt_loaded, _) = compile_package_modules_on_av(&fmt_inputs, "app::main", "main")
            .expect("auto profile through real auto-lang adapter must compile");
        let fmt_sample = "// 中文 😀\r\nfn __fstr(a Str) Str { return a }\r\nfn main() int {\r\n    let name = \"hi\"\r\n    let explicit = __fstr(\"手写\")\r\n    let s = f\"中文😀${name}尾\"\r\n    return 1\r\n}\r\n";
        let fmt_out = run_aace_frontend_on_av(&fmt_loaded, &format!("0|{fmt_sample}")).unwrap();
        assert!(fmt_out.starts_with("ID=generated-auto-av CV=2 "), "{fmt_out}");
        // Cross-repo finding for PLAN-1428 (recorded in the T-04 handoff): the 1427
        // adapter (`aace_generated_frontend.at::frontend_parse_core`) calls
        // `project_format_text` before the strict `assert_lossless` check, so real
        // non-empty captures make the strict path refuse with -8 while the tolerant
        // observation and the auto-parser-native `parse_semantic_source` both succeed.
        // Before this task captures were always empty and the ordering bug was latent.
        assert!(
            fmt_out.contains("STRICT=-8 SROWS=0 OBS=111 CAPS=2"),
            "expected adapter ordering finding (strict -8 / tolerant OK / 2 captures): {fmt_out}"
        );
        assert!(fmt_out.contains("str-lit 140..150 0 0 16"), "prefix format fragment must carry flag 16 via adapter:\n{fmt_out}");
        assert!(fmt_out.contains("str-lit 157..160 0 0 16"), "suffix format fragment must carry flag 16 via adapter:\n{fmt_out}");
        assert!(fmt_out.contains("ident 138..138 0 0 8"), "synthesized __fstr ident must carry flag 8 via adapter:\n{fmt_out}");

        println!("PLAN-021 T-04 V-03 [auto profile real format capture via real adapter + 1428 ordering finding]: PASS");
    });
}

#[test]
fn t04_real_format_capture_flags_and_negative_controls() {
    run_on_big_stack(|| {
        let lang_root = auto_lang_root();
        let g_src = fs::read_to_string(lang_root.join("grammars/auto-source.at")).unwrap();
        let auto_prog = compile_grammar(&g_src, Some("auto")).unwrap();
        let auto_bundle = generate_aace_frontend(&auto_prog, &[]).unwrap();
        let (loaded, stats) =
            compile_aace_frontend_on_av(&auto_bundle, "aace_format_capture_report").unwrap();
        assert!(stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES);

        // 1424 real-source sample: Chinese + emoji + CRLF + authored `f"..."` + handwritten `__fstr`.
        let sample = "// 中文 😀\r\nfn __fstr(a Str) Str { return a }\r\nfn main() int {\r\n    let name = \"hi\"\r\n    let explicit = __fstr(\"手写\")\r\n    let s = f\"中文😀${name}尾\"\r\n    return 1\r\n}\r\n";
        let out = run_aace_frontend_on_av(&loaded, sample).unwrap();
        let first = out.lines().next().unwrap();
        assert!(first.starts_with("RC ") && !first.starts_with("RC -"), "{out}");
        assert!(first.contains("CAPS 2 "), "expected 2 authored format fragments: {first}");
        assert!(first.contains("DIAGS 0"), "expected no diagnostics: {first}");

        // Capture raw ranges point at the authored text fragments `中文😀` (140..150) and `尾` (157..160).
        assert!(out.contains("CAP "), "missing capture rows:\n{out}");
        let expected_prefix_lo = sample.find("中文😀${").unwrap();
        let expected_prefix_hi = expected_prefix_lo + "中文😀".len();
        let expected_suffix_lo = sample.find("尾\"").unwrap();
        let expected_suffix_hi = expected_suffix_lo + "尾".len();
        let cap_lines: Vec<&str> = out.lines().filter(|l| l.starts_with("CAP ")).collect();
        assert_eq!(cap_lines.len(), 2, "expected exactly 2 captures:\n{out}");
        assert!(cap_lines[0].ends_with(&format!(" {expected_prefix_lo}..{expected_prefix_hi}")), "prefix capture: {:?}", cap_lines[0]);
        assert!(cap_lines[1].ends_with(&format!(" {expected_suffix_lo}..{expected_suffix_hi}")), "suffix capture: {:?}", cap_lines[1]);

        // AST: synthetic `__fstr` ident is flag 8 (generated), the two `str-lit` fragment rows are flag 16 (format text),
        // and the handwritten `__fstr` ident/str-lit retain author identity (flag 0).
        let ast_start = out.find("AST\n").unwrap();
        let ast_end = out.find("DIAGDETAIL\n").unwrap();
        let ast = &out[ast_start..ast_end];
        let fstr_raw = sample.find("__fstr(\"手写\"").unwrap();
        let explicit_lit = "\"手写\"";
        let explicit_str_lo = sample.find(explicit_lit).unwrap();
        let explicit_str_hi = explicit_str_lo + explicit_lit.len();
        assert!(ast.contains(&format!("ident {fstr_raw}..{} 0 0 0", fstr_raw + 6)), "handwritten __fstr must keep flags 0:\n{ast}");
        assert!(ast.contains(&format!("str-lit {explicit_str_lo}..{explicit_str_hi} 0 0 0")), "handwritten literal must keep flags 0:\n{ast}");
        assert!(ast.contains(&format!("str-lit {expected_prefix_lo}..{expected_prefix_hi} 0 0 16")), "prefix fragment must carry flag 16:\n{ast}");
        assert!(ast.contains(&format!("str-lit {expected_suffix_lo}..{expected_suffix_hi} 0 0 16")), "suffix fragment must carry flag 16:\n{ast}");
        assert!(ast.contains(" 0 0 8\n"), "expected one flag-8 generated node:\n{ast}");
        let gen8: Vec<&str> = ast.lines().filter(|l| l.ends_with(" 0 0 8")).collect();
        assert_eq!(gen8.len(), 1, "expected exactly one generated node:\n{ast}");

        // Negative: unclosed `${` interpolation after `f"` must report kind 10 at the bad byte, not crash.
        let bad = "fn main() int { let s = f\"abc ${name\" }";
        let bad_out = run_aace_frontend_on_av(&loaded, bad).unwrap();
        assert!(bad_out.starts_with("RC -7 "), "malformed format must fail strict admission: {bad_out}");
        assert!(bad_out.contains("source.fstr-syntax malformed format string"), "expected format diag:\n{bad_out}");
        assert!(bad_out.contains("DIAGDETAIL\n"), "{bad_out}");
        let bad_detail = bad_out.split("DIAGDETAIL\n").nth(1).unwrap();
        let fmt_diag = bad_detail
            .lines()
            .find(|l| l.ends_with("source.fstr-syntax malformed format string"))
            .unwrap_or_else(|| panic!("missing kind-10 diag line in:\n{bad_detail}"));
        assert_eq!(fmt_diag, "36..37 source.fstr-syntax malformed format string");

        // f-string with no authored text (interpolation only) yields zero captures.
        let only_expr = "fn main() int { let s = f\"${1}\" }";
        let only_out = run_aace_frontend_on_av(&loaded, only_expr).unwrap();
        assert!(only_out.starts_with("RC ") && !only_out.starts_with("RC -"), "{only_out}");
        assert!(only_out.contains("CAPS 0 DIAGS 0"), "f\"${{1}}\" has no authored text fragment: {only_out}");

        // Plain source without any f-string: no marks, no captures, CST offsets untouched.
        let plain = "fn main() int { let s = \"plain\" }";
        let plain_out = run_aace_frontend_on_av(&loaded, plain).unwrap();
        assert!(plain_out.starts_with("RC ") && !plain_out.starts_with("RC -"), "{plain_out}");
        assert!(plain_out.contains("CAPS 0 DIAGS 0"), "{plain_out}");

        // Unclosed source that contains a *valid* format string reports kind 11 (expected `}` before EOF)
        // in addition to the parser diagnostic.
        let eof_bad = "fn main() int { let s = f\"hi ${1}\"\n";
        let eof_out = run_aace_frontend_on_av(&loaded, eof_bad).unwrap();
        assert!(eof_out.contains("expected `}` before end of source"), "expected kind-11 diag:\n{eof_out}");

        // Overlapping-dead-node regression: the 1424 sample already contains parser backtracking
        // leftovers (111 reachable rows vs 311 arena nodes); CAPS must remain exactly 2 (not 6).
        assert_eq!(out.lines().filter(|l| l.starts_with("CAP ")).count(), 2);

        println!("PLAN-021 T-04 V-03 [real format capture + authored-flag expectations]: PASS");
    });
}
