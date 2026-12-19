use std::fs;
use std::path::PathBuf;

use ace_av_core::mir::MirInstr;
use ace_av_core::{decode_abc, encode_abc};
use auto_parser_core::compile_grammar;
use auto_parser_dialect::{
    check_dialect_files, compile_cte_plugin_abc, compile_dialect, lower_to_hir_with_options,
    run_av_with_options, run_dialect_test_file, run_differential_oracle_with_options, DialectError,
    OracleOptions, PluginOverrides,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn load_pack(rel: &str) -> (PathBuf, ace_syntax_runtime::program::GrammarProgram, auto_parser_dialect::DialectProgram) {
    let dir = repo_root().join(rel);
    let g_src = fs::read_to_string(dir.join("grammar.at")).expect("read grammar.at");
    let d_src = fs::read_to_string(dir.join("dialect.at")).expect("read dialect.at");
    let g = compile_grammar(&g_src, None).expect("compile grammar");
    let d = compile_dialect(&d_src, &g).expect("compile dialect");
    (dir, g, d)
}

#[test]
fn p012_v01_v1_compat_regression() {
    let root = repo_root();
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
        let (g, d, summary) =
            check_dialect_files(&root.join(g_rel), &root.join(d_rel), None).expect("v1 check ok");
        assert_eq!(summary.dialect_version, 1);
        let report =
            run_dialect_test_file(&root.join(t_rel), &g, &d, false, false).expect("dtest ok");
        assert_eq!(
            report.failed, 0,
            "v1 suite `{t_rel}` had failures: {:#?}",
            report.cases
        );
        assert!(report.passed > 0, "v1 suite `{t_rel}` ran zero cases");
    }

    let core_toml =
        fs::read_to_string(root.join("crates/auto-parser-core/Cargo.toml")).expect("read Cargo.toml");
    for forbidden in [
        "ace-core",
        "ace-lowering",
        "ace-av-core",
        "ace-a2x-core",
        "ace-a2x-rust",
        "ace-a2x-c",
        "ace-a2x-python",
        "ace-native",
        "auto-parser-dialect",
    ] {
        assert!(
            !core_toml.contains(forbidden),
            "Layer A auto-parser-core/Cargo.toml must not depend on `{forbidden}`"
        );
    }
}

#[test]
fn p012_v02_auto_lane_features() {
    let (_dir, g, d) = load_pack("dialects/auto-mini");

    let cases: &[(&str, &str, Option<i32>)] = &[
        (
            "wide_i64_and_f64",
            r#"
fn main() -> int {
    let big: i64 = 100i64;
    let ratio: f64 = 3.5;
    if (big == 100i64 && ratio > 3.0) {
        return 1;
    }
    return 0;
}
"#,
            Some(1),
        ),
        (
            "array_index_and_assign",
            r#"
fn main() -> int {
    mut xs: [3]int = [10, 20, 30];
    xs[1] = 25;
    return xs[0] + xs[1] + xs[2];
}
"#,
            Some(65),
        ),
        (
            "enum_and_is_match",
            r#"
enum Shape {
    Unit,
    Sized(int)
}

fn score(s: Shape) -> int {
    is s {
        Shape.Unit => 5,
        Shape.Sized(n) => n * 2,
    }
}

fn main() -> int {
    return score(Shape.Sized(11)) + score(Shape.Unit);
}
"#,
            Some(27),
        ),
        (
            "closure_non_capturing_and_capturing",
            r#"
fn main() -> int {
    let base: int = 10;
    let add_base = |x: int| -> int => x + base;
    let dbl = |x: int| -> int => x * 2;
    return add_base(dbl(6));
}
"#,
            Some(22),
        ),
        (
            "try_catch_and_propagate",
            r#"
fn may_fail(flag: bool) -> ?int {
    if (flag) {
        return None;
    }
    return Some(7);
}

fn main() -> int {
    mut out: int = 0;
    try {
        out = may_fail(false).?(99) + may_fail(true).?(99);
    } catch (e) {
        out = -1;
    }
    return out;
}
"#,
            Some(106),
        ),
    ];

    for &(name, src, expect_i32) in cases {
        let hir = lower_to_hir_with_options(&g, &d, src, &format!("auto_mini/{name}.am"), None, None)
            .unwrap_or_else(|e| panic!("V-02 case `{name}` failed lower_to_hir: {e}"));
        let _ = hir;
        let av = run_av_with_options(&g, &d, src, &format!("auto_mini/{name}.am"), Some("main"), None, None, None)
            .unwrap_or_else(|e| panic!("V-02 case `{name}` failed run_av: {e}"));
        assert_eq!(av.status, "ok", "V-02 `{name}` status: {av:?}");
        if let Some(expected) = expect_i32 {
            assert_eq!(av.value_i32, Some(expected), "V-02 `{name}` value: {av:?}");
        }
    }

    // Negative control: ill-typed Auto code rejected by verify_auto_language with line pointing to user source.
    let bad_src = "// line 1\n// line 2\nfn main() -> int {\n    return \"not-an-int\";\n}\n";
    let err = lower_to_hir_with_options(&g, &d, bad_src, "auto_mini/bad.am", None, None)
        .expect_err("ill-typed Auto code must fail verify_auto_language");
    match err {
        DialectError::Hir(diags) => {
            assert!(!diags.is_empty(), "expected non-empty HIR diagnostics");
            let line = diags[0].line.unwrap_or(0);
            assert!(
                line >= 3,
                "expected diagnostic line >= 3, got {line}: {diags:?}"
            );
        }
        other => panic!("expected DialectError::Hir, got {other}"),
    }
}

