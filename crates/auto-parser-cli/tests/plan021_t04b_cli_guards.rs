//! PLAN-021 T-04b CLI guards: duplicate `--target`, silent-flag rejection,
//! strict byte `--check` (disk CRLF tamper rejected), and direct assembly of
//! CLI-written five-file bundles.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use auto_parser_dialect::{
    compile_aace_frontend_modules_on_av, generate_aace_frontend, run_aace_frontend_on_av,
    AACE_FILE_AST, AACE_FRONTEND_FILES,
};
use auto_parser_core::compile_grammar;
use ace_syntax_runtime::program::GrammarProgram;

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
        .expect("group dir")
        .join("auto-lang")
}

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_auto-parser"))
}

fn run_codegen(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(bin_path())
        .args(args)
        .output()
        .expect("spawn auto-parser");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn scalar_bundle() -> (PathBuf, auto_parser_dialect::AaceFrontendBundle, GrammarProgram) {
    let lang_root = auto_lang_root();
    let g_path = lang_root.join("grammars/auto-source.at");
    let g_src = fs::read_to_string(&g_path).unwrap();
    let scalar = compile_grammar(&g_src, Some("scalar")).unwrap();
    let bundle = generate_aace_frontend(&scalar, &[]).unwrap();
    (g_path, bundle, scalar)
}

#[test]
fn t04b_duplicate_target_and_silent_flags_are_rejected() {
    let (g_path, bundle, _) = scalar_bundle();
    let tmp = tempfile::tempdir().unwrap();
    let out_dir = tmp.path().join("gen");
    let g = g_path.to_str().unwrap();
    let o = out_dir.to_str().unwrap();

    // Duplicate `--target` (same value twice) must be rejected.
    let (rc, _so, se) = run_codegen(&["codegen", "--grammar", g, "--profile", "scalar", "--target", "aace-frontend", "--target", "aace-frontend", "-o", o]);
    assert_eq!(rc, 1, "duplicate --target must fail");
    assert!(se.contains("duplicate `--target` flag"), "unexpected stderr: {se}");

    // Duplicate `--target` with conflicting values must also be rejected.
    let (rc, _so, se) = run_codegen(&["codegen", "--grammar", g, "--profile", "scalar", "--target", "default", "--target", "aace-frontend", "-o", o]);
    assert_eq!(rc, 1, "conflicting duplicate --target must fail");
    assert!(se.contains("duplicate `--target` flag"), "unexpected stderr: {se}");

    // Silent flags on `--target aace-frontend` must be rejected, not ignored.
    for flag in [
        &["--ast-crate", "ace_core::source::ast"][..],
        &["--emit-shadow-diff"][..],
        &["--auto-mode", "ast"][..],
    ] {
        let mut args = vec!["codegen", "--grammar", g, "--profile", "scalar", "--target", "aace-frontend", "-o", o];
        args.extend_from_slice(flag);
        let (rc, _so, se) = run_codegen(&args);
        assert_eq!(rc, 1, "flag {flag:?} must be rejected for aace-frontend");
        assert!(
            se.contains("only valid for `--dialect` codegen"),
            "unexpected stderr for {flag:?}: {se}"
        );
    }

    // Sanity: clean invocation succeeds and writes all five files.
    let (rc, so, se) = run_codegen(&["codegen", "--grammar", g, "--profile", "scalar", "--target", "aace-frontend", "-o", o]);
    assert_eq!(rc, 0, "clean codegen failed:\nstdout={so}\nstderr={se}");
    for fname in AACE_FRONTEND_FILES {
        let written = fs::read_to_string(out_dir.join(fname)).unwrap();
        assert_eq!(written, *bundle.files.get(fname).unwrap(), "{fname} mismatch");
    }
}

#[test]
fn t04b_check_strict_byte_compare_rejects_disk_crlf_tamper() {
    let (g_path, _bundle, _) = scalar_bundle();
    let tmp = tempfile::tempdir().unwrap();
    let out_dir = tmp.path().join("gen");
    let g = g_path.to_str().unwrap();
    let o = out_dir.to_str().unwrap();

    let (rc, _so, se) = run_codegen(&["codegen", "--grammar", g, "--profile", "scalar", "--target", "aace-frontend", "-o", o]);
    assert_eq!(rc, 0, "initial codegen failed: {se}");

    // Clean `--check` passes.
    let (rc, _so, se) = run_codegen(&["codegen", "--grammar", g, "--profile", "scalar", "--target", "aace-frontend", "-o", o, "--check"]);
    assert_eq!(rc, 0, "clean --check failed: {se}");

    // Convert disk AST file to CRLF (same content modulo LF): strict byte
    // compare must reject this tamper without rewriting the file.
    let ast_path = out_dir.join(AACE_FILE_AST);
    let original = fs::read_to_string(&ast_path).unwrap();
    let crlf = original.replace('\n', "\r\n");
    assert_ne!(original, crlf);
    fs::write(&ast_path, &crlf).unwrap();
    let (rc, _so, se) = run_codegen(&["codegen", "--grammar", g, "--profile", "scalar", "--target", "aace-frontend", "-o", o, "--check"]);
    assert_eq!(rc, 1, "CRLF tamper must fail --check");
    assert!(se.contains("aace.codegen.drift"), "expected drift error, got: {se}");
    assert_eq!(fs::read_to_string(&ast_path).unwrap(), crlf, "--check must not modify tampered file");
}

#[test]
fn t04b_cli_written_bundle_direct_assembly_on_av() {
    let (g_path, bundle, _scalar) = scalar_bundle();
    let tmp = tempfile::tempdir().unwrap();
    let out_dir = tmp.path().join("gen");
    let g = g_path.to_str().unwrap();
    let o = out_dir.to_str().unwrap();
    let (rc, _so, se) = run_codegen(&["codegen", "--grammar", g, "--profile", "scalar", "--target", "aace-frontend", "-o", o]);
    assert_eq!(rc, 0, "codegen failed: {se}");

    // Read the five CLI-written files back into a bundle (no in-memory reuse)
    // and assemble them directly with a caller module on AV.
    let mut written = bundle.clone();
    written.files.clear();
    for fname in AACE_FRONTEND_FILES {
        let text = fs::read_to_string(out_dir.join(fname)).unwrap();
        assert!(!text.contains('\r'), "{fname} must be LF-only");
        written.files.insert(fname.to_string(), text);
    }
    let caller = r#"use app.aace_gen_ast.aace_parse_report

pub fn main(src str) Str {
    return aace_parse_report(src)
}
"#;
    let (loaded, stats) = compile_aace_frontend_modules_on_av(&written, caller, "main")
        .expect("CLI-written bundle must assemble directly");
    assert!(stats.analysis_bytes <= auto_parser_dialect::AACE_MAX_VERIFY_ANALYSIS_BYTES);
    let src = "fn main() int { return 7 }";
    let out = run_aace_frontend_on_av(&loaded, src).expect("AV run on CLI bundle");
    assert!(out.ends_with("LOSSLESS 1\n"), "expected LOSSLESS 1:\n{out}");
}
