use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicBool;

use auto_ape::pkg::{read_apepkg, write_apepkg};
use auto_ape::{PackageStore, EDITOR_PARSER_POINT};
use auto_parser_core::{
    compile_grammar, compile_symbols, extract_apg_from_apepkg, extract_file_symbols_from_text,
    ApgArtifact, SymbolProgram, WorkspaceIndexBudget, WorkspaceSymbolIndex,
    EMBEDDED_SYMBOLS_ENTRY,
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
fn p024_v01_symbols_codec_roundtrip_negative_controls_and_apg_compat() {
    let root = repo_root();
    let g_src = fs::read_to_string(root.join("grammars/tsmini/grammar.at")).unwrap();
    let s_src = fs::read_to_string(root.join("grammars/tsmini/symbols.at")).unwrap();
    let prog = compile_grammar(&g_src, None).unwrap();
    let sym = compile_symbols(&s_src, &prog).unwrap();

    // Canonical roundtrip.
    let encoded = sym.encode_canonical().unwrap();
    let decoded = SymbolProgram::decode_canonical(&encoded, &prog).unwrap();
    assert_eq!(sym, decoded);

    // 1-byte tamper rejected.
    let mut bad = encoded.clone();
    bad[0] ^= 0xff;
    assert!(SymbolProgram::decode_canonical(&bad, &prog).is_err());

    // Trailing byte rejected.
    let mut trailing = encoded.clone();
    trailing.push(0);
    assert!(SymbolProgram::decode_canonical(&trailing, &prog).is_err());

    // Unknown rule / field negative controls.
    assert!(compile_symbols(
        r#"symbols(version: 1) { decl(rule: "nonexistent", kind: "function", name: "@name") }"#,
        &prog
    )
    .is_err());
    assert!(compile_symbols(
        r#"symbols(version: 1) { decl(rule: "fn-decl", kind: "function", name: "@nope") }"#,
        &prog
    )
    .is_err());
    assert!(compile_symbols(
        r#"symbols(version: 1) { decl(rule: "fn-decl", kind: "function", name: "@name", bogus: "1") }"#,
        &prog
    )
    .is_err());

    // Legacy APG1 without SYM1 flag stays 100% compatible.
    let legacy_bytes = ApgArtifact::new(prog.clone(), None, None, None).encode().unwrap();
    let legacy_decoded = ApgArtifact::decode(&legacy_bytes).unwrap();
    assert!(legacy_decoded.symbols_payload.is_none());
    assert!(legacy_decoded.decode_symbols().unwrap().is_none());

    // APG1 with SYM1 flag roundtrips cleanly.
    let with_sym_bytes = ApgArtifact::new(prog.clone(), None, None, None)
        .with_symbols_payload(Some(encoded))
        .encode()
        .unwrap();
    let with_sym_decoded = ApgArtifact::decode(&with_sym_bytes).unwrap();
    assert_eq!(with_sym_decoded.decode_symbols().unwrap(), Some(sym));
}

#[test]
fn p024_v02_v03_cold_body_invalidation_and_cross_file_nav_hover() {
    let root = repo_root();
    let g_src = fs::read_to_string(root.join("grammars/tsmini/grammar.at")).unwrap();
    let s_src = fs::read_to_string(root.join("grammars/tsmini/symbols.at")).unwrap();
    let prog = compile_grammar(&g_src, None).unwrap();
    let sym = compile_symbols(&s_src, &prog).unwrap();

    let lib_v1 = "// Adds one to input.\nfunction helper(x: number): number {\n    return x + 1;\n}\n\nclass Greeter {\n    greet(name: string): string {\n        return name;\n    }\n}\n";
    let lib_v2_body_only = "// Adds one to input.\nfunction helper(x: number): number {\n    let tmp = x + 2;\n    return tmp * 3;\n}\n\nclass Greeter {\n    greet(name: string): string {\n        return name;\n    }\n}\n";
    let lib_v3_sig_change = "// Adds one to input.\nfunction helper(x: number, y: number): number {\n    return x + y;\n}\n\nclass Greeter {\n    greet(name: string): string {\n        return name;\n    }\n}\n";
    let main_src = "function main(): number {\n    return helper(42);\n}\n";

    let mut idx = WorkspaceSymbolIndex::default();
    let t_lib1 = extract_file_symbols_from_text("file:///ws/lib.ts", &prog, &sym, lib_v1).unwrap();
    let o1 = idx.upsert_file_table(t_lib1, lib_v1.len());
    assert!(o1.interface_changed);
    assert_eq!(o1.cross_file_rebuilds, 1);

    let t_main = extract_file_symbols_from_text("file:///ws/main.ts", &prog, &sym, main_src).unwrap();
    let o_main = idx.upsert_file_table(t_main, main_src.len());
    assert!(o_main.interface_changed);
    assert_eq!(o_main.cross_file_rebuilds, 2);

    // Cold body edit does NOT invalidate interface_hash or increment cross_file_rebuilds.
    let t_lib2 =
        extract_file_symbols_from_text("file:///ws/lib.ts", &prog, &sym, lib_v2_body_only).unwrap();
    let o2 = idx.upsert_file_table(t_lib2, lib_v2_body_only.len());
    assert!(!o2.interface_changed, "cold body edit must keep interface_hash");
    assert_eq!(o2.cross_file_rebuilds, 2);

    // Cross-file go-to-definition from `helper` call in main.ts (line 2, col 12).
    let defs = idx.find_definitions("file:///ws/main.ts", 2, 12);
    assert_eq!(defs.len(), 1, "expected 1 definition for helper: {defs:?}");
    assert_eq!(defs[0].uri, "file:///ws/lib.ts");
    assert_eq!(defs[0].line, 2);

    // Cross-file references include both lib.ts and main.ts.
    let refs = idx.find_references("file:///ws/main.ts", 2, 12, true);
    assert!(refs.iter().any(|r| r.uri == "file:///ws/lib.ts"));
    assert!(refs.iter().any(|r| r.uri == "file:///ws/main.ts"));

    // Hover returns signature + doc comment.
    let hover = idx.hover_at("file:///ws/main.ts", 2, 12).expect("hover hit");
    assert!(hover.signature.contains("helper"), "hover: {hover:?}");
    assert_eq!(hover.doc_summary.as_deref(), Some("Adds one to input."));

    // Nested class -> method present.
    let ws_greet = idx.workspace_symbols("greet", 10);
    assert!(
        ws_greet.iter().any(|m| m.scope_path == ["Greeter"]),
        "expected Greeter::greet scope_path: {ws_greet:?}"
    );

    // Signature edit DOES increment cross_file_rebuilds.
    let t_lib3 =
        extract_file_symbols_from_text("file:///ws/lib.ts", &prog, &sym, lib_v3_sig_change).unwrap();
    let o3 = idx.upsert_file_table(t_lib3, lib_v3_sig_change.len());
    assert!(o3.interface_changed);
    assert_eq!(o3.cross_file_rebuilds, 3);
}

#[test]
fn p024_v04_pack_symbols_tamper_budget_cancel_and_layer_a_purity() {
    let tmp = TempDir::new().unwrap();
    let root = repo_root();

    // Pack tsmini and verify symbols.sym1 embedded + inspect report + tamper rejection.
    let ts_pkg = tmp.path().join("tsmini.apepkg");
    let pack_out = run_cli(&[
        "pack",
        root.join("grammars/tsmini").to_str().unwrap(),
        "-o",
        ts_pkg.to_str().unwrap(),
        "--json",
    ]);
    assert!(pack_out.status.success(), "{}", String::from_utf8_lossy(&pack_out.stderr));

    let insp_out = run_cli(&["inspect-pkg", ts_pkg.to_str().unwrap(), "--json"]);
    assert!(insp_out.status.success(), "{}", String::from_utf8_lossy(&insp_out.stderr));
    let json: Value = serde_json::from_slice(&insp_out.stdout).unwrap();
    assert_eq!(json["apg_info"]["has_symbols"], true);
    assert_eq!(json["editor_parser"]["symbols_binding_ok"], true);
    let entries = json["entries"].as_array().unwrap();
    assert!(entries.iter().any(|e| e == EMBEDDED_SYMBOLS_ENTRY));

    let apg = extract_apg_from_apepkg(&ts_pkg).unwrap();
    assert!(apg.decode_symbols().unwrap().is_some());

    // Tampering 1 byte of symbols.sym1 must fail inspect-pkg and PackageStore install.
    let tampered = tmp.path().join("tsmini.bad-sym.apepkg");
    let mut raw = read_apepkg(&ts_pkg).unwrap();
    raw.get_mut(EMBEDDED_SYMBOLS_ENTRY).unwrap()[0] ^= 0xff;
    write_apepkg(&raw, &tampered).unwrap();
    assert!(!run_cli(&["inspect-pkg", tampered.to_str().unwrap(), "--json"])
        .status
        .success());
    let store = PackageStore::for_host(tmp.path().join("store"), "autoedit").unwrap();
    assert!(store.apply(0, auto_ape::Command::Install(&tampered)).is_err());

    // Valid pack loads symbols bytes through PackageStore.
    let ok_store = PackageStore::for_host(tmp.path().join("store-ok"), "autoedit").unwrap();
    let cat = ok_store.apply(0, auto_ape::Command::Install(&ts_pkg)).unwrap();
    let (pkg, contrib, _) = cat.select_contribution(EDITOR_PARSER_POINT, ".tsm").unwrap().unwrap();
    let bundle = ok_store.read_editor_parser_bundle(&pkg, &contrib).unwrap();
    assert!(bundle.symbols.is_some());

    // WorkspaceIndexBudget & CancelFlag negative controls.
    let ws_dir = tmp.path().join("ws");
    fs::create_dir_all(&ws_dir).unwrap();
    fs::write(ws_dir.join("a.ts"), "function a(): number { return 1; }\n").unwrap();
    fs::write(ws_dir.join("b.ts"), "function b(): number { return 2; }\n").unwrap();
    let g_src = fs::read_to_string(root.join("grammars/tsmini/grammar.at")).unwrap();
    let s_src = fs::read_to_string(root.join("grammars/tsmini/symbols.at")).unwrap();
    let prog = compile_grammar(&g_src, None).unwrap();
    let sym = compile_symbols(&s_src, &prog).unwrap();

    let mut small = WorkspaceSymbolIndex::new(WorkspaceIndexBudget {
        max_files: 1,
        max_file_bytes: 1024,
        max_total_bytes: 2048,
    });
    let rep = small
        .scan_workspace_dir(
            &ws_dir,
            &[".ts".into()],
            &prog,
            &sym,
            &HashSet::new(),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(rep.updated_files, 1);
    assert_eq!(rep.skipped_budget_files, 1);
    assert_eq!(small.stats().indexed_files, 1);

    let mut cancelled_idx = WorkspaceSymbolIndex::default();
    let crep = cancelled_idx
        .scan_workspace_dir(
            &ws_dir,
            &[".ts".into()],
            &prog,
            &sym,
            &HashSet::new(),
            &AtomicBool::new(true),
        )
        .unwrap();
    assert!(crep.cancelled);
    assert_eq!(cancelled_idx.stats().indexed_files, 0);

    // Layer A purity check.
    let core_toml = fs::read_to_string(root.join("crates/auto-parser-core/Cargo.toml")).unwrap();
    for forbidden in ["ace-core", "ace-lowering", "auto-parser-dialect"] {
        assert!(!core_toml.contains(forbidden));
    }
}