#[test]
fn p012_v03_domain_mini_age() {
    let (dir, g, d) = load_pack("dialects/mini-age");
    let src = fs::read_to_string(dir.join("sample.age")).expect("read sample.age");

    let hir = lower_to_hir_with_options(&g, &d, &src, "mini_age/sample.age", Some(&dir), None)
        .expect("mini-age lower_to_hir");
    assert_eq!(hir.domain_rows.len(), 1);
    let node_row = &hir.domain_rows[0];
    assert_eq!(node_row.role, "node");
    assert_eq!(node_row.name.as_deref(), Some("Counter"));
    let slice = &src[node_row.start as usize..node_row.end as usize];
    assert!(slice.starts_with("node Counter"), "unexpected span slice: {slice}");

    // Verify child roles (`model`, `on`, `view`) and resolved binding on `view`.
    let roles: Vec<&str> = node_row.children.iter().map(|c| c.role.as_str()).collect();
    assert!(roles.contains(&"model"), "missing model row: {roles:?}");
    assert!(roles.contains(&"on"), "missing on row: {roles:?}");
    assert!(roles.contains(&"view"), "missing view row: {roles:?}");
    let view_row = node_row.children.iter().find(|c| c.role == "view").unwrap();
    assert!(
        !view_row.bindings.is_empty(),
        "expected view row to carry generated hidden_fn binding"
    );
    assert_eq!(view_row.bindings[0].hidden_fn, "__age_eval_0");

    // AV == A2R parity on event evaluation (Counter_on_inc(10, 5)=15 + __age_eval_0(10)=20 => 35).
    let diff = run_differential_oracle_with_options(
        &g,
        &d,
        &src,
        "mini_age/sample.age",
        Some("main"),
        OracleOptions {
            dialect_base_dir: Some(&dir),
            ..OracleOptions::default()
        },
    )
    .expect("mini-age oracle");
    assert!(diff.matched, "mini-age diff mismatch: {diff:#?}");
    assert_eq!(diff.av.value_i32, Some(35));
    assert_eq!(diff.rust.value_i32, Some(35));
}

