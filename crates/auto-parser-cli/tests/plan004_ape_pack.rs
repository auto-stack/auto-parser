use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use auto_ape::editor_view::{
    validate_folding_response, validate_viewport_syntax_response, FoldingRequest, FoldingRules,
    ViewportSyntaxRequest, ViewportSyntaxRules,
};
use auto_ape::marketplace::sideload_apepkg;
use auto_ape::store::{inspect_apepkg, Command as ApeCommand, PackageStore};
use auto_ape::trust::KeyPairFile;
use auto_ape::{validate_outline, Category, OutlineRules, FOLDING_POINT, OUTLINE_POINT, SYNTAX_V2_POINT};
use auto_parser_core::{extract_apg_from_apepkg, PkgInspectReport};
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

fn pack_cli_to(grammar_dir: &Path, out_pkg: &Path, extra: &[&str]) -> Value {
    let g = grammar_dir.to_string_lossy().to_string();
    let o = out_pkg.to_string_lossy().to_string();
    let mut args = vec!["pack", &g, "-o", &o, "--json"];
    args.extend_from_slice(extra);
    let out = run_cli(&args);
    assert!(
        out.status.success(),
        "pack failed: stdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("pack JSON stdout")
}

fn inspect_cli_json(pkg_path: &Path) -> PkgInspectReport {
    let p = pkg_path.to_string_lossy().to_string();
    let out = run_cli(&["inspect-pkg", &p, "--json"]);
    assert!(
        out.status.success(),
        "inspect-pkg failed: stdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let val: Value = serde_json::from_slice(&out.stdout).expect("inspect JSON");
    assert_eq!(val["schema"], "ape.plugin/v2");
    assert!(val["digest"].as_str().is_some_and(|s| !s.is_empty()));
    PkgInspectReport {
        schema: val["schema"].as_str().unwrap().to_string(),
        id: val["id"].as_str().unwrap().to_string(),
        version: val["version"].as_str().unwrap().to_string(),
        host: val["host"].as_str().map(str::to_string),
        host_api: val["host_api"].as_str().map(str::to_string),
        language: val["language"].as_str().unwrap().to_string(),
        suffixes: val["suffixes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect(),
        digest: val["digest"].as_str().unwrap().to_string(),
        signed: val["signed"].as_bool().unwrap(),
        publisher: val["publisher"].as_str().map(str::to_string),
        key_id: val["key_id"].as_str().map(str::to_string),
        entries: val["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect(),
        has_embedded_apg: val["has_embedded_apg"].as_bool().unwrap(),
        has_injections: val["has_injections"].as_bool().unwrap(),
        has_outline: val["has_outline"].as_bool().unwrap_or(false),
        apg_info: None,
        dialect_info: None,
        editor_parser: None,
        contributions: Vec::new(),
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

#[test]
fn p004_v01_demo_packs_zero_arg_pack_and_inspect_roundtrip() {
    let tmp = TempDir::new().unwrap();
    let root = repo_root();

    for (lang, expect_outline) in [("json", false), ("toml", true), ("sql", true)] {
        let gdir = root.join("grammars").join(lang);
        let out_pkg = tmp.path().join(format!("{lang}.apepkg"));
        let summary = pack_cli_to(&gdir, &out_pkg, &[]);

        assert_eq!(summary["id"], format!("auto.lang.{lang}"));
        assert_eq!(summary["version"], "0.1.0");
        assert_eq!(summary["language"], lang);
        assert_eq!(summary["embedded_apg"], true);
        assert_eq!(summary["signed"], false);

        let inspect_out = run_cli(&[
            "inspect-pkg",
            &out_pkg.to_string_lossy(),
            "--json",
        ]);
        assert!(inspect_out.status.success());
        let inspected: Value = serde_json::from_slice(&inspect_out.stdout).unwrap();
        assert_eq!(inspected["has_embedded_apg"], true);
        assert_eq!(inspected["apg_info"]["grammar_name"], lang);
        assert_eq!(inspected["apg_info"]["has_highlights"], true);
        assert_eq!(inspected["apg_info"]["has_folds"], true);
        let expected_contribs = if expect_outline { 4 } else { 3 };
        assert_eq!(
            inspected["contributions"].as_array().unwrap().len(),
            expected_contribs
        );

        let ape_pkg = inspect_apepkg(&out_pkg).expect("auto_ape inspect_apepkg");
        assert_eq!(ape_pkg.id(), format!("auto.lang.{lang}"));

        let apg = extract_apg_from_apepkg(&out_pkg).expect("extract embedded grammar.apg");
        assert_eq!(apg.program.name, lang);
        assert!(apg.highlight_payload.is_some());
        assert!(apg.fold_payload.is_some());
    }

    // Verify true zero-option invocation (`auto-parser pack <dir>`) writes `<id>-<version>.apepkg`.
    let json_copy = tmp.path().join("json-copy");
    copy_dir_recursive(&root.join("grammars").join("json"), &json_copy);
    let out = run_cli(&["pack", &json_copy.to_string_lossy()]);
    assert!(
        out.status.success(),
        "default pack failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let default_pkg = json_copy.join("auto.lang.json-0.1.0.apepkg");
    assert!(default_pkg.exists(), "expected default output package");
    let report = inspect_cli_json(&default_pkg);
    assert_eq!(report.id, "auto.lang.json");
}

#[test]
fn p004_v02_autoedit_host_sideload_and_100kb_viewport_execution() {
    let tmp = TempDir::new().unwrap();
    let root = repo_root();

    let store = PackageStore::for_host(tmp.path().join("autoedit-store"), "autoedit")
        .expect("PackageStore::for_host");
    let mut rev = store.catalog().unwrap().revision();

    for lang in ["json", "toml", "sql"] {
        let gdir = root.join("grammars").join(lang);
        let pkg_path = tmp.path().join(format!("{lang}.apepkg"));
        pack_cli_to(&gdir, &pkg_path, &[]);
        let catalog = sideload_apepkg(&store, rev, &pkg_path, |_pkg, _atom| Ok(()))
            .expect("sideload_apepkg");
        rev = catalog.revision();
    }

    let catalog = store.catalog().unwrap();

    // 1. JSON contribution execution in autoedit host
    let json_sample =
        fs::read_to_string(root.join("grammars/json/samples/sample.json")).unwrap();
    let (json_syn_pkg, _) = catalog
        .select_for_point(SYNTAX_V2_POINT, ".json")
        .unwrap()
        .expect("json syntax provider");
    let syn_contrib = json_syn_pkg
        .contributions()
        .into_iter()
        .find(|c| c.point == SYNTAX_V2_POINT)
        .unwrap();
    let syn_bytes = store
        .read_contribution_payload(json_syn_pkg, &syn_contrib)
        .unwrap();
    let json_rules = ViewportSyntaxRules::parse(&syn_bytes).unwrap();
    let json_syn_req = ViewportSyntaxRequest {
        document_revision: 1,
        language: "json".into(),
        start_line: 0,
        text: json_sample.clone(),
        carry_state: None,
    };
    let json_syn_resp = json_rules.highlight_viewport(&json_syn_req).unwrap();
    validate_viewport_syntax_response(&json_syn_req, &json_syn_resp).unwrap();
    assert!(
        json_syn_resp
            .tokens
            .iter()
            .any(|t| t.category == Category::Constant),
        "JSON viewport highlight should tag true/false/null constants"
    );
    assert!(
        json_syn_resp
            .tokens
            .iter()
            .any(|t| t.category == Category::String),
        "JSON viewport highlight should tag string literals"
    );

    let (json_fold_pkg, _) = catalog
        .select_for_point(FOLDING_POINT, ".json")
        .unwrap()
        .expect("json fold provider");
    let fold_contrib = json_fold_pkg
        .contributions()
        .into_iter()
        .find(|c| c.point == FOLDING_POINT)
        .unwrap();
    let fold_bytes = store
        .read_contribution_payload(json_fold_pkg, &fold_contrib)
        .unwrap();
    let json_folds = FoldingRules::parse(&fold_bytes).unwrap();
    let json_fold_req = FoldingRequest {
        document_revision: 1,
        language: "json".into(),
        start_line: 0,
        total_lines: json_sample.lines().count(),
        text: json_sample.clone(),
    };
    let json_fold_resp = json_folds.fold(&json_fold_req).unwrap();
    validate_folding_response(&json_fold_req, &json_fold_resp).unwrap();
    assert!(!json_fold_resp.ranges.is_empty(), "JSON should produce fold ranges");

    // 2. TOML contribution execution (syntax + fold + outline)
    let toml_sample =
        fs::read_to_string(root.join("grammars/toml/samples/sample.toml")).unwrap();
    let (toml_out_pkg, _) = catalog
        .select_for_point(OUTLINE_POINT, ".toml")
        .unwrap()
        .expect("toml outline provider");
    let toml_out_contrib = toml_out_pkg
        .contributions()
        .into_iter()
        .find(|c| c.point == OUTLINE_POINT)
        .unwrap();
    let toml_out_bytes = store
        .read_contribution_payload(toml_out_pkg, &toml_out_contrib)
        .unwrap();
    let toml_outline = OutlineRules::parse(&toml_out_bytes).unwrap();
    let toml_items = toml_outline.outline(&toml_sample).unwrap();
    validate_outline(&toml_sample, &toml_items).unwrap();
    assert_eq!(toml_items.len(), 4, "expected 4 TOML table/array-table sections");

    let (toml_fold_pkg, _) = catalog
        .select_for_point(FOLDING_POINT, ".toml")
        .unwrap()
        .expect("toml fold provider");
    let toml_fold_contrib = toml_fold_pkg
        .contributions()
        .into_iter()
        .find(|c| c.point == FOLDING_POINT)
        .unwrap();
    let toml_fold_bytes = store
        .read_contribution_payload(toml_fold_pkg, &toml_fold_contrib)
        .unwrap();
    let toml_folds = FoldingRules::parse(&toml_fold_bytes).unwrap();
    let multiline_toml = "[package]\nplugins = [\n  \"json\",\n  \"sql\"\n]\n";
    let toml_fold_req = FoldingRequest {
        document_revision: 1,
        language: "toml".into(),
        start_line: 0,
        total_lines: multiline_toml.lines().count(),
        text: multiline_toml.into(),
    };
    let toml_fold_resp = toml_folds.fold(&toml_fold_req).unwrap();
    validate_folding_response(&toml_fold_req, &toml_fold_resp).unwrap();
    assert_eq!(toml_fold_resp.ranges.len(), 1);

    // 3. SQL contribution execution + 100KB+ chunked viewport with carry_state continuity
    let sql_sample = fs::read_to_string(root.join("grammars/sql/samples/sample.sql")).unwrap();
    let (sql_syn_pkg, _) = catalog
        .select_for_point(SYNTAX_V2_POINT, ".sql")
        .unwrap()
        .expect("sql syntax provider");
    let sql_syn_contrib = sql_syn_pkg
        .contributions()
        .into_iter()
        .find(|c| c.point == SYNTAX_V2_POINT)
        .unwrap();
    let sql_syn_bytes = store
        .read_contribution_payload(sql_syn_pkg, &sql_syn_contrib)
        .unwrap();
    let sql_rules = ViewportSyntaxRules::parse(&sql_syn_bytes).unwrap();

    // Synthesize >100 KiB SQL document containing a block comment spanning a chunk boundary
    let mut big_lines = Vec::with_capacity(2600);
    big_lines.push("/* header start".to_string());
    for i in 0..2400usize {
        if i == 199 {
            // Chunk 0 (lines 0..200) stops right inside the open block comment
            big_lines.push(" * continues across viewport boundary".to_string());
        } else if i == 202 {
            big_lines.push(" * closes block comment */".to_string());
        } else if i < 202 {
            big_lines.push(format!(" * comment filler line {i:04}"));
        } else {
            big_lines.push(format!(
                "SELECT id, name FROM users WHERE id = {i} AND active = TRUE; -- row {i}"
            ));
        }
    }
    let big_sql = big_lines.join("\n");
    assert!(
        big_sql.len() > 100 * 1024,
        "synthetic SQL must exceed 100KB (got {} bytes)",
        big_sql.len()
    );

    let mut carry: Option<String> = None;
    let mut chunk_idx = 0usize;
    let mut saw_carried_comment = false;
    for chunk_lines in big_lines.chunks(200) {
        let start_line = chunk_idx * 200;
        let text = chunk_lines.join("\n");
        let req = ViewportSyntaxRequest {
            document_revision: 7,
            language: "sql".into(),
            start_line,
            text,
            carry_state: carry.clone(),
        };
        let resp = sql_rules.highlight_viewport(&req).unwrap();
        validate_viewport_syntax_response(&req, &resp).unwrap();
        if chunk_idx == 1 {
            assert!(
                carry.is_some(),
                "expected active block-comment carry_state entering chunk 1"
            );
            assert!(
                resp.tokens
                    .iter()
                    .any(|t| t.category == Category::Comment),
                "chunk 1 should inherit block-comment category via carry_state"
            );
            saw_carried_comment = true;
        }
        carry = resp.next_state;
        chunk_idx += 1;
    }
    assert!(saw_carried_comment);

    let (sql_fold_pkg, _) = catalog
        .select_for_point(FOLDING_POINT, ".sql")
        .unwrap()
        .expect("sql fold provider");
    let sql_fold_contrib = sql_fold_pkg
        .contributions()
        .into_iter()
        .find(|c| c.point == FOLDING_POINT)
        .unwrap();
    let sql_fold_bytes = store
        .read_contribution_payload(sql_fold_pkg, &sql_fold_contrib)
        .unwrap();
    let sql_folds = FoldingRules::parse(&sql_fold_bytes).unwrap();
    let sql_fold_req = FoldingRequest {
        document_revision: 1,
        language: "sql".into(),
        start_line: 0,
        total_lines: sql_sample.lines().count(),
        text: sql_sample.clone(),
    };
    let sql_fold_resp = sql_folds.fold(&sql_fold_req).unwrap();
    validate_folding_response(&sql_fold_req, &sql_fold_resp).unwrap();
    assert!(
        sql_fold_resp.ranges.len() >= 2,
        "expected comment fold + CREATE TABLE fold in sample.sql"
    );

    let (sql_out_pkg, _) = catalog
        .select_for_point(OUTLINE_POINT, ".sql")
        .unwrap()
        .expect("sql outline provider");
    let sql_out_contrib = sql_out_pkg
        .contributions()
        .into_iter()
        .find(|c| c.point == OUTLINE_POINT)
        .unwrap();
    let sql_out_bytes = store
        .read_contribution_payload(sql_out_pkg, &sql_out_contrib)
        .unwrap();
    let sql_outline = OutlineRules::parse(&sql_out_bytes).unwrap();
    let sql_items = sql_outline.outline(&sql_sample).unwrap();
    validate_outline(&sql_sample, &sql_items).unwrap();
    assert_eq!(sql_items.len(), 2, "expected CREATE TABLE + CREATE VIEW outline entries");
}

#[test]
fn p004_v03_tamper_rejection_and_ed25519_signing() {
    let tmp = TempDir::new().unwrap();
    let gdir = repo_root().join("grammars").join("sql");
    let signed_pkg = tmp.path().join("sql-signed.apepkg");

    let key_path = tmp.path().join("publisher-key.json");
    let kp = KeyPairFile::generate("auto-stack-ci").unwrap();
    kp.save(&key_path).unwrap();
    let key_str = key_path.to_string_lossy().to_string();

    let summary = pack_cli_to(
        &gdir,
        &signed_pkg,
        &["--sign-key", &key_str, "--publisher", "auto-stack"],
    );
    assert_eq!(summary["signed"], true);
    assert_eq!(summary["publisher"], "auto-stack");
    assert_eq!(summary["key_id"], "auto-stack-ci");

    let inspected = inspect_cli_json(&signed_pkg);
    assert!(inspected.signed);
    assert_eq!(inspected.publisher.as_deref(), Some("auto-stack"));
    assert_eq!(inspected.key_id.as_deref(), Some("auto-stack-ci"));

    let ape_pkg = inspect_apepkg(&signed_pkg).unwrap();
    assert!(ape_pkg.signature().is_some());

    // Register trusted publisher key in host PackageStore and sideload signed package cleanly.
    let store = PackageStore::for_host(tmp.path().join("host-store"), "autoedit").unwrap();
    store
        .update_trust(|cfg| {
            cfg.add_publisher_key("auto-stack", "auto-stack-ci", &kp.public_key_hex)
        })
        .unwrap();
    sideload_apepkg(&store, 0, &signed_pkg, |_, _| Ok(())).unwrap();

    // Flip 1 byte in payload tail and confirm both CLI inspect-pkg and auto_ape reject it.
    let tampered = tmp.path().join("tampered.apepkg");
    let mut bytes = fs::read(&signed_pkg).unwrap();
    let flip_idx = bytes.len() - 5;
    bytes[flip_idx] ^= 0x42;
    fs::write(&tampered, &bytes).unwrap();

    let inspect_tampered = run_cli(&["inspect-pkg", &tampered.to_string_lossy()]);
    assert!(
        !inspect_tampered.status.success(),
        "inspect-pkg must fail on tampered .apepkg"
    );
    assert!(
        inspect_apepkg(&tampered).is_err(),
        "auto_ape::inspect_apepkg must reject tampered .apepkg"
    );
}

#[test]
fn p004_v04_hot_reload_upgrade_without_recompiling() {
    let tmp = TempDir::new().unwrap();
    let root = repo_root();
    let sql_dir = tmp.path().join("sql-hot");
    copy_dir_recursive(&root.join("grammars").join("sql"), &sql_dir);

    let store = PackageStore::for_host(tmp.path().join("hot-store"), "autoedit").unwrap();

    // Install v0.1.0
    let pkg_v1 = tmp.path().join("sql-0.1.0.apepkg");
    pack_cli_to(&sql_dir, &pkg_v1, &[]);
    let cat1 = sideload_apepkg(&store, 0, &pkg_v1, |_, _| Ok(())).unwrap();
    let (p1, _) = cat1.select_for_point(SYNTAX_V2_POINT, ".sql").unwrap().unwrap();
    let c1 = p1
        .contributions()
        .into_iter()
        .find(|c| c.point == SYNTAX_V2_POINT)
        .unwrap();
    let rules_v1 =
        ViewportSyntaxRules::parse(&store.read_contribution_payload(p1, &c1).unwrap()).unwrap();
    let sample_fetch = "FETCH FIRST 10 ROWS;";
    let resp_v1 = rules_v1
        .highlight_viewport(&ViewportSyntaxRequest {
            document_revision: 1,
            language: "sql".into(),
            start_line: 0,
            text: sample_fetch.into(),
            carry_state: None,
        })
        .unwrap();
    assert!(
        !resp_v1.tokens.iter().any(|t| &sample_fetch[t.start..t.end] == "FETCH" && t.category == Category::Keyword),
        "FETCH must not be a keyword before upgrade"
    );

    // Modify grammar.at + highlights.at + pack.at for v0.2.0 and hot-reload into same store
    let g_src = fs::read_to_string(sql_dir.join("grammar.at")).unwrap();
    let g_v2 = g_src.replace(
        "kw-select { literal: \"SELECT\", ignore-case: true }",
        "kw-select { literal: \"SELECT\", ignore-case: true }\n        kw-fetch { literal: \"FETCH\", ignore-case: true }",
    );
    fs::write(sql_dir.join("grammar.at"), g_v2).unwrap();

    let h_src = fs::read_to_string(sql_dir.join("highlights.at")).unwrap();
    let h_v2 = h_src.replace(
        "token(of: \"kw-select\", capture: \"keyword\")",
        "token(of: \"kw-select\", capture: \"keyword\")\n    token(of: \"kw-fetch\", capture: \"keyword\")",
    );
    fs::write(sql_dir.join("highlights.at"), h_v2).unwrap();
    fs::write(
        sql_dir.join("pack.at"),
        "pack(\n    id: \"auto.lang.sql\",\n    version: \"0.2.0\",\n    language: \"sql\",\n    suffixes: [\".sql\"],\n    host: \"autoedit\",\n    host_api: \"1.0.0\"\n)\n",
    )
    .unwrap();

    let pkg_v2 = tmp.path().join("sql-0.2.0.apepkg");
    pack_cli_to(&sql_dir, &pkg_v2, &[]);
    let cat2 = store
        .apply_with(cat1.revision(), ApeCommand::Update(&pkg_v2), |_, _| Ok(()))
        .unwrap();
    assert_eq!(cat2.active_version("auto.lang.sql"), Some("0.2.0"));

    let (p2, _) = cat2.select_for_point(SYNTAX_V2_POINT, ".sql").unwrap().unwrap();
    let c2 = p2
        .contributions()
        .into_iter()
        .find(|c| c.point == SYNTAX_V2_POINT)
        .unwrap();
    let rules_v2 =
        ViewportSyntaxRules::parse(&store.read_contribution_payload(p2, &c2).unwrap()).unwrap();
    let resp_v2 = rules_v2
        .highlight_viewport(&ViewportSyntaxRequest {
            document_revision: 2,
            language: "sql".into(),
            start_line: 0,
            text: sample_fetch.into(),
            carry_state: None,
        })
        .unwrap();
    assert!(
        resp_v2
            .tokens
            .iter()
            .any(|t| &sample_fetch[t.start..t.end] == "FETCH" && t.category == Category::Keyword),
        "FETCH must immediately highlight as keyword after hot-reload upgrade"
    );
}

#[test]
fn p004_v05_optional_flags_no_apg_and_invalid_id_rejection() {
    let tmp = TempDir::new().unwrap();
    let gdir = repo_root().join("grammars").join("json");

    let no_apg_pkg = tmp.path().join("json-no-apg.apepkg");
    let summary = pack_cli_to(&gdir, &no_apg_pkg, &["--no-apg"]);
    assert_eq!(summary["embedded_apg"], false);

    let report = inspect_cli_json(&no_apg_pkg);
    assert!(!report.has_embedded_apg);
    assert!(extract_apg_from_apepkg(&no_apg_pkg).is_err());

    for bad_id in ["INVALID_ID", ".starts-with-dot", "has space"] {
        let bad_out = tmp.path().join("should-not-exist.apepkg");
        let out = run_cli(&[
            "pack",
            &gdir.to_string_lossy(),
            "-o",
            &bad_out.to_string_lossy(),
            "--id",
            bad_id,
        ]);
        assert!(
            !out.status.success(),
            "expected pack to reject invalid id `{bad_id}`"
        );
        assert!(
            !bad_out.exists(),
            "rejected pack must not leave output file `{}`",
            bad_out.display()
        );
    }
}
