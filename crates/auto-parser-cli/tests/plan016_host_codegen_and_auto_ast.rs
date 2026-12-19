#[path = "generated/host_auto_mini.rs"]
mod host_auto_mini;

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use ace_core::atom_text::Span;
use auto_parser_core::{compile_grammar, ParserSession};
use auto_parser_dialect::{
    codegen_bundle_from_manifest, codegen_from_files_with_options, compile_auto_projector_entry,
    compile_dialect, compute_rust_wire_parity, emit_rust_host_crate, encode_cst_wire,
    project_cst_to_ast, run_loaded_projector_on_av, AutoCodegenMode, CodegenIr, CodegenLang,
    CodegenOptions, DialectError, RustCodegenTarget,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_auto-parser"))
}

#[test]
fn v01_host_crate_zero_dep_and_shadow_diff() {
    let root = repo_root();
    let gen_path = root.join("crates/auto-parser-cli/tests/generated/host_auto_mini.rs");
    let gen_src = fs::read_to_string(&gen_path).expect("read host_auto_mini.rs");

    assert!(
        !gen_src.contains("auto_parser_dialect"),
        "host-crate output must not reference auto_parser_dialect"
    );
    assert!(
        !gen_src.contains("auto_parser_core"),
        "host-crate output must not reference auto_parser_core"
    );

    let g_path = root.join("dialects/auto-mini/grammar.at");
    let d_path = root.join("dialects/auto-mini/dialect.at");
    let g_src = fs::read_to_string(&g_path).expect("read grammar");
    let d_src = fs::read_to_string(&d_path).expect("read dialect");
    let grammar = compile_grammar(&g_src, None).expect("compile grammar");
    let dialect = compile_dialect(&d_src, &grammar).expect("compile dialect");

    let sample = r#"
type Point {
    x: int;
    y: int;
}
enum Shape {
    Circle(int),
    Dot,
}
const BASE: int = 10;
fn main() -> int {
    let p: Point = Point(1, 2);
    mut acc: int = BASE;
    if (acc > 0) {
        acc = acc + 5;
    }
    return acc;
}
"#;
    let session = ParserSession::new(grammar.clone(), sample).expect("session");
    let rt_prog = project_cst_to_ast(&session, sample, &dialect).expect("runtime project");
    let host_prog = host_auto_mini::project_cst(
        sample,
        session.program(),
        &session.output().tree,
        session.snapshot(),
    )
    .expect("host project");

    host_auto_mini::compare_shadow_programs(&rt_prog, &host_prog)
        .expect("shadow diff must be empty for identical projections");

    // Negative control: mutate one AST item and verify ShadowDiffMismatch fires.
    let mut mutated = host_prog.clone();
    mutated.items.pop();
    let len_err = host_auto_mini::compare_shadow_programs(&rt_prog, &mutated)
        .expect_err("truncated AST must fail shadow diff");
    assert_eq!(len_err.field, "program.items.len");

    let mut mutated_item = host_prog.clone();
    if let Some(ace_core::source::ast::Item::Const(c)) = mutated_item
        .items
        .iter_mut()
        .find(|it| matches!(it, ace_core::source::ast::Item::Const(_)))
    {
        c.name.name = "TAMPERED".to_string();
    }
    let item_err = host_auto_mini::compare_shadow_programs(&rt_prog, &mutated_item)
        .expect_err("mutated item must fail shadow diff");
    assert_eq!(item_err.field, "program.item");

    // 4-tuple diagnostic shadow-diff positive and negative controls.
    let bad_src = "fn broken( { return 1; }";
    let bad_session = ParserSession::new(grammar.clone(), bad_src).expect("bad session");
    let diag = host_auto_mini::project_cst(
        bad_src,
        bad_session.program(),
        &bad_session.output().tree,
        bad_session.snapshot(),
    )
    .expect_err("broken source must emit HostDiag");
    assert!(
        host_auto_mini::compare_shadow_diags(
            Some((diag.stage, diag.code, diag.span, &diag.message)),
            Some(&diag),
        )
        .is_ok()
    );
    assert_eq!(
        host_auto_mini::compare_shadow_diags(
            Some(("wrong-stage", diag.code, diag.span, &diag.message)),
            Some(&diag),
        )
        .unwrap_err()
        .field,
        "diag.stage"
    );
    assert_eq!(
        host_auto_mini::compare_shadow_diags(
            Some((diag.stage, "wrong.code", diag.span, &diag.message)),
            Some(&diag),
        )
        .unwrap_err()
        .field,
        "diag.code"
    );
    assert_eq!(
        host_auto_mini::compare_shadow_diags(
            Some((
                diag.stage,
                diag.code,
                Span {
                    start: diag.span.start + 1,
                    end: diag.span.end + 1
                },
                &diag.message
            )),
            Some(&diag),
        )
        .unwrap_err()
        .field,
        "diag.span"
    );
    assert_eq!(
        host_auto_mini::compare_shadow_diags(
            Some((diag.stage, diag.code, diag.span, "different message")),
            Some(&diag),
        )
        .unwrap_err()
        .field,
        "diag.message"
    );

    // Verify CLI `--check` matches checked-in host_auto_mini.rs byte-for-byte.
    let out = Command::new(bin_path())
        .current_dir(&root)
        .args([
            "codegen",
            "--grammar",
            "dialects/auto-mini/grammar.at",
            "--dialect",
            "dialects/auto-mini/dialect.at",
            "--lang",
            "rust",
            "--target",
            "host-crate",
            "--emit-shadow-diff",
            "--check",
            "-o",
            "crates/auto-parser-cli/tests/generated/host_auto_mini.rs",
        ])
        .output()
        .expect("run auto-parser codegen --check");
    assert!(
        out.status.success(),
        "codegen --check failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn v02_wave1_decls_and_diag_rules_fail_closed() {
    let grammar_src = r#"
grammar(name: "wave1-test", revision: 1, newline: false, stmt-end: ["semi"], sync: ["semi", "rbrace"]) {
    tokens {
        ws(trivia: true) { charset: " \t\r\n" }
        kw-use { literal: "use" }
        kw-type { literal: "type" }
        kw-spec { literal: "spec" }
        kw-ext { literal: "ext" }
        kw-as { literal: "as" }
        at-sign { literal: "@" }
        eq { literal: "=" }
        star { literal: "*" }
        lbrace { literal: "{" }
        rbrace { literal: "}" }
        semi { literal: ";" }
        ident { charset: "a-zA-Z_", cont: "a-zA-Z0-9_" }
    }
    rules {
        program { many { ref(of: "item") } }
        item(recover: true) {
            alt { ref(of: "use-item") }
            alt { ref(of: "type-alias-item") }
            alt { ref(of: "spec-item") }
            alt { ref(of: "ext-item") }
            alt { ref(of: "attr-item") }
        }
        use-item { tok(of: "kw-use") tok(of: "ident", field: "path") opt { tok(of: "semi") } }
        type-alias-item { tok(of: "kw-type") tok(of: "ident", field: "name") tok(of: "eq") tok(of: "ident", field: "target") opt { tok(of: "semi") } }
        spec-item { tok(of: "kw-spec") tok(of: "ident", field: "name") tok(of: "lbrace") tok(of: "rbrace") }
        ext-item { tok(of: "kw-ext") tok(of: "ident", field: "target") opt { tok(of: "kw-as") tok(of: "ident", field: "spec") } tok(of: "lbrace") tok(of: "rbrace") }
        attr-item { tok(of: "at-sign") tok(of: "ident", field: "name") }
    }
}
"#;
    let grammar = compile_grammar(grammar_src, None).expect("compile wave1 grammar");

    let valid_dialect = r#"
dialect(version: 2, grammar: "wave1-test", profile: "auto") {
    wave1-decls {
        use-decl(rule: "use-item", path: "path", wildcard-token: "star")
        type-alias(rule: "type-alias-item", name: "name", type-field: "target")
        spec-decl(rule: "spec-item", name: "name")
        ext-decl(rule: "ext-item", target: "target", spec: "spec")
        decl-attr(rule: "attr-item", name: "name", targets: ["fn", "type"])
    }
    diag-rules {
        diag(on-rule: "use-item", stage: "syntax", code: "wave1.bad-use", message: "invalid use declaration")
        diag(missing-field: "name", stage: "syntax", code: "wave1.missing-name", message: "expected declaration name")
    }
}
"#;
    let dialect = compile_dialect(valid_dialect, &grammar).expect("compile valid wave1 dialect");
    let summary = dialect.check_summary();
    assert_eq!(summary.wave1_decl_count, 5);
    assert_eq!(summary.diag_rule_count, 2);

    let ir = CodegenIr::build(&grammar, &dialect, "test-hash".to_string()).expect("build ir");
    let emitted = emit_rust_host_crate(
        &ir,
        &CodegenOptions {
            rust_target: RustCodegenTarget::HostCrate,
            ast_crate: "ace_source_ast".to_string(),
            emit_shadow_diff: true,
            auto_mode: AutoCodegenMode::WireParity,
        },
    )
    .expect("emit wave1 host-crate");
    for needle in [
        "WAVE1_RULE_USE_DECL",
        "WAVE1_RULE_TYPE_ALIAS",
        "WAVE1_RULE_SPEC_DECL",
        "WAVE1_RULE_EXT_DECL",
        "WAVE1_RULE_DECL_ATTR",
        "HOST_DIAG_RULES",
        "classify_decl_kind",
        "use ace_source_ast::Span;",
        "wave1.bad-use",
        "wave1.missing-name",
    ] {
        assert!(emitted.contains(needle), "missing `{needle}` in wave1 host output");
    }
    assert!(!emitted.contains("auto_parser_dialect"));
    assert!(!emitted.contains("auto_parser_core"));

    // Fail-closed negative controls
    let neg_cases = [
        (
            "unknown rule",
            r#"dialect(version: 2, grammar: "wave1-test", profile: "auto") { wave1-decls { use-decl(rule: "no-such-rule") } }"#,
        ),
        (
            "unknown field",
            r#"dialect(version: 2, grammar: "wave1-test", profile: "auto") { wave1-decls { type-alias(rule: "type-alias-item", name: "no_such_field") } }"#,
        ),
        (
            "duplicate diag code",
            r#"dialect(version: 2, grammar: "wave1-test", profile: "auto") {
                wave1-decls { use-decl(rule: "use-item") }
                diag-rules {
                    diag(on-rule: "use-item", stage: "syntax", code: "dup.code", message: "m1")
                    diag(on-rule: "spec-item", stage: "syntax", code: "dup.code", message: "m2")
                }
            }"#,
        ),
        (
            "empty diag message",
            r#"dialect(version: 2, grammar: "wave1-test", profile: "auto") {
                wave1-decls { use-decl(rule: "use-item") }
                diag-rules {
                    diag(on-rule: "use-item", stage: "syntax", code: "bad.msg", message: "   ")
                }
            }"#,
        ),
        (
            "missing diag target",
            r#"dialect(version: 2, grammar: "wave1-test", profile: "auto") {
                wave1-decls { use-decl(rule: "use-item") }
                diag-rules {
                    diag(stage: "syntax", code: "no.target", message: "msg")
                }
            }"#,
        ),
    ];
    for (label, src) in neg_cases {
        let err = compile_dialect(src, &grammar)
            .expect_err(&format!("negative case `{label}` must fail closed"));
        assert!(
            matches!(err, DialectError::Schema(_)),
            "case `{label}` expected DialectError::Schema, got {err:?}"
        );
    }

    // Standalone diag-rules-only v2 dialect (PLAN-018 T-03 Wave 3)
    let diag_only_dialect = r#"