#[test]
fn p012_v03_domain_mini_pac() {
    let (dir, g, d) = load_pack("dialects/mini-pac");
    let src = fs::read_to_string(dir.join("sample.pac")).expect("read sample.pac");

    let hir = lower_to_hir_with_options(&g, &d, &src, "mini_pac/sample.pac", Some(&dir), None)
        .expect("mini-pac lower_to_hir");
    assert_eq!(hir.domain_rows.len(), 1);
    let pkg = &hir.domain_rows[0];
    assert_eq!(pkg.role, "package");
    assert_eq!(pkg.name.as_deref(), Some("demo"));
    assert_eq!(pkg.children.len(), 2);
    assert_eq!(pkg.children[0].role, "entry");
    assert_eq!(pkg.children[0].name.as_deref(), Some("port"));
    assert_eq!(pkg.children[0].bindings[0].hidden_fn, "__pac_eval_0");
    assert_eq!(pkg.children[1].name.as_deref(), Some("version"));

    let diff = run_differential_oracle_with_options(
        &g,
        &d,
        &src,
        "mini_pac/sample.pac",
        Some("__pac_eval_0"),
        OracleOptions {
            dialect_base_dir: Some(&dir),
            ..OracleOptions::default()
        },
    )
    .expect("mini-pac oracle");
    assert!(diff.matched, "mini-pac diff mismatch: {diff:#?}");
    assert_eq!(diff.av.value_i32, Some(8080));
    assert_eq!(diff.rust.value_i32, Some(8080));
}

#[test]
fn p012_v03_domain_mini_cte() {
    let (dir, g, d) = load_pack("dialects/mini-cte");
    let plugin_src = fs::read_to_string(dir.join("plugin_src.at")).expect("read plugin_src.at");
    let abc_bytes = compile_cte_plugin_abc(&plugin_src, "lower_dialect")
        .expect("compile mini-cte plugin_src.at to .abc");

    // Persist compiled lower.abc when absent so CLI tests can also load it directly from disk.
    let abc_path = dir.join("lower.abc");
    if !abc_path.exists() {
        fs::write(&abc_path, &abc_bytes).expect("write lower.abc");
    }

    let mut overrides = PluginOverrides::new();
    overrides.insert("lower.abc".to_string(), abc_bytes);

    let src = fs::read_to_string(dir.join("sample.cte")).expect("read sample.cte");
    let hir = lower_to_hir_with_options(
        &g,
        &d,
        &src,
        "mini_cte/sample.cte",
        Some(&dir),
        Some(&overrides),
    )
    .expect("mini-cte lower_to_hir");
    assert_eq!(hir.domain_rows.len(), 1);
    assert_eq!(hir.domain_rows[0].role, "calc");
    assert_eq!(hir.domain_rows[0].name.as_deref(), Some("answer"));
    assert_eq!(hir.domain_rows[0].spelling.as_deref(), Some("42"));

    let diff = run_differential_oracle_with_options(
        &g,
        &d,
        &src,
        "mini_cte/sample.cte",
        Some("main"),
        OracleOptions {
            dialect_base_dir: Some(&dir),
            plugin_overrides: Some(&overrides),
            ..OracleOptions::default()
        },
    )
    .expect("mini-cte oracle");
    assert!(diff.matched, "mini-cte diff mismatch: {diff:#?}");
    assert_eq!(diff.av.value_i32, Some(42));
    assert_eq!(diff.rust.value_i32, Some(42));
}

