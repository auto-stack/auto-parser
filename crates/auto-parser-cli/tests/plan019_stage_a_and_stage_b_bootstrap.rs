use std::fs;
use std::path::PathBuf;
use std::process::Command;

use auto_parser_core::{compile_grammar, compile_grammar_with_overlays, ApgArtifact, ParserSession};
use auto_parser_dialect::{
    compile_auto_str_entry, compile_dialect, compute_rust_wire_parity, emit_auto_ast_structs,
    encode_apir1_wire, encode_cst_wire, load_bootstrap_specs_from_manifest,
    run_bootstrap_fixed_point, run_loaded_str_entry_on_av, sha256_hex,
    BootstrapInputSpec, CodegenIr,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn auto_lang_root() -> PathBuf {
    repo_root()
        .parent()
        .expect("sibling group dir")
        .join("auto-lang")
}

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_auto-parser"))
}

fn run_on_big_stack<F: FnOnce() + Send + 'static>(f: F) {
    std::thread::Builder::new()
        .stack_size(32 * 1024 * 1024)
        .spawn(f)
        .expect("spawn test thread")
        .join()
        .expect("test thread panicked");
}

#[test]
fn v01_stage_a_auto_bundle_generation_and_av_compile() {
    run_on_big_stack(|| {
        let root = repo_root();
        let manifest = root.join("bootstrap/stage-a-auto-bundle.at");
        let tmp = tempfile::tempdir().expect("tempdir");
        let out_dir = tmp.path().join("stage_a");

        let out = Command::new(bin_path())
            .args([
                "codegen-bundle",
                "--manifest",
                &manifest.display().to_string(),
                "-o",
                &out_dir.display().to_string(),
                "--json",
            ])
            .output()
            .expect("run codegen-bundle");
        assert!(
            out.status.success(),
            "codegen-bundle failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !out_dir.join("mod.rs").exists(),
            "auto-only bundle must not emit Rust mod.rs"
        );
        assert!(out_dir.join("bundle-lock.json").exists());

        // `--check` passes on untouched output.
        let chk_ok = Command::new(bin_path())
            .args([
                "codegen-bundle",
                "--manifest",
                &manifest.display().to_string(),
                "-o",
                &out_dir.display().to_string(),
                "--check",
            ])
            .output()
            .expect("run codegen-bundle --check");
        assert!(chk_ok.status.success());

        // Every generated `.at` module has zero Rust/auto-parser deps, zero abs paths,
        // and compiles through real ACE -> AV `.abc`.
        let modules = [
            "wave0_pilot.at",
            "wave1_decls.at",
            "wave3_diags.at",
            "wave4_config.at",
            "wave4_age.at",
            "wave4_ui_component.at",
            "auto_mini_ast.at",
        ];
        for file in modules {
            let src = fs::read_to_string(out_dir.join(file))
                .unwrap_or_else(|e| panic!("read {file}: {e}"));
            assert!(!src.contains('\r'), "{file} must use LF line endings");
            assert!(!src.contains("auto_parser_"), "{file} must not reference auto_parser_*");
            assert!(!src.contains("D:\\"), "{file} must not contain absolute Windows path");
            assert!(!src.contains("D:/"), "{file} must not contain absolute Windows path");
            compile_auto_str_entry(&src, "project_cst_canonical")
                .unwrap_or_else(|e| panic!("{file} failed AV compilation: {e}"));
        }

        // 1-byte tamper fails `--check` without overwriting disk.
        let target = out_dir.join("auto_mini_ast.at");
        let mut tampered = fs::read(&target).expect("read auto_mini_ast.at");
        tampered.push(b'\n');
        fs::write(&target, &tampered).expect("write tampered");
        let chk_fail = Command::new(bin_path())
            .args([
                "codegen-bundle",
                "--manifest",
                &manifest.display().to_string(),
                "-o",
                &out_dir.display().to_string(),
                "--check",
            ])
            .output()
            .expect("run codegen-bundle --check tampered");
        assert!(!chk_fail.status.success(), "tampered bundle must fail --check");
        assert_eq!(fs::read(&target).expect("re-read"), tampered);
    });
}

