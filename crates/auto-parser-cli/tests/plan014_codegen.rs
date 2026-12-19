#[path = "generated/aot_pymini.rs"]
mod aot_pymini;
#[path = "generated/aot_tsmini_scalar.rs"]
mod aot_tsmini_scalar;
#[path = "generated/aot_tsmini_text_record.rs"]
mod aot_tsmini_text_record;
#[path = "generated/aot_tsmini_collections.rs"]
mod aot_tsmini_collections;
#[path = "generated/aot_auto_mini.rs"]
mod aot_auto_mini;

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

use ace_core::source::cst::parse_program_via_cst;
use ace_core::source::SourceProfile;
use auto_parser_core::{compile_grammar, ParserSession, TextEditSpec};
use auto_parser_dialect::{
    compile_and_run_auto_projector_on_av, compile_auto_projector_entry, compile_dialect,
    compute_rust_wire_parity, encode_cst_wire, parse_dialect_corpus, project_cst_to_ast,
    run_loaded_projector_on_av, DialectError, DialectProgram, DialectUnitSession,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_auto-parser"))
}

fn load_pair(g_rel: &str, d_rel: &str) -> (ace_syntax_runtime::program::GrammarProgram, DialectProgram) {
    let root = repo_root();
    let g_src = fs::read_to_string(root.join(g_rel)).expect("read grammar");
    let d_src = fs::read_to_string(root.join(d_rel)).expect("read dialect");
    let g = compile_grammar(&g_src, None).expect("compile grammar");
    let d = compile_dialect(&d_src, &g).expect("compile dialect");
    (g, d)
}

fn assert_outcome_eq<T: std::fmt::Debug>(
    label: &str,
    aot: &auto_parser_dialect::Result<T>,
    rt: &auto_parser_dialect::Result<T>,
) {
    match (aot, rt) {
        (Ok(a), Ok(b)) => {
            assert_eq!(
                format!("{a:?}"),
                format!("{b:?}"),
                "{label}: AST/Span byte mismatch\nAOT={a:#?}\nRT={b:#?}"
            );
        }
        (Err(e1), Err(e2)) => {
            let d1 = e1.diagnostics();
            let d2 = e2.diagnostics();
            assert_eq!(
                d1.len(),
                d2.len(),
                "{label}: diag count mismatch\nAOT={e1:?}\nRT={e2:?}"
            );
            for (a, b) in d1.iter().zip(d2.iter()) {
                assert_eq!(
                    (&a.stage, &a.code, (a.start, a.end), &a.message),
                    (&b.stage, &b.code, (b.start, b.end), &b.message),
                    "{label}: diagnostic mismatch\nAOT={a:?}\nRT={b:?}"
                );
            }
        }
        _ => panic!("{label}: outcome variant mismatch\nAOT={aot:?}\nRT={rt:?}"),
    }
}

fn run_check(g_rel: &str, d_rel: &str, out_rel: &str) {
    let root = repo_root();
    let status = Command::new(bin_path())
        .args([
            "codegen",
            "--grammar",
            root.join(g_rel).to_str().unwrap(),
            "--dialect",
            root.join(d_rel).to_str().unwrap(),
            "--lang",
            "rust",
            "-o",
            root.join(out_rel).to_str().unwrap(),
            "--check",
        ])
        .output()
        .expect("run auto-parser codegen --check");
    assert!(
        status.status.success(),
        "codegen --check failed for `{out_rel}`:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&status.stdout),
        String::from_utf8_lossy(&status.stderr)
    );
}

