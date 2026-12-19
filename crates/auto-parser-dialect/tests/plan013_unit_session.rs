use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use ace_core::source::ast::Item;
use auto_parser_core::{compile_grammar, ParserSession, TextEditSpec};
use auto_parser_dialect::{
    compile_dialect, extract_item_tree, project_cst_with_domain, project_unit_body_by_key,
    DialectError, DialectUnitKind, DialectUnitSession, UnitChangeEvent,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn load_auto_mini() -> (
    ace_syntax_runtime::program::GrammarProgram,
    auto_parser_dialect::DialectProgram,
) {
    let dir = repo_root().join("dialects/auto-mini");
    let g_src = fs::read_to_string(dir.join("grammar.at")).expect("read grammar.at");
    let d_src = fs::read_to_string(dir.join("dialect.at")).expect("read dialect.at");
    let g = compile_grammar(&g_src, None).expect("compile grammar");
    let d = compile_dialect(&d_src, &g).expect("compile dialect");
    (g, d)
}

fn gen_fns(count: usize, crlf: bool) -> String {
    let nl = if crlf { "\r\n" } else { "\n" };
    let mut s = String::new();
    for i in 0..count {
        s.push_str(&format!(
            "fn fn_{i}(x: int) -> int {{{nl}    let tmp: int = x + {i};{nl}    return tmp;{nl}}}{nl}{nl}"
        ));
    }
    s
}

#[test]
fn p013_v01_tier_a_zero_cold_body_projection() {
    let (g, d) = load_auto_mini();
    let mut src = String::from("type Pair {\n    a: int;\n    b: int;\n}\n\n");
    src.push_str(&gen_fns(52, false));
    src.push_str("fn main() -> int {\n    return fn_0(1);\n}\n");

    let session = ParserSession::new(g.clone(), &src).expect("parse");
    let (tree, meter) =
        extract_item_tree(&session, &src, &d, "v01.am").expect("extract_item_tree");

    assert!(!meter.whole_file_fallback);
    assert_eq!(meter.body_projections, 0, "Tier A must project ZERO cold bodies");
    assert_eq!(meter.tier_a_only_bodies_skipped, 53);
    assert_eq!(tree.entries.len(), 54);

    // Compare extracted function names against full projection.
    let (full_prog, _, _) = project_cst_with_domain(&session, &src, &d).expect("full project");
    let full_fn_names: Vec<String> = full_prog
        .items
        .iter()
        .filter_map(|it| match it {
            Item::Fn(f) => Some(f.name.name.clone()),
            _ => None,
        })
        .collect();
    let tree_fn_names: Vec<String> = tree
        .entries
        .iter()
        .filter(|e| e.kind == DialectUnitKind::Fn)
        .map(|e| e.name.clone())
        .collect();
    assert_eq!(tree_fn_names, full_fn_names);

    // Positive control: explicitly requesting ONE body produces body_projections == 1.
    let target = tree
        .entries
        .iter()
        .find(|e| e.name == "fn_17")
        .expect("find fn_17");
    let (_item, single_meter) =
        project_unit_body_by_key(&session, &src, &d, &tree, &target.key).expect("project single");
    assert_eq!(single_meter.produced_units, 1);
    assert_eq!(single_meter.body_projections, 1);
}

#[test]
fn p013_v02_single_body_edit_p0_rc_reuse_and_shifted_hir_diag() {
    let (g, d) = load_auto_mini();
    let src = "\
fn alpha(x: int) -> int {
    return x + 1;
}

fn middle(x: int) -> int {
    return x * 2;
}

fn broken_tail() -> int {
    return \"type-error\";
}
";
    let (mut sess, init_meter) =
        DialectUnitSession::new(g.clone(), d.clone(), src, "v02.am").expect("init session");
    assert_eq!(init_meter.produced_units, 3);
    assert_eq!(init_meter.reused_units, 0);
    let old_snap = sess.snapshot();

    // Old pinned snapshot reports error on line 10.
    let old_err = old_snap
        .lower_to_hir(&g, &d, None, None)
        .expect_err("old snapshot must fail HIR");
    let old_line = match old_err {
        DialectError::Hir(ds) => ds[0].line.expect("old line"),
        other => panic!("expected Hir error, got {other}"),
    };
    assert_eq!(old_line, 10, "pre-edit broken_tail return should be line 10");

    // Edit alpha body inserting 2 extra lines containing multi-byte Chinese UTF-8 comment.
    let needle = "return x + 1;";
    let pos = src.find(needle).unwrap();
    let replacement = "// 中文注释：多字节偏移验证\n    let z: int = x + 1;\n    return z;";
    let outcome = sess
        .apply_edits(&[TextEditSpec {
            start: pos as u64,
            end: (pos + needle.len()) as u64,
            insert: replacement.to_string(),
        }])
        .expect("single body edit");

    assert!(!outcome.meter.whole_file_fallback);
    assert_eq!(outcome.meter.produced_units, 1);
    assert_eq!(outcome.meter.body_projections, 1);
    assert_eq!(outcome.meter.reused_units, 2);
    assert!(outcome
        .events
        .iter()
        .any(|e| matches!(e, UnitChangeEvent::BodyChanged { key } if key.owner == "alpha")));

    let new_snap = sess.snapshot();
    // Untouched units MUST share the exact same Rc pointer identity.
    for name in ["middle", "broken_tail"] {
        let old_e = old_snap
            .entries
            .iter()
            .find(|e| e.key.owner == name)
            .unwrap();
        let new_e = new_snap
            .entries
            .iter()
            .find(|e| e.key.owner == name)
            .unwrap();
        assert!(
            Rc::ptr_eq(&old_e.unit, &new_e.unit),
            "untouched unit `{name}` must preserve Rc::ptr_eq"
        );
    }

    // New snapshot reports exact shifted line 12 (+2 lines), while old pinned snapshot stays line 10!
    let new_err = new_snap
        .lower_to_hir(&g, &d, None, None)
        .expect_err("new snapshot must fail HIR");
    let new_line = match new_err {
        DialectError::Hir(ds) => ds[0].line.expect("new line"),
        other => panic!("expected Hir error, got {other}"),
    };
    assert_eq!(new_line, 12, "post-edit broken_tail return should shift to line 12");

    let old_err_again = old_snap
        .lower_to_hir(&g, &d, None, None)
        .expect_err("pinned old snapshot must stay intact");
    let old_line_again = match old_err_again {
        DialectError::Hir(ds) => ds[0].line.expect("old line again"),
        other => panic!("expected Hir error, got {other}"),
    };
    assert_eq!(old_line_again, 10, "old pinned snapshot must NEVER be mutated in place");
}

