//! PLAN-027 incremental lexer diagnostics, edit-header integer ranges and host
//! output publication (V-01..V-03). Every case runs the real generated AV
//! frontend against a hand-computed oracle; the cold parse is only a reference.
//!
//! One incremental report costs three AV parses, so each test keeps to a few
//! reports. The 100-step scalar/JSON runs of the public report are
//! `plan020_aace_aot_frontend::v05`.

use std::path::PathBuf;
use std::time::Instant;

use ace_av_core::abc_verify::LoadedModule;
use auto_parser_core::compile_grammar;
use auto_parser_dialect::{
    compile_aace_frontend_on_av, generate_aace_frontend, run_aace_frontend_on_av,
    AACE_HOST_PAGE_ELEMS, AACE_INTERNAL_PAGE_ELEMS, AACE_MAX_VERIFY_ANALYSIS_BYTES,
};

fn run_on_big_stack<F: FnOnce() + Send + 'static>(f: F) {
    let handle = std::thread::Builder::new()
        .name("plan027-big-stack".into())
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
    repo_root().parent().expect("group dir").join("auto-lang")
}

fn scalar_bundle() -> auto_parser_dialect::AaceFrontendBundle {
    let g_src = std::fs::read_to_string(auto_lang_root().join("grammars/auto-source.at")).unwrap();
    generate_aace_frontend(&compile_grammar(&g_src, Some("scalar")).unwrap(), &[]).unwrap()
}

struct Timed<'a>(&'a str, Instant);
impl Timed<'_> {
    fn start(name: &str) -> Timed<'_> {
        Timed(name, Instant::now())
    }
}
impl Drop for Timed<'_> {
    fn drop(&mut self) {
        eprintln!("PLAN-027 {} elapsed {:.3}s", self.0, self.1.elapsed().as_secs_f64());
    }
}

/// Header + old + insertion, as byte offsets/lengths of the payload.
fn payload(old: &str, e_start: usize, e_end: usize, ins: &str) -> String {
    format!("{e_start}|{e_end}|{}|{}\n{old}{ins}", ins.len(), old.len())
}

/// Single contiguous edit turning `old` into `new` (common prefix/suffix trim).
fn payload_edit(old: &str, new: &str) -> String {
    assert!(old != new);
    let (ob, nb) = (old.as_bytes(), new.as_bytes());
    let mut p = 0;
    while p < ob.len() && p < nb.len() && ob[p] == nb[p] {
        p += 1;
    }
    let mut s = 0;
    while s < ob.len() - p && s < nb.len() - p && ob[ob.len() - 1 - s] == nb[nb.len() - 1 - s] {
        s += 1;
    }
    let (e_end, s_end) = (ob.len() - s, nb.len() - s);
    assert!(old.is_char_boundary(p) && new.is_char_boundary(p));
    assert!(old.is_char_boundary(e_end) && new.is_char_boundary(s_end));
    payload(old, p, e_end, &new[p..s_end])
}

/// Lexer diagnostic rows (`LEX start..end`) of rendered rows.
fn lex_rows<'a>(rows: &[&'a str]) -> Vec<&'a str> {
    rows.iter().copied().filter(|l| l.starts_with("LEX ")).collect()
}

#[derive(Debug)]
struct Inc<'a> {
    ctx: String,
    fb: i64,
    matched: i64,
    reused_decls: i64,
    reused_containers: i64,
    fresh: Vec<&'a str>,
    inc: Vec<&'a str>,
}

/// Parse `aace_incremental_diag_report` output: head numbers plus the FRESH and
/// INC diagnostic rows.
fn inc_diag<'a>(out: &'a str, ctx: &str) -> Inc<'a> {
    let head = out.lines().next().unwrap_or("");
    let nums: Vec<i64> = head
        .split(|c: char| !c.is_ascii_digit() && c != '-')
        .filter(|t| !t.is_empty())
        .map(|t| t.parse().unwrap())
        .collect();
    assert_eq!(nums.len(), 4, "{ctx}: unexpected diag-report head:\n{out}");
    let rows = |mark: &str| -> Vec<&'a str> {
        out.lines()
            .skip_while(|l| *l != mark)
            .skip(1)
            .take_while(|l| *l != "INC")
            .collect()
    };
    Inc {
        ctx: ctx.to_string(),
        fb: nums[0],
        matched: nums[1],
        reused_decls: nums[2],
        reused_containers: nums[3],
        fresh: rows("FRESH"),
        inc: rows("INC"),
    }
}