#[test]
fn v02_stage_a_parity_with_rust_and_ecosystem_samples() {
    run_on_big_stack(|| {
        let root = repo_root();
        let lang_root = auto_lang_root();
        let manifest = root.join("bootstrap/stage-a-auto-bundle.at");
        let tmp = tempfile::tempdir().expect("tempdir");
        let out_dir = tmp.path().join("stage_a");

        let out = Command::new(bin_path())
            .args([
                "codegen-bundle",
                "--manifest",
                &manifest.display().to_string(),
                "-o",
                &out_dir.display().to_string(),
            ])
            .output()
            .expect("run codegen-bundle");
        assert!(out.status.success());

        // 1. auto-mini positive + syntax-error 4-tuple parity with Rust wire oracle
        let mini_g = compile_grammar(
            &fs::read_to_string(root.join("dialects/auto-mini/grammar.at")).unwrap(),
            None,
        )
        .unwrap();
        let mini_d = compile_dialect(
            &fs::read_to_string(root.join("dialects/auto-mini/dialect.at")).unwrap(),
            &mini_g,
        )
        .unwrap();
        let mini_auto = fs::read_to_string(out_dir.join("auto_mini_ast.at")).unwrap();
        let mini_loaded = compile_auto_str_entry(&mini_auto, "project_cst_canonical").unwrap();

        let good_src = "type Point { x: int; y: int; }\nconst BASE: int = 7;\nfn main() -> int { return BASE; }\n";
        let good_sess = ParserSession::new(mini_g.clone(), good_src).unwrap();
        let good_wire = encode_cst_wire(&good_sess);
        let rust_good = compute_rust_wire_parity(&good_sess, &mini_d);
        let av_good = run_loaded_str_entry_on_av(&mini_loaded, &good_wire).unwrap();
        assert!(
            av_good.starts_with("OK|fn=1|rec=1|enum=0|const=1|"),
            "unexpected auto-mini OK canonical: {av_good}"
        );
        assert!(
            av_good.ends_with(&format!("|chk={}", rust_good.checksum)),
            "checksum mismatch: av={av_good} vs rust={}",
            rust_good.checksum
        );

        let bad_src = "fn broken( { return 1; }";
        let bad_sess = ParserSession::new(mini_g.clone(), bad_src).unwrap();
        let bad_wire = encode_cst_wire(&bad_sess);
        let rust_bad = compute_rust_wire_parity(&bad_sess, &mini_d);
        let av_bad = run_loaded_str_entry_on_av(&mini_loaded, &bad_wire).unwrap();
        assert!(
            av_bad.starts_with(&format!(
                "DIAG|stage=1|code=-1|span={}..{}|",
                rust_bad.error_start, rust_bad.error_end
            )),
            "unexpected auto-mini DIAG canonical: {av_bad}"
        );

        // Negative control: mutate `fn-decl` rule ID inside generated `.at` -> parity breaks.
        let fn_rk = mini_d.fn_rule.as_ref().unwrap().rule_kind;
        let mutated = mini_auto.replacen(
            &format!("if kind == {fn_rk} {{ return 1 }}"),
            &format!("if kind == {} {{ return 1 }}", fn_rk + 777),
            1,
        );
        assert_ne!(mutated, mini_auto);
        let mut_loaded = compile_auto_str_entry(&mutated, "project_cst_canonical").unwrap();
        let av_mut = run_loaded_str_entry_on_av(&mut_loaded, &good_wire).unwrap();
        assert!(
            av_mut.starts_with("DIAG|"),
            "mutated rule ID must reject previously valid input, got: {av_mut}"
        );

        // 2. AutoOS (`config-document` + `wave4_config.at`)
        let auto_src_g = fs::read_to_string(lang_root.join("grammars/auto-source.at")).unwrap();
        let cfg_ov = fs::read_to_string(lang_root.join("grammars/overlays/auto-config.at")).unwrap();
        let (cfg_g, _) =
            compile_grammar_with_overlays(&auto_src_g, Some("config-document"), &[cfg_ov.as_str()])
                .unwrap();
        let cfg_auto = fs::read_to_string(out_dir.join("wave4_config.at")).unwrap();
        let cfg_loaded = compile_auto_str_entry(&cfg_auto, "project_cst_canonical").unwrap();
        let cfg_sample = "name: \"auto-calc\"\nversion: \"0.1.0\"\n";
        let cfg_sess = ParserSession::new(cfg_g, cfg_sample).unwrap();
        let cfg_out = run_loaded_str_entry_on_av(&cfg_loaded, &encode_cst_wire(&cfg_sess)).unwrap();
        assert!(
            cfg_out.starts_with("OK|") && !cfg_out.contains("|w4=0|"),
            "wave4_config must recognize config-document domain nodes: {cfg_out}"
        );

        // 3. AGE (`age-h0` + `wave4_age.at`)
        let age_ov = fs::read_to_string(lang_root.join("grammars/overlays/auto-age.at")).unwrap();
        let (age_g, _) =
            compile_grammar_with_overlays(&auto_src_g, Some("age-h0"), &[age_ov.as_str()]).unwrap();
        let age_auto = fs::read_to_string(out_dir.join("wave4_age.at")).unwrap();
        let age_loaded = compile_auto_str_entry(&age_auto, "project_cst_canonical").unwrap();
        let age_sample = "node Counter {\n    view {\n        text \"hi\" {}\n    }\n}\n";
        let age_sess = ParserSession::new(age_g, age_sample).unwrap();
        let age_out = run_loaded_str_entry_on_av(&age_loaded, &encode_cst_wire(&age_sess)).unwrap();
        assert!(
            age_out.starts_with("OK|") && !age_out.contains("|w4=0|"),
            "wave4_age must recognize age-h0 domain nodes: {age_out}"
        );

        // 4. AutoUI (`age-component` + `wave4_ui_component.at`)
        let ui_ov =
            fs::read_to_string(lang_root.join("grammars/overlays/auto-ui-component.at")).unwrap();
        let (ui_g, _) =
            compile_grammar_with_overlays(&auto_src_g, Some("age-component"), &[ui_ov.as_str()])
                .unwrap();
        let ui_auto = fs::read_to_string(out_dir.join("wave4_ui_component.at")).unwrap();
        let ui_loaded = compile_auto_str_entry(&ui_auto, "project_cst_canonical").unwrap();
        let ui_sample = "widget App {\n    model {\n        count int = 0\n    }\n    view {\n        text \"hi\"\n    }\n}\n";
        let ui_sess = ParserSession::new(ui_g, ui_sample).unwrap();
        let ui_out = run_loaded_str_entry_on_av(&ui_loaded, &encode_cst_wire(&ui_sess)).unwrap();
        assert!(
            ui_out.starts_with("OK|") && !ui_out.contains("|w4=0|"),
            "wave4_ui_component must recognize age-component domain nodes: {ui_out}"
        );

        // 5. Wave 3 `diag-rules` lookup table present and executable on AV
        let w3_auto = fs::read_to_string(out_dir.join("wave3_diags.at")).unwrap();
        let w3_count = auto_parser_dialect::compile_and_run_auto_projector_on_av(
            &w3_auto,
            "ast_diag_rule_count",
            "0,0,0,0;",
        )
        .unwrap();
        assert!(w3_count >= 1, "wave3_diags must embed diag rules, got {w3_count}");

        // 6. Wave 0 pilot declarations (`use.rs`)
        let fm_ov =
            fs::read_to_string(lang_root.join("grammars/overlays/auto-file-mode.at")).unwrap();
        let (w0_g, _) =
            compile_grammar_with_overlays(&auto_src_g, Some("auto"), &[fm_ov.as_str()]).unwrap();
        let w0_auto = fs::read_to_string(out_dir.join("wave0_pilot.at")).unwrap();
        let w0_loaded = compile_auto_str_entry(&w0_auto, "project_cst_canonical").unwrap();
        let w0_sess = ParserSession::new(w0_g, "use.rs std\n").unwrap();
        let w0_out = run_loaded_str_entry_on_av(&w0_loaded, &encode_cst_wire(&w0_sess)).unwrap();
        assert!(
            w0_out.starts_with("OK|") && !w0_out.contains("|w0=0|"),
            "wave0_pilot must recognize use-rs-item: {w0_out}"
        );
    });
}

