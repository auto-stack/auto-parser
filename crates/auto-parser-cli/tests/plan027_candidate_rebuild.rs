//! PLAN-027 V-04 CLI guards for the candidate generator: the eight locked
//! configurations are rebuilt twice through `codegen --target aace-frontend`,
//! pass a strict `--check`, reject single-byte and CRLF tampering, carry the
//! candidate identity, and CLI-written bundles run on AV.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use auto_parser_dialect::{
    compile_aace_frontend_modules_on_av, run_aace_frontend_on_av, AaceFrontendBundle, AACE_FILE_AST,
    AACE_FILE_LEXER, AACE_FILE_PARSER, AACE_FRONTEND_FILES,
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
    repo_root().parent().expect("group dir").join("auto-lang")
}

fn run_codegen(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_auto-parser"))
        .args(args)
        .output()
        .expect("spawn auto-parser");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

/// `source_hash` of each configuration under the 1428 lock (`8125b5c`). The
/// candidate folds its own generator revision into the hash, so every
/// configuration must differ from exactly this value.
const LOCKED_SOURCE_HASH: [(&str, &str); 8] = [
    ("scalar", "f0bd9c04bd7bebda586968ed2957b08c139727a36199539c77a01e9d7cb44e05"),
    ("auto", "6b2dfa5e2e64b2de6578159d7f30b3f441275566d10e73c6cd1d22b6f017911f"),
    ("auto-plain", "92871528c850ce0c038dba7ae54f6e55cad1313ae86e0d01211feec2ddcabc9e"),
    ("aac", "b8a732539a1d167b3ef8fcf1d17dd94fe5e1f8dd7ea855d7a0879f70d49c9799"),
    ("config-document", "2d81a26cb5aa9ccf8e8ef690fe8dcfc3801fe997d4c00f0af4690bc4646e5fe6"),
    ("age-h0", "a5cd0d44528f3f72f642eb7233327d91cf31fd93f615dc69071bc8e943ee2eda"),
    ("age-component", "d1eeea27844c0b12ead3011518f33aa5ca61604cd0b41f4305087a7b9b107fda"),
    ("age-package", "e14e6eedc4c013dde5452896756f1cd84bd4c88d3c4d97fbc36ddfc600161c94"),
];

/// (config, profile, overlay) of the 1428 lock.
const CONFIGS: [(&str, &str, Option<&str>); 8] = [
    ("scalar", "scalar", None),
    ("auto", "auto", Some("auto-file-mode")),
    ("auto-plain", "auto", None),
    ("aac", "aac", None),
    ("config-document", "config-document", Some("auto-config")),
    ("age-h0", "age-h0", Some("auto-age")),
    ("age-component", "age-component", Some("auto-ui-component")),
    ("age-package", "age-package", Some("auto-ui-component")),
];

fn codegen_args(lang_root: &Path, profile: &str, overlay: Option<&str>, out_dir: &Path, extra: &[&str]) -> Vec<String> {
    let mut args = vec![
        "codegen".to_string(),
        "--grammar".to_string(),
        lang_root.join("grammars/auto-source.at").to_string_lossy().into_owned(),
        "--profile".to_string(),
        profile.to_string(),
        "--target".to_string(),
        "aace-frontend".to_string(),
        "--json".to_string(),
        "-o".to_string(),
        out_dir.to_string_lossy().into_owned(),
    ];
    if let Some(name) = overlay {
        args.push("--overlay".to_string());
        args.push(lang_root.join("grammars/overlays").join(format!("{name}.at")).to_string_lossy().into_owned());
    }
    args.extend(extra.iter().map(|s| s.to_string()));
    args
}

fn run_args(args: &[String]) -> (i32, String, String) {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_codegen(&refs)
}

fn read_bundle(dir: &Path) -> Vec<(String, Vec<u8>)> {
    AACE_FRONTEND_FILES
        .iter()
        .map(|name| (name.to_string(), fs::read(dir.join(name)).unwrap()))
        .collect()
}

#[test]
fn v04_eight_configs_rebuild_twice_check_and_reject_tamper() {
    let started = std::time::Instant::now();
    let lang_root = auto_lang_root();
    let tmp = tempfile::tempdir().unwrap();
    for (config, profile, overlay) in CONFIGS {
        let (first, second) = (tmp.path().join(format!("{config}-1")), tmp.path().join(format!("{config}-2")));
        let (rc, so, se) = run_args(&codegen_args(&lang_root, profile, overlay, &first, &[]));
        assert_eq!(rc, 0, "{config}: codegen failed: {se}");
        assert!(so.contains("\"source_hash\""), "{config}: expected a JSON report:\n{so}");
        let (rc, so, se) = run_args(&codegen_args(&lang_root, profile, overlay, &second, &[]));
        assert_eq!(rc, 0, "{config}: second codegen failed: {se}");
        let (one, two) = (read_bundle(&first), read_bundle(&second));
        assert_eq!(one, two, "{config}: two runs must be byte-identical");
        assert_eq!(one.len(), 5, "{config}: five files");

        // Candidate identity: all five banners carry one `source_hash`, and it is
        // not the locked one.
        let locked = LOCKED_SOURCE_HASH.iter().find(|(c, _)| *c == config).unwrap().1;
        let mut hashes = std::collections::BTreeSet::new();
        for (name, bytes) in &one {
            let text = String::from_utf8_lossy(bytes);
            assert!(!text.contains('\r'), "{config}/{name}: LF-only");
            let banner = text.lines().nth(2).unwrap_or("");
            let hash = banner.split(" source_hash=").nth(1).unwrap_or("");
            assert!(hash.len() == 64, "{config}/{name}: banner source_hash: {banner}");
            assert_ne!(hash, locked, "{config}: candidate must not reproduce the locked hash");
            hashes.insert(hash.to_string());
        }
        assert_eq!(hashes.len(), 1, "{config}: one source_hash across the five files");
        let text = |file: &str| -> String {
            String::from_utf8(one.iter().find(|(n, _)| n == file).unwrap().1.clone()).unwrap()
        };
        let lexer = text(AACE_FILE_LEXER);
        assert!(lexer.contains("pub fn incremental_lex_diags("), "{config}: lexer diagnostic splice");
        let ast = text(AACE_FILE_AST);
        for symbol in ["fn host_publish_checked(", "fn inc_parse_header_int(", "pub fn aace_incremental_diag_report("] {
            assert!(ast.contains(symbol), "{config}: {symbol} missing from the AST module");
        }
        // The calling convention of the splice entry is unchanged.
        assert!(lexer.contains("return incremental_lex(") || lexer.contains("pub fn incremental_lex("), "{config}");

        let check = || run_args(&codegen_args(&lang_root, profile, overlay, &first, &["--json", "--check"]));
        let (rc, _, se) = check();
        assert_eq!(rc, 0, "{config}: clean --check failed: {se}");

        // Single-byte tamper of the parser module.
        let parser_path = first.join(AACE_FILE_PARSER);
        let original = fs::read(&parser_path).unwrap();
        let mut tampered = original.clone();
        let at = tampered.len() / 2;
        tampered[at] ^= 0x01;
        fs::write(&parser_path, &tampered).unwrap();
        let (rc, _, se) = check();
        assert_eq!(rc, 1, "{config}: single-byte tamper must fail --check");
        assert!(se.contains("aace.codegen.drift"), "{config}: {se}");
        assert_eq!(fs::read(&parser_path).unwrap(), tampered, "{config}: --check must not rewrite");

        // CRLF tamper of the AST module.
        fs::write(&parser_path, &original).unwrap();
        let ast_path = first.join(AACE_FILE_AST);
        let ast_original = fs::read_to_string(&ast_path).unwrap();
        fs::write(&ast_path, ast_original.replace('\n', "\r\n")).unwrap();
        let (rc, _, se) = check();
        assert_eq!(rc, 1, "{config}: CRLF tamper must fail --check");
        assert!(se.contains("aace.codegen.drift"), "{config}: {se}");

        // Restoring both files recovers a passing check.
        fs::write(&ast_path, &ast_original).unwrap();
        let (rc, _, se) = check();
        assert_eq!(rc, 0, "{config}: restored --check failed: {se}");
    }
    println!(
        "PLAN-027 V-04 [eight configs x2, --check, tamper, restore]: PASS ({:.3}s)",
        started.elapsed().as_secs_f64()
    );
}

#[test]
fn v04_cli_written_scalar_and_overlay_bundles_run_on_av() {
    let started = std::time::Instant::now();
    run_on_big_stack(move || {
        let lang_root = auto_lang_root();
        let tmp = tempfile::tempdir().unwrap();
        let mut written = |config: &str, profile: &str, overlay: Option<&str>| -> auto_parser_dialect::AaceFrontendBundle {
            let dir = tmp.path().join(config);
            let (rc, _, se) = run_args(&codegen_args(&lang_root, profile, overlay, &dir, &[]));
            assert_eq!(rc, 0, "{config}: codegen failed: {se}");
            // Identity fields are not read by the assembler; only the five files are.
            let files: std::collections::BTreeMap<String, String> = read_bundle(&dir)
                .into_iter()
                .map(|(name, bytes)| (name, String::from_utf8(bytes).unwrap()))
                .collect();
            assert_eq!(files.len(), 5);
            AaceFrontendBundle {
                grammar_name: config.to_string(),
                grammar_id: String::new(),
                codec_version: 6,
                overlays: overlay.into_iter().map(str::to_string).collect(),
                source_hash: String::new(),
                files,
            }
        };

        // scalar: the incremental entry of the CLI-written modules carries a
        // lexer error introduced by the edit.
        let scalar = written("scalar", "scalar", None);
        let caller = "use app.aace_gen_ast.aace_incremental_report\n\npub fn main(payload str) Str {\n    return aace_incremental_report(payload)\n}\n";
        let (loaded, stats) = compile_aace_frontend_modules_on_av(&scalar, caller, "main").expect("scalar CLI bundle must assemble");
        assert!(stats.analysis_bytes <= auto_parser_dialect::AACE_MAX_VERIFY_ANALYSIS_BYTES);
        let base = "fn f0() int { return 0 }\nfn f1() int { return 1 }\nfn f2() int { return 2 }\nfn f3() int { return 3 }\nfn f4() int { return 4 }\n";
        let at = base.find("fn f2() int { return ").unwrap() + "fn f2() int { return ".len();
        let payload = format!("{at}|{}|1|{}\n{base}@", at + 1, base.len());
        let out = run_aace_frontend_on_av(&loaded, &payload).expect("scalar incremental run");
        assert!(out.starts_with("MATCH 1 REUSED_DECLS ") && out.ends_with(" FALLBACK 0\n"), "lexer-error edit through CLI-written modules:\n{out}");
        assert!(!out.starts_with("MATCH 1 REUSED_DECLS 0 "), "the untouched declarations are grafted:\n{out}");
        let over = format!("0|0|0|{}\n{base}", base.len() + 1);
        assert_eq!(run_aace_frontend_on_av(&loaded, &over).unwrap(), "BAD_BOUNDS\n", "overlong field is refused, not trapped");

        // config-document + auto-config overlay: a clean parse through the
        // CLI-written modules.
        let config = written("config-document", "config-document", Some("auto-config"));
        let caller = "use app.aace_gen_ast.aace_parse_report\n\npub fn main(src str) Str {\n    return aace_parse_report(src)\n}\n";
        let (loaded, stats) = compile_aace_frontend_modules_on_av(&config, caller, "main").expect("overlay CLI bundle must assemble");
        assert!(stats.analysis_bytes <= auto_parser_dialect::AACE_MAX_VERIFY_ANALYSIS_BYTES);
        let out = run_aace_frontend_on_av(&loaded, "name: \"auto-calc\"\nversion: \"0.1.0\"\n").unwrap();
        assert!(out.ends_with("DIAGS\nLOSSLESS 1\n"), "config-document parse:\n{out}");
        println!(
            "PLAN-027 V-04 [CLI-written scalar + overlay on AV]: PASS ({:.3}s)",
            started.elapsed().as_secs_f64()
        );
    });
}

/// Run `f` on a large stack and print the wall time of the calling test.
fn run_on_big_stack<F: FnOnce() + Send + 'static>(f: F) {
    let handle = std::thread::Builder::new()
        .stack_size(32 * 1024 * 1024)
        .spawn(f)
        .expect("spawn big-stack test thread");
    handle.join().expect("big-stack test thread panicked");
}