#[test]
fn p013_v03_signature_topology_fallback_and_schema_negatives() {
    let (g, d) = load_auto_mini();
    let src = "\
type Boxed {
    val: int;
}

fn use_boxed(b: Boxed) -> int {
    return b.val;
}

fn helper(a: int) -> int {
    return a + 1;
}
";
    let (mut sess, _) = DialectUnitSession::new(g.clone(), d.clone(), src, "v03.am").unwrap();

    // 1. Parameter type change -> SignatureChanged with incremented signature_version.
    let old_helper_ver = sess
        .snapshot()
        .entries
        .iter()
        .find(|e| e.key.owner == "helper")
        .unwrap()
        .signature_version;
    let p_pos = src.find("a: int)").unwrap();
    let sig_out = sess
        .apply_edits(&[TextEditSpec {
            start: p_pos as u64,
            end: (p_pos + "a: int)".len()) as u64,
            insert: "a: i64)".to_string(),
        }])
        .expect("sig edit");
    let new_helper_ver = sess
        .snapshot()
        .entries
        .iter()
        .find(|e| e.key.owner == "helper")
        .unwrap()
        .signature_version;
    assert_eq!(new_helper_ver, old_helper_ver + 1);
    assert!(sig_out.events.iter().any(|e| matches!(
        e,
        UnitChangeEvent::SignatureChanged { key, .. } if key.owner == "helper"
    )));

    // 2. Record field change -> invalidates dependent `use_boxed` referencing `Boxed`.
    let cur = sess.snapshot().source.clone();
    let f_pos = cur.find("val: int;").unwrap();
    let rec_out = sess
        .apply_edits(&[TextEditSpec {
            start: f_pos as u64,
            end: (f_pos + "val: int;".len()) as u64,
            insert: "val: i64;".to_string(),
        }])
        .expect("record edit");
    assert!(rec_out.events.iter().any(|e| matches!(
        e,
        UnitChangeEvent::SignatureChanged { key, dependents, .. }
            if key.owner == "Boxed" && dependents.iter().any(|n| n == "use_boxed")
    )));
    assert!(rec_out.meter.produced_units >= 2, "Boxed and dependent use_boxed must both re-project");

    // 3. Same-name sibling insertion triggers TopologyReordered.
    let cur2 = sess.snapshot().source.clone();
    let topo_out = sess
        .apply_edits(&[TextEditSpec {
            start: cur2.len() as u64,
            end: cur2.len() as u64,
            insert: "\nfn helper(a: int) -> int {\n    return a + 2;\n}\n".to_string(),
        }])
        .expect("dup helper insert");
    assert!(topo_out.events.iter().any(|e| matches!(
        e,
        UnitChangeEvent::TopologyReordered { owner, kind: DialectUnitKind::Fn } if owner == "helper"
    )));

    // 4. v1 dialect without `units` section explicitly reports `whole_file_fallback = true`.
    let py_dir = repo_root().join("grammars/pymini");
    let py_g = compile_grammar(&fs::read_to_string(py_dir.join("grammar.at")).unwrap(), None).unwrap();
    let py_d = compile_dialect(&fs::read_to_string(py_dir.join("dialect.at")).unwrap(), &py_g).unwrap();
    let (_py_sess, py_meter) =
        DialectUnitSession::new(py_g, py_d, "def main():\n    return 1\n", "v1.py").unwrap();
    assert!(py_meter.whole_file_fallback);
    assert_eq!(py_meter.reused_units, 0);

    // 5. Invalid `units` schema field fails closed.
    let bad_unit_dialect = r#"
