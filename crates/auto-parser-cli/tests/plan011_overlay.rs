use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use auto_parser_core::{
    compile_grammar_with_overlays, ApgArtifact, CoreError, ParserSession, TextEditSpec,
    APG_CONTAINER_VERSION, APG_CONTAINER_VERSION_V2,
};
use serde_json::Value;
use tempfile::TempDir;

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_auto-parser"))
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn run_cli(args: &[&str]) -> std::process::Output {
    Command::new(bin())
        .args(args)
        .output()
        .expect("spawn auto-parser CLI")
}

fn parse_json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).expect("valid json stdout")
}

#[test]
fn p011_v01_non_overlay_compile_remains_apg1() {
    let tmp = TempDir::new().expect("tempdir");
    let json_g = repo_root().join("grammars/json/grammar.at");
    let out_apg = tmp.path().join("json.apg");

    let out = run_cli(&[
        "compile",
        &json_g.to_string_lossy(),
        "-o",
        &out_apg.to_string_lossy(),
        "--json",
    ]);
    assert!(
        out.status.success(),
        "compile failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let summary = parse_json(&out.stdout);
    assert!(summary.get("overlay_manifest").is_none());

    let art = ApgArtifact::read_from_file(&out_apg).expect("decode json.apg");
    assert_eq!(art.header.container_version, APG_CONTAINER_VERSION);
    assert!(art.overlay_manifest.is_none());
}

#[test]
fn p011_v02_hot_pluggable_overlays_and_order_sensitivity() {
    let root = repo_root();
    let base = root.join("overlays/mini-base/grammar.at");
    let ov_ui = root.join("overlays/mini-ui/overlay.at");
    let ov_cfg = root.join("overlays/mini-config/overlay.at");

    let s_base = root.join("overlays/samples/base_only.m");
    let s_ui = root.join("overlays/samples/with_ui.m");
    let s_cfg = root.join("overlays/samples/with_config.m");
    let s_both = root.join("overlays/samples/with_both.m");

    let base_bytes_before = fs::read(&base).expect("read base before");
    let tmp = TempDir::new().expect("tempdir");

    // 1. mini-base alone (APG1)
    let apg_base = tmp.path().join("base.apg");
    let o1 = run_cli(&[
        "compile",
        &base.to_string_lossy(),
        "-o",
        &apg_base.to_string_lossy(),
        "--json",
    ]);
    assert!(o1.status.success(), "{}", String::from_utf8_lossy(&o1.stderr));
    let j1 = parse_json(&o1.stdout);
    assert!(j1.get("overlay_manifest").is_none());

    let p1 = run_cli(&[
        "parse",
        "--apg",
        &apg_base.to_string_lossy(),
        &s_base.to_string_lossy(),
        "--verify-lossless",
    ]);
    assert!(p1.status.success(), "{}", String::from_utf8_lossy(&p1.stderr));
    assert!(
        p1.stderr.is_empty(),
        "unexpected base parse diags: {}",
        String::from_utf8_lossy(&p1.stderr)
    );

    // 2. mini-base + mini-ui (APG2)
    let apg_ui = tmp.path().join("ui.apg");
    let c_ui = run_cli(&[
        "check",
        &base.to_string_lossy(),
        "--overlay",
        &ov_ui.to_string_lossy(),
        "--json",
    ]);
    assert!(c_ui.status.success(), "{}", String::from_utf8_lossy(&c_ui.stderr));

    let o2 = run_cli(&[
        "compile",
        &base.to_string_lossy(),
        "--overlay",
        &ov_ui.to_string_lossy(),
        "-o",
        &apg_ui.to_string_lossy(),
        "--json",
    ]);
    assert!(o2.status.success(), "{}", String::from_utf8_lossy(&o2.stderr));
    let j2 = parse_json(&o2.stdout);
    assert_eq!(j2["grammar_name"], "mini-base+mini-ui");
    assert_eq!(j2["overlay_manifest"]["base_name"], "mini-base");
    assert_eq!(j2["overlay_manifest"]["overlays"].as_array().unwrap().len(), 1);

    let p_ui_apg = run_cli(&[
        "parse",
        "--apg",
        &apg_ui.to_string_lossy(),
        &s_ui.to_string_lossy(),
        "--verify-lossless",
    ]);
    assert!(p_ui_apg.status.success(), "{}", String::from_utf8_lossy(&p_ui_apg.stderr));
    assert!(
        p_ui_apg.stderr.is_empty(),
        "unexpected ui parse diags: {}",
        String::from_utf8_lossy(&p_ui_apg.stderr)
    );
    let sexpr_ui = String::from_utf8_lossy(&p_ui_apg.stdout);
    assert!(sexpr_ui.contains("let-stmt"), "expected let-stmt in {sexpr_ui}");
    assert!(sexpr_ui.contains("node-decl"), "expected node-decl in {sexpr_ui}");

    // --grammar + --overlay matches compiled --apg identically.
    let p_ui_src = run_cli(&[
        "parse",
        "--grammar",
        &base.to_string_lossy(),
        "--overlay",
        &ov_ui.to_string_lossy(),
        &s_ui.to_string_lossy(),
        "--verify-lossless",
    ]);
    assert!(p_ui_src.status.success(), "{}", String::from_utf8_lossy(&p_ui_src.stderr));
    assert_eq!(p_ui_src.stdout, p_ui_apg.stdout);

    // 3. mini-base + mini-config (APG2)
    let apg_cfg = tmp.path().join("cfg.apg");
    let o3 = run_cli(&[
        "compile",
        &base.to_string_lossy(),
        "--overlay",
        &ov_cfg.to_string_lossy(),
        "-o",
        &apg_cfg.to_string_lossy(),
        "--json",
    ]);
    assert!(o3.status.success(), "{}", String::from_utf8_lossy(&o3.stderr));
    let j3 = parse_json(&o3.stdout);
    assert_eq!(j3["grammar_name"], "mini-base+mini-config");

    let p_cfg = run_cli(&[
        "parse",
        "--apg",
        &apg_cfg.to_string_lossy(),
        &s_cfg.to_string_lossy(),
        "--verify-lossless",
    ]);
    assert!(p_cfg.status.success(), "{}", String::from_utf8_lossy(&p_cfg.stderr));
    assert!(
        p_cfg.stderr.is_empty(),
        "unexpected config parse diags: {}",
        String::from_utf8_lossy(&p_cfg.stderr)
    );

    // 4. mini-base + mini-ui + mini-config vs swapped order
    let apg_ab = tmp.path().join("ab.apg");
    let apg_ba = tmp.path().join("ba.apg");
    let o4a = run_cli(&[
        "compile",
        &base.to_string_lossy(),
        "--overlay",
        &ov_ui.to_string_lossy(),
        "--overlay",
        &ov_cfg.to_string_lossy(),
        "-o",
        &apg_ab.to_string_lossy(),
        "--json",
    ]);
    let o4b = run_cli(&[
        "compile",
        &base.to_string_lossy(),
        "--overlay",
        &ov_cfg.to_string_lossy(),
        "--overlay",
        &ov_ui.to_string_lossy(),
        "-o",
        &apg_ba.to_string_lossy(),
        "--json",
    ]);
    assert!(o4a.status.success(), "{}", String::from_utf8_lossy(&o4a.stderr));
    assert!(o4b.status.success(), "{}", String::from_utf8_lossy(&o4b.stderr));
    let j4a = parse_json(&o4a.stdout);
    let j4b = parse_json(&o4b.stdout);
    assert_ne!(j4a["grammar_id"], j4b["grammar_id"]);
    assert_ne!(j4a["blake3"], j4b["blake3"]);

    let art_ab = ApgArtifact::read_from_file(&apg_ab).expect("decode ab.apg");
    assert_eq!(art_ab.header.container_version, APG_CONTAINER_VERSION_V2);
    assert_eq!(art_ab.overlay_manifest.as_ref().unwrap().overlays.len(), 2);

    let p_both = run_cli(&[
        "parse",
        "--apg",
        &apg_ab.to_string_lossy(),
        &s_both.to_string_lossy(),
        "--verify-lossless",
    ]);
    assert!(p_both.status.success(), "{}", String::from_utf8_lossy(&p_both.stderr));
    assert!(
        p_both.stderr.is_empty(),
        "unexpected both parse diags: {}",
        String::from_utf8_lossy(&p_both.stderr)
    );
    let sexpr_both = String::from_utf8_lossy(&p_both.stdout);
    assert!(sexpr_both.contains("node-decl"));
    assert!(sexpr_both.contains("config-decl"));
    assert!(sexpr_both.contains("let-stmt"));

    // Base grammar file untouched.
    assert_eq!(fs::read(&base).expect("read base after"), base_bytes_before);
}

#[test]
fn p011_v03_fail_closed_negative_matrix_and_apg2_tamper() {
    let root = repo_root();
    let base = root.join("overlays/mini-base/grammar.at");
    let ov_ui = root.join("overlays/mini-ui/overlay.at");
    let tmp = TempDir::new().expect("tempdir");

    let cases: &[(&str, &str, &str)] = &[
        (
            "unknown_slot.at",
            r#"grammar(name: "bad-slot", revision: 1, extends: "mini-base") { extend(slot: "nope") { r { tok(of: "int") } } }"#,
            "nope",
        ),
        (
            "bad_extends.at",
            r#"grammar(name: "bad-ext", revision: 1, extends: "other") { extend(slot: "top-item") { r { tok(of: "int") } } }"#,
            "extends",
        ),
        (
            "dup_token.at",
            r#"grammar(name: "bad-tok", revision: 1, extends: "mini-base") { tokens { ident { charset: "a-z" } } }"#,
            "duplicate token",
        ),
        (
            "dup_rule.at",
            r#"grammar(name: "bad-rule", revision: 1, extends: "mini-base") { rules { let-stmt { tok(of: "int") } } }"#,
            "duplicate rule",
        ),
        (
            "ctx_conflict.at",
            r#"grammar(name: "bad-ctx", revision: 1, extends: "mini-base") { contextual(version: 1) { name(kw_node_2, spelling: "node", token: "ident", role: "graph") } }"#,
            "already declares role",
        ),
        (
            "slot_collide.at",
            r#"grammar(name: "bad-col", revision: 1, extends: "mini-base") { contextual(version: 1) { name(kw_node_col, spelling: "node", token: "ident", role: "node") } extend(slot: "top-item") { alt-node { name(of: "kw_node_col") tok(of: "ident") lit(of: ";") } } }"#,
            "same-slot conflict",
        ),
        (
            "cross_lr.at",
            r#"grammar(name: "bad-lr", revision: 1, extends: "mini-base") { extend(slot: "top-item") { lr-rule { ref(of: "decl") lit(of: ";") } } }"#,
            "left recursion",
        ),
    ];

    for (file, body, needle) in cases {
        let p = tmp.path().join(file);
        fs::write(&p, body).expect("write bad overlay");
        let use_ui = matches!(*file, "ctx_conflict.at" | "slot_collide.at");
        let out = if use_ui {
            run_cli(&[
                "check",
                &base.to_string_lossy(),
                "--overlay",
                &ov_ui.to_string_lossy(),
                "--overlay",
                &p.to_string_lossy(),
            ])
        } else {
            run_cli(&[
                "check",
                &base.to_string_lossy(),
                "--overlay",
                &p.to_string_lossy(),
            ])
        };
        assert!(!out.status.success(), "{file} should have failed");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(needle),
            "{file}: expected `{needle}` in stderr, got: {stderr}"
        );
    }

    // APG2 1-byte tamper rejected by both core API and CLI.
    let apg_ok = tmp.path().join("ok.apg");
    let c = run_cli(&[
        "compile",
        &base.to_string_lossy(),
        "--overlay",
        &ov_ui.to_string_lossy(),
        "-o",
        &apg_ok.to_string_lossy(),
    ]);
    assert!(c.status.success());
    let orig = fs::read(&apg_ok).expect("read ok.apg");
    for offset in [10usize, orig.len() - 40, orig.len() - 1] {
        let mut bad = orig.clone();
        bad[offset] ^= 0x01;
        assert_eq!(ApgArtifact::decode(&bad), Err(CoreError::IntegrityMismatch));
    }
    let apg_bad = tmp.path().join("bad.apg");
    let mut bad = orig;
    let mid = bad.len() - 40;
    bad[mid] ^= 0x01;
    fs::write(&apg_bad, bad).expect("write bad.apg");
    let p_bad = run_cli(&[
        "parse",
        "--apg",
        &apg_bad.to_string_lossy(),
        &root.join("overlays/samples/with_ui.m").to_string_lossy(),
    ]);
    assert!(!p_bad.status.success(), "tampered APG2 must fail");

    // --apg + --overlay combined must fail closed.
    let combo = run_cli(&[
        "parse",
        "--apg",
        &apg_ok.to_string_lossy(),
        "--overlay",
        &ov_ui.to_string_lossy(),
        &root.join("overlays/samples/with_ui.m").to_string_lossy(),
    ]);
    assert!(!combo.status.success());
    assert!(String::from_utf8_lossy(&combo.stderr).contains("--overlay"));
}

