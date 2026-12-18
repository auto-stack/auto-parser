use std::fs;
use std::path::PathBuf;

use auto_parser_core::compile_grammar;
use auto_parser_dialect::{
    check_dialect_files, compile_dialect, lower_to_hir, run_dialect_test_file,
    run_differential_oracle, DialectError,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

#[test]
fn p010_v01_profile_boundaries_and_layer_a_isolation() {
    let root = repo_root();

    // 1. Existing Phase 3A dialects stay green unchanged.
    for (g_rel, d_rel) in [
        ("grammars/pymini/grammar.at", "grammars/pymini/dialect.at"),
        ("grammars/tsmini/grammar.at", "grammars/tsmini/dialect.at"),
    ] {
        let (_g, d, s) =
            check_dialect_files(&root.join(g_rel), &root.join(d_rel), None).expect("3A dialect ok");
        assert_eq!(d.profile_kind.as_str(), "scalar-i32");
        assert_eq!(s.profile, "scalar-i32");
    }

    // 2. Layer A Cargo.toml contains zero Layer B / HIR / AV / A2X dependencies.
    let core_toml =
        fs::read_to_string(root.join("crates/auto-parser-core/Cargo.toml")).expect("read Cargo.toml");
    for forbidden in [
        "ace-core",
        "ace-lowering",
        "ace-av-core",
        "ace-a2x-core",
        "ace-a2x-rust",
        "ace-a2x-c",
        "auto-parser-dialect",
    ] {
        assert!(
            !core_toml.contains(forbidden),
            "Layer A Cargo.toml must remain free of `{forbidden}`"
        );
    }

    // 3. `scalar-i32` rejects richer profile types & clauses fail-closed.
    let ts_src = fs::read_to_string(root.join("grammars/tsmini/grammar.at")).unwrap();
    let ts_grammar = compile_grammar(&ts_src, None).unwrap();

    let scalar_with_str_type = r#"dialect(
    version: 1,
    grammar: "tsmini",
    profile: "scalar-i32",
    entry: "main",
    default-type: "int"
) {
    unwrap { rule(of: "item") rule(of: "stmt") }
    types {
        map(from: "number", to: "int")
        map(from: "string", to: "str")
    }
    rules {
        fn(rule: "fn-decl", name: "name", params: "params", body: "body")
        param-list(rule: "param-list", item-rule: "param", name: "name")
        block(rule: "block")
        return(rule: "return-stmt", value: "value")
        int-lit(token: "number")
        call-or-var(rule: "postfix-expr", ident-token: "ident", call-rule: "call-args", args-rule: "arg-list")
    }
}"#;
    let err = compile_dialect(scalar_with_str_type, &ts_grammar).unwrap_err();
    assert!(
        err.diagnostics()
            .iter()
            .any(|d| d.code == "dialect.type-outside-profile"),
        "expected dialect.type-outside-profile, got: {:?}",
        err.diagnostics()
    );

    let scalar_with_rich_clauses = r#"dialect(
    version: 1,
    grammar: "tsmini",
    profile: "scalar-i32",
    entry: "main",
    default-type: "int"
) {
    unwrap { rule(of: "item") rule(of: "stmt") }
    types {
        map(from: "number", to: "int")
    }
    rules {
        record(rule: "interface-decl", name: "name", field-rule: "field-sig", field-name: "name", field-type-rule: "type-ann", field-type-field: "type")
        fn(rule: "fn-decl", name: "name", params: "params", body: "body")
        param-list(rule: "param-list", item-rule: "param", name: "name")
        block(rule: "block")
        return(rule: "return-stmt", value: "value")
        int-lit(token: "number")
        str-lit(token: "string")
        list-lit(rule: "array-lit", items-rule: "arg-list")
        call-or-var(rule: "postfix-expr", ident-token: "ident", call-rule: "call-args", args-rule: "arg-list", member-rule: "member-access", member-token: "ident")
    }
}"#;
    let err = compile_dialect(scalar_with_rich_clauses, &ts_grammar).unwrap_err();
    let diags = err.diagnostics();
    let codes: Vec<&str> = diags.iter().map(|d| d.code.as_str()).collect();
    assert!(
        codes.contains(&"dialect.clause-outside-profile"),
        "expected dialect.clause-outside-profile, got: {codes:?}"
    );
}

#[test]
fn p010_v02_tsmini_text_record_three_backend_parity() {
    let root = repo_root();
    let (grammar, dialect, summary) = check_dialect_files(
        &root.join("grammars/tsmini/grammar.at"),
        &root.join("grammars/tsmini/dialect-text-record.at"),
        None,
    )
    .expect("tsmini text-record dialect must validate");
    assert_eq!(summary.profile, "text-record");

    let src = r#"interface Point {
    x: number;
    y: number;
}

function main(): number {
    let p: Point = Point(3, 4);
    p.x = p.x + 10;
    const label: string = "hello";
    if (label == "hello") {
        return p.x + p.y + label.len();
    }
    return 0;
}
"#;
    let diff = run_differential_oracle(&grammar, &dialect, src, "ts_tr_mod", None, true)
        .expect("3-backend differential oracle must succeed");
    assert!(diff.matched, "3 backends must match: {diff:?}");
    assert_eq!(diff.av.value_i32, Some(22));
    assert_eq!(diff.rust.value_i32, Some(22));
    let c = diff.c.as_ref().expect("C11 compiler required");
    assert_eq!(c.value_i32, Some(22));

    // Unknown field must produce HIR diagnostic pointing at line 8.
    let bad_src = r#"interface Point {
    x: number;
    y: number;
}