impl Inc<'_> {
    /// The splice was used: no cold fallback.
    fn spliced(self) -> Self {
        assert_eq!(self.fb, 0, "{}: fallback reason must be 0:\n{self:?}", self.ctx);
        self
    }

    /// The incremental parse matched the fresh one and both carry exactly the
    /// hand-computed lexer rows (order included), as does every other row.
    fn matched(self, want_lex: &[(usize, usize)]) -> Self {
        let ctx = &self.ctx;
        assert_eq!(self.matched, 1, "{ctx}: incremental result must match the fresh parse:\n{self:?}");
        assert_eq!(self.fresh, self.inc, "{ctx}: every diagnostic row (order included):\n{self:?}");
        let want: Vec<String> = want_lex.iter().map(|(s, e)| format!("LEX {s}..{e}")).collect();
        let want: Vec<&str> = want.iter().map(String::as_str).collect();
        assert_eq!(lex_rows(&self.fresh), want, "{ctx}: fresh lexer diagnostics:\n{self:?}");
        assert_eq!(lex_rows(&self.inc), want, "{ctx}: incremental lexer diagnostics:\n{self:?}");
        self
    }

    fn reused(&self) -> i64 {
        self.reused_decls + self.reused_containers
    }
}

/// The one lexer-error byte of a source, if any.
fn err_at(src: &str) -> Option<usize> {
    let mut hits = src.match_indices('@').map(|(i, _)| i);
    let first = hits.next();
    assert!(hits.next().is_none(), "cases keep at most one lexer error:\n{src}");
    first
}

fn lex_want(src: &str) -> Vec<(usize, usize)> {
    err_at(src).map(|a| (a, a + 1)).into_iter().collect()
}

// ---- scalar document: one-line functions, the shape that really grafts decls --

const NF: usize = 8;

/// One-line functions; the returned value is `@` for the function carrying the
/// lexer error.
fn scalar_src(err_fn: Option<usize>, note_before: Option<(usize, &str)>) -> String {
    (0..NF)
        .map(|j| {
            let mut s = String::new();
            if let Some((i, note)) = note_before {
                if i == j {
                    s.push_str(note);
                }
            }
            let value = if err_fn == Some(j) { "@".to_string() } else { j.to_string() };
            s.push_str(&format!("fn f{j}() int {{ return {value} }}\n"));
            s
        })
        .collect()
}

/// The clean document and hand-computed byte offsets into it:
/// (base, value offset of f0, value offset of f2, fn f1, fn f3, insertion text).
fn scalar_doc() -> (String, usize, usize, usize, usize, &'static str) {
    let base = scalar_src(None, None);
    let val = |j: usize| {
        let head = format!("fn f{j}() int {{ return ");
        base.find(&head).unwrap() + head.len()
    };
    let fn_at = |j: usize| base.find(&format!("fn f{j}()")).unwrap();
    let (v0, v2, f1, f3) = (val(0), val(2), fn_at(1), fn_at(3));
    (base, v0, v2, f1, f3, "// 注释😀 平移\n")
}

fn diag_endpoint(bundle: &auto_parser_dialect::AaceFrontendBundle) -> LoadedModule {
    compile_aace_frontend_on_av(bundle, "aace_incremental_diag_report").unwrap().0
}

/// One `aace_incremental_diag_report` run.
fn report(loaded: &LoadedModule, payload: &str, ctx: &str) -> Inc<'static> {
    let out = run_aace_frontend_on_av(loaded, payload).unwrap_or_else(|e| panic!("{ctx}: must not trap: {e}"));
    inc_diag(Box::leak(out.into_boxed_str()), ctx)
}