#[test]
fn p014_v01_rust_aot_parity_all_dialects() {
    // 1. Verify all compiled fixtures match current generator output byte-for-byte.
    let checks: &[(&str, &str, &str)] = &[
        ("grammars/pymini/grammar.at", "grammars/pymini/dialect.at", "crates/auto-parser-cli/tests/generated/aot_pymini.rs"),
        ("grammars/tsmini/grammar.at", "grammars/tsmini/dialect.at", "crates/auto-parser-cli/tests/generated/aot_tsmini_scalar.rs"),
        ("grammars/tsmini/grammar.at", "grammars/tsmini/dialect-text-record.at", "crates/auto-parser-cli/tests/generated/aot_tsmini_text_record.rs"),
        ("grammars/tsmini/grammar.at", "grammars/tsmini/dialect-collections.at", "crates/auto-parser-cli/tests/generated/aot_tsmini_collections.rs"),
        ("dialects/auto-mini/grammar.at", "dialects/auto-mini/dialect.at", "crates/auto-parser-cli/tests/generated/aot_auto_mini.rs"),
    ];
    for (g, d, out) in checks {
        run_check(g, d, out);
    }

    // 2. Compare AOT vs runtime table-driven projector across every `.dtest` case.
    let suites: Vec<(&str, &str, &str, fn(&ParserSession, &str) -> auto_parser_dialect::Result<ace_core::source::ast::Program>)> = vec![
        ("grammars/pymini/grammar.at", "grammars/pymini/dialect.at", "grammars/pymini/dialect-tests/scalar.dtest", aot_pymini::project_cst_to_ast),
        ("grammars/tsmini/grammar.at", "grammars/tsmini/dialect.at", "grammars/tsmini/dialect-tests/scalar.dtest", aot_tsmini_scalar::project_cst_to_ast),
        ("grammars/tsmini/grammar.at", "grammars/tsmini/dialect-text-record.at", "grammars/tsmini/dialect-tests/text-record.dtest", aot_tsmini_text_record::project_cst_to_ast),
        ("grammars/tsmini/grammar.at", "grammars/tsmini/dialect-collections.at", "grammars/tsmini/dialect-tests/collections.dtest", aot_tsmini_collections::project_cst_to_ast),
        ("dialects/auto-mini/grammar.at", "dialects/auto-mini/dialect.at", "dialects/auto-mini/corpus/auto_lane.dtest", aot_auto_mini::project_cst_to_ast),
    ];

    let root = repo_root();
    let mut total_cases = 0usize;
    for (g_rel, d_rel, t_rel, aot_fn) in suites {
        let (g, d) = load_pair(g_rel, d_rel);
        let dtest_src = fs::read_to_string(root.join(t_rel)).expect("read dtest");
        let cases = parse_dialect_corpus(&dtest_src, t_rel).expect("parse dtest");
        assert!(!cases.is_empty(), "empty corpus {t_rel}");
        for case in cases {
            let sess = ParserSession::new(g.clone(), &case.source).expect("parse cst");
            let aot_res = aot_fn(&sess, &case.source);
            let rt_res = project_cst_to_ast(&sess, &case.source, &d);
            assert_outcome_eq(&format!("{t_rel}::{}", case.title), &aot_res, &rt_res);
            total_cases += 1;
        }
    }
    assert!(total_cases >= 10, "expected >=10 corpus cases across 5 suites, got {total_cases}");

    // 3. Edge cases: deep nesting (iterative stack!), UTF-8, CRLF, missing node, empty file, duplicate defs.
    let (ag, ad) = load_pair("dialects/auto-mini/grammar.at", "dialects/auto-mini/dialect.at");
    let deep_parens = format!(
        "fn main() -> int {{ return {}42{}; }}",
        "(".repeat(250),
        ")".repeat(250)
    );
    let deep_blocks = {
        let mut s = String::from("fn main() -> int {\n");
        for _ in 0..80 {
            s.push_str("if (true) {\n");
        }
        s.push_str("return 7;\n");
        for _ in 0..80 {
            s.push_str("}\n");
        }
        s.push_str("return 0;\n}\n");
        s
    };
    let deep_unary = format!("fn main() -> int {{ return {}42; }}", "-".repeat(120));
    let edge_cases: &[(&str, &str)] = &[
        ("empty", ""),
        ("utf8_comment_and_str", "// 中文注释 🚀\nfn main() -> int { let s: str = \"你好\"; return 1; }\n"),
        ("crlf", "fn add(a: int, b: int) -> int {\r\n    return a + b;\r\n}\r\nfn main() -> int {\r\n    return add(20, 22);\r\n}\r\n"),
        ("syntax_missing_rbrace", "fn main() -> int { return 1;"),
        ("duplicate_fn", "fn dup() -> int { return 1; }\nfn dup() -> int { return 2; }\nfn main() -> int { return dup(); }\n"),
        ("i32_min_fold", "fn main() -> int { return -2147483648; }"),
        ("deep_parens_250", &deep_parens),
        ("deep_if_blocks_80", &deep_blocks),
        ("deep_unary_120", &deep_unary),
    ];
    for (name, src) in edge_cases {
        let sess = ParserSession::new(ag.clone(), src).expect("parse edge");
        let aot_res = aot_auto_mini::project_cst_to_ast(&sess, src);
        let rt_res = project_cst_to_ast(&sess, src, &ad);
        assert_outcome_eq(&format!("auto-mini::edge::{name}"), &aot_res, &rt_res);
    }

    // 4. Negative check: pymini with deep nested parens + bad syntax.
    let (pg, pd) = load_pair("grammars/pymini/grammar.at", "grammars/pymini/dialect.at");
    let py_deep = format!("def main():\n    return {}1{}\n", "(".repeat(250), ")".repeat(250));
    for (name, src) in [
        ("py_deep_250", py_deep.as_str()),
        ("py_syntax_err", "def main(:\n    return 1\n"),
        ("py_utf8", "# 中文注释\ndef main():\n    return 42\n"),
    ] {
        let sess = ParserSession::new(pg.clone(), src).expect("parse py edge");
        let aot_res = aot_pymini::project_cst_to_ast(&sess, src);
        let rt_res = project_cst_to_ast(&sess, src, &pd);
        assert_outcome_eq(&format!("pymini::edge::{name}"), &aot_res, &rt_res);
    }
}