#[test]
fn p012_v04_cte_fail_closed_controls() {
    let (dir, g, d) = load_pack("dialects/mini-cte");
    let src = fs::read_to_string(dir.join("sample.cte")).expect("read sample.cte");
    let plugin_src = fs::read_to_string(dir.join("plugin_src.at")).expect("read plugin_src.at");
    let valid_abc = compile_cte_plugin_abc(&plugin_src, "lower_dialect")
        .expect("compile valid CTE plugin");

    // 1. 1-byte tamper -> `dialect.cte.bad-abc`.
    let mut tampered = valid_abc.clone();
    let mid = tampered.len() / 2;
    tampered[mid] ^= 0xFF;
    let mut ov = PluginOverrides::new();
    ov.insert("lower.abc".to_string(), tampered);
    let err = lower_to_hir_with_options(&g, &d, &src, "mini_cte/tamper.cte", Some(&dir), Some(&ov))
        .expect_err("tampered .abc must be rejected");
    let rendered = err.to_string();
    assert!(
        rendered.contains("dialect.cte.bad-abc"),
        "expected dialect.cte.bad-abc, got: {rendered}"
    );

    // 2. Over-fuel infinite loop -> `dialect.cte.fuel-exceeded`.
    let loop_plugin = r#"
fn lower_dialect(input str) Str {
    var i = 0
    while i >= 0 {
        i = i + 1
    }
    let out str = "fn main() int { return 0 }"
    return out.clone()
}
"#;
    let loop_abc =
        compile_cte_plugin_abc(loop_plugin, "lower_dialect").expect("compile loop plugin");
    let mut ov = PluginOverrides::new();
    ov.insert("lower.abc".to_string(), loop_abc);
    let err = lower_to_hir_with_options(&g, &d, &src, "mini_cte/loop.cte", Some(&dir), Some(&ov))
        .expect_err("infinite loop plugin must be rejected");
    let rendered = err.to_string();
    assert!(
        rendered.contains("dialect.cte.fuel-exceeded"),
        "expected dialect.cte.fuel-exceeded, got: {rendered}"
    );

    // 3a. Unauthorized capability -> `dialect.cte.unauthorized-capability`.
    let mut bad_cap = decode_abc(&valid_abc).expect("decode valid abc");
    bad_cap.module.capabilities.push("hir.test.trace.v1".to_string());
    let bad_cap_abc = encode_abc(&bad_cap.module)
        .expect("re-encode bad_cap")
        .to_flat();
    let mut ov = PluginOverrides::new();
    ov.insert("lower.abc".to_string(), bad_cap_abc);
    let err = lower_to_hir_with_options(&g, &d, &src, "mini_cte/badcap.cte", Some(&dir), Some(&ov))
        .expect_err("unauthorized capability must be rejected");
    assert!(
        err.to_string().contains("dialect.cte.unauthorized-capability"),
        "expected unauthorized-capability, got: {err}"
    );

    // 3b. Forbidden PlatformCall instruction -> rejected at admission (never executes).
    let mut bad_host = decode_abc(&valid_abc).expect("decode valid abc");
    let target_block = &mut bad_host.module.funcs[0].blocks[0];
    target_block.instrs.push(MirInstr::PlatformCall {
        dst: 0,
        host: 0,
        args: Vec::new(),
    });
    let bad_host_abc = encode_abc(&bad_host.module)
        .expect("re-encode bad_host")
        .to_flat();
    let mut ov = PluginOverrides::new();
    ov.insert("lower.abc".to_string(), bad_host_abc);
    let err =
        lower_to_hir_with_options(&g, &d, &src, "mini_cte/badhost.cte", Some(&dir), Some(&ov))
            .expect_err("PlatformCall must be rejected");
    let rendered = err.to_string();
    assert!(
        rendered.contains("dialect.cte.unauthorized-host-call")
            || rendered.contains("dialect.cte.bad-abc"),
        "expected unauthorized-host-call or bad-abc admission rejection, got: {rendered}"
    );

    // 4. Plugin emitting ill-typed Auto code -> verify_auto_language rejects with line == 3 (user calc line).
    let ill_plugin = r#"
fn lower_dialect(input str) Str {
    let out str = "fn main() int { return \"bad\" }"
    return out.clone()
}
"#;
    let ill_abc =
        compile_cte_plugin_abc(ill_plugin, "lower_dialect").expect("compile ill-typed plugin");
    let mut ov = PluginOverrides::new();
    ov.insert("lower.abc".to_string(), ill_abc);
    let err = lower_to_hir_with_options(&g, &d, &src, "mini_cte/ill.cte", Some(&dir), Some(&ov))
        .expect_err("ill-typed plugin output must fail verify_auto_language");
    match err {
        DialectError::Hir(diags) => {
            assert!(!diags.is_empty(), "expected HIR diagnostics");
            assert_eq!(
                diags[0].line,
                Some(3),
                "expected error line remapped to user calc line 3, got: {diags:?}"
            );
        }
        other => panic!("expected DialectError::Hir, got {other}"),
    }

    // 5. Valid plugin still succeeds cleanly afterward.
    let mut ov = PluginOverrides::new();
    ov.insert("lower.abc".to_string(), valid_abc);
    let ok = lower_to_hir_with_options(&g, &d, &src, "mini_cte/ok.cte", Some(&dir), Some(&ov))
        .expect("valid plugin must still succeed after negative controls");
    assert_eq!(ok.domain_rows.len(), 1);
}