// V-01: named scalar edits on a real generated frontend. Each case states its
// own byte offsets; the oracle is the `@` position of the edited source.
#[test]
fn v01_scalar_new_error_and_shifted_suffix_error() {
    run_on_big_stack(|| {
        let _t = Timed::start("v01_new_and_suffix");
        let diag = diag_endpoint(&scalar_bundle());
        let (base, _val0, val2, fn1, _fn3, ins) = scalar_doc();

        // (a) New lexer error inside the edit, in the middle of the file: the
        // rescan carries it and the untouched declarations are still grafted.
        let suffix_err = scalar_src(Some(2), None);
        assert_eq!(err_at(&suffix_err), Some(val2));
        let a = report(&diag, &payload(&base, val2, val2 + 1, "@"), "new error in rescan").spliced();
        let a_reuse = a.reused();
        assert!(a_reuse > 0, "untouched declarations must stay grafted:\n{a:?}");
        a.matched(&[(val2, val2 + 1)]);

        // (b) Lexer error in the retained suffix, shifted by a multi-byte insertion.
        let b_new = format!("{}{ins}{}", &suffix_err[..fn1], &suffix_err[fn1..]);
        assert_eq!(err_at(&b_new), Some(val2 + ins.len()));
        let b = report(&diag, &payload_edit(&suffix_err, &b_new), "suffix error shifted").spliced();
        let b_reuse = b.reused();
        b.matched(&[(val2 + ins.len(), val2 + ins.len() + 1)]);
        println!("PLAN-027 V-01 [scalar new/suffix]: PASS (reuse units a={a_reuse} b={b_reuse})");
    });
}

#[test]
fn v01_scalar_prefix_error_and_fix() {
    run_on_big_stack(|| {
        let _t = Timed::start("v01_prefix_and_fix");
        let diag = diag_endpoint(&scalar_bundle());
        let (_base, val0, val2, _fn1, fn3, ins) = scalar_doc();

        // (c) Lexer error in the retained prefix, edit after it.
        let prefix_err = scalar_src(Some(0), None);
        assert_eq!(err_at(&prefix_err), Some(val0));
        let c_new = format!("{}{ins}{}", &prefix_err[..fn3], &prefix_err[fn3..]);
        assert_eq!(err_at(&c_new), Some(val0));
        report(&diag, &payload_edit(&prefix_err, &c_new), "prefix error retained")
            .spliced()
            .matched(&[(val0, val0 + 1)]);

        // (d) Fix: the edit removes the error, so the old diagnostic is dropped.
        let suffix_err = scalar_src(Some(2), None);
        let fixed = scalar_src(None, None);
        assert_eq!(err_at(&fixed), None);
        report(&diag, &payload_edit(&suffix_err, &fixed), "error fixed").spliced().matched(&[]);
        println!("PLAN-027 V-01 [scalar prefix/fix]: PASS");
    });
}

#[test]
fn v01_scalar_undo_and_deletion_shift() {
    run_on_big_stack(|| {
        let _t = Timed::start("v01_undo_and_delete");
        let diag = diag_endpoint(&scalar_bundle());
        let (base, _val0, val2, fn1, _fn3, _ins) = scalar_doc();
        let suffix_err = scalar_src(Some(2), None);

        // (e) Fix then undo returns to the original diagnostics.
        report(&diag, &payload_edit(&base, &suffix_err), "undo of the fix")
            .spliced()
            .matched(&[(val2, val2 + 1)]);

        // (f) Deletion before a suffix error shifts it backwards.
        let note7 = "// 注释😀 7\n";
        let noted_err = scalar_src(Some(2), Some((1, note7)));
        assert_eq!(&noted_err[fn1..fn1 + note7.len()], note7);
        assert_eq!(err_at(&noted_err), Some(val2 + note7.len()));
        report(&diag, &payload_edit(&noted_err, &suffix_err), "deletion before suffix error")
            .spliced()
            .matched(&[(val2, val2 + 1)]);
        println!("PLAN-027 V-01 [scalar undo/deletion]: PASS");
    });
}