#[test]
fn p014_v02_auto_codegen_av_execution_and_negative_control() {
    let root = repo_root();
    let td = tempfile::tempdir().expect("tempdir");

    // 1. Generate `--lang auto` for pymini, tsmini, and auto-mini and execute on real AV VM.
    let targets = [
        ("pymini", "grammars/pymini/grammar.at", "grammars/pymini/dialect.at", "def main():\n    # 中文\n    return 40 + 2\n", "def main(:\n    return 1\n"),
        ("tsmini", "grammars/tsmini/grammar.at", "grammars/tsmini/dialect.at", "function main(): number { return 20 + 22; }", "function main(: number { return 1; }"),
        ("auto-mini", "dialects/auto-mini/grammar.at", "dialects/auto-mini/dialect.at", "// 中文 🚀\nfn main() -> int { return 20 + 22; }\n", "fn main( -> int { return 1; }\n"),
    ];

    let mut auto_mini_src_saved = String::new();
    let mut auto_mini_valid_wire = String::new();
    let mut auto_mini_expected = 0i32;

    for (name, g_rel, d_rel, valid_src, invalid_src) in targets {
        let out_at = td.path().join(format!("{name}.projector.at"));
        let res = Command::new(bin_path())
            .args([
                "codegen",
                "--grammar",
                root.join(g_rel).to_str().unwrap(),
                "--dialect",
                root.join(d_rel).to_str().unwrap(),
                "--lang",
                "auto",
                "-o",
                out_at.to_str().unwrap(),
            ])
            .output()
            .expect("run auto codegen");
        assert!(
            res.status.success(),
            "auto codegen failed for {name}: {}",
            String::from_utf8_lossy(&res.stderr)
        );
        let at_src = fs::read_to_string(&out_at).expect("read generated .at");
        let (g, d) = load_pair(g_rel, d_rel);

        let valid_sess = ParserSession::new(g.clone(), valid_src).expect("parse valid");
        let valid_wire = encode_cst_wire(&valid_sess);
        let valid_exp = compute_rust_wire_parity(&valid_sess, &d);

        let loaded_main =
            compile_auto_projector_entry(&at_src, "project_cst_wire").expect("compile generated auto on ACE/AV");
        let av_valid =
            run_loaded_projector_on_av(&loaded_main, &valid_wire).expect("run valid on AV");
        assert_eq!(
            av_valid, valid_exp.checksum,
            "{name} valid AV checksum mismatch (wire={valid_wire})"
        );
        assert!(av_valid > 0, "{name} expected positive checksum, got {av_valid}");

        let bad_sess = ParserSession::new(g, invalid_src).expect("parse invalid");
        let bad_wire = encode_cst_wire(&bad_sess);
        let bad_exp = compute_rust_wire_parity(&bad_sess, &d);
        let av_bad = run_loaded_projector_on_av(&loaded_main, &bad_wire).expect("run invalid on AV");
        assert_eq!(av_bad, bad_exp.error_code, "{name} invalid AV error code mismatch");

        let av_err_start = compile_and_run_auto_projector_on_av(&at_src, "project_cst_first_error_start", &bad_wire)
            .expect("run err_start on AV");
        let av_err_end = compile_and_run_auto_projector_on_av(&at_src, "project_cst_first_error_end", &bad_wire)
            .expect("run err_end on AV");
        assert_eq!(av_err_start, bad_exp.error_start, "{name} err_start mismatch");
        assert_eq!(av_err_end, bad_exp.error_end, "{name} err_end mismatch");

        if name == "auto-mini" {
            auto_mini_src_saved = at_src;
            auto_mini_valid_wire = valid_wire;
            auto_mini_expected = valid_exp.checksum;
        }
    }

    // 2. Negative control: mutate ONE generated dispatch line in `classify_top_item` and verify parity FAILS.
    let needle = format!("if kind == {} {{ return 1 }}", aot_auto_mini::RULE_FN_DECL);
    assert!(
        auto_mini_src_saved.contains(&needle),
        "expected generated dispatch line `{needle}` in auto-mini projector"
    );
    let mutated = auto_mini_src_saved.replacen(
        &needle,
        &format!("if kind == {} {{ return 99 }}", aot_auto_mini::RULE_FN_DECL),
        1,
    );
    let mutated_loaded = compile_auto_projector_entry(&mutated, "project_cst_wire")
        .expect("mutated .at still compiles");
    let mutated_out = run_loaded_projector_on_av(&mutated_loaded, &auto_mini_valid_wire)
        .expect("mutated runs on AV");
    assert_ne!(
        mutated_out, auto_mini_expected,
        "negative control failed: mutating generated dispatch must change AV output"
    );

    // 3. Reserved-keyword & escape stress test for `--lang auto` emitter.
    let kw_grammar = r#"grammar(name: "kwstress", revision: 1, newline: false, stmt-end: ["semi"], sync: ["semi", "rbrace"]) {
    tokens {
        ws(trivia: true) { charset: " \t\r\n" }
        fn { literal: "fn" }
        type { literal: "type" }
        in { literal: "in" }
        is { literal: "is" }
        use { literal: "use" }
        str { literal: "str" }
        return { literal: "return" }
        lparen { literal: "(" }
        rparen { literal: ")" }
        lbrace { literal: "{" }
        rbrace { literal: "}" }
        semi { literal: ";" }
        number { charset: "0-9" }
        ident { charset: "a-zA-Z_", cont: "a-zA-Z0-9_" }
    }
    rules {
        program { many { ref(of: "fn") } }
        fn {
            tok(of: "fn")
            tok(of: "ident", field: "use")
            tok(of: "lparen")
            tok(of: "rparen")
            ref(of: "is", field: "in")
        }
        is {
            tok(of: "lbrace")
            many { ref(of: "type") }
            tok(of: "rbrace")
        }
        type {
            tok(of: "return")
            tok(of: "number", field: "str")
            tok(of: "semi")
        }
    }
}"#;
    let kw_dialect = r#"dialect(version: 1, grammar: "kwstress", profile: "scalar-i32", entry: "main", default-type: "int", implicit-var-on-assign: false) {
    rules {
        fn(rule: "fn", name: "use", params: "use", body: "in")
        block(rule: "is")
        return(rule: "type", value: "str")
        int-lit(token: "number")
    }
}"#;
    let kw_g_path = td.path().join("kw.grammar.at");
    let kw_d_path = td.path().join("kw.dialect.at");
    let kw_out = td.path().join("kw.projector.at");
    fs::write(&kw_g_path, kw_grammar).unwrap();
    fs::write(&kw_d_path, kw_dialect).unwrap();
    let kw_res = Command::new(bin_path())
        .args([
            "codegen",
            "--grammar",
            kw_g_path.to_str().unwrap(),
            "--dialect",
            kw_d_path.to_str().unwrap(),
            "--lang",
            "auto",
            "-o",
            kw_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(kw_res.status.success(), "kwstress codegen failed: {}", String::from_utf8_lossy(&kw_res.stderr));
    let kw_at = fs::read_to_string(&kw_out).unwrap();
    let kw_g = compile_grammar(kw_grammar, None).expect("compile kw grammar");
    let kw_d = compile_dialect(kw_dialect, &kw_g).expect("compile kw dialect");
    let kw_sess = ParserSession::new(kw_g, "fn main() { return 7; }").expect("parse kw sample");
    let kw_wire = encode_cst_wire(&kw_sess);
    let kw_exp = compute_rust_wire_parity(&kw_sess, &kw_d);
    let kw_av = compile_and_run_auto_projector_on_av(&kw_at, "project_cst_wire", &kw_wire)
        .expect("kwstress generated Auto must compile and run on AV");
    assert_eq!(kw_av, kw_exp.checksum);
}

fn percentile_ms(samples: &mut [f64], p: f64) -> f64 {
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let idx = ((samples.len() as f64 - 1.0) * p).round() as usize;
    samples[idx.min(samples.len() - 1)]
}

#[test]
fn p014_v03_three_way_benchmark() {
    let (g, d) = load_pair("dialects/auto-mini/grammar.at", "dialects/auto-mini/dialect.at");

    // Shared syntax accepted identically by `auto-mini` AND `ace-core` `SourceProfile::Auto`.
    // Keep body strictly inside both dialects' intersection (scalar fn + return arithmetic).
    let make_corpus = |n_fns: usize| -> String {
        let mut s = String::with_capacity(n_fns * 120 + 64);
        for i in 0..n_fns {
            s.push_str(&format!(
                "fn f_{i}(a int, b int) int {{ return a + b + {i} }}\n"
            ));
        }
        s.push_str("fn main() int { return f_0(10, 32) }\n");
        s
    };

    // Wait: `auto-mini` uses `fn f(a: int) -> int { return ...; }`, whereas `ace-core` accepts
    // `fn f(a int, b int) int { return a + b }` — build matching paired samples with exact same structure.
    let make_auto_mini = |n_fns: usize| -> String {
        let mut s = String::with_capacity(n_fns * 120 + 64);
        for i in 0..n_fns {
            s.push_str(&format!(
                "fn f_{i}(a: int, b: int) -> int {{ return a + b + {i}; }}\n"
            ));
        }
        s.push_str("fn main() -> int { return f_0(10, 32); }\n");
        s
    };
    let _ = make_corpus;
    let make_ace_scalar = |n_fns: usize| -> String {
        let mut s = String::with_capacity(n_fns * 120 + 64);
        for i in 0..n_fns {
            s.push_str(&format!(
                "fn f_{i}(a int, b int) int {{ return a + b + {i} }}\n"
            ));
        }
        s.push_str("fn main() int { return f_0(10, 32) }\n");
        s
    };

    let small_am = make_auto_mini(8);
    let large_am = make_auto_mini(1800);
    assert!(large_am.len() >= 100_000, "large corpus must be >=100KB, got {}", large_am.len());
    let small_ace = make_ace_scalar(8);
    let large_ace = make_ace_scalar(1800);

    // Verify AST semantic parity on the small sample first.
    let small_sess = ParserSession::new(g.clone(), &small_am).expect("parse small");
    let aot_small = aot_auto_mini::project_cst_to_ast(&small_sess, &small_am).expect("aot small");
    let rt_small = project_cst_to_ast(&small_sess, &small_am, &d).expect("rt small");
    assert_eq!(format!("{aot_small:?}"), format!("{rt_small:?}"));
    let ace_small = parse_program_via_cst(&small_ace, SourceProfile::Auto).expect("ace small");
    assert_eq!(ace_small.items.len(), aot_small.items.len());

    // Helper: measure AOT vs RT projection only (shared pre-parsed CST).
    let bench_pair = |label: &str, src: &str, iters: usize| {
        let sess = ParserSession::new(g.clone(), src).expect("parse");
        let mut aot_ms = Vec::with_capacity(iters);
        let mut rt_ms = Vec::with_capacity(iters);
        for _ in 0..iters {
            let t0 = Instant::now();
            let p_aot = aot_auto_mini::project_cst_to_ast(&sess, src).expect("aot");
            aot_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            std::hint::black_box(&p_aot);

            let t1 = Instant::now();
            let p_rt = project_cst_to_ast(&sess, src, &d).expect("rt");
            rt_ms.push(t1.elapsed().as_secs_f64() * 1000.0);
            std::hint::black_box(&p_rt);
        }
        let aot_p50 = percentile_ms(&mut aot_ms, 0.50);
        let aot_p95 = percentile_ms(&mut aot_ms.clone(), 0.95);
        let rt_p50 = percentile_ms(&mut rt_ms, 0.50);
        let rt_p95 = percentile_ms(&mut rt_ms.clone(), 0.95);
        let mb = src.len() as f64 / (1024.0 * 1024.0);
        println!(
            "BENCH[{label}] bytes={} iters={iters} | AOT: p50={aot_p50:.3}ms p95={aot_p95:.3}ms ({:.2} MB/s) | RT-Table: p50={rt_p50:.3}ms p95={rt_p95:.3}ms ({:.2} MB/s) | speedup={:.2}x",
            src.len(),
            mb / (aot_p50 / 1000.0),
            mb / (rt_p50 / 1000.0),
            rt_p50 / aot_p50.max(1e-6),
        );
    };

    bench_pair("small_proj", &small_am, 100);
    bench_pair("large_100kb_proj", &large_am, 10);

    // Cold full pipeline (parse + project) 3-way: AOT vs RT-Table vs ace-core `parse_program_via_cst`.
    let bench_e2e = |label: &str, am_src: &str, ace_src: &str, iters: usize| {
        let mut aot_ms = Vec::with_capacity(iters);
        let mut rt_ms = Vec::with_capacity(iters);
        let mut ace_ms = Vec::with_capacity(iters);
        for _ in 0..iters {
            let t0 = Instant::now();
            let s0 = ParserSession::new(g.clone(), am_src).expect("parse");
            let p0 = aot_auto_mini::project_cst_to_ast(&s0, am_src).expect("aot");
            aot_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            std::hint::black_box(p0);

            let t1 = Instant::now();
            let s1 = ParserSession::new(g.clone(), am_src).expect("parse");
            let p1 = project_cst_to_ast(&s1, am_src, &d).expect("rt");
            rt_ms.push(t1.elapsed().as_secs_f64() * 1000.0);
            std::hint::black_box(p1);

            let t2 = Instant::now();
            let p2 = parse_program_via_cst(ace_src, SourceProfile::Auto).expect("ace");
            ace_ms.push(t2.elapsed().as_secs_f64() * 1000.0);
            std::hint::black_box(p2);
        }
        let a50 = percentile_ms(&mut aot_ms, 0.50);
        let r50 = percentile_ms(&mut rt_ms, 0.50);
        let h50 = percentile_ms(&mut ace_ms, 0.50);
        println!(
            "BENCH[{label}] am_bytes={} ace_bytes={} iters={iters} | AOT-E2E p50={a50:.2}ms | RT-E2E p50={r50:.2}ms | ACE-Handwritten-E2E p50={h50:.2}ms",
            am_src.len(),
            ace_src.len(),
        );
    };
    bench_e2e("small_e2e", &small_am, &small_ace, 30);
    bench_e2e("large_100kb_e2e", &large_am, &large_ace, 3);

    // Hot single-body edit via Tier B DialectUnitSession (PLAN-013 reuse vs fresh AOT).
    let (mut unit_sess, _cold_meter) =
        DialectUnitSession::new(g.clone(), d.clone(), &large_am, "bench").expect("unit session");
    let needle = "a + b + 900;";
    let pos = large_am.find(needle).expect("needle");
    let t_hot = Instant::now();
    let edit_out = unit_sess
        .apply_edits(&[TextEditSpec {
            start: pos as u64,
            end: (pos + needle.len()) as u64,
            insert: "a + b + 901;".to_string(),
        }])
        .expect("single body edit");
    let hot_ms = t_hot.elapsed().as_secs_f64() * 1000.0;
    println!(
        "BENCH[large_100kb_hot_single_body] hot_ms={hot_ms:.2}ms produced={} reused={} body_proj={} total_units={}",
        edit_out.meter.produced_units,
        edit_out.meter.reused_units,
        edit_out.meter.body_projections,
        unit_sess.snapshot().entries.len()
    );
    assert_eq!(edit_out.meter.produced_units, 1);
    assert_eq!(edit_out.meter.body_projections, 1);
}

#[test]
fn p014_v05_determinism_check_and_layer_a() {
    let root = repo_root();
    let td = tempfile::tempdir().expect("tempdir");

    let dir_a = td.path().join("ascii_dir");
    let dir_b = td.path().join("测试 目录/plan 014");
    fs::create_dir_all(&dir_a).unwrap();
    fs::create_dir_all(&dir_b).unwrap();

    for lang in ["rust", "auto"] {
        let out_a = dir_a.join(format!("out.{lang}"));
        let out_b = dir_b.join(format!("out.{lang}"));
        for (cwd, out) in [(&dir_a, &out_a), (&dir_b, &out_b)] {
            let res = Command::new(bin_path())
                .current_dir(cwd)
                .args([
                    "codegen",
                    "--grammar",
                    root.join("dialects/auto-mini/grammar.at").to_str().unwrap(),
                    "--dialect",
                    root.join("dialects/auto-mini/dialect.at").to_str().unwrap(),
                    "--lang",
                    lang,
                    "-o",
                    out.to_str().unwrap(),
                ])
                .output()
                .expect("run codegen");
            assert!(
                res.status.success(),
                "codegen ({lang}) failed in {}: {}",
                cwd.display(),
                String::from_utf8_lossy(&res.stderr)
            );
        }
        let bytes_a = fs::read(&out_a).unwrap();
        let bytes_b = fs::read(&out_b).unwrap();
        assert_eq!(
            bytes_a, bytes_b,
            "codegen ({lang}) output must be byte-for-byte identical across directories"
        );
        // Ensure no absolute path leaked into generated header/body.
        let txt = String::from_utf8(bytes_a.clone()).unwrap();
        assert!(!txt.contains(&dir_a.display().to_string()));
        assert!(!txt.contains(&dir_b.display().to_string()));

        // `--check` passes on untouched output.
        let ok_check = Command::new(bin_path())
            .args([
                "codegen",
                "--grammar",
                root.join("dialects/auto-mini/grammar.at").to_str().unwrap(),
                "--dialect",
                root.join("dialects/auto-mini/dialect.at").to_str().unwrap(),
                "--lang",
                lang,
                "-o",
                out_a.to_str().unwrap(),
                "--check",
            ])
            .output()
            .unwrap();
        assert!(ok_check.status.success(), "--check should pass on fresh {lang}");

        // Tamper 1 byte -> `--check` exits non-zero and does NOT modify file.
        let mut tampered = bytes_a.clone();
        let last = tampered.len() - 1;
        tampered[last] = if tampered[last] == b'X' { b'Y' } else { b'X' };
        fs::write(&out_a, &tampered).unwrap();
        let bad_check = Command::new(bin_path())
            .args([
                "codegen",
                "--grammar",
                root.join("dialects/auto-mini/grammar.at").to_str().unwrap(),
                "--dialect",
                root.join("dialects/auto-mini/dialect.at").to_str().unwrap(),
                "--lang",
                lang,
                "-o",
                out_a.to_str().unwrap(),
                "--check",
            ])
            .output()
            .unwrap();
        assert!(!bad_check.status.success(), "--check must fail on 1-byte tamper ({lang})");
        assert_eq!(
            fs::read(&out_a).unwrap(),
            tampered,
            "--check must not modify tampered file ({lang})"
        );

        // Failing codegen (missing file / bad dialect) must NOT clobber existing valid output.
        let sentinel = fs::read(&out_b).unwrap();
        let fail_gen = Command::new(bin_path())
            .args([
                "codegen",
                "--grammar",
                root.join("dialects/auto-mini/does-not-exist.at").to_str().unwrap(),
                "--dialect",
                root.join("dialects/auto-mini/dialect.at").to_str().unwrap(),
                "--lang",
                lang,
                "-o",
                out_b.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(!fail_gen.status.success(), "missing grammar must fail");
        assert_eq!(fs::read(&out_b).unwrap(), sentinel, "failed codegen must preserve prior output");
    }

    // Domain-only dialect with dynamic CTE must fail-closed (never emit todo!()).
    let cte_out = td.path().join("cte.rs");
    let cte_fail = Command::new(bin_path())
        .args([
            "codegen",
            "--grammar",
            root.join("dialects/mini-cte/grammar.at").to_str().unwrap(),
            "--dialect",
            root.join("dialects/mini-cte/dialect.at").to_str().unwrap(),
            "--lang",
            "rust",
            "-o",
            cte_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!cte_fail.status.success(), "CTE domain dialect must fail closed in AOT codegen");
    assert!(!cte_out.exists(), "failed codegen must not create output file");

    // Bad overlay rejection.
    let bad_ov = td.path().join("bad_overlay.at");
    fs::write(&bad_ov, "grammar(name: \"bad\", revision: 1, extends: \"wrong-base\") {}").unwrap();
    let ov_fail = Command::new(bin_path())
        .args([
            "codegen",
            "--grammar",
            root.join("dialects/auto-mini/grammar.at").to_str().unwrap(),
            "--overlay",
            bad_ov.to_str().unwrap(),
            "--dialect",
            root.join("dialects/auto-mini/dialect.at").to_str().unwrap(),
            "--lang",
            "rust",
            "-o",
            cte_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!ov_fail.status.success(), "mismatched overlay must fail");

    // Layer A purity check.
    let core_toml = fs::read_to_string(root.join("crates/auto-parser-core/Cargo.toml")).unwrap();
    for forbidden in [
        "ace-core",
        "ace-lowering",
        "ace-av-core",
        "ace-a2x-core",
        "ace-a2x-rust",
        "ace-a2x-c",
        "ace-a2x-python",
        "ace-native",
        "auto-parser-dialect",
    ] {
        assert!(!core_toml.contains(forbidden), "Layer A violation: `{forbidden}` in auto-parser-core/Cargo.toml");
    }

    // Confirm `DialectError` is reachable and unused warning free.
    let _ = std::any::type_name::<DialectError>();
}
