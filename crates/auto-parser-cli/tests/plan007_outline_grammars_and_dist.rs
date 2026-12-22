use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use auto_ape::KeyPairFile;
use auto_parser_core::{
    check_grammar_file_all, compile_grammar, compile_highlights, compile_injections,
    compile_outline, discover_and_run_corpus_with_queries, outline_tree_session,
    render_outline_tree_text, verify_pack_dist, ApgArtifact, CoreError, InjectionSession,
    LanguageRegistry, LineRange, ParserSession, TextEditSpec,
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

#[test]
fn p007_v01_hierarchical_outline_cst_sections_apg_and_cli() {
    let tmp = TempDir::new().unwrap();
    let root = repo_root();

    let ts_dir = root.join("grammars/tsmini");
    let ts_grammar = ts_dir.join("grammar.at");
    let ts_outline = ts_dir.join("outline.at");
    let ts_sample = ts_dir.join("samples/sample.ts");
    let ts_apg = tmp.path().join("tsmini.apg");

    // 1. CLI `check --outline` & `compile --outline` embed OUT1 into `.apg`.
    let check_out = run_cli(&[
        "check",
        ts_grammar.to_str().unwrap(),
        "--outline",
        ts_outline.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        check_out.status.success(),
        "check --outline failed: {}",
        String::from_utf8_lossy(&check_out.stderr)
    );
    let check_json: Value = serde_json::from_slice(&check_out.stdout).unwrap();
    assert_eq!(check_json["has_outline"], true);

    let comp_out = run_cli(&[
        "compile",
        ts_grammar.to_str().unwrap(),
        "-o",
        ts_apg.to_str().unwrap(),
        "--outline",
        ts_outline.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        comp_out.status.success(),
        "compile --outline failed: {}",
        String::from_utf8_lossy(&comp_out.stderr)
    );
    let comp_json: Value = serde_json::from_slice(&comp_out.stdout).unwrap();
    assert_eq!(comp_json["has_outline"], true);

    let art = ApgArtifact::read_from_file(&ts_apg).unwrap();
    let decoded_outline = art
        .decode_outline()
        .unwrap()
        .expect("expected OUT1 payload embedded in .apg");
    assert!(!decoded_outline.rules.is_empty());

    // 2. CLI `outline --apg --tree --json` produces hierarchical CST outline, while `--flat` keeps legacy flat entries.
    let tree_cli = run_cli(&[
        "outline",
        "--apg",
        ts_apg.to_str().unwrap(),
        ts_sample.to_str().unwrap(),
        "--tree",
        "--json",
    ]);
    assert!(
        tree_cli.status.success(),
        "outline --tree failed: {}",
        String::from_utf8_lossy(&tree_cli.stderr)
    );
    let tree_json: Value = serde_json::from_slice(&tree_cli.stdout).unwrap();
    let items = tree_json["items"].as_array().unwrap();
    assert_eq!(items.len(), 3, "expected interface, class, function at top level");
    assert_eq!(items[0]["kind"], "interface");
    assert_eq!(items[0]["name"], "WidgetConfig");
    assert_eq!(items[1]["kind"], "class");
    assert_eq!(items[1]["name"], "CounterWidget");
    let methods = items[1]["children"].as_array().unwrap();
    assert_eq!(methods.len(), 2);
    assert_eq!(methods[0]["kind"], "method");
    assert_eq!(methods[0]["name"], "mount");
    assert_eq!(methods[0]["children"][0]["kind"], "variable");
    assert_eq!(methods[0]["children"][0]["name"], "start");
    assert_eq!(methods[1]["kind"], "method");
    assert_eq!(methods[1]["name"], "increment");
    assert_eq!(items[2]["kind"], "function");
    assert_eq!(items[2]["name"], "initWidget");

    // Backward compatibility: `--flat` preserves the legacy flat `OutlineEntry` output on flat-enabled grammars (`autodown`).
    let flat_cli = run_cli(&[
        "outline",
        "--grammar",
        root.join("grammars/autodown/grammar.at").to_str().unwrap(),
        root.join("grammars/autodown/samples/sample.md").to_str().unwrap(),
        "--flat",
        "--json",
    ]);
    assert!(flat_cli.status.success());
    let flat_json: Value = serde_json::from_slice(&flat_cli.stdout).unwrap();
    let flat_items = flat_json["items"].as_array().unwrap();
    assert!(!flat_items.is_empty());
    assert!(flat_items.iter().all(|it| it.get("children").is_none()));

    // 3. Section folding (`autodown` & `toml`) + post-edit incremental == fresh equivalence.
    let ad_src = fs::read_to_string(root.join("grammars/autodown/grammar.at")).unwrap();
    let ad_out_src = fs::read_to_string(root.join("grammars/autodown/outline.at")).unwrap();
    let ad_prog = compile_grammar(&ad_src, None).unwrap();
    let ad_out = compile_outline(&ad_out_src, &ad_prog).unwrap();
    let md_doc = "# Top\n## Mid\n### Leaf\n## Sibling\n";
    let mut session = ParserSession::new(ad_prog.clone(), md_doc).unwrap();
    let tree_before = outline_tree_session(&session, Some(&ad_out)).unwrap();
    assert_eq!(
        render_outline_tree_text(&tree_before),
        "section Top\n  section Mid\n    section Leaf\n  section Sibling\n"
    );

    let leaf_pos = md_doc.find("Leaf").unwrap() as u64;
    let edit = TextEditSpec {
        start: leaf_pos,
        end: leaf_pos + 4,
        insert: "Node".into(),
    };
    session.apply_edits_verified(&[edit]).unwrap();
    let fresh_src = session.source_text().unwrap();
    let fresh = ParserSession::new(ad_prog, &fresh_src).unwrap();
    let inc_tree = outline_tree_session(&session, Some(&ad_out)).unwrap();
    let fresh_tree = outline_tree_session(&fresh, Some(&ad_out)).unwrap();
    assert_eq!(inc_tree, fresh_tree);
    assert_eq!(
        render_outline_tree_text(&inc_tree),
        "section Top\n  section Mid\n    section Node\n  section Sibling\n"
    );
}

#[test]
fn p007_v02_mainstream_grammars_check_corpus_and_lossless() {
    let root = repo_root();
    let grammars_dir = root.join("grammars");

    let expected_outline = ["autodown", "css", "html", "toml", "tsmini", "yaml"];
    for lang in [
        "autodown", "css", "html", "json", "pymini", "sql", "toml", "tsmini", "yaml",
    ] {
        let dir = grammars_dir.join(lang);
        let hl = dir.join("highlights.at");
        let fld = dir.join("folds.at");
        let inj = dir.join("injections.at");
        let out = dir.join("outline.at");

        let summary = check_grammar_file_all(
            &dir.join("grammar.at"),
            None,
            hl.is_file().then_some(hl.as_path()),
            fld.is_file().then_some(fld.as_path()),
            inj.is_file().then_some(inj.as_path()),
            out.is_file().then_some(out.as_path()),
        )
        .unwrap_or_else(|e| panic!("check failed for `{lang}`: {e}"));
        assert_eq!(summary.has_outline, expected_outline.contains(&lang));
    }

    let corpus = discover_and_run_corpus_with_queries(
        &grammars_dir,
        None,
        None,
        None,
        None,
        None,
        None,
        false,
    )
    .unwrap();
    assert_eq!(corpus.total_packs, 16);
    assert_eq!(corpus.failed, 0, "corpus failures found: {corpus:#?}");
    assert!(corpus.passed >= 28);

    // Every new sample parses cleanly with zero diagnostics and strict lossless verification.
    for (lang, sample_rel) in [
        ("yaml", "samples/sample.yaml"),
        ("tsmini", "samples/sample.ts"),
        ("css", "samples/sample.css"),
        ("html", "samples/sample.html"),
    ] {
        let gsrc = fs::read_to_string(grammars_dir.join(lang).join("grammar.at")).unwrap();
        let ssrc = fs::read_to_string(grammars_dir.join(lang).join(sample_rel)).unwrap();
        let prog = compile_grammar(&gsrc, None).unwrap();
        let session = ParserSession::new(prog, &ssrc).unwrap();
        assert!(
            session.diagnostics().is_empty(),
            "`{lang}` sample had diagnostics: {:?}",
            session.diagnostics()
        );
        session.verify_lossless().unwrap();
    }
}

#[test]
fn p007_v03_html_mixed_style_script_injection_and_reuse() {
    let root = repo_root();
    let html_dir = root.join("grammars/html");
    let html_g = fs::read_to_string(html_dir.join("grammar.at")).unwrap();
    let html_h = fs::read_to_string(html_dir.join("highlights.at")).unwrap();
    let html_i = fs::read_to_string(html_dir.join("injections.at")).unwrap();

    let prog = compile_grammar(&html_g, None).unwrap();
    let hl = compile_highlights(&html_h, &prog).unwrap();
    let inj = compile_injections(&html_i, &prog).unwrap();

    let mut reg = LanguageRegistry::new();
    for child in ["css", "tsmini"] {
        reg.register_grammar_dir(None, &root.join("grammars").join(child))
            .unwrap();
    }

    let doc = concat!(
        "<!DOCTYPE html>\n",
        "<html lang=\"en\">\n",
        "  <head>\n",
        "    <style>\n",
        "body { color: #111827; }\n",
        "    </style>\n",
        "  </head>\n",
        "  <body>\n",
        "    <h1>Hello</h1>\n",
        "    <script>\n",
        "function boot(): number {\n",
        "  return 1;\n",
        "}\n",
        "    </script>\n",
        "  </body>\n",
        "</html>\n"
    );

    let mut isess = InjectionSession::new(prog, Some(hl), inj, reg, doc).unwrap();
    isess.verify_lossless().unwrap();
    assert_eq!(isess.regions().len(), 2);
    assert_eq!(isess.regions()[0].resolved_lang, "css");
    assert_eq!(isess.regions()[1].resolved_lang, "tsmini");

    let css_before = Rc::clone(isess.regions()[0].embedded.as_ref().unwrap());
    let ts_before = Rc::clone(isess.regions()[1].embedded.as_ref().unwrap());

    let joint = auto_parser_core::highlight_injected_session(
        &isess,
        Some(LineRange {
            start_line: 1,
            end_line: 20,
        }),
    )
    .unwrap();
    assert!(joint.windows(2).all(|w| w[0].end <= w[1].start));
    assert!(joint
        .iter()
        .any(|s| s.language == "html" && &doc[s.start as usize..s.end as usize] == "html"));
    assert!(joint
        .iter()
        .any(|s| s.language == "css" && &doc[s.start as usize..s.end as usize] == "#111827"));
    assert!(joint
        .iter()
        .any(|s| s.language == "tsmini" && &doc[s.start as usize..s.end as usize] == "boot"));

    // Edit unrelated HTML text ("Hello" -> "World") and verify 100% Rc child reuse.
    let hello_pos = doc.find("Hello").unwrap();
    let stats = isess
        .apply_edits(&[TextEditSpec {
            start: hello_pos as u64,
            end: (hello_pos + 5) as u64,
            insert: "World".into(),
        }])
        .unwrap();
    assert_eq!(stats.reused_children, 2);
    assert_eq!(stats.reparsed_children, 0);
    assert!(Rc::ptr_eq(&css_before, isess.regions()[0].embedded.as_ref().unwrap()));
    assert!(Rc::ptr_eq(&ts_before, isess.regions()[1].embedded.as_ref().unwrap()));
    isess.verify_lossless().unwrap();
    isess.verify_eq_fresh().unwrap();

    // CLI `parse --inject-dir grammars grammars/html/samples/sample.html --verify-lossless --json`
    let cli_out = run_cli(&[
        "parse",
        "--grammar",
        html_dir.join("grammar.at").to_str().unwrap(),
        "--injections",
        html_dir.join("injections.at").to_str().unwrap(),
        "--inject-dir",
        root.join("grammars").to_str().unwrap(),
        html_dir.join("samples/sample.html").to_str().unwrap(),
        "--verify-lossless",
        "--json",
    ]);
    assert!(
        cli_out.status.success(),
        "html CLI inject parse failed: {}",
        String::from_utf8_lossy(&cli_out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&cli_out.stdout).unwrap();
    assert_eq!(parsed["error_count"], 0);
    let injs = parsed["injections"].as_array().unwrap();
    assert_eq!(injs.len(), 2);
    assert_eq!(injs[0]["language"], "css");
    assert_eq!(injs[0]["loaded"], true);
    assert_eq!(injs[1]["language"], "tsmini");
    assert_eq!(injs[1]["loaded"], true);
}

#[test]
fn p007_v04_pack_all_dist_manifest_and_verify_tamper() {
    let tmp = TempDir::new().unwrap();
    let root = repo_root();
    let grammars_dir = root.join("grammars");
    let dist_dir = tmp.path().join("dist");
    let key_path = tmp.path().join("dist-key.json");
    let kp = KeyPairFile::generate("auto-parser-dist-key").unwrap();
    kp.save(&key_path).unwrap();

    // 1. CLI `pack-all` emits all 9 signed `.apepkg` files + `manifest.json` (`auto-parser.dist/v1`).
    let pack_out = run_cli(&[
        "pack-all",
        grammars_dir.to_str().unwrap(),
        "-o",
        dist_dir.to_str().unwrap(),
        "--sign-key",
        key_path.to_str().unwrap(),
        "--publisher",
        "auto-stack",
        "--json",
    ]);
    assert!(
        pack_out.status.success(),
        "pack-all failed: {}",
        String::from_utf8_lossy(&pack_out.stderr)
    );
    let pack_json: Value = serde_json::from_slice(&pack_out.stdout).unwrap();
    assert_eq!(pack_json["schema"], "auto-parser.dist/v1");
    assert_eq!(pack_json["package_count"], 16);

    let pkgs = pack_json["packages"].as_array().unwrap();
    assert_eq!(pkgs.len(), 16);
    let html_entry = pkgs.iter().find(|p| p["language"] == "html").unwrap();
    assert_eq!(html_entry["has_outline"], true);
    assert_eq!(html_entry["has_injections"], true);
    assert_eq!(html_entry["signed"], true);

    // Inspect HTML package directly via CLI `inspect-pkg`.
    let inspect_out = run_cli(&[
        "inspect-pkg",
        dist_dir.join("html.apepkg").to_str().unwrap(),
        "--json",
    ]);
    assert!(inspect_out.status.success());
    let inspect_json: Value = serde_json::from_slice(&inspect_out.stdout).unwrap();
    assert_eq!(inspect_json["has_outline"], true);
    assert_eq!(inspect_json["has_injections"], true);
    assert_eq!(inspect_json["apg_info"]["has_outline"], true);

    // 2. CLI `verify-dist` passes 9/9 on intact dist directory.
    let verify_out = run_cli(&["verify-dist", dist_dir.to_str().unwrap(), "--json"]);
    assert!(
        verify_out.status.success(),
        "verify-dist failed: {}",
        String::from_utf8_lossy(&verify_out.stderr)
    );
    let verify_json: Value = serde_json::from_slice(&verify_out.stdout).unwrap();
    assert_eq!(verify_json["package_count"], 16);
    assert_eq!(verify_json["verified"], 16);

    // 3. Negative control: 1-byte tamper of `yaml.apepkg` causes `verify-dist` to fail.
    let yaml_pkg = dist_dir.join("yaml.apepkg");
    let mut bytes = fs::read(&yaml_pkg).unwrap();
    let idx = bytes.len() - 1;
    bytes[idx] ^= 0x01;
    fs::write(&yaml_pkg, &bytes).unwrap();

    let tamper_err = verify_pack_dist(&dist_dir).unwrap_err();
    assert!(matches!(tamper_err, CoreError::IntegrityMismatch));

    let bad_cli = run_cli(&["verify-dist", dist_dir.to_str().unwrap()]);
    assert!(!bad_cli.status.success());
}
