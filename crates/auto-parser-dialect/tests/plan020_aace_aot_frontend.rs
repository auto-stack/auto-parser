//! PLAN-020 end-to-end tests for `--target aace-frontend` (V-01..V-06).

use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use ace_syntax_runtime::lexer::CompiledScanner;
use ace_syntax_runtime::parse::{parse_snapshot_with_ctx, CtxTokenText};
use ace_syntax_runtime::program::{Budget, GrammarProgram, PROGRAM_CODEC_VERSION_V2};
use ace_syntax_runtime::snapshot::{PageStore, Snapshot};
use auto_parser_core::{
    compile_grammar, compile_grammar_with_overlays, ApgArtifact, OverlayManifest,
    OverlayManifestEntry,
};
use auto_parser_dialect::{
    compile_aace_frontend_on_av, generate_aace_frontend, generate_aace_frontend_from_files,
    run_aace_frontend_on_av, sha256_hex, AACE_FILE_AST, AACE_FRONTEND_FILES,
    AACE_MAX_VERIFY_ANALYSIS_BYTES,
};

fn run_on_big_stack<F: FnOnce() + Send + 'static>(f: F) {
    let handle = std::thread::Builder::new()
        .name("plan020-big-stack".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(f)
        .expect("spawn big-stack test thread");
    handle.join().expect("big-stack test thread panicked");
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("auto-parser root")
        .to_path_buf()
}

fn auto_lang_root() -> PathBuf {
    repo_root()
        .parent()
        .expect("group dir")
        .join("auto-lang")
}

fn normalize_rust_canonical(raw: &str) -> String {
    raw.replace("4294967295", "-1")
        .replace("n4294967294", "n-1")
        .replace("n4294967293", "n-2")
        .replace("n4294967292", "n-3")
        .replace("n4294967291", "n-4")
}

struct StrCtxText<'a>(&'a str);
impl CtxTokenText for StrCtxText<'_> {
    fn token_equals(&self, start: u64, end: u64, want: &str) -> bool {
        self.0
            .as_bytes()
            .get(start as usize..end as usize)
            .is_some_and(|b| b == want.as_bytes())
    }
}