dialect(version: 2, grammar: "auto-mini", profile: "auto") {
    rules {
        fn(rule: "fn-decl", name: "name", params: "params", body: "body")
        block(rule: "block")
        return(rule: "return-stmt", value: "value")
    }
    units {
        unit(rule: "fn-decl", kind: "fn", name: "name", sig: ["no_such_field"], body: "body")
    }
}
"#;
    assert!(compile_dialect(bad_unit_dialect, &g).is_err());
}

#[test]
fn p013_v04_100_step_seeded_mix_crlf_and_rollback() {
    let (g, d) = load_auto_mini();
    let initial = gen_fns(8, false);
    let (mut sess, _) = DialectUnitSession::new(g.clone(), d.clone(), &initial, "v04.am").unwrap();

    // Deterministic xorshift64 PRNG (zero external dep).
    let mut seed: u64 = 0x2026_1219_0013_cafe;
    let mut next_u64 = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };

    let mut applied_valid = 0usize;
    let mut rolled_back = 0usize;

    for step in 0..100usize {
        let cur = sess.snapshot().source.clone();
        let choice = next_u64() % 10;

        if choice == 0 {
            // Syntax error -> transactional rollback, old snapshot preserved.
            let prev_gen = sess.snapshot().generation;
            let err = sess.apply_edits(&[TextEditSpec {
                start: 0,
                end: 0,
                insert: "fn bad( { ??? ".to_string(),
            }]);
            assert!(err.is_err(), "step {step}: syntax error must fail");
            assert_eq!(sess.snapshot().generation, prev_gen);
            assert_eq!(sess.snapshot().source, cur);
            assert!(sess.last_discarded_units() >= 1);
            rolled_back += 1;
            continue;
        }

        let edit = if choice == 1 {
            // Append a new function.
            let n = 100 + step;
            TextEditSpec {
                start: cur.len() as u64,
                end: cur.len() as u64,
                insert: format!("fn extra_{n}(v: int) -> int {{\n    return v + {n};\n}}\n\n"),
            }
        } else if choice == 2 && cur.matches("let tmp: int = x + ").count() > 2 {
            // Insert a UTF-8 Chinese comment inside an existing function body.
            let idx = cur.find("let tmp: int = x + ").unwrap();
            let comment = format!("// 步{step}\n    ");
            TextEditSpec {
                start: idx as u64,
                end: idx as u64,
                insert: comment,
            }
        } else {
            // Replace an existing `return tmp;` with `return tmp + k;`.
            let matches: Vec<usize> = cur.match_indices("return tmp;").map(|(i, _)| i).collect();
            if let Some(&pos) = matches.get((next_u64() as usize) % matches.len().max(1)) {
                let k = (next_u64() % 9) + 1;
                TextEditSpec {
                    start: pos as u64,
                    end: (pos + "return tmp;".len()) as u64,
                    insert: format!("return tmp + {k};"),
                }
            } else {
                // Revert one back to `return tmp;` to keep mix rich.
                let idx = cur.find("return tmp + ").unwrap();
                let end = cur[idx..].find(';').unwrap() + idx + 1;
                TextEditSpec {
                    start: idx as u64,
                    end: end as u64,
                    insert: "return tmp;".to_string(),
                }
            }
        };

        sess.apply_edits(&[edit])
            .unwrap_or_else(|e| panic!("step {step} failed unexpectedly: {e}"));
        let inc_src = sess.snapshot().source.clone();
        let (inc_prog, _, _) = sess.materialize_program();

        // Brand-new fresh parse + projection oracle comparison (AST Debug equality includes all Spans!).
        let fresh_sess = ParserSession::new(g.clone(), &inc_src).expect("fresh parse");
        let (fresh_prog, _, _) =
            project_cst_with_domain(&fresh_sess, &inc_src, &d).expect("fresh project");
        assert_eq!(
            format!("{inc_prog:?}"),
            format!("{fresh_prog:?}"),
            "step {step}: Incremental AST/Span diverged from Fresh!"
        );
        applied_valid += 1;
    }

    assert!(applied_valid >= 80, "expected >=80 valid steps, got {applied_valid}");
    assert!(rolled_back >= 1, "expected >=1 rolled-back bad edit, got {rolled_back}");

    // CRLF variant parity check.
    let crlf_src = gen_fns(6, true);
    let (mut crlf_sess, _) = DialectUnitSession::new(g.clone(), d.clone(), &crlf_src, "crlf.am").unwrap();
    let needle = "return tmp;";
    let pos = crlf_src.find(needle).unwrap();
    let out = crlf_sess
        .apply_edits(&[TextEditSpec {
            start: pos as u64,
            end: (pos + needle.len()) as u64,
            insert: "return tmp + 42;".to_string(),
        }])
        .expect("crlf edit");
    assert_eq!(out.meter.produced_units, 1);
    let inc_src = crlf_sess.snapshot().source.clone();
    let (inc_prog, _, _) = crlf_sess.materialize_program();
    let fresh_sess = ParserSession::new(g, &inc_src).unwrap();
    let (fresh_prog, _, _) = project_cst_with_domain(&fresh_sess, &inc_src, &d).unwrap();
    assert_eq!(format!("{inc_prog:?}"), format!("{fresh_prog:?}"));
}

