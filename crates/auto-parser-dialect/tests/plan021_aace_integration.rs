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
    generate_aace_frontend, generate_aace_frontend_from_files_with_domain,
    generate_aace_frontend_with_domain, load_aace_domain_map_from_file, run_aace_frontend_on_av,
    run_aace_frontend_on_av_with_limits, run_aace_frontend_on_av_with_steps,
    sha256_hex, AaceDomainRoleEntry, AaceDomainRoleMap, AACE_DOMAIN_MAP_SCHEMA, AACE_FILE_AST,
    AACE_FILE_KINDS, AACE_FRONTEND_CONTRACT_VERSION, AACE_HOST_PAGE_ELEMS,
    AACE_INTERNAL_PAGE_ELEMS, AACE_MAX_SOURCE_BYTES, AACE_MAX_VERIFY_ANALYSIS_BYTES,
};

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