#[test]
fn p012_v05_four_way_differential_oracle() {
    let (_dir, g, d) = load_pack("dialects/auto-mini");

    let ok_src = r#"
fn add_two(a: int, b: int) -> int {
    return a + b;
}

fn main() -> int {
    return add_two(19, 23);
}
"#;
    let ok_report = run_differential_oracle_with_options(
        &g,
        &d,
        ok_src,
        "auto_mini/oracle_ok.am",
        Some("main"),
        OracleOptions {
            require_python: true,
            ..OracleOptions::default()
        },
    )
    .expect("4-way oracle ok");
    assert!(ok_report.matched, "4-way ok mismatch: {ok_report:#?}");
    assert_eq!(ok_report.av.value_i32, Some(42));
    assert_eq!(ok_report.rust.value_i32, Some(42));
    assert_eq!(
        ok_report.python.as_ref().and_then(|o| o.value_i32),
        Some(42),
        "Python outcome missing or mismatched: {ok_report:#?}"
    );
    eprintln!(
        "PLAN-012 V-05 ok: ac_native={:?} excluded={:?}",
        ok_report.ac_native, ok_report.ac_native_excluded_reason
    );

    let trap_src = r#"
fn div_it(a: int, b: int) -> int {
    return a / b;
}

fn main() -> int {
    return div_it(10, 0);
}
"#;
    let trap_report = run_differential_oracle_with_options(
        &g,
        &d,
        trap_src,
        "auto_mini/oracle_trap.am",
        Some("main"),
        OracleOptions {
            require_python: true,
            ..OracleOptions::default()
        },
    )
    .expect("4-way oracle trap");
    assert!(trap_report.matched, "4-way trap mismatch: {trap_report:#?}");
    assert_eq!(trap_report.av.trap.as_deref(), Some("DivByZero"));
    assert_eq!(trap_report.rust.trap.as_deref(), Some("DivByZero"));
    assert_eq!(
        trap_report.python.as_ref().and_then(|o| o.trap.as_deref()),
        Some("DivByZero"),
        "Python trap outcome missing or mismatched: {trap_report:#?}"
    );
    eprintln!(
        "PLAN-012 V-05 trap: ac_native={:?} excluded={:?}",
        trap_report.ac_native, trap_report.ac_native_excluded_reason
    );
}

#[test]
fn p012_v02_schema_v2_negative_diagnostics() {
    let (_dir, g, _d) = load_pack("dialects/auto-mini");

    // 1. Unknown schema version -> `dialect.unsupported-version`.
    let bad_ver = r#"
dialect(version: 99, grammar: "auto-mini", profile: "auto") {
    rules {
        fn(rule: "fn-decl", name: "name", params: "params", body: "body")
        block(rule: "block")
        return(rule: "return-stmt", value: "value")
    }
}
"#;
    assert!(
        matches!(
            compile_dialect(bad_ver, &g),
            Err(DialectError::Schema(ds)) if ds.iter().any(|d| d.code == "dialect.unsupported-version")
        ),
        "unknown version must fail with dialect.unsupported-version"
    );

    // 2. `profile: "auto"` under `version: 1` -> fail-closed schema rejection.
    let v1_auto = r#"
dialect(version: 1, grammar: "auto-mini", profile: "auto") {
    rules {
        fn(rule: "fn-decl", name: "name", params: "params", body: "body")
        block(rule: "block")
        return(rule: "return-stmt", value: "value")
    }
}
"#;
    assert!(
        matches!(
            compile_dialect(v1_auto, &g),
            Err(DialectError::Schema(ds)) if !ds.is_empty()
        ),
        "profile `auto` on version 1 must be rejected"
    );

    // 3. Unknown rule field in `dialect.at` -> fail-closed schema rejection (never degraded).
    let bad_field = r#"
dialect(version: 2, grammar: "auto-mini", profile: "auto") {
    rules {
        fn(rule: "fn-decl", name: "no_such_field", params: "params", body: "body")
        block(rule: "block")
        return(rule: "return-stmt", value: "value")
    }
}
"#;
    assert!(
        matches!(
            compile_dialect(bad_field, &g),
            Err(DialectError::Schema(ds)) if !ds.is_empty()
        ),
        "unknown rule field must fail closed"
    );
}