/// JSON on the demo grammar. An error-free key insertion keeps grafting the
/// `@reuse` containers of the untouched items; the same insertion in front of
/// a lexer error carries that error's shifted row.
#[test]
fn v01_json_reuse_and_shifted_error() {
    run_on_big_stack(|| {
        let _t = Timed::start("v01_json");
        let json_g = compile_grammar(
            &std::fs::read_to_string(repo_root().join("grammars/json/grammar.at")).unwrap(),
            None,
        )
        .unwrap();
        let bundle = generate_aace_frontend(&json_g, &[]).unwrap();
        let (diag, stats) = compile_aace_frontend_on_av(&bundle, "aace_incremental_diag_report").unwrap();
        assert!(stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES);

        let src = |key: Option<&str>, err: Option<usize>| -> String {
            let mut s = String::from("[\n");
            for j in 0..6 {
                let ok = if err == Some(j) { "@" } else if j % 2 == 0 { "true" } else { "false" };
                s.push_str(&format!("  {{\"id\": {j}, \"ok\": {ok}, "));
                if j == 1 {
                    if let Some(k) = key {
                        s.push_str(&format!("\"{k}\": 1, "));
                    }
                }
                s.push_str("\"tail\": 0},\n");
            }
            s.push_str("  \"end\"\n]\n");
            s
        };
        let key = "\"新增😀键\": 1, ";
        let clean = src(None, None);
        let with_key = src(Some("新增😀键"), None);
        assert_eq!(err_at(&clean), None);
        let a = report(&diag, &payload_edit(&clean, &with_key), "json key inserted").spliced();
        let a_reuse = a.reused();
        assert!(a_reuse > 0, "untouched containers must stay grafted:\n{a:?}");
        a.matched(&[]);

        let old = src(None, Some(4));
        let shifted = src(Some("新增😀键"), Some(4));
        let (o, s) = (err_at(&old).unwrap(), err_at(&shifted).unwrap());
        assert_eq!(s - o, key.len());
        let b = report(&diag, &payload_edit(&old, &shifted), "json suffix error shifted").spliced();
        let b_reuse = b.reused();
        b.matched(&[(s, s + 1)]);
        println!("PLAN-027 V-01 [json]: PASS (reuse units clean={a_reuse} with-error={b_reuse})");
    });
}

/// Independent cold reference: `aace_parse_report` on the edited source lists
/// the same rows (lexer and syntax) the incremental path reported.
#[test]
fn v01_scalar_rows_equal_independent_cold_parse() {
    run_on_big_stack(|| {
        let _t = Timed::start("v01_cold_ref");
        let bundle = scalar_bundle();
        let diag = diag_endpoint(&bundle);
        let (cold, _) = compile_aace_frontend_on_av(&bundle, "aace_parse_report").unwrap();
        let (base, _val0, _val2, fn1, _fn3, ins) = scalar_doc();
        let suffix_err = scalar_src(Some(2), None);
        let shifted = format!("{}{ins}{}", &suffix_err[..fn1], &suffix_err[fn1..]);
        for (si, new) in [suffix_err, shifted].into_iter().enumerate() {
            let ctx = format!("cold reference sample {si}");
            let r = report(&diag, &payload_edit(&base, &new), &ctx).spliced();
            let cold_out = run_aace_frontend_on_av(&cold, &new).unwrap();
            assert!(cold_out.ends_with("LOSSLESS 1\n"), "{cold_out}");
            let cold_rows: Vec<&str> = cold_out
                .lines()
                .skip_while(|l| *l != "DIAGS")
                .skip(1)
                .take_while(|l| !l.starts_with("LOSSLESS"))
                .collect();
            assert_eq!(r.fresh, cold_rows, "sample {si}: all rows vs the cold parse");
            assert_eq!(lex_rows(&r.inc), lex_rows(&cold_rows), "sample {si}: lexer rows");
            r.matched(&lex_want(&new));
        }
        println!("PLAN-027 V-01 [cold reference]: PASS");
    });
}

