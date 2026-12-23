use std::fs;
use std::path::PathBuf;
use std::process::Command;

use auto_ape::marketplace::sideload_apepkg;
use auto_ape::{ExtensionRegistry, PackageStore};
use auto_parser_core::{
    compile_folds, compile_grammar, compile_highlights, compile_injections, compile_outline,
    compile_symbols, extract_file_symbols_from_text, fold_session, highlight_injected_session,
    highlight_session, outline_tree_session, verify_pack_dist, CoreError, InjectionSession,
    LanguageRegistry, ParserSession, TextEditSpec, WorkspaceSymbolIndex,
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

struct Wave8LangSpec {
    name: &'static str,
    sample: &'static str,
    broken: &'static str,
    edit_needle: &'static str,
    edit_replacement: &'static str,
    lib_file: &'static str,
    lib_src: &'static str,
    main_file: &'static str,
    main_src: &'static str,
    def_ident: &'static str,
}

const WAVE8_LANGS: &[Wave8LangSpec] = &[
    Wave8LangSpec {
        name: "cpp",
        sample: "samples/sample.cpp",
        broken: "int broken( { return ; }\n",
        edit_needle: "return acc + 1;",
        edit_replacement: "return acc + 2;",
        lib_file: "helper.cpp",
        lib_src: "namespace demo {\nint add_one(int x) {\n    return x + 1;\n}\n}\n",
        main_file: "main.cpp",
        main_src: "#include \"helper.hpp\"\nint main() {\n    return add_one(41);\n}\n",
        def_ident: "add_one",
    },
    Wave8LangSpec {
        name: "java",
        sample: "samples/sample.java",
        broken: "public class Broken( { return ; }\n",
        edit_needle: "return count + 1;",
        edit_replacement: "return count + 2;",
        lib_file: "Helper.java",
        lib_src: "public class Helper {\n    public int addOne(int x) {\n        return x + 1;\n    }\n}\n",
        main_file: "Main.java",
        main_src: "public class Main {\n    public int run() {\n        return addOne(41);\n    }\n}\n",
        def_ident: "addOne",
    },
    Wave8LangSpec {
        name: "dockerfile",
        sample: "samples/sample.dockerfile",
        broken: "FROM \n",
        edit_needle: "ENV APP_BIN=/usr/local/bin/demo",
        edit_replacement: "ENV APP_BIN=/usr/bin/demo",
        lib_file: "base.dockerfile",
        lib_src: "FROM alpine:3.20 AS builder\nARG APP_VER=1\nENV MODE=prod\nWORKDIR /app\n",
        main_file: "app.dockerfile",
        main_src: "FROM alpine:3.20 AS run\nCOPY --from=builder /app /app\nRUN echo $APP_VER\n",
        def_ident: "builder",
    },
    Wave8LangSpec {
        name: "markdown",
        sample: "samples/sample.md",
        broken: "",
        edit_needle: "Quote block across mainstream languages.",
        edit_replacement: "Updated quote block across languages.",
        lib_file: "guide.md",
        lib_src: "# Architecture\n## Overview\nDetails here.\n",
        main_file: "index.md",
        main_src: "# Index\nSee Architecture notes.\n",
        def_ident: "Architecture",
    },
];

fn find_1based_line_col(text: &str, needle: &str) -> (u64, u64) {
    let off = text.find(needle).expect("needle not found");
    let prefix = &text[..off];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() as u64 + 1;
    let col = match prefix.rfind('\n') {
        Some(nl) => (off - nl - 1) as u64 + 1,
        None => off as u64 + 1,
    };
    (line, col)
}

#[test]
fn p026_v01_wave8_4_packs_lossless_recovery_incremental_and_nav() {
    let root = repo_root();
    let grammars_dir = root.join("grammars");

    for spec in WAVE8_LANGS {
        let dir = grammars_dir.join(spec.name);
        let g_src = fs::read_to_string(dir.join("grammar.at")).unwrap();
        let h_src = fs::read_to_string(dir.join("highlights.at")).unwrap();
        let f_src = fs::read_to_string(dir.join("folds.at")).unwrap();
        let o_src = fs::read_to_string(dir.join("outline.at")).unwrap();
        let s_src = fs::read_to_string(dir.join("symbols.at")).unwrap();
        let sample = fs::read_to_string(dir.join(spec.sample)).unwrap();

        let prog = compile_grammar(&g_src, None)
            .unwrap_or_else(|e| panic!("{} compile_grammar failed: {e}", spec.name));
        let hl = compile_highlights(&h_src, &prog)
            .unwrap_or_else(|e| panic!("{} compile_highlights failed: {e}", spec.name));
        let fld = compile_folds(&f_src, &prog)
            .unwrap_or_else(|e| panic!("{} compile_folds failed: {e}", spec.name));
        let out_prog = compile_outline(&o_src, &prog)
            .unwrap_or_else(|e| panic!("{} compile_outline failed: {e}", spec.name));
        let sym_prog = compile_symbols(&s_src, &prog)
            .unwrap_or_else(|e| panic!("{} compile_symbols failed: {e}", spec.name));

        // 1. Clean lossless parse + highlights + folds + outline tree.
        let mut session = ParserSession::new(prog.clone(), &sample).unwrap();
        assert!(
            session.diagnostics().is_empty(),
            "{} sample diagnostics: {:?}",
            spec.name,
            session.diagnostics()
        );
        session.verify_lossless().unwrap();

        let spans = highlight_session(&session, &hl, None).unwrap();
        assert!(!spans.is_empty(), "{} produced zero highlight spans", spec.name);
        let regions = fold_session(&session, &fld).unwrap();
        assert!(!regions.is_empty(), "{} produced zero fold regions", spec.name);
        let outline_tree = outline_tree_session(&session, Some(&out_prog)).unwrap();
        assert!(!outline_tree.is_empty(), "{} produced empty outline tree", spec.name);

        // 2. Mid-file incremental edit eq_fresh.
        let pos = sample
            .find(spec.edit_needle)
            .unwrap_or_else(|| panic!("{} missing needle {:?}", spec.name, spec.edit_needle));
        session
            .apply_edits_verified(&[TextEditSpec {
                start: pos as u64,
                end: (pos + spec.edit_needle.len()) as u64,
                insert: spec.edit_replacement.to_string(),
            }])
            .unwrap_or_else(|e| panic!("{} mid-file incremental failed: {e}", spec.name));

        // 3. EOF append incremental edit eq_fresh.
        let cur_len = session.source_text().unwrap().len() as u64;
        session
            .apply_edits_verified(&[TextEditSpec {
                start: cur_len,
                end: cur_len,
                insert: "\n".to_string(),
            }])
            .unwrap_or_else(|e| panic!("{} EOF incremental failed: {e}", spec.name));

        // 4. Broken input recovery stays lossless.
        if !spec.broken.is_empty() {
            let broken_sess = ParserSession::new(prog.clone(), spec.broken).unwrap();
            assert!(!broken_sess.diagnostics().is_empty(), "{} broken input had 0 diagnostics", spec.name);
            broken_sess.verify_lossless().unwrap();
        }

        // 5. Tier A SYM1 cross-file definition / references / hover.
        let mut idx = WorkspaceSymbolIndex::default();
        let lib_uri = format!("file:///ws/{}", spec.lib_file);
        let main_uri = format!("file:///ws/{}", spec.main_file);
        let lib_tbl = extract_file_symbols_from_text(&lib_uri, &prog, &sym_prog, spec.lib_src).unwrap();
        let main_tbl = extract_file_symbols_from_text(&main_uri, &prog, &sym_prog, spec.main_src).unwrap();
        assert!(!lib_tbl.symbols.is_empty(), "{} lib symbols empty", spec.name);
        idx.upsert_file_table(lib_tbl, spec.lib_src.len());
        idx.upsert_file_table(main_tbl, spec.main_src.len());

        if spec.name == "markdown" {
            // Markdown heading tokens retain their leading `# ` prefix in raw CST leaves.
            let (line, col) = find_1based_line_col(spec.lib_src, spec.def_ident);
            let defs = idx.find_definitions(&lib_uri, line, col);
            assert!(
                defs.iter().any(|l| l.uri == lib_uri),
                "markdown heading self-definition missing {lib_uri}: {defs:?}"
            );
            let hover = idx.hover_at(&lib_uri, line, col);
            assert!(hover.is_some(), "markdown heading hover returned None");
        } else {
            let (line, col) = find_1based_line_col(spec.main_src, spec.def_ident);
            let defs = idx.find_definitions(&main_uri, line, col);
            assert!(
                defs.iter().any(|l| l.uri == lib_uri),
                "{} definition missing {lib_uri}: {defs:?}",
                spec.name
            );
            let refs = idx.find_references(&main_uri, line, col, true);
            assert!(
                refs.iter().any(|l| l.uri == lib_uri),
                "{} references missing {lib_uri}: {refs:?}",
                spec.name
            );
            let hover = idx.hover_at(&main_uri, line, col);
            assert!(
                hover.is_some(),
                "{} hover returned None for {}",
                spec.name,
                spec.def_ident
            );
        }
    }
}

#[test]
fn p026_v02_markdown_13_language_fenced_injection_matrix_and_reuse() {
    let root = repo_root();
    let grammars_dir = root.join("grammars");
    let md_dir = grammars_dir.join("markdown");

    let prog = compile_grammar(&fs::read_to_string(md_dir.join("grammar.at")).unwrap(), None).unwrap();
    let hl = compile_highlights(&fs::read_to_string(md_dir.join("highlights.at")).unwrap(), &prog).unwrap();
    let inj = compile_injections(&fs::read_to_string(md_dir.join("injections.at")).unwrap(), &prog).unwrap();

    let mut reg = LanguageRegistry::new();
    let expected_langs = [
        "python",
        "c",
        "cpp",
        "rust",
        "typescript",
        "go",
        "lua",
        "shell",
        "java",
        "dockerfile",
        "json",
        "sql",
        "yaml",
    ];
    for child in expected_langs {
        reg.register_grammar_dir(None, &grammars_dir.join(child)).unwrap();
    }

    let source = fs::read_to_string(md_dir.join("samples/sample.md")).unwrap();
    let mut sess = InjectionSession::new(prog, Some(hl), inj, reg, &source).unwrap();
    sess.verify_lossless().unwrap();
    assert_eq!(sess.regions().len(), expected_langs.len());

    let resolved: Vec<&str> = sess
        .regions()
        .iter()
        .map(|r| r.resolved_lang.as_str())
        .collect();
    assert_eq!(resolved, expected_langs);
    for r in sess.regions() {
        assert!(r.embedded.is_some(), "child `{}` failed to load", r.resolved_lang);
    }

    // Joint highlights emit spans for EVERY embedded child language.
    let joint = highlight_injected_session(&sess, None).unwrap();
    for child in expected_langs {
        assert!(
            joint.iter().any(|s| s.language == child),
            "missing joint highlight spans for embedded `{child}`"
        );
    }

    // Edit strictly inside the Python fence -> all 12 untouched sibling fences reused by Rc!
    let py_start = sess.regions()[0].content_start as usize;
    let needle = "return a + b";
    let rel = source[py_start..].find(needle).unwrap();
    let stats = sess
        .apply_edits(&[TextEditSpec {
            start: (py_start + rel) as u64,
            end: (py_start + rel + needle.len()) as u64,
            insert: "return a * b".into(),
        }])
        .unwrap();
    assert_eq!(stats.total_regions, 13);
    assert_eq!(stats.loaded_regions, 13);
    assert!(
        stats.reused_children >= 12,
        "expected >=12 reused sibling fences, got {}",
        stats.reused_children
    );
    assert_eq!(stats.reparsed_children, 1);
    sess.verify_lossless().unwrap();
    sess.verify_eq_fresh().unwrap();
}

#[test]
fn p026_v03_pack_all_20_verify_dist_and_single_store_install() {
    let tmp = TempDir::new().unwrap();
    let root = repo_root();
    let dist_dir = tmp.path().join("dist");

    let pack_out = run_cli(&[
        "pack-all",
        root.join("grammars").to_str().unwrap(),
        "-o",
        dist_dir.to_str().unwrap(),
        "--host",
        "autoedit",
        "--json",
    ]);
    assert!(
        pack_out.status.success(),
        "pack-all failed: {}",
        String::from_utf8_lossy(&pack_out.stderr)
    );
    let pack_json: Value = serde_json::from_slice(&pack_out.stdout).unwrap();
    assert_eq!(pack_json["package_count"], 20);

    let verify_out = run_cli(&["verify-dist", dist_dir.to_str().unwrap(), "--json"]);
    assert!(
        verify_out.status.success(),
        "verify-dist failed: {}",
        String::from_utf8_lossy(&verify_out.stderr)
    );
    let verify_json: Value = serde_json::from_slice(&verify_out.stdout).unwrap();
    assert_eq!(verify_json["verified"], 20);

    // Install ALL 20 packs into ONE autoedit PackageStore (zero suffix conflicts).
    let store = PackageStore::for_host(tmp.path().join("autoedit-store"), "autoedit").unwrap();
    let reg = ExtensionRegistry::autoedit_default();
    let mut rev = 0u64;
    for pkg in pack_json["packages"].as_array().unwrap() {
        let name = pkg["file"].as_str().unwrap();
        let path = dist_dir.join(name);
        let cat = sideload_apepkg(&store, rev, &path, |p, _| reg.verify_package("autoedit", p))
            .unwrap_or_else(|e| panic!("failed to install {name}: {e}"));
        rev = cat.revision();
    }

    // Verify all 4 new packs + markdown injections metadata.
    for spec in WAVE8_LANGS {
        let pkg_path = dist_dir.join(format!("{}.apepkg", spec.name));
        let insp = run_cli(&["inspect-pkg", pkg_path.to_str().unwrap(), "--json"]);
        assert!(insp.status.success());
        let j: Value = serde_json::from_slice(&insp.stdout).unwrap();
        assert_eq!(j["apg_info"]["has_highlights"], true);
        assert_eq!(j["apg_info"]["has_folds"], true);
        assert_eq!(j["apg_info"]["has_outline"], true);
        assert_eq!(j["apg_info"]["has_symbols"], true);
        assert_eq!(j["editor_parser"]["grammar_binding_ok"], true);
        assert_eq!(j["editor_parser"]["symbols_binding_ok"], true);
        if spec.name == "markdown" {
            assert_eq!(j["apg_info"]["has_injections"], true);
            assert_eq!(j["has_injections"], true);
        }
    }

    // Tamper negative control on markdown.apepkg.
    let md_pkg = dist_dir.join("markdown.apepkg");
    let mut bytes = fs::read(&md_pkg).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x01;
    fs::write(&md_pkg, &bytes).unwrap();
    assert!(matches!(
        verify_pack_dist(&dist_dir),
        Err(CoreError::IntegrityMismatch)
    ));
}
