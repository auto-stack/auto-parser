use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use auto_ape::marketplace::sideload_apepkg;
use auto_ape::store::{inspect_apepkg, PackageStore};
use auto_parser_core::{
    compile_grammar, compile_highlights, compile_injections, extract_injections_from_apepkg,
    highlight_injected_session, InjectionSession, LanguageRegistry, LineRange, TextEditSpec,
};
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

fn load_autodown_fixtures(root: &Path) -> (auto_parser_core::GrammarProgram, auto_parser_core::HighlightProgram, auto_parser_core::InjectionProgram, LanguageRegistry) {
    let ad_dir = root.join("grammars").join("autodown");
    let g_src = fs::read_to_string(ad_dir.join("grammar.at")).unwrap();
    let h_src = fs::read_to_string(ad_dir.join("highlights.at")).unwrap();
    let i_src = fs::read_to_string(ad_dir.join("injections.at")).unwrap();

    let prog = compile_grammar(&g_src, None).unwrap();
    let hl = compile_highlights(&h_src, &prog).unwrap();
    let inj = compile_injections(&i_src, &prog).unwrap();

    let mut reg = LanguageRegistry::new();
    for lang in ["json", "toml", "sql"] {
        reg.register_grammar_dir(None, &root.join("grammars").join(lang))
            .unwrap();
    }
    (prog, hl, inj, reg)
}