/// The public report and its fallback reasons through the fixed path.
#[test]
fn v01_public_report_matches_and_keeps_fallback_reasons() {
    run_on_big_stack(|| {
        let _t = Timed::start("v01_public_report");
        let bundle = scalar_bundle();
        let (plain, _) = compile_aace_frontend_on_av(&bundle, "aace_incremental_report").unwrap();
        let (base, val0, _val2, _fn1, _fn3, _ins) = scalar_doc();
        let out = run_aace_frontend_on_av(&plain, &payload(&base, val0, val0 + 1, "@")).unwrap();
        assert_eq!(out, "MATCH 1 REUSED_DECLS 0 REUSED_CONTAINERS 0 FALLBACK 0\n", "format unchanged");

        // An edit too close to the end has no 8-token run to align on: the cold
        // fallback is reported with its own reason instead of MATCH 0.
        let tail = run_aace_frontend_on_av(&plain, &payload(&base, base.len(), base.len(), "// 尾\n")).unwrap();
        assert!(tail.starts_with("MATCH 1 ") && tail.ends_with("FALLBACK 2\n"), "{tail}");

        // Indentation grammars keep their own fallback reason (5): no splice.
        let yaml = compile_grammar(
            &std::fs::read_to_string(repo_root().join("grammars/yaml/grammar.at")).unwrap(),
            None,
        )
        .unwrap();
        let yaml_bundle = generate_aace_frontend(&yaml, &[]).unwrap();
        let (yaml_inc, _) = compile_aace_frontend_on_av(&yaml_bundle, "aace_incremental_report").unwrap();
        let y = "a: 1\nb: 2\n";
        let y_out = run_aace_frontend_on_av(&yaml_inc, &payload(y, 0, 0, "# 注释\n")).unwrap();
        assert!(y_out.starts_with("MATCH 1 ") && y_out.contains("FALLBACK 5"), "indent grammar keeps fallback 5:\n{y_out}");
        println!("PLAN-027 V-01 [public report / fallback reasons]: PASS");
    });
}

// V-02: edit header. Every malformed field is refused by classification before
// any slicing, never by an AV trap.
#[test]
fn v02_edit_header_malformed_fields_are_refused_before_slicing() {
    run_on_big_stack(|| {
        let _t = Timed::start("v02_header_malformed");
        let bundle = scalar_bundle();
        let (inc, _) = compile_aace_frontend_on_av(&bundle, "aace_incremental_report").unwrap();
        let (base, _val0, _val2, _fn1, _fn3, _ins) = scalar_doc();
        let n = base.len();
        let at = base.find("return 0").unwrap();
        let run = |header: String, old: &str, ins: &str| {
            run_aace_frontend_on_av(&inc, &format!("{header}\n{old}{ins}"))
                .unwrap_or_else(|e| panic!("header `{header}` must not trap: {e}"))
        };
        let bare = |header: String| run(header, &base, "");
        let bounds = |out: String, what: &str| assert_eq!(out, "BAD_BOUNDS\n", "{what}");

        // Overlong digits in each of the four fields.
        let long = "9".repeat(20);
        for h in [format!("{long}|0|0|"), format!("0|{long}|0|"), format!("0|0|{long}|"), format!("0|0|0|{long}")] {
            bounds(bare(h.clone()), &h);
        }
        // Accumulator overflow just past i32 and u32, and far past the payload.
        for v in ["2147483648", "4294967296", "9999999999"] {
            bounds(bare(format!("{v}|0|0|")), "e_start");
            bounds(bare(format!("0|{v}|0|")), "e_end");
            bounds(bare(format!("0|0|{v}|")), "ins_len");
            bounds(bare(format!("0|0|0|{v}")), "old_len");
        }
        // In-range digits that name one byte past the payload.
        let over = (n + 1).to_string();
        bounds(bare(format!("0|0|0|{over}")), "old_len = payload+1");
        bounds(bare(format!("{over}|0|0|")), "e_start = payload+1");
        bounds(run(format!("0|0|{over}|{n}"), &base, ""), "ins_len = payload+1");

        // Length sum: declared bytes must equal the payload.
        bounds(run(format!("{at}|{at}|1|{n}"), &base, "xy"), "longer insertion");
        bounds(run(format!("{at}|{at}|2|{n}"), &base, "x"), "shorter insertion");
        bounds(run(format!("{at}|{at}|0|{}", n - 1), &base, ""), "old_len short");
        // Reverse order and out-of-range ranges.
        bounds(bare(format!("{at}|0|0|{n}")), "e_end < e_start");
        bounds(bare(format!("{n}|{n}|0|{}", n - 1)), "e_end > old_len");
        bounds(run(format!("0|{}|1|{n}", n + 1), &base, "x"), "range past old end");
        for bad in ["-1|0|0|", " 1|0|0|", "1|0|0|x", "1||0|", "|0|0|0", "1|+1|0|0"] {
            bounds(bare(format!("{bad}{n}")), &format!("non-digit `{bad}`"));
        }
        bounds(bare("1|0|0|".to_string()), "missing last field value");

        // Separator count and payload shape.
        assert_eq!(bare("1|0|0".to_string()), "BAD_HEADER\n", "missing last separator");
        assert_eq!(bare(format!("0|0|{n}")), "BAD_HEADER\n", "2 pipes");
        assert_eq!(bare(format!("0|0|0|0|{n}")), "BAD_HEADER\n", "4 pipes");
        assert_eq!(bare(format!("0;0;0;{n}")), "BAD_HEADER\n", "no pipes");
        assert_eq!(run_aace_frontend_on_av(&inc, &format!("0|0|0|{n}")).unwrap(), "BAD_PAYLOAD\n", "no newline");
        assert_eq!(run_aace_frontend_on_av(&inc, "").unwrap(), "BAD_PAYLOAD\n", "empty payload");
        assert_eq!(run(format!("\n{base}"), "", ""), "BAD_HEADER\n", "empty header");
        println!("PLAN-027 V-02 [edit header malformed]: PASS");
    });
}

