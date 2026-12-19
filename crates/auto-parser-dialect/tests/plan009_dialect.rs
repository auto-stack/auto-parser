use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use auto_parser_core::compile_grammar;
use auto_parser_dialect::{
    check_dialect_files, compile_dialect, emit_target, lower_to_hir, run_av, DialectError,
    EmitTarget,
};
use serde_json::Value;
use tempfile::TempDir;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn load_pymini() -> (
    auto_parser_core::GrammarProgram,
    auto_parser_dialect::DialectProgram,
) {
    let root = repo_root();
    let (g, d, _s) = check_dialect_files(
        &root.join("grammars/pymini/grammar.at"),
        &root.join("grammars/pymini/dialect.at"),
        None,
    )
    .expect("pymini dialect must validate");
    (g, d)
}

fn load_tsmini() -> (
    auto_parser_core::GrammarProgram,
    auto_parser_dialect::DialectProgram,
) {
    let root = repo_root();
    let (g, d, _s) = check_dialect_files(
        &root.join("grammars/tsmini/grammar.at"),
        &root.join("grammars/tsmini/dialect.at"),
        None,
    )
    .expect("tsmini dialect must validate");
    (g, d)
}

#[test]
fn p009_v01_layer_a_isolation_and_schema_validation() {
    let root = repo_root();
    let core_cargo =
        fs::read_to_string(root.join("crates/auto-parser-core/Cargo.toml")).unwrap();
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
            !core_cargo.contains(forbidden),
            "Layer A violation: `auto-parser-core/Cargo.toml` must not reference `{forbidden}`"
        );
    }

    let (py_g, _) = load_pymini();
    let (ts_g, _) = load_tsmini();
    assert_eq!(py_g.name, "pymini");
    assert_eq!(ts_g.name, "tsmini");

    // Negative fail-closed schema checks:
    let bad_version = r#"
dialect(version: 99, grammar: "pymini", profile: "scalar-i32") {
    rules { fn(rule: "def-stmt", name: "name", params: "params", body: "body") block(rule: "block") return(rule: "return-stmt") }
}
"#;
    assert!(matches!(
        compile_dialect(bad_version, &py_g),
        Err(DialectError::Schema(ds)) if ds.iter().any(|d| d.code == "dialect.unsupported-version")
    ));

    let grammar_mismatch = r#"
dialect(version: 1, grammar: "tsmini", profile: "scalar-i32") {
    rules { fn(rule: "def-stmt", name: "name", params: "params", body: "body") block(rule: "block") return(rule: "return-stmt") }
}
"#;
    assert!(matches!(
        compile_dialect(grammar_mismatch, &py_g),
        Err(DialectError::Schema(ds)) if ds.iter().any(|d| d.code == "dialect.grammar-mismatch")
    ));

    let unsupported_profile = r#"
dialect(version: 1, grammar: "pymini", profile: "async-effects") {
    rules { fn(rule: "def-stmt", name: "name", params: "params", body: "body") block(rule: "block") return(rule: "return-stmt") }
}
"#;
    assert!(matches!(
        compile_dialect(unsupported_profile, &py_g),
        Err(DialectError::Schema(ds)) if ds.iter().any(|d| d.code == "dialect.unsupported-profile")
    ));

    let unknown_refs = r#"
dialect(version: 1, grammar: "pymini", profile: "scalar-i32") {
    unwrap { rule(of: "nonexistent-rule") }
    binops { op(token: "missing-tok", to: "add") op(token: "plus", to: "pow") }
    rules {
        fn(rule: "def-stmt", name: "nope-field", params: "params", body: "body")
        block(rule: "block")
        return(rule: "return-stmt")
    }
}
"#;
    match compile_dialect(unknown_refs, &py_g) {
        Err(DialectError::Schema(ds)) => {
            let codes: Vec<&str> = ds.iter().map(|d| d.code.as_str()).collect();
            assert!(codes.contains(&"dialect.unknown-rule"));
            assert!(codes.contains(&"dialect.unknown-token"));
            assert!(codes.contains(&"dialect.binops-unknown-op"));
            assert!(codes.contains(&"dialect.unknown-field"));
        }
        other => panic!("expected schema error, got {other:?}"),
    }

    let missing_required = r#"