#[test]
fn p011_v04_dual_invariants_multi_step_incremental_edits() {
    let root = repo_root();
    let base_src = fs::read_to_string(root.join("overlays/mini-base/grammar.at")).expect("base");
    let ui_src = fs::read_to_string(root.join("overlays/mini-ui/overlay.at")).expect("ui");
    let cfg_src = fs::read_to_string(root.join("overlays/mini-config/overlay.at")).expect("cfg");
    let initial = fs::read_to_string(root.join("overlays/samples/with_both.m")).expect("sample");

    let (prog, manifest) =
        compile_grammar_with_overlays(&base_src, None, &[&ui_src, &cfg_src]).expect("compile");
    assert!(manifest.is_some());

    let mut session = ParserSession::new(prog, &initial).expect("session");
    session.verify_lossless().expect("initial lossless");
    assert!(session.diagnostics().is_empty(), "diags: {:?}", session.diagnostics());

    // Step 1: rename `let node = 1;` -> `let node = 42;`
    let s0 = session.source_text().expect("src");
    let pos1 = s0.find("= 1;").expect("pos1") + 2;
    let st1 = session
        .apply_edits_verified(&[TextEditSpec {
            start: pos1 as u64,
            end: (pos1 + 1) as u64,
            insert: "42".into(),
        }])
        .expect("edit 1");
    assert!(st1.verified_eq_fresh);
    session.verify_lossless().expect("lossless 1");
    assert!(session.diagnostics().is_empty());

    // Step 2: edit inside node-decl (`"hello"` -> `"world!"`)
    let s1 = session.source_text().expect("src1");
    let pos2 = s1.find("\"hello\"").expect("pos2");
    let st2 = session
        .apply_edits_verified(&[TextEditSpec {
            start: pos2 as u64,
            end: (pos2 + 7) as u64,
            insert: "\"world!\"".into(),
        }])
        .expect("edit 2");
    assert!(st2.verified_eq_fresh);
    session.verify_lossless().expect("lossless 2");
    assert!(session.diagnostics().is_empty());

    // Step 3: edit inside config-decl (`8080` -> `9090`)
    let s2 = session.source_text().expect("src2");
    let pos3 = s2.find("8080").expect("pos3");
    let st3 = session
        .apply_edits_verified(&[TextEditSpec {
            start: pos3 as u64,
            end: (pos3 + 4) as u64,
            insert: "9090".into(),
        }])
        .expect("edit 3");
    assert!(st3.verified_eq_fresh);
    session.verify_lossless().expect("lossless 3");
    assert!(session.diagnostics().is_empty());

    // Step 4: append another `node` declaration
    let end = session.source_text().expect("src3").len() as u64;
    let st4 = session
        .apply_edits_verified(&[TextEditSpec {
            start: end,
            end,
            insert: "node Panel { view { let z = 7; } }\n".into(),
        }])
        .expect("edit 4");
    assert!(st4.verified_eq_fresh);
    session.verify_lossless().expect("lossless 4");
    assert!(session.diagnostics().is_empty());
}