#[test]
fn v02_edit_header_legal_inner_and_exact_end() {
    run_on_big_stack(|| {
        let _t = Timed::start("v02_header_legal_a");
        let bundle = scalar_bundle();
        let (inc, _) = compile_aace_frontend_on_av(&bundle, "aace_incremental_report").unwrap();
        let (base, _val0, _val2, _fn1, _fn3, _ins) = scalar_doc();
        let n = base.len();
        let at = base.find("return 0").unwrap();
        let run = |payload: &str| {
            run_aace_frontend_on_av(&inc, payload).unwrap_or_else(|e| panic!("payload `{payload}` must not trap: {e}"))
        };
        // Empty insertion at an inner position.
        let out = run(&format!("{at}|{at}|0|{n}\n{base}"));
        assert_eq!(out, "MATCH 1 REUSED_DECLS 0 REUSED_CONTAINERS 0 FALLBACK 0\n", "empty insertion");
        // The same edit with leading zeros names the same thing.
        assert_eq!(run(&format!("000{at}|{at}|000|{n}\n{base}")), out, "leading zeros");
        // Insertion at the exact end of the source.
        let out = run(&format!("{n}|{n}|2|{n}\n{base}\n\n"));
        assert!(out.starts_with("MATCH 1 ") && out.ends_with("FALLBACK 2\n"), "insert at exact end:\n{out}");
        println!("PLAN-027 V-02 [edit header legal a]: PASS");
    });
}

#[test]
fn v02_edit_header_zero_fields_and_longer_payload() {
    run_on_big_stack(|| {
        let _t = Timed::start("v02_header_legal_b");
        let bundle = scalar_bundle();
        let (inc, _) = compile_aace_frontend_on_av(&bundle, "aace_incremental_report").unwrap();
        let (base, _val0, _val2, _fn1, _fn3, _ins) = scalar_doc();
        let run = |payload: &str| {
            run_aace_frontend_on_av(&inc, payload).unwrap_or_else(|e| panic!("payload must not trap: {e}"))
        };
        // All-zero fields on empty sources: a legal empty edit.
        assert!(run("0|0|0|0\n").starts_with("MATCH 1 "), "all-zero header");
        // A longer legal payload is not narrowed by the limit.
        let mut big = base.clone();
        big.push_str(&"// 注释😀\n".repeat(20));
        let big_at = big.find("return 0").unwrap();
        let out = run(&format!("{big_at}|{big_at}|1|{}\n{big}z", big.len()));
        assert!(out.starts_with("MATCH 1 ") && out.ends_with("FALLBACK 0\n"), "longer legal payload:\n{out}");
        println!("PLAN-027 V-02 [edit header legal b]: PASS");
    });
}

