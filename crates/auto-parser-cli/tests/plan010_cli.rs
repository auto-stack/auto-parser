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
fn p010_cli_dialect_diff_and_test_end_to_end() {
    let tmp = TempDir::new().unwrap();
    let root = repo_root();

    let ts_g = root.join("grammars/tsmini/grammar.at");
    let ts_tr_d = root.join("grammars/tsmini/dialect-text-record.at");
    let ts_tr_src = tmp.path().join("tr_ok.ts");
    fs::write(
        &ts_tr_src,
        "interface Pair {\n    a: number;\n    b: number;\n}\nfunction main(): number {\n    const p: Pair = Pair(8, 9);\n    const tag: string = \"hi\";\n    return p.a + p.b + tag.len();\n}\n",
    )
    .unwrap();

    // 1. `dialect diff --require-c --json` on text-record normal value.
    let diff_out = run_cli(&[
        "dialect",
        "diff",
        "--grammar",
        ts_g.to_str().unwrap(),
        "--dialect",
        ts_tr_d.to_str().unwrap(),
        ts_tr_src.to_str().unwrap(),
        "--require-c",
        "--json",
    ]);
    assert!(
        diff_out.status.success(),
        "dialect diff failed: {}",
        String::from_utf8_lossy(&diff_out.stderr)
    );
    let diff_json: Value = serde_json::from_slice(&diff_out.stdout).expect("valid diff json");
    assert_eq!(diff_json["matched"], true);
    assert_eq!(diff_json["profile"], "text-record");
    assert_eq!(diff_json["av"]["value_i32"], 19);
    assert_eq!(diff_json["rust"]["value_i32"], 19);
    assert_eq!(diff_json["c"]["value_i32"], 19);

    // 2. `dialect diff --require-c --json` on DivByZero trap.
    let py_g = root.join("grammars/pymini/grammar.at");
    let py_d = root.join("grammars/pymini/dialect.at");
    let trap_src = tmp.path().join("trap.py");
    fs::write(
        &trap_src,
        "def div_by(a, b):\n    return a / b\n\ndef main():\n    return div_by(10, 0)\n",
    )
    .unwrap();
    let trap_out = run_cli(&[
        "dialect",
        "diff",
        "--grammar",
        py_g.to_str().unwrap(),
        "--dialect",
        py_d.to_str().unwrap(),
        trap_src.to_str().unwrap(),
        "--require-c",
        "--json",
    ]);
    assert!(
        trap_out.status.success(),
        "dialect diff trap failed: {}",
        String::from_utf8_lossy(&trap_out.stderr)
    );
    let trap_json: Value = serde_json::from_slice(&trap_out.stdout).expect("valid trap json");
    assert_eq!(trap_json["matched"], true);
    assert_eq!(trap_json["av"]["trap"], "DivByZero");
    assert_eq!(trap_json["rust"]["trap"], "DivByZero");
    assert_eq!(trap_json["c"]["trap"], "DivByZero");

    // 3. `dialect test` passing suite exits 0 with JSON summary.
    let tr_suite = root.join("grammars/tsmini/dialect-tests/text-record.dtest");
    let test_out = run_cli(&[
        "dialect",
        "test",
        tr_suite.to_str().unwrap(),
        "--grammar",
        ts_g.to_str().unwrap(),
        "--dialect",
        ts_tr_d.to_str().unwrap(),
        "--diff",
        "--require-c",
        "--json",
    ]);
    assert!(
        test_out.status.success(),
        "dialect test failed: {}",
        String::from_utf8_lossy(&test_out.stderr)
    );
    let test_json: Value = serde_json::from_slice(&test_out.stdout).expect("valid test json");
    assert_eq!(test_json["failed"], 0);
    assert!(test_json["passed"].as_u64().unwrap() >= 2);

    // 4. `dialect test` on a failing expectation exits non-zero and prints JSON summary.
    let bad_suite = tmp.path().join("bad.dtest");
    fs::write(
        &bad_suite,
        "===\nwrong expectation\n===\ndef main():\n    return 7\n---\nexpect: value 99\n",
    )
    .unwrap();
    let fail_out = run_cli(&[
        "dialect",
        "test",
        bad_suite.to_str().unwrap(),
        "--grammar",
        py_g.to_str().unwrap(),
        "--dialect",
        py_d.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        !fail_out.status.success(),
        "failing .dtest must exit non-zero"
    );
    let fail_json: Value =
        serde_json::from_slice(&fail_out.stdout).expect("failing dialect test still emits JSON");
    assert_eq!(fail_json["failed"], 1);
}