dialect(version: 2, grammar: "wave1-test", profile: "auto", overlay: true) {
    diag-rules {
        diag(on-rule: "spec-item", stage: "text", code: "wave3.spec.syntax", message: "invalid spec declaration")
        diag(missing-field: "name", stage: "text", code: "wave3.missing-name", message: "expected declaration name")
    }
}
"#;
    let diag_only = compile_dialect(diag_only_dialect, &grammar).expect("compile standalone diag-rules dialect");
    assert_eq!(diag_only.check_summary().diag_rule_count, 2);
    let diag_ir = CodegenIr::build(&grammar, &diag_only, "diag-hash".to_string()).expect("build diag-only ir");
    assert_eq!(diag_ir.mode_name(), "diag-rules");
    let diag_emitted = emit_rust_host_crate(
        &diag_ir,
        &CodegenOptions {
            rust_target: RustCodegenTarget::HostCrate,
            ast_crate: "ace_source_ast".to_string(),
            emit_shadow_diff: true,
            auto_mode: AutoCodegenMode::WireParity,
        },
    )
    .expect("emit diag-only host-crate");
    for needle in [
        "// mode: host-crate-diag-rules",
        "HOST_DIAG_RULES",
        "wave3.spec.syntax",
        "wave3.missing-name",
        "use ace_source_ast::Span;",
    ] {
        assert!(diag_emitted.contains(needle), "missing `{needle}` in diag-only host output");
    }
    assert!(!diag_emitted.contains("auto_parser_dialect"));
    assert!(!diag_emitted.contains("auto_parser_core"));
}