// V-03: host publication. Legal output equals the internal entry element by
// element and keeps the 32768 layout across internal page boundaries.
#[test]
fn v03_host_outputs_equal_internal_entry_across_pages() {
    run_on_big_stack(|| {
        let _t = Timed::start("v03_host_dump");
        let (dump, _) = compile_aace_frontend_on_av(&scalar_bundle(), "aace_host_semantic_dump").unwrap();
        let g_src = std::fs::read_to_string(auto_lang_root().join("grammars/auto-source.at")).unwrap();
        let auto_bundle = generate_aace_frontend(&compile_grammar(&g_src, Some("auto")).unwrap(), &[]).unwrap();
        let (auto_dump, _) = compile_aace_frontend_on_av(&auto_bundle, "aace_host_semantic_dump").unwrap();
        assert_eq!(AACE_INTERNAL_PAGE_ELEMS, 256);
        assert_eq!(AACE_HOST_PAGE_ELEMS, 32768);

        let field = |line: &str, name: &str| -> String {
            line.split(&format!(" {name}=")).nth(1).unwrap().split(' ').next().unwrap().to_string()
        };
        let mut check = |dump: &LoadedModule, src: &str, rc: i64, rows: usize, diags: usize, caps: usize, pages: &str| {
            let out = run_aace_frontend_on_av(dump, src).unwrap();
            assert_eq!(field(&out, "irc"), rc.to_string(), "{src:?}\n{out}");
            assert_eq!(field(&out, "hrc"), rc.to_string(), "{src:?}\n{out}");
            assert_eq!(field(&out, "rows"), rows.to_string(), "{src:?}\n{out}");
            assert_eq!(field(&out, "diags"), diags.to_string(), "{src:?}\n{out}");
            assert_eq!(field(&out, "caps"), caps.to_string(), "{src:?}\n{out}");
            assert_eq!(field(&out, "same"), "111", "{src:?}\n{out}");
            assert_eq!(field(&out, "layout"), "0,0,0", "{src:?}\n{out}");
            assert_eq!(out.trim_end().split(" hpages=").nth(1).unwrap(), pages, "{src:?}\n{out}");
        };

        // 1 function x 19 rows + the file row.
        check(&dump, "fn main() int { return 1 }", 20, 200, 0, 0, "1,0,0");
        // >256 elements in rows: 4 functions x 19 rows + the file row.
        let mut big_src = String::new();
        for i in 0..4 {
            big_src.push_str(&format!("fn f{i}() int {{ return {i} }}\n"));
        }
        check(&dump, &big_src, 77, 770, 0, 0, "1,0,0");
        // Strict syntax refusal: same rc and diagnostics on both entries, no rows.
        check(&dump, "fn main() int { return 1", -7, 0, 4, 0, "0,1,0");
        // A lexer error is refused strictly with its original span on both entries.
        check(&dump, "fn main() int { let x = @ 1 }", -7, 0, 16, 0, "0,1,0");
        // Captures through the host entry of the `auto` profile (f-strings), with
        // CJK text parts: two captures x 3 columns, identical on both entries.
        let fmt = "// 中文 😀\nfn __fstr(a Str) Str { return a }\nfn main() int {\n    let name = \"hi\"\n    let s = f\"中文😀${name}尾\"\n    return 1\n}\n";
        let out = run_aace_frontend_on_av(&auto_dump, fmt).unwrap();
        assert!(out.starts_with("DUMP irc=") && !out.starts_with("DUMP irc=-"), "{out}");
        assert_eq!(field(&out, "irc"), field(&out, "hrc"), "{out}");
        assert_eq!(field(&out, "diags"), "0", "{out}");
        assert_eq!(field(&out, "caps"), "6", "{out}");
        assert_eq!(field(&out, "same"), "111", "{out}");
        assert_eq!(field(&out, "layout"), "0,0,0", "{out}");
        println!("PLAN-027 V-03 [host dump]: PASS");
    });
}

// V-03: refusals. Bad layout, pre-filled outputs and strict syntax refusal keep
// their codes; a late conversion failure leaves no consumable rows.
#[test]
fn v03_host_refusals_publish_nothing_partial() {
    run_on_big_stack(|| {
        let _t = Timed::start("v03_host_refusals");
        let bundle = scalar_bundle();
        let (neg, _) = compile_aace_frontend_on_av(&bundle, "aace_host_semantic_neg").unwrap();
        let (pub_neg, _) = compile_aace_frontend_on_av(&bundle, "aace_host_publish_neg").unwrap();
        let run = |l: &LoadedModule, s: &str| run_aace_frontend_on_av(l, s).unwrap();

        assert_eq!(run(&neg, "prepopulated"), "NEG -9 ROWS 1\n", "pre-filled rows refused, buffer untouched");
        assert_eq!(run(&neg, "bad_layout"), "NEG -9\n");
        assert_eq!(run(&neg, "syntax"), "NEG -7 DIAGS 1 LAYOUT 0\n", "strict refusal still delivers diagnostics");

        // Good rows + internally malformed captures, and the reverse: the real
        // conversion path refuses and leaves both host buffers empty.
        assert_eq!(run(&pub_neg, "bad_caps"), "PUB -1 ROWS 0 CAPS 0 PAGES 0+0\n");
        assert_eq!(run(&pub_neg, "bad_rows"), "PUB -1 ROWS 0 CAPS 0 PAGES 0+0\n");
        assert_eq!(run(&pub_neg, "good"), "PUB 0 ROWS 300 CAPS 300 PAGES 1+1\n", "300 elements cross one 256 page");
        assert_eq!(run(&pub_neg, "prepopulated_rows"), "PUB -1 ROWS 1 CAPS 0 PAGES 1+0\n");
        assert_eq!(run(&pub_neg, "prepopulated_caps"), "PUB -1 ROWS 0 CAPS 1 PAGES 0+1\n");
        println!("PLAN-027 V-03 [host refusals]: PASS");
    });
}

