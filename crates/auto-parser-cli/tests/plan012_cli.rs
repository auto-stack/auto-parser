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
fn p012_cli_check_hir_emit_python_diff_and_overlay() {
    let root = repo_root();
    let tmp = TempDir::new().unwrap();

    // 1. `dialect check --json` on mini-age (v2, profile=auto, domain_id).
    let age_g = root.join("dialects/mini-age/grammar.at");
    let age_d = root.join("dialects/mini-age/dialect.at");
    let age_s = root.join("dialects/mini-age/sample.age");
    let check_out = run_cli(&[
        "dialect",
        "check",
        "--grammar",
        age_g.to_str().unwrap(),
        "--dialect",
        age_d.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        check_out.status.success(),
        "dialect check failed: {}",
        String::from_utf8_lossy(&check_out.stderr)
    );
    let check_json: Value = serde_json::from_slice(&check_out.stdout).expect("check json");
    assert_eq!(check_json["dialect_version"], 2);
    assert_eq!(check_json["profile"], "auto");
    assert_eq!(check_json["domain_id"], "mini.age/1");

    // 2. `dialect hir --json` exposes `domain_rows` for mini-age and mini-pac.
    let hir_out = run_cli(&[
        "dialect",
        "hir",
        "--grammar",
        age_g.to_str().unwrap(),
        "--dialect",
        age_d.to_str().unwrap(),
        age_s.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        hir_out.status.success(),
        "dialect hir failed: {}",
        String::from_utf8_lossy(&hir_out.stderr)
    );
    let hir_json: Value = serde_json::from_slice(&hir_out.stdout).expect("hir json");
    assert_eq!(hir_json["domain_rows"][0]["role"], "node");
    assert_eq!(hir_json["domain_rows"][0]["name"], "Counter");

    let pac_g = root.join("dialects/mini-pac/grammar.at");
    let pac_d = root.join("dialects/mini-pac/dialect.at");
    let pac_s = root.join("dialects/mini-pac/sample.pac");
    let pac_hir_out = run_cli(&[
        "dialect",
        "hir",
        "--grammar",
        pac_g.to_str().unwrap(),
        "--dialect",
        pac_d.to_str().unwrap(),
        pac_s.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        pac_hir_out.status.success(),
        "mini-pac dialect hir failed: {}",
        String::from_utf8_lossy(&pac_hir_out.stderr)
    );
    let pac_json: Value = serde_json::from_slice(&pac_hir_out.stdout).expect("pac hir json");
    assert_eq!(pac_json["domain_rows"][0]["role"], "package");
    assert_eq!(pac_json["domain_rows"][0]["name"], "demo");

    // 3. `dialect emit --target python` on auto-mini.
    let am_g = root.join("dialects/auto-mini/grammar.at");
    let am_d = root.join("dialects/auto-mini/dialect.at");
    let am_corpus = root.join("dialects/auto-mini/corpus/auto_lane.dtest");
    let py_out_dir = tmp.path().join("py_out");
    let py_src = tmp.path().join("ok.am");
    std::fs::write(&py_src, "fn main() -> int { return 40 + 2; }\n").unwrap();
    let emit_out = run_cli(&[
        "dialect",
        "emit",
        "--grammar",
        am_g.to_str().unwrap(),
        "--dialect",
        am_d.to_str().unwrap(),
        "--target",
        "python",
        "-o",
        py_out_dir.to_str().unwrap(),
        py_src.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        emit_out.status.success(),
        "dialect emit --target python failed: {}",
        String::from_utf8_lossy(&emit_out.stderr)
    );
    assert!(py_out_dir.join("generated.py").is_file());
    assert!(py_out_dir.join("a2x_main.py").is_file());

    // 4. `dialect diff --json` reports AV, Rust, Python (and AC-Native or explicit excluded reason).
    let diff_out = run_cli(&[
        "dialect",
        "diff",
        "--grammar",
        am_g.to_str().unwrap(),
        "--dialect",
        am_d.to_str().unwrap(),
        "--require-python",
        py_src.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        diff_out.status.success(),
        "dialect diff failed: {}",
        String::from_utf8_lossy(&diff_out.stderr)
    );
    let diff_json: Value = serde_json::from_slice(&diff_out.stdout).expect("diff json");
    assert_eq!(diff_json["matched"], true, "diff mismatch: {diff_json}");
    assert_eq!(diff_json["av"]["value_i32"], 42);
    assert_eq!(diff_json["rust"]["value_i32"], 42);
    assert_eq!(diff_json["python"]["value_i32"], 42);
    assert!(
        diff_json.get("ac_native").is_some() || diff_json.get("ac_native_excluded_reason").is_some(),
        "expected ac_native outcome or explicit excluded reason: {diff_json}"
    );

    // 5. `dialect test --diff` on auto-mini corpus.
    let test_out = run_cli(&[
        "dialect",
        "test",
        am_corpus.to_str().unwrap(),
        "--grammar",
        am_g.to_str().unwrap(),
        "--dialect",
        am_d.to_str().unwrap(),
        "--diff",
        "--json",
    ]);
    assert!(
        test_out.status.success(),
        "dialect test --diff failed: {}",
        String::from_utf8_lossy(&test_out.stderr)
    );
    let test_json: Value = serde_json::from_slice(&test_out.stdout).expect("test json");
    assert_eq!(test_json["failed"], 0, "auto_lane.dtest failed: {test_json}");
    assert_eq!(test_json["passed"], 2);

    // 6. `--overlay` flag loads composed grammar cleanly in CLI `dialect check` error/reject path.
    let base_g = root.join("overlays/mini-base/grammar.at");
    let ui_ov = root.join("overlays/mini-ui/overlay.at");
    let bad_ov_check = run_cli(&[
        "dialect",
        "check",
        "--grammar",
        base_g.to_str().unwrap(),
        "--overlay",
        ui_ov.to_str().unwrap(),
        "--dialect",
        age_d.to_str().unwrap(),
    ]);
    assert!(
        !bad_ov_check.status.success(),
        "mismatched overlay grammar name must fail dialect check"
    );
    let stderr = String::from_utf8_lossy(&bad_ov_check.stderr);
    assert!(
        stderr.contains("mini-base+mini-ui"),
        "expected composed overlay grammar name in stderr, got: {stderr}"
    );

    // 7. Chinese / UTF-8 path check through 4-way `dialect diff --json`.
    let utf8_dir = tmp.path().join("中文路径");
    std::fs::create_dir_all(&utf8_dir).unwrap();
    let utf8_src = utf8_dir.join("样例.am");
    std::fs::write(&utf8_src, "fn main() -> int { return 40 + 2; }\n").unwrap();
    let utf8_out = run_cli(&[
        "dialect",
        "diff",
        "--grammar",
        am_g.to_str().unwrap(),
        "--dialect",
        am_d.to_str().unwrap(),
        "--require-python",
        utf8_src.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        utf8_out.status.success(),
        "UTF-8 path dialect diff failed: {}",
        String::from_utf8_lossy(&utf8_out.stderr)
    );
    let utf8_json: Value = serde_json::from_slice(&utf8_out.stdout).expect("utf8 diff json");
    assert_eq!(utf8_json["matched"], true, "utf8 diff mismatch: {utf8_json}");
    assert_eq!(utf8_json["av"]["value_i32"], 42);
    assert_eq!(utf8_json["rust"]["value_i32"], 42);
    assert_eq!(utf8_json["python"]["value_i32"], 42);
    assert!(
        utf8_json.get("ac_native").is_some() || utf8_json.get("ac_native_excluded_reason").is_some(),
        "expected ac_native outcome or explicit excluded reason on UTF-8 path: {utf8_json}"
    );

    // 8. Disk-loaded Level 2 `.abc` plugin via CLI `dialect run --json`.
    let cte_g = root.join("dialects/mini-cte/grammar.at");
    let cte_d = root.join("dialects/mini-cte/dialect.at");
    let cte_s = root.join("dialects/mini-cte/sample.cte");
    let cte_run = run_cli(&[
        "dialect",
        "run",
        "--grammar",
        cte_g.to_str().unwrap(),
        "--dialect",
        cte_d.to_str().unwrap(),
        cte_s.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        cte_run.status.success(),
        "disk CTE dialect run failed: {}",
        String::from_utf8_lossy(&cte_run.stderr)
    );
    let cte_json: Value = serde_json::from_slice(&cte_run.stdout).expect("cte run json");
    assert_eq!(cte_json["status"], "ok", "cte run status: {cte_json}");
    assert_eq!(cte_json["value_i32"], 42, "cte run value: {cte_json}");
}