dialect(version: 1, grammar: "pymini", profile: "scalar-i32") {
    rules { block(rule: "block") return(rule: "return-stmt") }
}
"#;
    assert!(matches!(
        compile_dialect(missing_required, &py_g),
        Err(DialectError::Schema(ds)) if ds.iter().any(|d| d.code == "dialect.missing-fn")
    ));
}

#[test]
fn p009_v02_pymini_hir_av_loops_recursion_edge_cases_and_fail_closed() {
    let (py_g, py_d) = load_pymini();

    // 1. Recursive fib + elif + logical and/or/not + True/False.
    let fib_src = concat!(
        "def classify(n):\n",
        "    if n < 0 or not (n >= 0):\n",
        "        return -1\n",
        "    elif n == 0 and True:\n",
        "        return 0\n",
        "    else:\n",
        "        return 1\n",
        "\n",
        "def fib(n):\n",
        "    if n <= 1:\n",
        "        return n\n",
        "    return fib(n - 1) + fib(n - 2)\n",
        "\n",
        "def main():\n",
        "    return fib(10) + classify(5) - classify(0) - classify(-2)\n",
    );
    let hir = lower_to_hir(&py_g, &py_d, fib_src, "pymini_fib").expect("fib HIR must verify");
    assert_eq!(hir.functions.len(), 3);
    let run = run_av(&py_g, &py_d, fib_src, "pymini_fib", Some("main"), None)
        .expect("fib AV run must succeed");
    assert_eq!(run.status, "ok");
    // 55 + 1 - 0 - (-1) = 57
    assert_eq!(run.value_i32, Some(57));

    // 2. While loop + implicit-var-on-assign + pass noop.
    let while_src = concat!(
        "def sum_to(limit):\n",
        "    acc = 0\n",
        "    i = 1\n",
        "    while i <= limit:\n",
        "        acc = acc + i\n",
        "        i = i + 1\n",
        "    if acc < 0:\n",
        "        pass\n",
        "    return acc\n",
        "\n",
        "def main():\n",
        "    return sum_to(100)\n",
    );
    let run = run_av(&py_g, &py_d, while_src, "pymini_while", None, None).unwrap();
    assert_eq!(run.status, "ok");
    assert_eq!(run.value_i32, Some(5050));

    // 3. i32::MIN unary literal folding.
    let min_src = "def main():\n    x = -2147483648\n    return x\n";
    let run = run_av(&py_g, &py_d, min_src, "pymini_min", None, None).unwrap();
    assert_eq!(run.value_i32, Some(i32::MIN));

    // 4. Trap on division by zero.
    let trap_src = "def main():\n    return 10 / (2 - 2)\n";
    let run = run_av(&py_g, &py_d, trap_src, "pymini_trap", None, None).unwrap();
    assert_eq!(run.status, "trap");
    assert_eq!(run.trap.as_deref(), Some("av.trap.div-by-zero"));

    // 5. Syntax error fail-closed.
    let syn_err = "def main(:\n    return 1\n";
    assert!(matches!(
        lower_to_hir(&py_g, &py_d, syn_err, "bad_syn"),
        Err(DialectError::Syntax(_))
    ));

    // 6. Unmapped CST construct (`for` loop) fails closed with line/col.
    let unmapped_src = "def main():\n    for i in x:\n        return i\n";
    match lower_to_hir(&py_g, &py_d, unmapped_src, "unmapped") {
        Err(DialectError::Project(ds)) => {
            assert_eq!(ds[0].code, "dialect.unsupported-stmt");
            assert_eq!(ds[0].line, Some(2));
        }
        other => panic!("expected Project error, got {other:?}"),
    }

    // 7. Type error (`True + 1`) maps back to exact pymini line/col through ACE HIR.
    let type_err_src = "def main():\n    x = True + 1\n    return x\n";
    match lower_to_hir(&py_g, &py_d, type_err_src, "type_err") {
        Err(DialectError::Hir(ds)) => {
            assert!(!ds.is_empty());
            assert_eq!(ds[0].line, Some(2));
        }
        other => panic!("expected HIR error, got {other:?}"),
    }

    // Suppress unused import warning on compile_grammar (explicitly verified via load_pymini).
    let _ = compile_grammar;
}