fn rust_reference_parse(program: &GrammarProgram, src: &str) -> (String, usize) {
    let scanner = CompiledScanner::compile(program).expect("compile rust scanner");
    let snap = Snapshot::from_text(&Rc::new(PageStore::new()), src);
    let ctx = StrCtxText(src);
    let ctx_opt = (!program.ctx_names.is_empty()).then_some(&ctx as &dyn CtxTokenText);
    let parsed = parse_snapshot_with_ctx(program, &scanner, &snap, &Budget::default(), ctx_opt)
        .expect("rust parse");
    let canon = normalize_rust_canonical(&parsed.tree.canonical());
    let mut report = format!("CANON\n{canon}DIAGS\n");
    for d in &parsed.tree.diags {
        report.push_str(&format!("{}..{} {}\n", d.start, d.end, d.message));
    }
    (report, parsed.tree.diags.len())
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

#[test]
fn v01_deterministic_generation_and_facade_contract() {
    run_on_big_stack(|| {
        let lang_root = auto_lang_root();
        let g_path = lang_root.join("grammars/auto-source.at");
        let ov_file = lang_root.join("grammars/overlays/auto-file-mode.at");
        let ov_cfg = lang_root.join("grammars/overlays/auto-config.at");
        let ov_age = lang_root.join("grammars/overlays/auto-age.at");
        let ov_ui = lang_root.join("grammars/overlays/auto-ui-component.at");

        let cases: &[(&str, &[PathBuf])] = &[
            ("scalar", &[]),
            ("auto", std::slice::from_ref(&ov_file)),
            ("config-document", std::slice::from_ref(&ov_cfg)),
            ("age-h0", std::slice::from_ref(&ov_age)),
            ("age-component", std::slice::from_ref(&ov_ui)),
        ];

        let required_facade_fns = [
            "parse_cst",
            "parse_cst_for_semantics",
            "project_ast",
            "project_format_text",
            "assert_lossless",
            "has_error_nodes",
            "ast_stride",
            "ast_parent",
            "ast_field",
            "ast_kind",
            "ast_flags",
            "ast_start",
            "ast_end",
            "ast_source",
            "ast_origin",
            "ast_expected",
            "ast_decl",
            "ast_kind_name",
            "ast_kind_name_len",
            "ast_kind_is",
            "find_ast_kind",
            "field_name",
            "field_name_len",
            "field_name_is",
            "n_rules",
            "rule_kind",
            "rule_name",
            "str_to_bytes",
            "join_rows",
            "flag_generated",
            "format_text_flag",
            "identifier",
        ];

        for &(profile, ovs) in cases {
            let tmp = tempfile::tempdir().expect("tempdir");
            let out_a = tmp.path().join("a");
            let out_b = tmp.path().join("b");
            let r_a = generate_aace_frontend_from_files(&g_path, ovs, Some(profile), &out_a, false)
                .unwrap_or_else(|e| panic!("gen A {profile}: {e}"));
            let r_b = generate_aace_frontend_from_files(&g_path, ovs, Some(profile), &out_b, false)
                .unwrap_or_else(|e| panic!("gen B {profile}: {e}"));
            assert_eq!(r_a.source_hash, r_b.source_hash, "{profile} source_hash");
            assert_eq!(r_a.files, r_b.files, "{profile} byte determinism");

            // Check --check passes on clean dir.
            let chk = generate_aace_frontend_from_files(&g_path, ovs, Some(profile), &out_a, true)
                .unwrap_or_else(|e| panic!("check {profile}: {e}"));
            assert!(chk.checked);

            let mut joined = String::new();
            for fname in AACE_FRONTEND_FILES {
                let text = fs::read_to_string(out_a.join(fname)).expect("read emitted file");
                assert!(!text.contains('\r'), "{profile}/{fname} must be LF-only");
                assert!(
                    !text.contains("D:\\") && !text.contains("D:/"),
                    "{profile}/{fname} must not leak absolute path"
                );
                assert!(
                    !text.contains("use std."),
                    "{profile}/{fname} must not import std.*"
                );
                joined.push_str(&text);
                joined.push('\n');
            }
            for fn_name in required_facade_fns {
                assert!(
                    joined.contains(&format!("fn {fn_name}(")),
                    "{profile} missing facade function `{fn_name}`"
                );
            }

            // 1-byte tamper must fail --check without modifying file.
            let ast_file = out_a.join(AACE_FILE_AST);
            let mut tampered = fs::read(&ast_file).expect("read ast file");
            tampered.push(b'\n');
            fs::write(&ast_file, &tampered).expect("write tampered");
            let err = generate_aace_frontend_from_files(&g_path, ovs, Some(profile), &out_a, true)
                .expect_err("tampered file must fail --check");
            assert!(
                err.to_string().contains("drift") || err.to_string().contains("differs"),
                "unexpected drift error: {err}"
            );
            assert_eq!(fs::read(&ast_file).unwrap(), tampered);

            println!(
                "V-01 [{profile}]: codec=v{} total_bytes={} source_hash={}",
                r_a.codec_version,
                r_a.total_bytes,
                &r_a.source_hash[..16]
            );
        }
    });
}

#[test]
fn v02_v03_codec_v6_multilang_av_compile_and_parity() {
    run_on_big_stack(|| {
        let root = repo_root();

        // SQL: case-insensitive keywords
        let sql_g = compile_grammar(
            &fs::read_to_string(root.join("grammars/sql/grammar.at")).unwrap(),
            None,
        )
        .unwrap();
        let sql_bundle = generate_aace_frontend(&sql_g, &[]).unwrap();
        assert_eq!(sql_bundle.codec_version, PROGRAM_CODEC_VERSION_V2);
        let (sql_loaded, sql_stats) =
            compile_aace_frontend_on_av(&sql_bundle, "aace_parse_report").expect("sql AV compile");
        assert!(sql_stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES);
        let sql_src = "select id, name FROM users Where active = true;\nSeLeCt id from users;\n";
        let (sql_ref, _) = rust_reference_parse(&sql_g, sql_src);
        let sql_av = run_aace_frontend_on_av(&sql_loaded, sql_src).expect("sql AV run");
        assert_eq!(
            sql_av,
            format!("{sql_ref}LOSSLESS 1\n"),
            "SQL 0-Diff mismatch"
        );
        println!(
            "V-02/03 [sql]: analysis_bytes={} abc_bytes={} blocks={}",
            sql_stats.analysis_bytes, sql_stats.abc_bytes, sql_stats.total_blocks
        );

        // TOML: multi-line delimited string """..."""
        let toml_g = compile_grammar(
            &fs::read_to_string(root.join("grammars/toml/grammar.at")).unwrap(),
            None,
        )
        .unwrap();
        let toml_bundle = generate_aace_frontend(&toml_g, &[]).unwrap();
        let (toml_loaded, toml_stats) =
            compile_aace_frontend_on_av(&toml_bundle, "aace_parse_report").expect("toml AV compile");
        assert!(toml_stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES);
        let toml_src = "[pkg]\nname = \"demo\"\ndesc = \"\"\"line 1\nline 2\n\"\"\"\n";
        let (toml_ref, _) = rust_reference_parse(&toml_g, toml_src);
        let toml_av = run_aace_frontend_on_av(&toml_loaded, toml_src).expect("toml AV run");
        assert_eq!(
            toml_av,
            format!("{toml_ref}LOSSLESS 1\n"),
            "TOML 0-Diff mismatch"
        );
        println!(
            "V-02/03 [toml]: analysis_bytes={} abc_bytes={} blocks={}",
            toml_stats.analysis_bytes, toml_stats.abc_bytes, toml_stats.total_blocks
        );

        // PyMini: INDENT / DEDENT + blank/comment lines + unindent mismatch error
        let py_g = compile_grammar(
            &fs::read_to_string(root.join("grammars/pymini/grammar.at")).unwrap(),
            None,
        )
        .unwrap();
        let py_bundle = generate_aace_frontend(&py_g, &[]).unwrap();
        assert_eq!(py_bundle.codec_version, PROGRAM_CODEC_VERSION_V2);
        let (py_loaded, py_stats) =
            compile_aace_frontend_on_av(&py_bundle, "aace_parse_report").expect("pymini AV compile");
        assert!(py_stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES);
        let py_src = "# comment\n\ndef add(a, b):\n    if a > 0:\n        return a + b\n\n    return b\n";
        let (py_ref, _) = rust_reference_parse(&py_g, py_src);
        let py_av = run_aace_frontend_on_av(&py_loaded, py_src).expect("pymini AV run");
        assert_eq!(
            py_av,
            format!("{py_ref}LOSSLESS 1\n"),
            "PyMini 0-Diff mismatch"
        );
        let py_bad = "def f(x):\n    y = x\n  z = 1\n";
        let py_bad_av = run_aace_frontend_on_av(&py_loaded, py_bad).expect("pymini bad AV run");
        assert!(
            py_bad_av.contains("LEX "),
            "PyMini unindent mismatch must emit lex diag: {py_bad_av}"
        );
        println!(
            "V-02/03 [pymini]: analysis_bytes={} abc_bytes={} blocks={}",
            py_stats.analysis_bytes, py_stats.abc_bytes, py_stats.total_blocks
        );

        // JSON: @reuse container rule
        let json_g = compile_grammar(
            &fs::read_to_string(root.join("grammars/json/grammar.at")).unwrap(),
            None,
        )
        .unwrap();
        let json_bundle = generate_aace_frontend(&json_g, &[]).unwrap();
        let (json_loaded, json_stats) =
            compile_aace_frontend_on_av(&json_bundle, "aace_parse_report").expect("json AV compile");
        assert!(json_stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES);
        let json_src = fs::read_to_string(root.join("grammars/json/samples/sample.json")).unwrap();
        let (json_ref, _) = rust_reference_parse(&json_g, &json_src);
        let json_av = run_aace_frontend_on_av(&json_loaded, &json_src).expect("json AV run");
        assert_eq!(
            json_av,
            format!("{json_ref}LOSSLESS 1\n"),
            "JSON 0-Diff mismatch"
        );
        println!(
            "V-02/03 [json]: analysis_bytes={} abc_bytes={} blocks={}",
            json_stats.analysis_bytes, json_stats.abc_bytes, json_stats.total_blocks
        );
    });
}

#[test]
fn v04_auto_source_and_overlays_av_compile_and_parity() {
    run_on_big_stack(|| {
        let lang_root = auto_lang_root();
        let g_src = fs::read_to_string(lang_root.join("grammars/auto-source.at")).unwrap();
        let ov_file = fs::read_to_string(lang_root.join("grammars/overlays/auto-file-mode.at")).unwrap();
        let ov_cfg = fs::read_to_string(lang_root.join("grammars/overlays/auto-config.at")).unwrap();
        let ov_age = fs::read_to_string(lang_root.join("grammars/overlays/auto-age.at")).unwrap();
        let ov_ui = fs::read_to_string(lang_root.join("grammars/overlays/auto-ui-component.at")).unwrap();

        let cases: Vec<(&str, Vec<(&str, &str)>, &str, bool)> = vec![
            (
                "scalar",
                vec![],
                "fn main() int { return 1 }",
                false,
            ),
            (
                "auto",
                vec![("auto-file-mode", ov_file.as_str())],
                "#[script]\nfn main() int { return 42 }\n",
                false,
            ),
            (
                "auto",
                vec![("auto-file-mode", ov_file.as_str())],
                "#![script]\nfn main() int { return 42 }\n",
                false,
            ),
            (
                "config-document",
                vec![("auto-config", ov_cfg.as_str())],
                "name: \"auto-calc\"\nversion: \"0.1.0\"\n",
                false,
            ),
            (
                "age-h0",
                vec![("auto-age", ov_age.as_str())],
                "node Counter {\n    view {\n        text \"hi\" {}\n    }\n}\n",
                true,
            ),
            (
                "age-component",
                vec![("auto-ui-component", ov_ui.as_str())],
                "node Button {\n    view {\n        text \"ok\" {}\n    }\n}\n",
                true,
            ),
        ];

        for (profile, ovs, sample, expect_domain) in cases {
            let ov_refs: Vec<&str> = ovs.iter().map(|(_, s)| *s).collect();
            let ov_names: Vec<String> = ovs.iter().map(|(n, _)| (*n).to_string()).collect();
            let program = if ov_refs.is_empty() {
                compile_grammar(&g_src, Some(profile)).unwrap()
            } else {
                compile_grammar_with_overlays(&g_src, Some(profile), &ov_refs)
                    .unwrap()
                    .0
            };
            let bundle = generate_aace_frontend(&program, &ov_names).unwrap();
            let (loaded, stats) =
                compile_aace_frontend_on_av(&bundle, "aace_parse_report")
                    .unwrap_or_else(|e| panic!("{profile} AV compile: {e}"));
            assert!(
                stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES,
                "{profile} exceeded 16 MiB wall: {}",
                stats.analysis_bytes
            );

            let (rust_ref, _) = rust_reference_parse(&program, sample);
            let av_out = run_aace_frontend_on_av(&loaded, sample)
                .unwrap_or_else(|e| panic!("{profile} AV run: {e}"));
            assert_eq!(
                av_out,
                format!("{rust_ref}LOSSLESS 1\n"),
                "V-04 [{profile}] 0-Diff mismatch"
            );

            // Recovery parity on scalar missing '}'
            if profile == "scalar" {
                let broken = "fn main() int { return 1";
                let (broken_ref, n_diag) = rust_reference_parse(&program, broken);
                assert!(n_diag > 0);
                let broken_av = run_aace_frontend_on_av(&loaded, broken).unwrap();
                assert_eq!(
                    broken_av,
                    format!("{broken_ref}LOSSLESS 1\n"),
                    "scalar recovery 0-Diff mismatch"
                );
            }

            // DomainRow side table non-empty for AGE/AutoUI overlays
            if expect_domain {
                let (ast_loaded, _) =
                    compile_aace_frontend_on_av(&bundle, "aace_ast_report").unwrap();
                let ast_out = run_aace_frontend_on_av(&ast_loaded, sample).unwrap();
                assert!(
                    ast_out.starts_with("AST\n") && !ast_out.contains("DOMAINS 0\n"),
                    "V-04 [{profile}] expected non-empty DOMAINS, got:\n{ast_out}"
                );
            }

            println!(
                "V-04 [{profile}]: analysis_bytes={} abc_bytes={} blocks={} (0-Diff PASS)",
                stats.analysis_bytes, stats.abc_bytes, stats.total_blocks
            );
        }
    });
}

#[test]
fn v05_incremental_100_step_edit_sequences_and_reuse() {
    run_on_big_stack(|| {
        let root = repo_root();
        let lang_root = auto_lang_root();

        // 1. Auto scalar: 100-step edit sequence (insert/delete/newline/error+recover/undo)
        let scalar_g = compile_grammar(
            &fs::read_to_string(lang_root.join("grammars/auto-source.at")).unwrap(),
            Some("scalar"),
        )
        .unwrap();
        let scalar_bundle = generate_aace_frontend(&scalar_g, &[]).unwrap();
        let (scalar_loaded, _) =
            compile_aace_frontend_on_av(&scalar_bundle, "aace_incremental_report").unwrap();

        let mut base = String::new();
        for i in 0..8 {
            base.push_str(&format!("fn f{i}() int {{ return {i} }}\n"));
        }
        let mut total_reused_decls = 0i64;
        // PLAN-027: a `MATCH 1` may come from the cold fallback; count both kinds.
        let mut cold_fallbacks = 0usize;
        let mut cur = base.clone();
        for step in 0..100usize {
            let (e_start, e_end, ins) = if step % 10 == 4 {
                // Inject syntax error then recover next step
                let pos = cur.find("return 3").unwrap();
                (pos, pos + "return 3".len(), "return".to_string())
            } else if step % 10 == 5 {
                let pos = cur.find("return").unwrap();
                // Restore valid body at f3
                let needle = "fn f3() int { return }";
                let at = cur.find(needle).unwrap_or(pos);
                let end = if cur.find(needle).is_some() {
                    at + needle.len()
                } else {
                    at + 6
                };
                let repl = if cur.find(needle).is_some() {
                    "fn f3() int { return 3 }"
                } else {
                    "return"
                };
                (at, end, repl.to_string())
            } else {
                let marker = "fn f3() int { return ";
                let pos = cur.find(marker).unwrap() + marker.len();
                let close = cur[pos..].find(' ').unwrap() + pos;
                let new_val = if step % 2 == 0 {
                    format!("{}", 100 + step)
                } else {
                    "3".to_string()
                };
                (pos, close, new_val)
            };
            let payload = format!(
                "{e_start}|{e_end}|{}|{}\n{cur}{ins}",
                ins.len(),
                cur.len()
            );
            let out = run_aace_frontend_on_av(&scalar_loaded, &payload)
                .unwrap_or_else(|e| panic!("scalar inc step {step}: {e}"));
            assert!(
                out.starts_with("MATCH 1 "),
                "scalar inc step {step} mismatch:\n{out}"
            );
            if let Some(rest) = out.split("REUSED_DECLS ").nth(1) {
                let n: i64 = rest.split_whitespace().next().unwrap().parse().unwrap();
                total_reused_decls += n;
            }
            if !out.ends_with("FALLBACK 0\n") {
                cold_fallbacks += 1;
            }
            cur = format!("{}{ins}{}", &cur[..e_start], &cur[e_end..]);
        }
        assert!(
            total_reused_decls > 0,
            "expected scalar 100-step sequence to reuse declarations, got 0"
        );
        println!(
            "V-05 [scalar]: 100/100 MATCH, total_reused_decls={total_reused_decls}, cold_fallbacks={cold_fallbacks}"
        );

        // 2. JSON @reuse: 100-step edit sequence verifying container reuse > 0
        let json_g = compile_grammar(
            &fs::read_to_string(root.join("grammars/json/grammar.at")).unwrap(),
            None,
        )
        .unwrap();
        let json_bundle = generate_aace_frontend(&json_g, &[]).unwrap();
        let (json_loaded, _) =
            compile_aace_frontend_on_av(&json_bundle, "aace_incremental_report").unwrap();
        let mut jcur = String::from(
            "[\n  {\"id\": 0, \"ok\": true},\n  {\"id\": 1, \"ok\": false},\n  {\"id\": 2, \"ok\": true},\n  {\"id\": 3, \"ok\": false},\n  {\"id\": 4, \"ok\": true},\n  {\"id\": 5, \"ok\": false}\n]\n",
        );
        let mut total_reused_containers = 0i64;
        let mut cold_fallbacks = 0usize;
        for step in 0..100usize {
            let needle = "\"id\": 3, \"ok\": ";
            let pos = jcur.find(needle).unwrap() + needle.len();
            let end = jcur[pos..].find('}').unwrap() + pos;
            let ins = if step % 2 == 0 { "true" } else { "false" };
            let payload = format!("{pos}|{end}|{}|{}\n{jcur}{ins}", ins.len(), jcur.len());
            let out = run_aace_frontend_on_av(&json_loaded, &payload)
                .unwrap_or_else(|e| panic!("json inc step {step}: {e}"));
            assert!(
                out.starts_with("MATCH 1 "),
                "json inc step {step} mismatch:\n{out}"
            );
            if let Some(rest) = out.split("REUSED_CONTAINERS ").nth(1) {
                let n: i64 = rest.split_whitespace().next().unwrap().parse().unwrap();
                total_reused_containers += n;
            }
            if !out.ends_with("FALLBACK 0\n") {
                cold_fallbacks += 1;
            }
            jcur = format!("{}{ins}{}", &jcur[..pos], &jcur[end..]);
        }
        assert!(
            total_reused_containers > 0,
            "expected JSON @reuse 100-step sequence to reuse containers, got 0"
        );
        println!(
            "V-05 [json]: 100/100 MATCH, total_reused_containers={total_reused_containers}, cold_fallbacks={cold_fallbacks}"
        );
    });
}

#[test]
fn v06_negative_controls_and_apg_header_validation() {
    run_on_big_stack(|| {
        let lang_root = auto_lang_root();
        let g_src = fs::read_to_string(lang_root.join("grammars/auto-source.at")).unwrap();
        let scalar_g = compile_grammar(&g_src, Some("scalar")).unwrap();
        let b1 = generate_aace_frontend(&scalar_g, &[]).unwrap();

        // 1-byte source change alters grammar_id & source_hash
        let b_ov = generate_aace_frontend(&scalar_g, &["extra".to_string()]).unwrap();
        assert_ne!(b1.source_hash, b_ov.source_hash);

        // 1-token source edit breaks old expectation
        let (loaded, _) = compile_aace_frontend_on_av(&b1, "aace_parse_report").unwrap();
        let old_src = "fn main() int { return 1 }";
        let new_src = "fn main() int { return 12 }";
        let old_out = run_aace_frontend_on_av(&loaded, old_src).unwrap();
        let new_out = run_aace_frontend_on_av(&loaded, new_src).unwrap();
        assert_ne!(old_out, new_out);
        assert_ne!(
            sha256_hex(old_out.as_bytes()),
            sha256_hex(new_out.as_bytes())
        );

        // APG1 / APG2 validation hook + negative controls
        let (apg_loaded, _) =
            compile_aace_frontend_on_av(&b1, "aace_apg_validate_report").unwrap();
        let apg1 = ApgArtifact::new(scalar_g.clone(), Some("scalar".into()), None, None)
            .encode()
            .unwrap();
        let apg1_out = run_aace_frontend_on_av(&apg_loaded, &hex_encode(&apg1)).unwrap();
        assert_eq!(apg1_out, "APG 1\n");

        let apg2_art = ApgArtifact::new(scalar_g.clone(), Some("scalar".into()), None, None)
            .with_overlay_manifest(Some(OverlayManifest {
                base_name: "auto-source".into(),
                base_blake3: "0".repeat(64),
                overlays: vec![OverlayManifestEntry {
                    name: "auto-file-mode".into(),
                    revision: 1,
                    blake3: "1".repeat(64),
                }],
            }));
        let apg2 = apg2_art.encode().unwrap();
        let apg2_out = run_aace_frontend_on_av(&apg_loaded, &hex_encode(&apg2)).unwrap();
        assert_eq!(apg2_out, "APG 2\n");

        // Truncated, bad magic, bad version, bad flags
        assert_eq!(
            run_aace_frontend_on_av(&apg_loaded, &hex_encode(&apg1[..20])).unwrap(),
            "APG -1\n"
        );
        let mut bad_magic = apg1.clone();
        bad_magic[0] = b'X';
        assert_eq!(
            run_aace_frontend_on_av(&apg_loaded, &hex_encode(&bad_magic)).unwrap(),
            "APG -2\n"
        );
        let mut bad_ver = apg1.clone();
        bad_ver[4] = 9;
        assert_eq!(
            run_aace_frontend_on_av(&apg_loaded, &hex_encode(&bad_ver)).unwrap(),
            "APG -3\n"
        );
        let mut bad_flags = apg1.clone();
        bad_flags[6] = 0x10; // APG1 forbids overlay flag
        assert_eq!(
            run_aace_frontend_on_av(&apg_loaded, &hex_encode(&bad_flags)).unwrap(),
            "APG -4\n"
        );
        println!("V-06: all negative controls + APG1/APG2 hook PASS");
    });
}