#[test]
fn v03_v04_stage_b_auto_parser_auto_fixed_point_and_negative_controls() {
    run_on_big_stack(|| {
        let root = repo_root();
        let auto_compiler_path = root.join("bootstrap/auto-parser-auto/auto_parser_auto.at");
        let manifest = root.join("bootstrap/stage-a-auto-bundle.at");
        let specs = load_bootstrap_specs_from_manifest(&manifest).expect("load specs");
        assert_eq!(specs.len(), 7);

        let report = run_bootstrap_fixed_point(&auto_compiler_path, &specs)
            .expect("full 7-dialect Gen1==Gen2==Gen3 fixed point");
        assert!(report.all_fixed_points_match);
        for d in &report.dialects {
            assert!(d.fixed_point_ok, "fixed point failed for {}", d.name);
            assert!(d.gen2_av_exec_ok, "Gen2 AV exec failed for {}", d.name);
            assert_eq!(d.gen1_sha256, d.gen2_sha256);
            assert_eq!(d.gen2_sha256, d.gen3_sha256);
        }

        // Also prove `.apg` container input path works end-to-end inside `auto-parser-auto`.
        let tmp = tempfile::tempdir().expect("tempdir");
        let g_src = fs::read_to_string(root.join("dialects/auto-mini/grammar.at")).unwrap();
        let g = compile_grammar(&g_src, None).unwrap();
        let apg_path = tmp.path().join("auto_mini.apg");
        ApgArtifact::new(g.clone(), None, None, None).write_to_file(&apg_path).unwrap();
        let apg_report = run_bootstrap_fixed_point(
            &auto_compiler_path,
            &[BootstrapInputSpec {
                name: "auto_mini_from_apg".to_string(),
                grammar: apg_path,
                overlays: vec![],
                profile: None,
                dialect: root.join("dialects/auto-mini/dialect.at"),
            }],
        )
        .expect("bootstrap fixed point from .apg");
        assert!(apg_report.all_fixed_points_match);

        // Negative control 1: 1-byte tamper in APIR1 `source_hash` changes SHA-256 immediately.
        let d_src = fs::read_to_string(root.join("dialects/auto-mini/dialect.at")).unwrap();
        let d = compile_dialect(&d_src, &g).unwrap();
        let ir = CodegenIr::build(&g, &d, "aaaa0000bbbb1111".to_string()).unwrap();
        let gen1 = emit_auto_ast_structs(&ir).unwrap();
        let apir = encode_apir1_wire(&ir).unwrap();
        let auto_src = fs::read_to_string(&auto_compiler_path).unwrap();
        let compiler = compile_auto_str_entry(&auto_src, "codegen_auto_frontend").unwrap();

        let tampered_apir = apir.replacen("aaaa0000bbbb1111", "baaa0000bbbb1111", 1);
        assert_ne!(tampered_apir, apir);
        let gen2_tampered = run_loaded_str_entry_on_av(&compiler, &tampered_apir).unwrap();
        assert_ne!(
            sha256_hex(gen2_tampered.as_bytes()),
            sha256_hex(gen1.as_bytes()),
            "1-byte APIR1 tamper must change output SHA-256"
        );

        // Negative control 2: pure Auto fail-closed validation rejects malformed APIR1 inputs.
        let bad_cases = [
            ("bad magic", apir.replace("APIR1|", "APIR0|")),
            ("wrong frozen version", apir.replace("|2|2|1|", "|9|2|1|")),
            ("missing END", apir.replace("END\n", "")),
            (
                "duplicate diag code",
                apir.replace(
                    "END\n",
                    "DIAG|1|1|10000|0|dup.code|msg one\nDIAG|2|1|10000|0|dup.code|msg two\nEND\n",
                ),
            ),
            (
                "empty diag message",
                apir.replace("END\n", "DIAG|1|1|10000|0|empty.msg|   \nEND\n"),
            ),
        ];
        for (label, bad_wire) in bad_cases {
            let res = run_loaded_str_entry_on_av(&compiler, &bad_wire).unwrap();
            assert!(
                res.starts_with("ERROR:"),
                "negative case `{label}` must fail closed in auto-parser-auto, got: {res}"
            );
        }

        // Confirm `bootstrap-verify` CLI writes receipt JSON without errors.
        let receipt_path = tmp.path().join("receipt.json");
        let cli_out = Command::new(bin_path())
            .args([
                "bootstrap-verify",
                "--auto-compiler",
                &auto_compiler_path.display().to_string(),
                "--manifest",
                &manifest.display().to_string(),
                "--receipt",
                &receipt_path.display().to_string(),
                "--json",
            ])
            .output()
            .expect("run bootstrap-verify CLI");
        assert!(
            cli_out.status.success(),
            "bootstrap-verify CLI failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&cli_out.stdout),
            String::from_utf8_lossy(&cli_out.stderr)
        );
        let receipt_txt = fs::read_to_string(&receipt_path).unwrap();
        assert!(receipt_txt.contains("\"all_fixed_points_match\": true"));
    });
}