#[test]
fn v03_stage_a_auto_ast_structs_on_real_av_vm() {
    let root = repo_root();
    let tmp = tempfile::tempdir().expect("tempdir");
    let g_path = root.join("dialects/auto-mini/grammar.at");
    let base_dialect = fs::read_to_string(root.join("dialects/auto-mini/dialect.at"))
        .expect("read auto-mini dialect");
    let last_brace = base_dialect.rfind('}').expect("closing brace");
    let d_src = format!(
        "{}\n    diag-rules {{\n        diag(on-rule: \"fn-decl\", stage: \"syntax\", code: \"auto-mini.bad-fn\", message: \"invalid function declaration\")\n    }}\n}}\n",
        &base_dialect[..last_brace]
    );
    let d_path = tmp.path().join("auto_mini_diag.at");
    fs::write(&d_path, &d_src).expect("write dialect");
    let out_at = tmp.path().join("auto_ast_frontend.at");

    let report = codegen_from_files_with_options(
        &g_path,
        &[],
        None,
        &d_path,
        CodegenLang::Auto,
        &out_at,
        false,
        &CodegenOptions {
            rust_target: RustCodegenTarget::Default,
            ast_crate: "ace_core::source::ast".to_string(),
            emit_shadow_diff: false,
            auto_mode: AutoCodegenMode::AstStructs,
        },
    )
    .expect("generate Auto AST frontend");
    assert_eq!(report.mode, "auto-ast-structs");

    let auto_src = fs::read_to_string(&out_at).expect("read generated .at");
    assert!(auto_src.contains("type AutoSpan"));
    assert!(auto_src.contains("type AutoDiag"));
    assert!(auto_src.contains("type AutoProgramSummary"));

    let g_src = fs::read_to_string(&g_path).expect("read grammar");
    let grammar = compile_grammar(&g_src, None).expect("compile grammar");
    let dialect = compile_dialect(&d_src, &grammar).expect("compile dialect");

    let good_src = r#"
type Point { x: int; y: int; }
enum Color { Red, Blue, }
const BASE: int = 7;
fn helper(a: int) -> int { return a + BASE; }
fn main() -> int {
    let v: int = helper(5);
    return v;
}
"#;
    let good_sess = ParserSession::new(grammar.clone(), good_src).expect("good session");
    let good_wire = encode_cst_wire(&good_sess);
    let rust_good = compute_rust_wire_parity(&good_sess, &dialect);

    let run_entry = |src: &str, entry: &str, wire: &str| -> i32 {
        let loaded = compile_auto_projector_entry(src, entry)
            .unwrap_or_else(|e| panic!("compile entry `{entry}` failed: {e}"));
        run_loaded_projector_on_av(&loaded, wire)
            .unwrap_or_else(|e| panic!("run entry `{entry}` failed: {e}"))
    };

    assert_eq!(run_entry(&auto_src, "ast_fn_count", &good_wire), 2);
    assert_eq!(run_entry(&auto_src, "ast_record_count", &good_wire), 1);
    assert_eq!(run_entry(&auto_src, "ast_enum_count", &good_wire), 1);
    assert_eq!(run_entry(&auto_src, "ast_const_count", &good_wire), 1);
    assert!(run_entry(&auto_src, "ast_stmt_count", &good_wire) >= 3);
    assert!(run_entry(&auto_src, "ast_expr_count", &good_wire) > 0);
    assert_eq!(run_entry(&auto_src, "ast_has_diag", &good_wire), 0);
    assert_eq!(
        run_entry(&auto_src, "ast_checksum", &good_wire),
        rust_good.checksum
    );

    // Syntax-error input
    let bad_src = "fn broken( { return 1; }";
    let bad_sess = ParserSession::new(grammar.clone(), bad_src).expect("bad session");
    let bad_wire = encode_cst_wire(&bad_sess);
    let rust_bad = compute_rust_wire_parity(&bad_sess, &dialect);

    assert_eq!(run_entry(&auto_src, "ast_has_diag", &bad_wire), 1);
    assert!(run_entry(&auto_src, "ast_diag_stage", &bad_wire) >= 1);
    assert_ne!(run_entry(&auto_src, "ast_diag_code", &bad_wire), 0);
    assert_eq!(
        run_entry(&auto_src, "ast_diag_start", &bad_wire),
        rust_bad.error_start
    );
    assert_eq!(
        run_entry(&auto_src, "ast_diag_end", &bad_wire),
        rust_bad.error_end
    );

    // Negative control: mutate `fn-decl` rule ID inside generated `.at` -> checksum & fn_count must change.
    let fn_rk = dialect.fn_rule.as_ref().expect("fn_rule").rule_kind;
    let mutated_auto = auto_src.replacen(
        &format!("if kind == {fn_rk} {{ return 1 }}"),
        &format!("if kind == {} {{ return 1 }}", fn_rk + 999),
        1,
    );
    assert_ne!(mutated_auto, auto_src);
    assert_eq!(run_entry(&mutated_auto, "ast_has_diag", &good_wire), 1);
    assert_ne!(
        run_entry(&mutated_auto, "ast_checksum", &good_wire),
        rust_good.checksum
    );
}