/// Native lane (A2R Rust): rows and diagnostics crossing a 32768 host page. The
/// AV paged store is quadratic per page write, so a 3277-function module runs
/// through the emitted Rust fileset instead of the VM.
#[test]
fn v03_host_outputs_cross_32768_native() {
    run_on_big_stack(|| {
        let _t = Timed::start("v03_native_32768");
        let mut src = String::new();
        for i in 0..3277 {
            src.push_str(&format!("fn f{i}() int {{ return {i} }}\n"));
        }
        // Two diagnostics per `@ ` pair (lexer + top-level skip).
        let diag_src = "@ ".repeat(8200);
        let caller = format!(
            "use app.aace_gen_ast.aace_host_semantic_dump\n\npub fn main() Str {{\n    let a = aace_host_semantic_dump({:?})\n    let b = aace_host_semantic_dump({:?})\n    return a + b\n}}\n",
            src, diag_src
        );
        let tmp = tempfile::tempdir().unwrap();
        let emit_dir = tmp.path().join("native");
        let names = auto_parser_dialect::emit_aace_frontend_rust_fileset(&scalar_bundle(), &caller, "main", &emit_dir)
            .expect("emit native host-dump fileset");
        assert!(names.contains(&"main.rs".to_string()), "{names:?}");
        let exe = tmp.path().join("aace_host_native");
        let compile = std::process::Command::new("rustc")
            .args(["--edition", "2021", "-C", "opt-level=1", "main.rs", "-o"])
            .arg(&exe)
            .current_dir(&emit_dir)
            .output()
            .expect("run rustc");
        assert!(
            compile.status.success(),
            "rustc failed:\n{}",
            String::from_utf8_lossy(&compile.stderr).lines().take(30).collect::<Vec<_>>().join("\n")
        );
        let run = std::process::Command::new(&exe)
            .env("A2X_RT_BUDGET", "2000000000")
            .output()
            .expect("run native binary");
        assert!(run.status.success(), "native binary failed: {}", run.status);
        let stdout = String::from_utf8_lossy(&run.stdout);
        let report = stdout.strip_prefix("value:").unwrap_or(&stdout);
        let mut lines = report.lines().filter(|l| l.starts_with("DUMP "));
        let field = |line: &str, name: &str| -> usize {
            line.split(&format!(" {name}=")).nth(1).unwrap().split(' ').next().unwrap().parse().unwrap()
        };
        let rows_line = lines.next().expect("rows DUMP line");
        // (3277 functions x 19 rows + the file row) x 10 columns -> 20 host pages.
        assert_eq!(field(rows_line, "rows"), (3277 * 19 + 1) * 10, "{rows_line}");
        assert!(rows_line.contains(" same=111 layout=0,0,0 "), "{rows_line}");
        assert_eq!(rows_line.split(" hpages=").nth(1).unwrap().trim(), "20,0,0", "{rows_line}");
        let diag_line = lines.next().expect("diags DUMP line");
        // 8200 pairs x 2 diagnostics x 4 elements = 65600 elements -> 3 host pages.
        assert_eq!(field(diag_line, "diags"), 8200 * 8, "{diag_line}");
        assert!(diag_line.contains(" same=111 layout=0,0,0 "), "{diag_line}");
        assert_eq!(diag_line.split(" hpages=").nth(1).unwrap().trim(), "0,3,0", "{diag_line}");
        println!("PLAN-027 V-03 [native 32768 crossing]: PASS");
    });
}