#[test]
fn p005_v01_declarative_autodown_multi_language_injection() {
    let tmp = TempDir::new().unwrap();
    let root = repo_root();
    let ad_grammar = root.join("grammars/autodown/grammar.at");
    let ad_highlights = root.join("grammars/autodown/highlights.at");
    let ad_folds = root.join("grammars/autodown/folds.at");
    let ad_injections = root.join("grammars/autodown/injections.at");
    let grammars_dir = root.join("grammars");
    let sample_md = root.join("grammars/autodown/samples/sample.md");

    // 1. CLI `parse --inject-dir` in JSON format with strict lossless verification
    let out = run_cli(&[
        "parse",
        "--grammar",
        &ad_grammar.to_string_lossy(),
        "--inject-dir",
        &grammars_dir.to_string_lossy(),
        "--verify-lossless",
        "--json",
        &sample_md.to_string_lossy(),
    ]);
    assert!(
        out.status.success(),
        "CLI injected parse failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&out.stdout).expect("JSON output");
    assert_eq!(parsed["grammar"], "autodown");
    assert_eq!(parsed["lossless_verified"], true);
    assert_eq!(parsed["error_count"], 0);

    let injections = parsed["injections"].as_array().unwrap();
    assert_eq!(injections.len(), 3);
    assert_eq!(injections[0]["language"], "json");
    assert_eq!(injections[0]["loaded"], true);
    assert_eq!(injections[0]["error_count"], 0);
    assert_eq!(injections[1]["language"], "toml");
    assert_eq!(injections[1]["loaded"], true);
    assert_eq!(injections[2]["raw_lang"], "sqlite");
    assert_eq!(injections[2]["language"], "sql");
    assert_eq!(injections[2]["loaded"], true);

    // Check child CST coordinates are mapped into parent document byte & line space.
    let toml_start = injections[1]["content_start"].as_u64().unwrap();
    let toml_end = injections[1]["content_end"].as_u64().unwrap();
    let toml_tree_start = injections[1]["tree"]["start"].as_u64().unwrap();
    let toml_tree_end = injections[1]["tree"]["end"].as_u64().unwrap();
    assert!(toml_tree_start >= toml_start && toml_tree_end <= toml_end);
    assert!(injections[1]["tree"]["line"].as_u64().unwrap() > 10);

    // 2. CLI `--format sexpr` and `--format tree` joint rendering + explicit `--inject`
    for fmt in ["sexpr", "tree"] {
        let fmt_out = run_cli(&[
            "parse",
            "--grammar",
            &ad_grammar.to_string_lossy(),
            "--inject",
            &format!("json={}", grammars_dir.join("json").to_string_lossy()),
            "--format",
            fmt,
            &sample_md.to_string_lossy(),
        ]);
        assert!(fmt_out.status.success(), "format {fmt} failed");
        let text = String::from_utf8_lossy(&fmt_out.stdout);
        assert!(
            text.contains("injection") && text.contains("json"),
            "expected embedded json node in `{fmt}` output:\n{text}"
        );
    }

    // 3. Compile full `.apg` with embedded injections & parse using `--apg` + unloaded child grace
    let ad_apg = tmp.path().join("autodown.apg");
    let comp_out = run_cli(&[
        "compile",
        &ad_grammar.to_string_lossy(),
        "-o",
        &ad_apg.to_string_lossy(),
        "--highlights",
        &ad_highlights.to_string_lossy(),
        "--folds",
        &ad_folds.to_string_lossy(),
        "--injections",
        &ad_injections.to_string_lossy(),
        "--json",
    ]);
    assert!(
        comp_out.status.success(),
        "compile with injections failed: {}",
        String::from_utf8_lossy(&comp_out.stderr)
    );
    let comp_val: Value = serde_json::from_slice(&comp_out.stdout).unwrap();
    assert_eq!(comp_val["has_injections"], true);

    let extra_md = tmp.path().join("with_unloaded.md");
    fs::write(
        &extra_md,
        "# Head\n\n```json\n{\"a\": 1}\n```\n\n```rust\nfn main() {}\n```\n",
    )
    .unwrap();
    let apg_parse = run_cli(&[
        "parse",
        "--apg",
        &ad_apg.to_string_lossy(),
        "--inject",
        &format!("{}", grammars_dir.join("json").to_string_lossy()),
        "--verify-lossless",
        "--json",
        &extra_md.to_string_lossy(),
    ]);
    assert!(apg_parse.status.success());
    let apg_val: Value = serde_json::from_slice(&apg_parse.stdout).unwrap();
    let inj2 = apg_val["injections"].as_array().unwrap();
    assert_eq!(inj2.len(), 2);
    assert_eq!(inj2[0]["language"], "json");
    assert_eq!(inj2[0]["loaded"], true);
    assert_eq!(inj2[1]["language"], "rust");
    assert_eq!(inj2[1]["loaded"], false);
}

#[test]
fn p005_v02_parent_edit_100_percent_rc_child_reuse() {
    let root = repo_root();
    let (prog, hl, inj, reg) = load_autodown_fixtures(&root);
    let source = fs::read_to_string(root.join("grammars/autodown/samples/sample.md")).unwrap();

    let mut sess = InjectionSession::new(prog, Some(hl), inj, reg, &source).unwrap();
    sess.verify_lossless().unwrap();
    assert_eq!(sess.regions().len(), 3);

    let json_rc_0 = Rc::clone(sess.regions()[0].embedded.as_ref().unwrap());
    let toml_rc_0 = Rc::clone(sess.regions()[1].embedded.as_ref().unwrap());
    let sql_rc_0 = Rc::clone(sess.regions()[2].embedded.as_ref().unwrap());

    // Edit strictly inside parent introductory paragraph (before all code fences) -> 100% Rc reuse
    let para_idx = source.find("Introductory paragraph").unwrap() as u64;
    let stats_parent = sess
        .apply_edits(&[TextEditSpec {
            start: para_idx,
            end: para_idx + 12,
            insert: "Revised lead".into(),
        }])
        .unwrap();
    assert_eq!(stats_parent.total_regions, 3);
    assert_eq!(stats_parent.loaded_regions, 3);
    assert_eq!(stats_parent.reused_children, 3);
    assert_eq!(stats_parent.reparsed_children, 0);
    assert!((stats_parent.child_reuse_ratio - 1.0).abs() < f64::EPSILON);
    assert!(Rc::ptr_eq(&json_rc_0, sess.regions()[0].embedded.as_ref().unwrap()));
    assert!(Rc::ptr_eq(&toml_rc_0, sess.regions()[1].embedded.as_ref().unwrap()));
    assert!(Rc::ptr_eq(&sql_rc_0, sess.regions()[2].embedded.as_ref().unwrap()));
    sess.verify_lossless().unwrap();
    sess.verify_eq_fresh().unwrap();

    // Edit strictly inside the SQL fence body -> JSON & TOML reused 100% by Rc, SQL reparsed once
    let sql_start = sess.regions()[2].content_start;
    let sql_text_now = sess.source_text().unwrap();
    let where_rel = sql_text_now[sql_start as usize..].find("id = 1").unwrap() as u64;
    let stats_child = sess
        .apply_edits(&[TextEditSpec {
            start: sql_start + where_rel,
            end: sql_start + where_rel + 6,
            insert: "id = 42".into(),
        }])
        .unwrap();
    assert_eq!(stats_child.reused_children, 2);
    assert_eq!(stats_child.reparsed_children, 1);
    assert!(Rc::ptr_eq(&json_rc_0, sess.regions()[0].embedded.as_ref().unwrap()));
    assert!(Rc::ptr_eq(&toml_rc_0, sess.regions()[1].embedded.as_ref().unwrap()));
    assert!(!Rc::ptr_eq(&sql_rc_0, sess.regions()[2].embedded.as_ref().unwrap()));
    sess.verify_lossless().unwrap();
    sess.verify_eq_fresh().unwrap();

    // Edit across injection fence boundary (switch first fence label `json` -> `toml` and replace body)
    let cur = sess.source_text().unwrap();
    let json_fence_pos = cur.find("```json").unwrap() as u64;
    let json_fence_end = sess.regions()[0].parent_end;
    sess.apply_edits(&[TextEditSpec {
        start: json_fence_pos,
        end: json_fence_end,
        insert: "```toml\nkey = \"updated\"\n```".into(),
    }])
    .unwrap();
    assert_eq!(sess.regions()[0].resolved_lang, "toml");
    sess.verify_lossless().unwrap();
    sess.verify_eq_fresh().unwrap();
}

#[test]
fn p005_v03_joint_highlights_sorted_non_overlapping_and_edit_equivalent() {
    let root = repo_root();
    let ad_grammar = root.join("grammars/autodown/grammar.at");
    let grammars_dir = root.join("grammars");
    let sample_md = root.join("grammars/autodown/samples/sample.md");

    let out = run_cli(&[
        "highlight",
        "--grammar",
        &ad_grammar.to_string_lossy(),
        "--inject-dir",
        &grammars_dir.to_string_lossy(),
        "--json",
        &sample_md.to_string_lossy(),
    ]);
    assert!(
        out.status.success(),
        "CLI joint highlight failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let val: Value = serde_json::from_slice(&out.stdout).unwrap();
    let spans = val["spans"].as_array().unwrap();
    assert!(!spans.is_empty());

    let mut prev_end = 0u64;
    let mut langs = std::collections::BTreeSet::new();
    for sp in spans {
        let s = sp["start"].as_u64().unwrap();
        let e = sp["end"].as_u64().unwrap();
        assert!(s < e, "empty/inverted span {s}..{e}");
        assert!(s >= prev_end, "overlapping/unsorted span {s}..{e} < {prev_end}");
        prev_end = e;
        langs.insert(sp["language"].as_str().unwrap().to_string());
    }
    for expected_lang in ["autodown", "json", "toml", "sql"] {
        assert!(langs.contains(expected_lang), "missing language `{expected_lang}` in joint highlights");
    }

    // Viewport slicing via `--lines` works and ANSI output renders cleanly
    let vp_out = run_cli(&[
        "highlight",
        "--grammar",
        &ad_grammar.to_string_lossy(),
        "--inject-dir",
        &grammars_dir.to_string_lossy(),
        "--lines",
        "1..10",
        "--json",
        &sample_md.to_string_lossy(),
    ]);
    assert!(vp_out.status.success());
    let vp_val: Value = serde_json::from_slice(&vp_out.stdout).unwrap();
    for sp in vp_val["spans"].as_array().unwrap() {
        let line = sp["line"].as_u64().unwrap();
        let end_line = sp["end_line"].as_u64().unwrap();
        assert!(end_line >= 1 && line <= 10);
    }

    // Cross-language edit equivalence vs fresh full session
    let (prog, hl, inj, reg) = load_autodown_fixtures(&root);
    let source = fs::read_to_string(&sample_md).unwrap();
    let mut inc_sess = InjectionSession::new(prog.clone(), Some(hl.clone()), inj.clone(), reg.clone(), &source).unwrap();
    let sql_pos = source.find("WHERE id = 1").unwrap() as u64;
    inc_sess
        .apply_edits(&[TextEditSpec {
            start: sql_pos,
            end: sql_pos + 12,
            insert: "WHERE id = 99".into(),
        }])
        .unwrap();
    let inc_spans = highlight_injected_session(&inc_sess, Some(LineRange { start_line: 15, end_line: 30 })).unwrap();

    let updated = inc_sess.source_text().unwrap();
    let fresh_sess = InjectionSession::new(prog, Some(hl), inj, reg, &updated).unwrap();
    let fresh_spans = highlight_injected_session(&fresh_sess, Some(LineRange { start_line: 15, end_line: 30 })).unwrap();
    assert_eq!(inc_spans, fresh_spans);
}

#[test]
fn p005_v04_apepkg_optional_injections_pack_verify_and_negative_control() {
    let tmp = TempDir::new().unwrap();
    let root = repo_root();
    let ad_dir = root.join("grammars/autodown");
    let pkg_path = tmp.path().join("autodown.apepkg");

    let pack_out = run_cli(&[
        "pack",
        &ad_dir.to_string_lossy(),
        "-o",
        &pkg_path.to_string_lossy(),
        "--json",
    ]);
    assert!(
        pack_out.status.success(),
        "pack autodown failed: {}",
        String::from_utf8_lossy(&pack_out.stderr)
    );
    let pack_val: Value = serde_json::from_slice(&pack_out.stdout).unwrap();
    assert_eq!(pack_val["id"], "auto.lang.autodown");
    assert_eq!(pack_val["embedded_apg"], true);
    assert_eq!(pack_val["has_injections"], true);

    let inspect_out = run_cli(&[
        "inspect-pkg",
        &pkg_path.to_string_lossy(),
        "--json",
    ]);
    assert!(inspect_out.status.success());
    let ins_val: Value = serde_json::from_slice(&inspect_out.stdout).unwrap();
    assert_eq!(ins_val["has_injections"], true);
    assert_eq!(ins_val["apg_info"]["has_injections"], true);
    let entries: Vec<&str> = ins_val["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(entries.contains(&"injections.at"));

    let extracted_inj = extract_injections_from_apepkg(&pkg_path).expect("extract injections");
    assert_eq!(extracted_inj.rules.len(), 1);
    assert_eq!(extracted_inj.resolve_alias("sqlite"), "sql");

    // Sideload into real autoedit APE host PackageStore
    let ape_pkg = inspect_apepkg(&pkg_path).unwrap();
    assert_eq!(ape_pkg.id(), "auto.lang.autodown");
    let store = PackageStore::for_host(tmp.path().join("autoedit-host"), "autoedit").unwrap();
    let catalog = sideload_apepkg(&store, 0, &pkg_path, |_, _| Ok(())).unwrap();
    assert_eq!(catalog.active_version("auto.lang.autodown"), Some("0.1.0"));

    // Negative control 1: tampered .apepkg fails inspection
    let tampered = tmp.path().join("tampered.apepkg");
    let mut raw = fs::read(&pkg_path).unwrap();
    let tail = raw.len() - 7;
    raw[tail] ^= 0x11;
    fs::write(&tampered, &raw).unwrap();
    assert!(!run_cli(&["inspect-pkg", &tampered.to_string_lossy()]).status.success());
    assert!(inspect_apepkg(&tampered).is_err());

    // Negative control 2: invalid `injections.at` rejects pack & check cleanly
    let bad_dir = tmp.path().join("bad-autodown");
    fs::create_dir_all(&bad_dir).unwrap();
    fs::copy(ad_dir.join("grammar.at"), bad_dir.join("grammar.at")).unwrap();
    fs::write(
        bad_dir.join("injections.at"),
        "injections(version: 1) { inject(token: \"nonexistent\", lang: \"json\") }\n",
    )
    .unwrap();
    assert!(!run_cli(&[
        "pack",
        &bad_dir.to_string_lossy(),
        "-o",
        &tmp.path().join("should-fail.apepkg").to_string_lossy(),
    ])
    .status
    .success());
    assert!(!run_cli(&[
        "check",
        &bad_dir.join("grammar.at").to_string_lossy(),
        "--injections",
        &bad_dir.join("injections.at").to_string_lossy(),
    ])
    .status
    .success());
}