#[test]
fn p009_v03_tsmini_types_const_let_reassign_and_errors() {
    let (ts_g, ts_d) = load_tsmini();

    // 1. Explicit number/boolean types, let/const, === / !==, !, and variable reassignment.
    let src = r#"
function abs_diff(a: number, b: number): number {
  const lt_flag: boolean = a < b;
  if (!(lt_flag === false)) {
    return b - a;
  } else {
    return a - b;
  }
}

function fact_accum(n: number): number {
  let acc: number = 1;
  if (n !== 0) {
    acc = n * fact_accum(n - 1);
  }
  return acc;
}

function main(): number {
  return fact_accum(6) + abs_diff(12, 5);
}
"#;
    let run = run_av(&ts_g, &ts_d, src, "tsmini_ok", None, None).unwrap();
    assert_eq!(run.status, "ok");
    // 720 + 7 = 727
    assert_eq!(run.value_i32, Some(727));

    // 2. Reassigning `const` must fail at ACE HIR stage with line 3!
    let const_err = "\nfunction main(): number {\n  const x: number = 1;\n  x = 2;\n  return x;\n}\n";
    match lower_to_hir(&ts_g, &ts_d, const_err, "ts_const_err") {
        Err(DialectError::Hir(ds)) => {
            assert!(!ds.is_empty());
            assert_eq!(ds[0].line, Some(4));
        }
        other => panic!("expected HIR error for const reassignment, got {other:?}"),
    }

    // 3. Type mismatch (`const x: number = true;`) fails with exact line.
    let ty_err = "function main(): number {\n  const x: number = true;\n  return 0;\n}\n";
    match lower_to_hir(&ts_g, &ts_d, ty_err, "ts_ty_err") {
        Err(DialectError::Hir(ds)) => {
            assert_eq!(ds[0].line, Some(2));
        }
        other => panic!("expected HIR type error, got {other:?}"),
    }

    // 4. Unmapped top-level construct (`interface Config`) fails closed with line 2.
    let iface_err = "\ninterface Config {\n  count: number;\n}\nfunction main(): number {\n  return 0;\n}\n";
    match lower_to_hir(&ts_g, &ts_d, iface_err, "ts_iface") {
        Err(DialectError::Project(ds)) => {
            assert_eq!(ds[0].code, "dialect.unsupported-top-level");
            assert_eq!(ds[0].line, Some(2));
        }
        other => panic!("expected Project error for interface, got {other:?}"),
    }
}