function main(): number {
    let p: Point = Point(1, 2);
    return p.z;
}
"#;
    let err = lower_to_hir(&grammar, &dialect, bad_src, "ts_tr_bad").unwrap_err();
    match &err {
        DialectError::Hir(diagnostics) => {
            assert!(
                diagnostics.iter().any(|d| d.line == Some(8)),
                "expected line 8 HIR diagnostic, got: {diagnostics:?}"
            );
        }
        other => panic!("expected HIR diagnostic error, got: {other:?}"),
    }
}

#[test]
fn p010_v03_collections_three_backend_parity() {
    let root = repo_root();

    // 1. pymini collections (`list-lit` + `for-in`).
    let (py_g, py_d, _) = check_dialect_files(
        &root.join("grammars/pymini/grammar.at"),
        &root.join("grammars/pymini/dialect-collections.at"),
        None,
    )
    .expect("pymini collections dialect");
    let py_src = r#"def main():
    xs = [10, 20, 30, 40]
    total = 0
    for x in xs:
        total = total + x
    return total
"#;
    let py_diff = run_differential_oracle(&py_g, &py_d, py_src, "py_coll_mod", None, true)
        .expect("pymini collections oracle");
    assert!(py_diff.matched, "pymini collections mismatch: {py_diff:?}");
    assert_eq!(py_diff.av.value_i32, Some(100));

    // 2. tsmini collections (`array-lit` + `.push()` + `.len()`).
    let (ts_g, ts_d, _) = check_dialect_files(
        &root.join("grammars/tsmini/grammar.at"),
        &root.join("grammars/tsmini/dialect-collections.at"),
        None,
    )
    .expect("tsmini collections dialect");
    let ts_src = r#"function main(): number {
    let xs = [10, 20, 30];
    xs.push(40);
    return xs.len() * 10;
}
"#;
    let ts_diff = run_differential_oracle(&ts_g, &ts_d, ts_src, "ts_coll_mod", None, true)
        .expect("tsmini collections oracle");
    assert!(ts_diff.matched, "tsmini collections mismatch: {ts_diff:?}");
    assert_eq!(ts_diff.av.value_i32, Some(40));
}

#[test]
fn p010_v04_div_by_zero_trap_parity_and_all_dtest_suites() {
    let root = repo_root();

    // 1. Direct DivByZero 3-backend differential check.
    let (py_g, py_d, _) = check_dialect_files(
        &root.join("grammars/pymini/grammar.at"),
        &root.join("grammars/pymini/dialect.at"),
        None,
    )
    .unwrap();
    let trap_src = r#"def div_by(a, b):
    return a / b

def main():
    return div_by(42, 0)
"#;
    let trap_diff = run_differential_oracle(&py_g, &py_d, trap_src, "trap_mod", None, true)
        .expect("DivByZero differential oracle must succeed");
    assert!(trap_diff.matched, "trap mismatch: {trap_diff:?}");
    assert_eq!(trap_diff.av.trap.as_deref(), Some("DivByZero"));
    assert_eq!(trap_diff.rust.trap.as_deref(), Some("DivByZero"));
    assert_eq!(
        trap_diff.c.as_ref().and_then(|c| c.trap.as_deref()),
        Some("DivByZero")
    );

    // 2. Run all 5 declarative `.dtest` suites with `--diff --require-c`.
    let suites = [
        (
            "grammars/pymini/grammar.at",
            "grammars/pymini/dialect.at",
            "grammars/pymini/dialect-tests/scalar.dtest",
        ),
        (
            "grammars/pymini/grammar.at",
            "grammars/pymini/dialect-collections.at",
            "grammars/pymini/dialect-tests/collections.dtest",
        ),
        (
            "grammars/tsmini/grammar.at",
            "grammars/tsmini/dialect.at",
            "grammars/tsmini/dialect-tests/scalar.dtest",
        ),
        (
            "grammars/tsmini/grammar.at",
            "grammars/tsmini/dialect-text-record.at",
            "grammars/tsmini/dialect-tests/text-record.dtest",
        ),
        (
            "grammars/tsmini/grammar.at",
            "grammars/tsmini/dialect-collections.at",
            "grammars/tsmini/dialect-tests/collections.dtest",
        ),
    ];

    for (g_rel, d_rel, t_rel) in suites {
        let (g, d, _) = check_dialect_files(&root.join(g_rel), &root.join(d_rel), None).unwrap();
        let summary = run_dialect_test_file(&root.join(t_rel), &g, &d, true, true)
            .unwrap_or_else(|e| panic!("failed running {t_rel}: {e}"));
        assert_eq!(
            summary.failed, 0,
            "{t_rel} had failures: {:#?}",
            summary.cases
        );
        assert!(summary.passed >= 2, "{t_rel} too few cases: {summary:?}");
    }
}