#[test]
fn p013_v05_100kb_dialect_bench() {
    let (g, d) = load_auto_mini();
    let mut src = String::with_capacity(115_000);
    let mut i = 0usize;
    while src.len() < 110 * 1024 {
        src.push_str(&format!(
            "fn work_{i}(a: int, b: int) -> int {{\n    let x: int = a + b + {i};\n    let y: int = x * 2;\n    return y - {i};\n}}\n\n"
        ));
        i += 1;
    }
    let t_cold = std::time::Instant::now();
    let (mut sess, cold_meter) =
        DialectUnitSession::new(g, d, &src, "bench_110kb.am").expect("cold 110kb");
    let cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0;
    assert!(!cold_meter.whole_file_fallback);
    assert!(src.len() >= 100 * 1024);

    let needle = "let y: int = x * 2;";
    let pos = src.find(needle).unwrap();
    let t_edit = std::time::Instant::now();
    let out = sess
        .apply_edits(&[TextEditSpec {
            start: pos as u64,
            end: (pos + needle.len()) as u64,
            insert: "let y: int = x * 3; // 热编辑".to_string(),
        }])
        .expect("single body 110kb edit");
    let edit_ms = t_edit.elapsed().as_secs_f64() * 1000.0;

    let ratio = out.meter.reused_units as f64
        / (out.meter.produced_units + out.meter.reused_units).max(1) as f64;
    eprintln!(
        "PLAN-013 110KB bench: bytes={} units={} cold={:.2}ms single_body={:.2}ms produced={} reused={} body_proj={} ratio={:.2}%",
        src.len(),
        cold_meter.produced_units,
        cold_ms,
        edit_ms,
        out.meter.produced_units,
        out.meter.reused_units,
        out.meter.body_projections,
        ratio * 100.0
    );
    assert_eq!(out.meter.produced_units, 1);
    assert_eq!(out.meter.body_projections, 1);
    assert!(ratio >= 0.95, "expected reuse ratio >= 95%, got {:.2}%", ratio * 100.0);
}