#[test]
fn p009_v04_cross_syntax_parity_and_emit_rust_c_abc_with_native_rustc() {
    let (py_g, py_d) = load_pymini();
    let (ts_g, ts_d) = load_tsmini();

    let py_fib = concat!(
        "def fib(n):\n",
        "    if n <= 1:\n",
        "        return n\n",
        "    return fib(n - 1) + fib(n - 2)\n",
        "\n",
        "def main():\n",
        "    return fib(10)\n",
    );
    let ts_fib = r#"
function fib(n: number): number {
  if (n <= 1) {
    return n;
  }
  return fib(n - 1) + fib(n - 2);
}

function main(): number {
  return fib(10);
}
"#;

    let py_av = run_av(&py_g, &py_d, py_fib, "parity_mod", Some("main"), None).unwrap();
    let ts_av = run_av(&ts_g, &ts_d, ts_fib, "parity_mod", Some("main"), None).unwrap();
    assert_eq!(py_av.status, "ok");
    assert_eq!(ts_av.status, "ok");
    assert_eq!(py_av.value_i32, Some(55));
    assert_eq!(ts_av.value_i32, Some(55));

    let tmp = TempDir::new().unwrap();
    let py_rs_dir = tmp.path().join("py_rust");
    let ts_rs_dir = tmp.path().join("ts_rust");
    let py_c_dir = tmp.path().join("py_c");
    let ts_c_dir = tmp.path().join("ts_c");
    let py_abc_dir = tmp.path().join("py_abc");

    let py_rs = emit_target(&py_g, &py_d, py_fib, "parity_mod", None, EmitTarget::Rust, &py_rs_dir).unwrap();
    let ts_rs = emit_target(&ts_g, &ts_d, ts_fib, "parity_mod", None, EmitTarget::Rust, &ts_rs_dir).unwrap();
    let py_c = emit_target(&py_g, &py_d, py_fib, "parity_mod", None, EmitTarget::C, &py_c_dir).unwrap();
    let _ts_c = emit_target(&ts_g, &ts_d, ts_fib, "parity_mod", None, EmitTarget::C, &ts_c_dir).unwrap();
    let py_abc = emit_target(&py_g, &py_d, py_fib, "parity_mod", None, EmitTarget::Abc, &py_abc_dir).unwrap();

    assert_files_exist(&py_rs_dir, &["main.rs", "a2x_runtime.rs", "generated.rs", "manifest.json"]);
    assert_files_exist(&ts_rs_dir, &["main.rs", "a2x_runtime.rs", "generated.rs", "manifest.json"]);
    assert_files_exist(&py_c_dir, &["main.c", "a2x_c_runtime.h", "generated.c", "manifest.json"]);
    assert_files_exist(&ts_c_dir, &["main.c", "a2x_c_runtime.h", "generated.c", "manifest.json"]);
    assert_files_exist(&py_abc_dir, &["main.abc", "manifest.json"]);
    assert_eq!(py_abc.files.len(), 2);
    assert_eq!(py_c.files.len(), 4);

    // Inspect manifests as valid JSON.
    let rs_manifest: Value =
        serde_json::from_str(&fs::read_to_string(py_rs_dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(rs_manifest["entry"], "main");
    let c_manifest: Value =
        serde_json::from_str(&fs::read_to_string(py_c_dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(c_manifest["entry"], "main");

    // Compile and execute BOTH generated Rust crates with real `rustc` and assert `value:55`!
    assert_eq!(compile_and_run_rust(&py_rs_dir, "py_fib_bin"), "value:55");
    assert_eq!(compile_and_run_rust(&ts_rs_dir, "ts_fib_bin"), "value:55");
    assert!(!py_rs.input_hash.is_empty() && !ts_rs.input_hash.is_empty());
}

fn assert_files_exist(dir: &Path, names: &[&str]) {
    for n in names {
        let p = dir.join(n);
        assert!(p.is_file(), "expected emitted file `{}`", p.display());
    }
}

fn compile_and_run_rust(dir: &Path, exe_stem: &str) -> String {
    let exe_name = if cfg!(windows) {
        format!("{exe_stem}.exe")
    } else {
        exe_stem.to_string()
    };
    let exe_path = dir.join(exe_name);
    let compile = Command::new("rustc")
        .current_dir(dir)
        .args(["--edition", "2021", "main.rs", "-o"])
        .arg(&exe_path)
        .output()
        .expect("failed to launch rustc");
    assert!(
        compile.status.success(),
        "rustc failed on `{}`:\nstdout: {}\nstderr: {}",
        dir.display(),
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&exe_path)
        .output()
        .expect("failed to execute rustc binary");
    assert!(run.status.success(), "emitted rust binary exited non-zero");
    String::from_utf8_lossy(&run.stdout).trim().to_string()
}
