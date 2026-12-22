use std::fs;
use std::path::PathBuf;
use std::process::Command;

use auto_ape::pkg::{read_apepkg, write_apepkg};
use auto_ape::{ExtensionRegistry, PackageStore, EDITOR_PARSER_POINT};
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
fn p023_pack_emits_editor_parser_v1_and_legacy_json_projections() {
    let tmp = TempDir::new().unwrap();
    let root = repo_root();

    for lang in ["tsmini", "pymini", "json", "html", "autodown"] {
        let gdir = root.join("grammars").join(lang);
        let out_pkg = tmp.path().join(format!("{lang}.apepkg"));
        let pack_out = run_cli(&[
            "pack",
            gdir.to_str().unwrap(),
            "-o",
            out_pkg.to_str().unwrap(),
            "--json",
        ]);
        assert!(
            pack_out.status.success(),
            "pack {lang} failed: {}",
            String::from_utf8_lossy(&pack_out.stderr)
        );

        let inspect_out = run_cli(&["inspect-pkg", out_pkg.to_str().unwrap(), "--json"]);
        assert!(
            inspect_out.status.success(),
            "inspect-pkg {lang} failed: {}",
            String::from_utf8_lossy(&inspect_out.stderr)
        );
        let json: Value = serde_json::from_slice(&inspect_out.stdout).expect("valid inspect json");
        assert_eq!(json["has_embedded_apg"], true, "{lang} must embed grammar.apg");
        assert_eq!(
            json["editor_parser"]["grammar_binding_ok"], true,
            "{lang} editor_parser binding must pass"
        );
        let entries = json["entries"].as_array().expect("entries array");
        assert!(
            entries.iter().any(|e| e == "parser_manifest.json"),
            "{lang} must contain parser_manifest.json"
        );
        assert!(
            entries.iter().any(|e| e == "syntax_v2.json"),
            "{lang} must keep legacy syntax_v2.json"
        );
        assert!(
            entries.iter().any(|e| e == "folding.json"),
            "{lang} must keep legacy folding.json"
        );

        let contribs = json["contributions"].as_array().expect("contributions");
        assert!(
            contribs.iter().any(|c| c["point"] == EDITOR_PARSER_POINT),
            "{lang} must declare editor.parser/v1"
        );

        // Tampering 1 byte of grammar.apg must fail both inspect-pkg and PackageStore sideload.
        let tampered = tmp.path().join(format!("{lang}.tampered.apepkg"));
        let mut raw_entries = read_apepkg(&out_pkg).unwrap();
        raw_entries.get_mut("grammar.apg").unwrap()[0] ^= 0xff;
        write_apepkg(&raw_entries, &tampered).unwrap();

        let bad_inspect = run_cli(&["inspect-pkg", tampered.to_str().unwrap(), "--json"]);
        assert!(
            !bad_inspect.status.success(),
            "tampered {lang} must fail inspect-pkg"
        );

        let store_dir = tmp.path().join(format!("store-{lang}"));
        let store = PackageStore::for_host(&store_dir, "autoedit").unwrap();
        assert!(
            store
                .apply(0, auto_ape::Command::Install(&tampered))
                .is_err(),
            "tampered {lang} must fail PackageStore install"
        );
    }

    // Valid json pack (no compiler.dialect/v1) passes full autoedit registry admission.
    let json_pkg = tmp.path().join("json.apepkg");
    let json_store_dir = tmp.path().join("store-json-ok");
    let json_store = PackageStore::for_host(&json_store_dir, "autoedit").unwrap();
    let json_cat = json_store.apply(0, auto_ape::Command::Install(&json_pkg)).unwrap();
    let (jpkg, jcontrib, _) = json_cat
        .select_contribution(EDITOR_PARSER_POINT, ".json")
        .expect("select_contribution ok")
        .expect("editor.parser/v1 selectable by .json");
    ExtensionRegistry::autoedit_default()
        .verify_package("autoedit", &jpkg)
        .expect("autoedit registry admits pure editor.parser/v1 pack");
    let jbundle = json_store.read_editor_parser_bundle(&jpkg, &jcontrib).unwrap();
    assert_eq!(jbundle.manifest.grammar_entry, "grammar.apg");
    assert!(jbundle.symbols.is_none());

    // Valid tsmini pack installs cleanly and exposes editor.parser/v1 bundle.
    let ts_pkg = tmp.path().join("tsmini.apepkg");
    let store_dir = tmp.path().join("store-ok");
    let store = PackageStore::for_host(&store_dir, "autoedit").unwrap();
    let cat = store.apply(0, auto_ape::Command::Install(&ts_pkg)).unwrap();
    let (pkg, contrib, _) = cat
        .select_contribution(EDITOR_PARSER_POINT, ".tsm")
        .expect("select_contribution ok")
        .expect("editor.parser/v1 selectable by suffix");
    let bundle = store.read_editor_parser_bundle(&pkg, &contrib).unwrap();
    assert_eq!(bundle.manifest.grammar_entry, "grammar.apg");
    assert!(bundle.symbols.is_some());

    // Layer A purity check on auto-parser-core/Cargo.toml.
    let core_toml = fs::read_to_string(root.join("crates/auto-parser-core/Cargo.toml")).unwrap();
    for forbidden in [
        "ace-core",
        "ace-lowering",
        "ace-av-core",
        "ace-a2x-core",
        "auto-parser-dialect",
    ] {
        assert!(
            !core_toml.contains(forbidden),
            "Layer A Cargo.toml must stay free of `{forbidden}`"
        );
    }
}