#[test]
fn v04_codegen_bundle_determinism_and_check_tamper() {
    let root = repo_root();
    let tmp = tempfile::tempdir().expect("tempdir");
    let g_abs = root.join("dialects/auto-mini/grammar.at");
    let d_abs = root.join("dialects/auto-mini/dialect.at");
    let manifest_path = tmp.path().join("bundle.at");
    let g_rel = g_abs.display().to_string().replace('\\', "/");
    let d_rel = d_abs.display().to_string().replace('\\', "/");

    let manifest = format!(
        r#"
codegen-bundle(version: 1) {{
    module(
        name: "auto_mini_host",
        grammar: "{g_rel}",
        dialect: "{d_rel}",
        lang: "rust",
        target: "host-crate",
        ast-crate: "ace_core::source::ast",
        shadow-diff: true,
        out: "rust/auto_mini_host.rs"
    )
    module(
        name: "auto_mini_auto_ast",
        grammar: "{g_rel}",
        dialect: "{d_rel}",
        lang: "auto",
        auto-mode: "ast",
        out: "auto/auto_mini_ast.at"
    )
}}
"#
    );
    fs::write(&manifest_path, &manifest).expect("write manifest");

    let dir1 = tmp.path().join("out_ascii");
    let dir2 = tmp.path().join("测试 目录").join("plan 016");

    for dir in [&dir1, &dir2] {
        let out = Command::new(bin_path())
            .args([
                "codegen-bundle",
                "--manifest",
                &manifest_path.display().to_string(),
                "-o",
                &dir.display().to_string(),
                "--json",
            ])
            .output()
            .expect("run codegen-bundle");
        assert!(
            out.status.success(),
            "codegen-bundle failed for {}:\nstdout: {}\nstderr: {}",
            dir.display(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    for rel in [
        "rust/auto_mini_host.rs",
        "auto/auto_mini_ast.at",
        "mod.rs",
        "bundle-lock.json",
    ] {
        let b1 = fs::read(dir1.join(rel)).expect("read dir1 file");
        let b2 = fs::read(dir2.join(rel)).expect("read dir2 file");
        assert_eq!(b1, b2, "0-byte diff violated for `{rel}`");
    }

    let lock_text = fs::read_to_string(dir1.join("bundle-lock.json")).expect("read lock");
    assert!(
        !lock_text.contains(&dir1.display().to_string().replace('\\', "/"))
            && !lock_text.contains("测试 目录"),
        "bundle-lock.json must not contain absolute output paths"
    );

    // `--check` passes on untouched output
    let chk_ok = Command::new(bin_path())
        .args([
            "codegen-bundle",
            "--manifest",
            &manifest_path.display().to_string(),
            "-o",
            &dir1.display().to_string(),
            "--check",
        ])
        .output()
        .expect("run codegen-bundle --check");
    assert!(chk_ok.status.success());

    // Tamper 1 byte -> `--check` must fail without overwriting disk
    let host_file = dir1.join("rust/auto_mini_host.rs");
    let mut tampered = fs::read(&host_file).expect("read host file");
    tampered.push(b' ');
    fs::write(&host_file, &tampered).expect("write tampered");

    let chk_fail = Command::new(bin_path())
        .args([
            "codegen-bundle",
            "--manifest",
            &manifest_path.display().to_string(),
            "-o",
            &dir1.display().to_string(),
            "--check",
        ])
        .output()
        .expect("run codegen-bundle --check tampered");
    assert!(!chk_fail.status.success(), "tampered bundle must fail --check");
    assert_eq!(
        fs::read(&host_file).expect("re-read host file"),
        tampered,
        "--check must not overwrite tampered file on disk"
    );

    // Negative control: path traversal rejected fail-closed
    let bad_manifest = tmp.path().join("bad_bundle.at");
    fs::write(
        &bad_manifest,
        format!(
            r#"codegen-bundle(version: 1) {{ module(name: "esc", grammar: "{g_rel}", dialect: "{d_rel}", lang: "rust", out: "../escape.rs") }}"#
        ),
    )
    .expect("write bad manifest");
    let err = codegen_bundle_from_manifest(&bad_manifest, &dir1, false)
        .expect_err("path traversal must fail");
    assert!(
        err.to_string().contains("unsafe") || format!("{err:?}").contains("unsafe-path"),
        "expected unsafe-path error, got {err:?}"
    );
}

#[test]
fn v05_pilot_decls_host_crate_ast_crate_imports() {
    let grammar_src = r#"
grammar(name: "pilot-host-test", revision: 1, newline: false, stmt-end: ["semi"], sync: ["semi"]) {
    tokens {
        ws(trivia: true) { charset: " \t\r\n" }
        kw-tag { literal: "tag" }
        ident { charset: "a-zA-Z_", cont: "a-zA-Z0-9_" }
        semi { literal: ";" }
    }
    rules {
        program { many { ref(of: "item") } }
        item(recover: true) { alt { ref(of: "tag-item") } }
        tag-item { tok(of: "kw-tag") tok(of: "ident", field: "name") opt { tok(of: "semi") } }
    }
}
"#;
    let dialect_src = r#"
dialect(version: 2, grammar: "pilot-host-test", profile: "auto") {
    pilot-decls {
        retired-decl(
            rule: "tag-item",
            code: "source.legacy-tag-declaration",
            message: "the `tag` declaration was retired; use `enum`"
        )
    }
}
"#;
    let grammar = compile_grammar(grammar_src, None).expect("compile grammar");
    let dialect = compile_dialect(dialect_src, &grammar).expect("compile dialect");
    let ir = CodegenIr::build(&grammar, &dialect, "test-pilot-hash".to_string()).expect("build ir");

    let host_out = auto_parser_dialect::emit_rust_with_options(
        &ir,
        &CodegenOptions {
            rust_target: RustCodegenTarget::HostCrate,
            ast_crate: "ace_source_ast".to_string(),
            emit_shadow_diff: false,
            auto_mode: AutoCodegenMode::WireParity,
        },
    )
    .expect("emit pilot-decls host-crate");
    assert!(host_out.contains("// mode: pilot-decls-host-crate"));
    assert!(host_out.contains(
        "use ace_source_ast::{Diagnostic, ExternTypeItem, Ident, Item, Span, Stage, UsePyItem, UseRsItem};"
    ));
    assert!(!host_out.contains("crate::atom_text"));
    assert!(!host_out.contains("crate::source::ast"));
    assert!(!host_out.contains("auto_parser_core"));
    assert!(!host_out.contains("auto_parser_dialect"));

    // Backward-compatible default target still emits `pilot-decls` with `crate::` imports.
    let default_out = auto_parser_dialect::emit_rust_with_options(&ir, &CodegenOptions::default())
        .expect("emit pilot-decls default");
    assert!(default_out.contains("// mode: pilot-decls\n"));
    assert!(default_out.contains("use crate::atom_text::{Diagnostic, Span, Stage};"));
    assert!(default_out.contains("use crate::source::ast::{ExternTypeItem, Ident, Item, UsePyItem, UseRsItem};"));
}
