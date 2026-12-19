use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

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

#[test]
fn p013_cli_dialect_bench_110kb() {
    let root = repo_root();
    let g = root.join("dialects/auto-mini/grammar.at");
    let d = root.join("dialects/auto-mini/dialect.at");
    let out = Command::new(bin_path())
        .args([
            "dialect",
            "bench",
            "--grammar",
            g.to_str().unwrap(),
            "--dialect",
            d.to_str().unwrap(),
            "--synthetic-kb",
            "110",
            "--json",
        ])
        .output()
        .expect("run auto-parser dialect bench");
    assert!(
        out.status.success(),
        "dialect bench failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: Value = serde_json::from_slice(&out.stdout).expect("bench json");
    assert_eq!(json["ok"], true);
    assert!(json["source_bytes"].as_u64().unwrap() >= 100 * 1024);
    assert_eq!(json["whole_file_fallback"], false);
    assert_eq!(json["single_body_produced"], 1);
    assert!(json["single_body_reused"].as_u64().unwrap() >= 100);
    assert_eq!(json["single_body_body_projections"], 1);
    assert!(json["reuse_ratio"].as_f64().unwrap() >= 0.95);
    assert!(json["rollback_discarded_units"].as_u64().unwrap() >= 1);
}
