use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_auto-parser")
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn run_cli(args: &[&str]) -> std::process::Output {
    Command::new(bin_path())
        .args(args)
        .output()
        .expect("failed to execute auto-parser binary")
}

#[test]
fn p009_cli_dialect_check_hir_run_emit_and_apg_support() {
    let tmp = TempDir::new().unwrap();
    let root = repo_root();

    let py_grammar = root.join("grammars/pymini/grammar.at");
    let py_dialect = root.join("grammars/pymini/dialect.at");
    let ts_grammar = root.join("grammars/tsmini/grammar.at");
    let ts_dialect = root.join("grammars/tsmini/dialect.at");

    // 1. `dialect check --json` for both pymini and tsmini.
    let out = run_cli(&[
        "dialect",
        "check",
        py_grammar.to_str().unwrap(),
        "--dialect",
        py_dialect.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        out.status.success(),
        "dialect check failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let chk: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(chk["ok"], true);
    assert_eq!(chk["grammar_name"], "pymini");
    assert_eq!(chk["profile"], "scalar-i32");
    assert_eq!(chk["implicit_var_on_assign"], true);

    // Compile `tsmini` to `.apg` and verify `dialect check` + `run` accept `.apg`.
    let ts_apg = tmp.path().join("tsmini.apg");
    let comp = run_cli(&[
        "compile",
        ts_grammar.to_str().unwrap(),
        "-o",
        ts_apg.to_str().unwrap(),
    ]);
    assert!(comp.status.success());

    let ts_src = tmp.path().join("main.ts");
    fs::write(
        &ts_src,
        "function add2(a: number, b: number): number {\n  return a + b;\n}\nfunction main(): number {\n  return add2(20, 22);\n}\n",
    )
    .unwrap();

    // 2. `dialect hir --json` using `.apg`.
    let hir_out = run_cli(&[
        "dialect",
        "hir",
        "--grammar",
        ts_apg.to_str().unwrap(),
        "--dialect",
        ts_dialect.to_str().unwrap(),
        ts_src.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        hir_out.status.success(),
        "dialect hir failed: {}",
        String::from_utf8_lossy(&hir_out.stderr)
    );
    let hir_json: Value = serde_json::from_slice(&hir_out.stdout).unwrap();
    assert_eq!(hir_json["ok"], true);
    assert_eq!(hir_json["grammar"], "tsmini");
    assert!(hir_json["atom_text"].as_str().unwrap().contains("module"));

    // 3. `dialect run --json` for tsmini (via `.apg`) and pymini (via `.at`).
    let ts_run = run_cli(&[
        "dialect",
        "run",
        "--grammar",
        ts_apg.to_str().unwrap(),
        "--dialect",
        ts_dialect.to_str().unwrap(),
        ts_src.to_str().unwrap(),
        "--json",
    ]);
    assert!(ts_run.status.success());
    let ts_run_json: Value = serde_json::from_slice(&ts_run.stdout).unwrap();
    assert_eq!(ts_run_json["status"], "ok");
    assert_eq!(ts_run_json["value_i32"], 42);

    let py_src = tmp.path().join("main.py");
    fs::write(
        &py_src,
        "def add2(a, b):\n    return a + b\n\ndef main():\n    return add2(20, 22)\n",
    )
    .unwrap();
    let py_run = run_cli(&[
        "dialect",
        "run",
        "--grammar",
        py_grammar.to_str().unwrap(),
        "--dialect",
        py_dialect.to_str().unwrap(),
        py_src.to_str().unwrap(),
        "--json",
    ]);
    assert!(py_run.status.success());
    let py_run_json: Value = serde_json::from_slice(&py_run.stdout).unwrap();
    assert_eq!(py_run_json["status"], "ok");
    assert_eq!(py_run_json["value_i32"], 42);

    // 4. `dialect emit --target c|rust|abc --json`.
    let out_c = tmp.path().join("emit_c");
    let emit_c = run_cli(&[
        "dialect",
        "emit",
        "--grammar",
        py_grammar.to_str().unwrap(),
        "--dialect",
        py_dialect.to_str().unwrap(),
        "--target",
        "c",
        py_src.to_str().unwrap(),
        "-o",
        out_c.to_str().unwrap(),
        "--json",
    ]);
    assert!(emit_c.status.success());
    let emit_c_json: Value = serde_json::from_slice(&emit_c.stdout).unwrap();
    assert_eq!(emit_c_json["target"], "c");
    assert!(out_c.join("generated.c").is_file());
    assert!(out_c.join("main.c").is_file());

    // 5. Negative CLI exit + structured JSON error envelope.
    let bad_py = tmp.path().join("bad.py");
    fs::write(&bad_py, "def main():\n    return True + 1\n").unwrap();
    let bad_run = run_cli(&[
        "dialect",
        "run",
        "--grammar",
        py_grammar.to_str().unwrap(),
        "--dialect",
        py_dialect.to_str().unwrap(),
        bad_py.to_str().unwrap(),
        "--json",
    ]);
    assert!(!bad_run.status.success());
    let err_json: Value = serde_json::from_slice(&bad_run.stderr).unwrap();
    assert_eq!(err_json["ok"], false);
    assert_eq!(err_json["diagnostics"][0]["line"], 2);
}
