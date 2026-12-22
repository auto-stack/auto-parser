use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

use auto_ape::marketplace::sideload_apepkg;
use auto_ape::{ExtensionRegistry, PackageStore};
use auto_parser_core::{
    compile_folds, compile_grammar, compile_highlights, compile_outline, compile_symbols,
    extract_file_symbols_from_text, fold_session, highlight_session, outline_tree_session,
    verify_pack_dist, CoreError, HighlightKind, ParserSession, TextEditSpec, WorkspaceSymbolIndex,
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

struct LangSpec {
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

const MAINSTREAM_LANGS: &[LangSpec] = &[
    LangSpec {
        name: "python",
        sample: "samples/sample.py",
        broken: "def broken( :\n    return\n",
        edit_needle: "return 0",
        edit_replacement: "return 1",
        lib_file: "helper.py",
        lib_src: "# Adds one to value.\ndef add_one(x: int) -> int:\n    return x + 1\n",
        main_file: "main.py",
        main_src: "from helper import add_one\n\ndef main() -> int:\n    return add_one(41)\n",
        def_ident: "add_one",
    },
    LangSpec {
        name: "c",
        sample: "samples/sample.c",
        broken: "int broken( { return ; }\n",
        edit_needle: "return BUF_OK;",
        edit_replacement: "return 0;",
        lib_file: "helper.c",
        lib_src: "// Adds one.\nint add_one(int x) {\n    return x + 1;\n}\n",
        main_file: "main.c",
        main_src: "#include \"helper.h\"\nint main(void) {\n    return add_one(41);\n}\n",
        def_ident: "add_one",
    },
    LangSpec {
        name: "shell",
        sample: "samples/sample.sh",
        broken: "if [ \"$x\" == \"1\" ; then\n",
        edit_needle: "return 0",
        edit_replacement: "return 1",
        lib_file: "helper.sh",
        lib_src: "# Adds one.\nadd_one() {\n    echo \"ok\"\n}\n",
        main_file: "main.sh",
        main_src: "source \"./helper.sh\"\nmain() {\n    add_one\n}\n",
        def_ident: "add_one",
    },
    LangSpec {
        name: "typescript",
        sample: "samples/sample.ts",
        broken: "export function broken( { return ; }\n",
        edit_needle: "return 42;",
        edit_replacement: "return 99;",
        lib_file: "helper.ts",
        lib_src: "// Adds one.\nexport function add_one(x: number): number {\n    return x + 1;\n}\n",
        main_file: "main.ts",
        main_src: "import { add_one } from \"./helper\";\nexport function main(): number {\n    return add_one(41);\n}\n",
        def_ident: "add_one",
    },
    LangSpec {
        name: "lua",
        sample: "samples/sample.lua",
        broken: "function broken( return\n",
        edit_needle: "return steps",
        edit_replacement: "return cur",
        lib_file: "helper.lua",
        lib_src: "-- Adds one.\nfunction add_one(x)\n    return x + 1\nend\n",
        main_file: "main.lua",
        main_src: "local h = require(\"helper\")\nfunction main()\n    return add_one(41)\nend\n",
        def_ident: "add_one",
    },
    LangSpec {
        name: "go",
        sample: "samples/sample.go",
        broken: "func broken( { return }\n",
        edit_needle: "return hits",
        edit_replacement: "return 0",
        lib_file: "helper.go",
        lib_src: "package demo\n// Adds one.\nfunc add_one(x int) int {\n    return x + 1\n}\n",
        main_file: "main.go",
        main_src: "package demo\nfunc main() int {\n    return add_one(41)\n}\n",
        def_ident: "add_one",
    },
    LangSpec {
        name: "rust",
        sample: "samples/sample.rs",
        broken: "pub fn broken( { return ; }\n",
        edit_needle: "return DEFAULT_LIMIT;",
        edit_replacement: "return 1;",
        lib_file: "helper.rs",
        lib_src: "// Adds one.\npub fn add_one(x: usize) -> usize {\n    x + 1\n}\n",
        main_file: "main.rs",
        main_src: "use crate::helper;\npub fn main() -> usize {\n    add_one(41)\n}\n",
        def_ident: "add_one",
    },
];

fn find_1based_line_col(text: &str, needle: &str) -> (u64, u64) {
    let idx = text.rfind(needle).expect("needle present in main_src");
    let before = &text[..idx];
    let line = before.bytes().filter(|&b| b == b'\n').count() as u64 + 1;
    let col = before.rsplit('\n').next().unwrap_or(before).len() as u64 + 1;
    (line, col)
}

#[test]
fn p025_v01_v02_all_7_languages_lossless_recovery_incremental_and_nav() {
    let root = repo_root();
    for spec in MAINSTREAM_LANGS {
        let gdir = root.join("grammars").join(spec.name);
        let g_src = fs::read_to_string(gdir.join("grammar.at")).unwrap();
        let h_src = fs::read_to_string(gdir.join("highlights.at")).unwrap();
        let f_src = fs::read_to_string(gdir.join("folds.at")).unwrap();
        let o_src = fs::read_to_string(gdir.join("outline.at")).unwrap();
        let s_src = fs::read_to_string(gdir.join("symbols.at")).unwrap();
        let sample = fs::read_to_string(gdir.join(spec.sample)).unwrap();
        assert!(
            sample.lines().count() >= 100,
            "{} sample must have >= 100 lines, got {}",
            spec.name,
            sample.lines().count()
        );

        let prog = compile_grammar(&g_src, None)
            .unwrap_or_else(|e| panic!("{} compile_grammar failed: {e}", spec.name));
        let hl = compile_highlights(&h_src, &prog)
            .unwrap_or_else(|e| panic!("{} compile_highlights failed: {e}", spec.name));
        let fl = compile_folds(&f_src, &prog)
            .unwrap_or_else(|e| panic!("{} compile_folds failed: {e}", spec.name));
        let ol = compile_outline(&o_src, &prog)
            .unwrap_or_else(|e| panic!("{} compile_outline failed: {e}", spec.name));
        let sy = compile_symbols(&s_src, &prog)
            .unwrap_or_else(|e| panic!("{} compile_symbols failed: {e}", spec.name));

        // 1. Clean parse: lossless & zero syntax errors.
        let mut session = ParserSession::new(prog.clone(), &sample).unwrap();
        assert!(session.verify_lossless().is_ok(), "{} sample not lossless", spec.name);
        let diags = session.diagnostics();
        assert!(
            diags.is_empty(),
            "{} clean sample produced syntax diagnostics: {diags:?}",
            spec.name
        );

        // 2. Queries non-empty.
        let spans = highlight_session(&session, &hl, None).unwrap();
        assert!(!spans.is_empty(), "{} produced no highlight spans", spec.name);
        let folds = fold_session(&session, &fl).unwrap();
        assert!(!folds.is_empty(), "{} produced no fold regions", spec.name);
        let outline = outline_tree_session(&session, Some(&ol)).unwrap();
        assert!(!outline.is_empty(), "{} produced empty outline", spec.name);
        let ftab = extract_file_symbols_from_text(
            &format!("file:///ws/{}", spec.sample),
            &prog,
            &sy,
            &sample,
        )
        .unwrap();
        assert!(!ftab.symbols.is_empty(), "{} produced empty SYM1 symbols", spec.name);

        // 3. Shell heredoc guard: no Keyword highlight inside `<<EOF ... EOF`.
        if spec.name == "shell" {
            let start = sample.find("if then else fi").unwrap() as u64;
            let end = start + "if then else fi for while do done".len() as u64;
            let bad_kw = spans
                .iter()
                .any(|sp| sp.capture == HighlightKind::Keyword && sp.start >= start && sp.end <= end);
            assert!(!bad_kw, "shell heredoc leaked keyword highlight spans");
        }

        // 4. Incremental edit == fresh parse.
        let edit_pos = sample
            .find(spec.edit_needle)
            .unwrap_or_else(|| panic!("{} missing edit needle", spec.name));
        let edit = TextEditSpec {
            start: edit_pos as u64,
            end: (edit_pos + spec.edit_needle.len()) as u64,
            insert: spec.edit_replacement.to_string(),
        };
        let stats = session
            .apply_edits_verified(&[edit])
            .unwrap_or_else(|e| panic!("{} incremental edit failed: {e}", spec.name));
        assert!(stats.verified_eq_fresh, "{} verify_eq_fresh failed", spec.name);

        // 5. Broken syntax recovery: lossless and reports diagnostics without panicking.
        let broken_session = ParserSession::new(prog.clone(), spec.broken).unwrap();
        assert!(
            broken_session.verify_lossless().is_ok(),
            "{} broken parse not lossless",
            spec.name
        );
        assert!(
            !broken_session.diagnostics().is_empty(),
            "{} broken input produced zero diagnostics",
            spec.name
        );

        // 6. Cross-file WorkspaceSymbolIndex navigation & hover.
        let mut idx = WorkspaceSymbolIndex::default();
        let lib_uri = format!("file:///ws/{}", spec.lib_file);
        let main_uri = format!("file:///ws/{}", spec.main_file);
        idx.upsert_file_table(
            extract_file_symbols_from_text(&lib_uri, &prog, &sy, spec.lib_src).unwrap(),
            spec.lib_src.len(),
        );
        idx.upsert_file_table(
            extract_file_symbols_from_text(&main_uri, &prog, &sy, spec.main_src).unwrap(),
            spec.main_src.len(),
        );
        let (line, col) = find_1based_line_col(spec.main_src, spec.def_ident);
        let defs = idx.find_definitions(&main_uri, line, col);
        assert!(
            defs.iter().any(|d| d.uri == lib_uri),
            "{} definition did not resolve to {}: {defs:?}",
            spec.name,
            lib_uri
        );
        let refs = idx.find_references(&main_uri, line, col, true);
        assert!(
            refs.iter().any(|r| r.uri == lib_uri) && refs.iter().any(|r| r.uri == main_uri),
            "{} references missing cross-file hits: {refs:?}",
            spec.name
        );
        let hover = idx.hover_at(&main_uri, line, col).expect("hover hit");
        assert!(
            hover.signature.contains(spec.def_ident),
            "{} hover missing identifier: {hover:?}",
            spec.name
        );
    }
}

#[test]
fn p025_v02_pack_all_16_verify_dist_tamper_and_single_store_install() {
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
    assert_eq!(pack_json["package_count"], 16);

    let verify_out = run_cli(&["verify-dist", dist_dir.to_str().unwrap(), "--json"]);
    assert!(
        verify_out.status.success(),
        "verify-dist failed: {}",
        String::from_utf8_lossy(&verify_out.stderr)
    );
    let verify_json: Value = serde_json::from_slice(&verify_out.stdout).unwrap();
    assert_eq!(verify_json["verified"], 16);

    // Install ALL 16 packs into ONE autoedit PackageStore (zero suffix conflict).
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

    // Verify all 7 new packs carry highlights, folds, outline, and verified SYM1 symbols.
    for spec in MAINSTREAM_LANGS {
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
        println!(
            "[PLAN-025 PKG] lang={:<10} apepkg_bytes={:>6} grammar_id={}",
            spec.name,
            fs::metadata(&pkg_path).unwrap().len(),
            j["apg_info"]["grammar_id"].as_str().unwrap_or("")
        );
    }

    // Tamper negative control on rust.apepkg.
    let rust_pkg = dist_dir.join("rust.apepkg");
    let mut bytes = fs::read(&rust_pkg).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x01;
    fs::write(&rust_pkg, &bytes).unwrap();
    assert!(matches!(
        verify_pack_dist(&dist_dir),
        Err(CoreError::IntegrityMismatch)
    ));
}

#[test]
fn p025_v04_100kb_incremental_edit_p95_benchmark() {
    let root = repo_root();
    let cases: [(&str, fn(usize) -> String, &str, &str); 3] = [
        (
            "python",
            |i: usize| format!("def fn_{i:04}(x: int) -> int:\n    total = x + {i}\n    if total > 10:\n        return total + 1\n    return total\n\n"),
            "return total + 1",
            "return total + 2",
        ),
        (
            "c",
            |i: usize| format!("int fn_{i:04}(int x) {{\n    int total = x + {i};\n    if (total > 10) {{\n        return total + 1;\n    }}\n    return total;\n}}\n\n"),
            "return total + 1;",
            "return total + 2;",
        ),
        (
            "rust",
            |i: usize| format!("pub fn fn_{i:04}(x: usize) -> usize {{\n    let total = x + {i};\n    if total > 10 {{\n        return total + 1;\n    }}\n    total\n}}\n\n"),
            "return total + 1;",
            "return total + 2;",
        ),
    ];

    for (lang, gen, needle, repl) in cases {
        let g_src = fs::read_to_string(root.join("grammars").join(lang).join("grammar.at")).unwrap();
        let prog = compile_grammar(&g_src, None).unwrap();
        let mut buf = String::with_capacity(120 * 1024);
        let mut i = 0usize;
        while buf.len() < 105 * 1024 {
            buf.push_str(&gen(i));
            i += 1;
        }
        let cold_t0 = Instant::now();
        let mut session = ParserSession::new(prog, &buf).unwrap();
        let cold_ms = cold_t0.elapsed().as_secs_f64() * 1000.0;
        let anchor = buf.find(needle).unwrap();
        let mut cur_needle = needle;
        let mut cur_repl = repl;
        let mut latencies_ms = Vec::with_capacity(25);
        let mut last_reused = 0usize;
        for _ in 0..25 {
            let edit = TextEditSpec {
                start: anchor as u64,
                end: (anchor + cur_needle.len()) as u64,
                insert: cur_repl.to_string(),
            };
            let t0 = Instant::now();
            let stats = session.apply_edits(&[edit]).unwrap();
            latencies_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            last_reused = stats.reused_decls;
            std::mem::swap(&mut cur_needle, &mut cur_repl);
        }
        latencies_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p50 = latencies_ms[latencies_ms.len() / 2];
        let p95 = latencies_ms[(latencies_ms.len() * 95) / 100];
        println!(
            "[PLAN-025 BENCH] lang={:<6} bytes={:>6} decls={:>4} cold_ms={:>6.2} p50_ms={:>5.2} p95_ms={:>5.2} reused_decls={:>4}",
            lang,
            buf.len(),
            i,
            cold_ms,
            p50,
            p95,
            last_reused
        );
        assert!(session.verify_lossless().is_ok());
    }
}
