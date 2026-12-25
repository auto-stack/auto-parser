//! PLAN-028 M5 batch 3: pure Auto direct reader for real Grammar Overlays (`V-01..V-04`).
//!
//! Three independent paths converge only at assertions:
//!   (a) Pure Auto direct reader (`bootstrap/auto-parser-auto/overlay_reader.at`) on AV
//!       reading raw UTF-8 bytes with zero Rust tokenization / APIR1 / fallback.
//!   (b) Independent Rust reference compiler (`auto_parser_core::compile_grammar_with_overlays`).
//!   (c) Handwritten expected facts + byte-range slicing against the original source.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ace_av_core::abc_verify::LoadedModule;
use ace_av_core::av::execute_entry_text;
use ace_av_core::contract::{ExecOutcome, Value, TEXT_STR_ENTRY_CAPABILITY};
use ace_av_core::{decode_abc, encode_abc, verify_abc, verify_mir, CancelFlag, ExecLimits};
use ace_core::source::adapter::{compile_program_parts, RUNTIME_TEXT_CAPABILITY};
use ace_core::source::parse_program_with;
use ace_core::source::SourceProfile;
use ace_core::verify::verify_auto_language;
use auto_parser_core::compile_grammar_with_overlays;
use auto_parser_dialect::{sha256_hex, AACE_MAX_VERIFY_ANALYSIS_BYTES};

const INPUT_ROOT_ENV: &str = "PARSER028_INPUT_ROOT";

const PATH_AUTO_SOURCE: &str = "grammars/auto-source.at";
const PATH_AUTO_AGE: &str = "grammars/overlays/auto-age.at";
const PATH_AUTO_UI_COMPONENT: &str = "grammars/overlays/auto-ui-component.at";

// Frozen C4 (`auto-lang@a62544e3e83b3881a8a265ec37bd3101fc8ea1fb`) SHA-256 identities (PLAN-028 §6).
const SHA256_C4_AUTO_SOURCE: &str =
    "f5d5b424d6fb98207410b9eab2d0864fd2b5ab8d7f977f0bfdef66fa1a55a988";
const SHA256_C4_AUTO_AGE: &str = "57851d77d36eda0bd4cd0f58c2263b48dc195c186fe97518ac18c8db906d68a9";
const SHA256_C4_AUTO_UI_COMPONENT: &str =
    "b953c2489738e3172e73087fe0cda9c7d664af5156b0a32444e08c1a4bc64c24";

const EXPECTED_FACT_KEYS: [&str; 11] = [
    "grammar.name",
    "grammar.revision",
    "grammar.extends",
    "contextual.id",
    "contextual.spelling",
    "contextual.token",
    "contextual.role",
    "rule.name",
    "rule.step.of",
    "rule.step.resolved",
    "rule.step.field",
];

fn run_on_big_stack<F: FnOnce() + Send + 'static>(f: F) {
    let handle = std::thread::Builder::new()
        .name("plan028-big-stack".into())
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

fn read_overlay_reader_source() -> String {
    let path = repo_root().join("bootstrap/auto-parser-auto/overlay_reader.at");
    let src = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read `{}` failed: {e}", path.display()));
    assert!(!src.contains('\r'), "overlay_reader.at must be LF-only");
    assert!(
        !src.contains("use std."),
        "overlay_reader.at must have zero std.* imports"
    );
    src
}

fn compile_auto_str_entry(src: &str, entry: &str) -> (LoadedModule, u64) {
    let prog = parse_program_with(src, SourceProfile::Auto)
        .unwrap_or_else(|d| panic!("auto parse failed for `{entry}`: {}", d.message));
    let caps = vec![RUNTIME_TEXT_CAPABILITY.to_string()];
    let parts = compile_program_parts(&prog, src, "plan028_overlay", &caps, SourceProfile::Auto)
        .unwrap_or_else(|ds| {
            panic!(
                "auto compile failed for `{entry}`: {:?}",
                ds.iter().map(|d| &d.message).collect::<Vec<_>>()
            )
        });
    let mut checked = verify_auto_language(parts.bundle)
        .unwrap_or_else(|ds| panic!("auto verify failed for `{entry}`: {ds:?}"));
    checked.require_capability(TEXT_STR_ENTRY_CAPABILITY);
    let mir_entry = checked
        .bundle()
        .modules
        .first()
        .and_then(|m| {
            let pref = format!("d_{entry}");
            m.defs
                .iter()
                .find(|d| d.id_text == pref || d.id_text == entry)
                .map(|d| d.id_text.clone())
        })
        .unwrap_or_else(|| entry.to_string());
    let mut mir = ace_lowering::lower_checked_auto_language(&checked, &mir_entry, 1)
        .unwrap_or_else(|e| panic!("lower failed for `{entry}`: {e:?}"));
    for cap in [RUNTIME_TEXT_CAPABILITY, TEXT_STR_ENTRY_CAPABILITY] {
        if !mir.capabilities.iter().any(|c| c == cap) {
            mir.capabilities.push(cap.to_string());
        }
    }
    let verified = verify_mir(&mir).unwrap_or_else(|e| panic!("MIR verify failed: {e:?}"));
    let analysis_bytes = verified.stats().analysis_bytes;
    assert!(
        analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES,
        "overlay_reader exceeded analysis budget: {analysis_bytes}"
    );
    let abc = encode_abc(verified.module()).expect("encode abc");
    let decoded = decode_abc(&abc.to_flat()).expect("decode abc");
    let loaded = verify_abc(decoded, &verified.module().owner).expect("verify abc");
    (loaded, analysis_bytes)
}

fn run_auto_str_entry(loaded: &LoadedModule, input: &str) -> String {
    let limits = ExecLimits {
        max_steps: 20_000_000,
        wall: Duration::from_secs(10),
        ..ExecLimits::default()
    };
    let (outcome, _) = execute_entry_text(
        loaded,
        &limits,
        &CancelFlag::new(false),
        &[input.as_bytes()],
    );
    match outcome {
        ExecOutcome::Success {
            value: Value::Str(h),
            ..
        } => String::from_utf8(h.bytes().to_vec()).expect("utf8 output"),
        other => panic!("AV execution failed: {other:?}"),
    }
}

#[derive(Debug, Clone)]
struct C4Inputs {
    auto_source: String,
    auto_age: String,
    auto_ui_component: String,
}

fn resolve_explicit_input_root(env_val: Option<String>) -> Result<PathBuf, String> {
    match env_val {
        Some(raw) if !raw.trim().is_empty() => Ok(PathBuf::from(raw)),
        _ => Err(format!(
            "missing required env `{INPUT_ROOT_ENV}`; refusing to fall back to default repo directory"
        )),
    }
}

fn require_input_root() -> PathBuf {
    resolve_explicit_input_root(env::var(INPUT_ROOT_ENV).ok()).unwrap_or_else(|e| panic!("{e}"))
}

fn read_verified_file(root: &Path, rel: &str, expected_sha256: &str) -> Result<String, String> {
    let path = root.join(rel);
    let bytes = fs::read(&path)
        .map_err(|e| format!("missing or unreadable C4 input `{}`: {e}", path.display()))?;
    let actual = sha256_hex(&bytes);
    if actual != expected_sha256 {
        return Err(format!(
            "SHA-256 mismatch for `{}`: expected {expected_sha256}, got {actual}",
            path.display()
        ));
    }
    String::from_utf8(bytes).map_err(|e| format!("non-UTF-8 C4 input `{}`: {e}", path.display()))
}

fn load_verified_c4_inputs(root: &Path) -> Result<C4Inputs, String> {
    if !root.is_dir() {
        return Err(format!(
            "C4 input root `{}` does not exist or is not a directory",
            root.display()
        ));
    }
    Ok(C4Inputs {
        auto_source: read_verified_file(root, PATH_AUTO_SOURCE, SHA256_C4_AUTO_SOURCE)?,
        auto_age: read_verified_file(root, PATH_AUTO_AGE, SHA256_C4_AUTO_AGE)?,
        auto_ui_component: read_verified_file(
            root,
            PATH_AUTO_UI_COMPONENT,
            SHA256_C4_AUTO_UI_COMPONENT,
        )?,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FactItem {
    key: String,
    start: usize,
    end: usize,
    value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ErrItem {
    category: String,
    start: usize,
    end: usize,
    detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ReaderOutcome {
    Ok(Vec<FactItem>),
    Err(ErrItem),
}

fn parse_span(tok: &str) -> Result<(usize, usize), String> {
    let (a, b) = tok
        .split_once("..")
        .ok_or_else(|| format!("malformed byte range `{tok}`"))?;
    let start: usize = a
        .parse()
        .map_err(|_| format!("invalid range start in `{tok}`"))?;
    let end: usize = b
        .parse()
        .map_err(|_| format!("invalid range end in `{tok}`"))?;
    if start > end {
        return Err(format!("inverted byte range `{tok}`"));
    }
    Ok((start, end))
}

fn parse_reader_output(raw: &str) -> Result<ReaderOutcome, String> {
    if raw.contains('\r') {
        return Err("reader output must be LF-only".into());
    }
    if !raw.ends_with('\n') {
        return Err(format!("reader output must end with LF: {raw:?}"));
    }
    let lines: Vec<&str> = raw.lines().collect();
    if lines.is_empty() {
        return Err("empty reader output".into());
    }
    if lines[0] == "OK" {
        if lines.len() != 1 + EXPECTED_FACT_KEYS.len() {
            return Err(format!(
                "expected {} fact lines after OK, got {}",
                EXPECTED_FACT_KEYS.len(),
                lines.len() - 1
            ));
        }
        let mut facts = Vec::with_capacity(EXPECTED_FACT_KEYS.len());
        for (idx, line) in lines[1..].iter().enumerate() {
            let (key, rest) = line
                .split_once(' ')
                .ok_or_else(|| format!("malformed fact line `{line}`"))?;
            if key != EXPECTED_FACT_KEYS[idx] {
                return Err(format!(
                    "fact order mismatch at index {idx}: expected `{}`, got `{key}`",
                    EXPECTED_FACT_KEYS[idx]
                ));
            }
            let (span_tok, value) = rest
                .split_once(' ')
                .ok_or_else(|| format!("missing span/value in `{line}`"))?;
            let (start, end) = parse_span(span_tok)?;
            facts.push(FactItem {
                key: key.to_string(),
                start,
                end,
                value: value.to_string(),
            });
        }
        return Ok(ReaderOutcome::Ok(facts));
    }
    if let Some(rest) = lines[0].strip_prefix("ERR ") {
        if lines.len() != 1 {
            return Err(format!(
                "error output must have exactly 1 line (no partial output), got {} lines:\n{raw}",
                lines.len()
            ));
        }
        let (category, rest2) = rest
            .split_once(' ')
            .ok_or_else(|| format!("malformed ERR line `{}`", lines[0]))?;
        let (span_tok, detail) = rest2
            .split_once(' ')
            .ok_or_else(|| format!("missing detail in ERR line `{}`", lines[0]))?;
        let (start, end) = parse_span(span_tok)?;
        return Ok(ReaderOutcome::Err(ErrItem {
            category: category.to_string(),
            start,
            end,
            detail: detail.to_string(),
        }));
    }
    Err(format!("unexpected reader output header: {:?}", lines[0]))
}

#[derive(Debug, Clone)]
struct ExpectedOverlay<'a> {
    grammar_name: &'a str,
    revision: u32,
    extends: &'a str,
    contextual_id: &'a str,
    spelling: &'a str,
    token: &'a str,
    role: &'a str,
    rule_name: &'a str,
    step_of: &'a str,
    step_field: &'a str,
}

const EXPECTED_AUTO_AGE: ExpectedOverlay<'static> = ExpectedOverlay {
    grammar_name: "auto-age",
    revision: 1,
    extends: "auto-source",
    contextual_id: "age-overlay-marker",
    spelling: "age_overlay",
    token: "ident",
    role: "age overlay marker",
    rule_name: "age-overlay-meta",
    step_of: "age-overlay-marker",
    step_field: "marker",
};

const EXPECTED_AUTO_UI_COMPONENT: ExpectedOverlay<'static> = ExpectedOverlay {
    grammar_name: "auto-ui-component",
    revision: 1,
    extends: "auto-source",
    contextual_id: "ui-overlay-marker",
    spelling: "ui_overlay",
    token: "ident",
    role: "ui component overlay marker",
    rule_name: "ui-component-overlay-meta",
    step_of: "ui-overlay-marker",
    step_field: "marker",
};

fn verify_facts_and_slices(
    src: &str,
    facts: &[FactItem],
    expected: &ExpectedOverlay<'_>,
) -> Result<(), String> {
    let rev_str = expected.revision.to_string();
    let expected_vals: [(&str, &str, bool); 11] = [
        ("grammar.name", expected.grammar_name, true),
        ("grammar.revision", &rev_str, false),
        ("grammar.extends", expected.extends, true),
        ("contextual.id", expected.contextual_id, false),
        ("contextual.spelling", expected.spelling, true),
        ("contextual.token", expected.token, true),
        ("contextual.role", expected.role, true),
        ("rule.name", expected.rule_name, false),
        ("rule.step.of", expected.step_of, true),
        ("rule.step.resolved", expected.contextual_id, false),
        ("rule.step.field", expected.step_field, true),
    ];
    let bytes = src.as_bytes();
    if facts.len() != expected_vals.len() {
        return Err(format!(
            "expected {} facts, got {}",
            expected_vals.len(),
            facts.len()
        ));
    }
    for (fact, (exp_key, exp_val, is_quoted)) in facts.iter().zip(expected_vals.iter()) {
        if fact.key != *exp_key {
            return Err(format!(
                "key mismatch: expected `{exp_key}`, got `{}`",
                fact.key
            ));
        }
        if fact.value != *exp_val {
            return Err(format!(
                "value mismatch for `{exp_key}`: expected `{exp_val}`, got `{}`",
                fact.value
            ));
        }
        let sliced = bytes.get(fact.start..fact.end).ok_or_else(|| {
            format!(
                "span {}..{} out of bounds (len={}) for `{exp_key}`",
                fact.start,
                fact.end,
                bytes.len()
            )
        })?;
        let sliced_str = std::str::from_utf8(sliced).map_err(|e| {
            format!(
                "span {}..{} for `{exp_key}` is not valid UTF-8 boundary: {e}",
                fact.start, fact.end
            )
        })?;
        if sliced_str != fact.value {
            return Err(format!(
                "source slice mismatch for `{exp_key}` at {}..{}: slice=`{sliced_str}`, reported=`{}`",
                fact.start, fact.end, fact.value
            ));
        }
        if *is_quoted {
            let before = fact
                .start
                .checked_sub(1)
                .and_then(|i| bytes.get(i).copied());
            let after = bytes.get(fact.end).copied();
            if before != Some(b'"') || after != Some(b'"') {
                return Err(format!(
                    "string span {}..{} for `{exp_key}` must cover inner text inside quotes",
                    fact.start, fact.end
                ));
            }
        }
    }

    // Local declaration reference resolution check:
    // `rule.step.of` value equals `contextual.id`, and `rule.step.resolved` points back
    // to the exact byte span and identifier of `contextual.id`.
    let ctx_decl = &facts[3];
    let step_of = &facts[8];
    let step_resolved = &facts[9];
    if step_of.value != ctx_decl.value {
        return Err(format!(
            "step_of `{}` does not match contextual.id `{}`",
            step_of.value, ctx_decl.value
        ));
    }
    if step_resolved.start != ctx_decl.start
        || step_resolved.end != ctx_decl.end
        || step_resolved.value != ctx_decl.value
    {
        return Err(format!(
            "rule.step.resolved ({:?}) does not point to contextual.id ({:?})",
            step_resolved, ctx_decl
        ));
    }
    Ok(())
}

fn find_nth_byte_span(src: &str, needle: &str, nth: usize) -> (usize, usize) {
    let mut from = 0;
    let mut seen = 0;
    while let Some(rel) = src[from..].find(needle) {
        let start = from + rel;
        let end = start + needle.len();
        if seen == nth {
            return (start, end);
        }
        seen += 1;
        from = start + 1;
    }
    panic!("needle `{needle}` occurrence #{nth} not found in:\n{src}");
}

fn expect_error(
    loaded: &LoadedModule,
    label: &str,
    src: &str,
    expected_cat: &str,
    expected_span: (usize, usize),
) -> ErrItem {
    let raw = run_auto_str_entry(loaded, src);
    let parsed = parse_reader_output(&raw)
        .unwrap_or_else(|e| panic!("[{label}] malformed reader output ({e}):\n{raw}"));
    match parsed {
        ReaderOutcome::Ok(facts) => {
            panic!("[{label}] expected `{expected_cat}`, but succeeded with {facts:?}")
        }
        ReaderOutcome::Err(err) => {
            assert_eq!(
                err.category, expected_cat,
                "[{label}] wrong error category (got `{}` detail=`{}` at {}..{}), raw={raw:?}",
                err.category, err.detail, err.start, err.end
            );
            assert_eq!(
                (err.start, err.end),
                expected_span,
                "[{label}] wrong error byte range for `{}` (detail=`{}`), src slice=`{:?}`, expected slice=`{:?}`",
                err.category,
                err.detail,
                src.as_bytes()
                    .get(err.start..err.end)
                    .and_then(|b| std::str::from_utf8(b).ok()),
                src.as_bytes()
                    .get(expected_span.0..expected_span.1)
                    .and_then(|b| std::str::from_utf8(b).ok()),
            );
            err
        }
    }
}

#[test]
fn v01_input_root_identity_and_missing_or_tampered_rejection() {
    run_on_big_stack(|| {
        let t0 = Instant::now();
        let reader_src = read_overlay_reader_source();
        let (_loaded, analysis_bytes) = compile_auto_str_entry(&reader_src, "read_overlay");

        // 1. Explicit PARSER028_INPUT_ROOT with exact C4 SHA-256 verification.
        let root = require_input_root();
        let inputs = load_verified_c4_inputs(&root).expect("load verified C4 inputs");
        assert_eq!(
            sha256_hex(inputs.auto_source.as_bytes()),
            SHA256_C4_AUTO_SOURCE
        );
        assert_eq!(sha256_hex(inputs.auto_age.as_bytes()), SHA256_C4_AUTO_AGE);
        assert_eq!(
            sha256_hex(inputs.auto_ui_component.as_bytes()),
            SHA256_C4_AUTO_UI_COMPONENT
        );

        // 2. Negative control: missing/empty env variable must fail explicitly (no default dir fallback).
        let err_unset = resolve_explicit_input_root(None).unwrap_err();
        assert!(err_unset.contains(INPUT_ROOT_ENV), "{err_unset}");
        let err_empty = resolve_explicit_input_root(Some("   ".into())).unwrap_err();
        assert!(err_empty.contains(INPUT_ROOT_ENV), "{err_empty}");

        // 3. Negative control: temp copy missing one overlay file must fail explicitly.
        let tmp_missing = tempfile::tempdir().expect("tempdir missing");
        fs::create_dir_all(tmp_missing.path().join("grammars/overlays")).unwrap();
        fs::write(
            tmp_missing.path().join(PATH_AUTO_SOURCE),
            &inputs.auto_source,
        )
        .unwrap();
        fs::write(tmp_missing.path().join(PATH_AUTO_AGE), &inputs.auto_age).unwrap();
        let err_missing = load_verified_c4_inputs(tmp_missing.path()).unwrap_err();
        assert!(
            err_missing.contains("missing or unreadable")
                && err_missing.contains("auto-ui-component.at"),
            "unexpected missing-file error: {err_missing}"
        );

        // 4. Negative control: temp copy missing base grammar must fail explicitly.
        let tmp_missing_base = tempfile::tempdir().expect("tempdir missing base");
        fs::create_dir_all(tmp_missing_base.path().join("grammars/overlays")).unwrap();
        fs::write(
            tmp_missing_base.path().join(PATH_AUTO_AGE),
            &inputs.auto_age,
        )
        .unwrap();
        fs::write(
            tmp_missing_base.path().join(PATH_AUTO_UI_COMPONENT),
            &inputs.auto_ui_component,
        )
        .unwrap();
        let err_missing_base = load_verified_c4_inputs(tmp_missing_base.path()).unwrap_err();
        assert!(
            err_missing_base.contains("missing or unreadable")
                && err_missing_base.contains("auto-source.at"),
            "unexpected missing-base error: {err_missing_base}"
        );

        // 5. Negative control: temp copy with tampered SHA-256 must fail explicitly.
        let tmp_tampered = tempfile::tempdir().expect("tempdir tampered");
        fs::create_dir_all(tmp_tampered.path().join("grammars/overlays")).unwrap();
        fs::write(
            tmp_tampered.path().join(PATH_AUTO_SOURCE),
            &inputs.auto_source,
        )
        .unwrap();
        fs::write(
            tmp_tampered.path().join(PATH_AUTO_AGE),
            format!("{} ", inputs.auto_age),
        )
        .unwrap();
        fs::write(
            tmp_tampered.path().join(PATH_AUTO_UI_COMPONENT),
            &inputs.auto_ui_component,
        )
        .unwrap();
        let err_sha = load_verified_c4_inputs(tmp_tampered.path()).unwrap_err();
        assert!(
            err_sha.contains("SHA-256 mismatch") && err_sha.contains("auto-age.at"),
            "unexpected SHA-256 error: {err_sha}"
        );

        println!(
            "PLAN-028 V-01 PASS in {:.3}s (analysis_bytes={analysis_bytes}, root={})",
            t0.elapsed().as_secs_f64(),
            root.display()
        );
    });
}

#[test]
fn v02_real_c4_overlays_three_way_check_and_swapped_expectation_negative() {
    run_on_big_stack(|| {
        let t0 = Instant::now();
        let root = require_input_root();
        let inputs = load_verified_c4_inputs(&root).expect("load verified C4 inputs");
        let reader_src = read_overlay_reader_source();
        let (loaded, analysis_bytes) = compile_auto_str_entry(&reader_src, "read_overlay");

        // --- Overlay 1: real C4 `auto-age.at` with profile `age-h0` ---
        let raw_age = run_auto_str_entry(&loaded, &inputs.auto_age);
        let facts_age = match parse_reader_output(&raw_age).expect("parse auto-age output") {
            ReaderOutcome::Ok(f) => f,
            ReaderOutcome::Err(e) => panic!("auto-age.at unexpectedly failed: {e:?}"),
        };
        verify_facts_and_slices(&inputs.auto_age, &facts_age, &EXPECTED_AUTO_AGE)
            .expect("auto-age facts + UTF-8 byte slices must match handwritten expectation");

        // Verify the 3-byte UTF-8 em-dash `—` in comment line 1 actually shifted byte offsets
        // relative to char count (`grammar.name` byte offset > char offset).
        let name_char_offset = inputs.auto_age[..facts_age[0].start].chars().count();
        assert_eq!(
            facts_age[0].start,
            name_char_offset + 2,
            "auto-age.at em-dash (3 bytes vs 1 scalar) must shift byte offset by +2"
        );

        // Independent Rust reference compiler for `auto-age.at` + `age-h0`.
        let (age_prog, age_manifest_opt) = compile_grammar_with_overlays(
            &inputs.auto_source,
            Some("age-h0"),
            &[inputs.auto_age.as_str()],
        )
        .expect("Rust reference compile_grammar_with_overlays(age-h0, auto-age)");
        let age_manifest = age_manifest_opt.expect("expected OverlayManifest for auto-age");
        assert_eq!(age_prog.name, "auto-source/age-h0+auto-age");
        assert_eq!(age_manifest.base_name, "auto-source");
        assert_eq!(
            age_manifest.base_blake3,
            blake3::hash(inputs.auto_source.as_bytes())
                .to_hex()
                .as_str()
        );
        assert_eq!(age_manifest.overlays.len(), 1);
        assert_eq!(age_manifest.overlays[0].name, "auto-age");
        assert_eq!(age_manifest.overlays[0].revision, 1);
        assert_eq!(
            age_manifest.overlays[0].blake3,
            blake3::hash(inputs.auto_age.as_bytes()).to_hex().as_str()
        );
        // Cross-check Auto reader header facts against Rust reference manifest.
        assert_eq!(facts_age[0].value, age_manifest.overlays[0].name);
        assert_eq!(
            facts_age[1].value,
            age_manifest.overlays[0].revision.to_string()
        );
        assert_eq!(facts_age[2].value, age_manifest.base_name);

        // --- Overlay 2: real C4 `auto-ui-component.at` with profile `age-component` ---
        let raw_ui = run_auto_str_entry(&loaded, &inputs.auto_ui_component);
        let facts_ui = match parse_reader_output(&raw_ui).expect("parse auto-ui-component output") {
            ReaderOutcome::Ok(f) => f,
            ReaderOutcome::Err(e) => panic!("auto-ui-component.at unexpectedly failed: {e:?}"),
        };
        verify_facts_and_slices(
            &inputs.auto_ui_component,
            &facts_ui,
            &EXPECTED_AUTO_UI_COMPONENT,
        )
        .expect("auto-ui-component facts + UTF-8 byte slices must match handwritten expectation");

        let ui_name_char_offset = inputs.auto_ui_component[..facts_ui[0].start]
            .chars()
            .count();
        assert_eq!(
            facts_ui[0].start,
            ui_name_char_offset + 2,
            "auto-ui-component.at em-dash (3 bytes vs 1 scalar) must shift byte offset by +2"
        );

        // Independent Rust reference compiler for `auto-ui-component.at` + `age-component`.
        let (ui_prog, ui_manifest_opt) = compile_grammar_with_overlays(
            &inputs.auto_source,
            Some("age-component"),
            &[inputs.auto_ui_component.as_str()],
        )
        .expect("Rust reference compile_grammar_with_overlays(age-component, auto-ui-component)");
        let ui_manifest = ui_manifest_opt.expect("expected OverlayManifest for auto-ui-component");
        assert_eq!(ui_prog.name, "auto-source/age-component+auto-ui-component");
        assert_eq!(ui_manifest.base_name, "auto-source");
        assert_eq!(
            ui_manifest.base_blake3,
            blake3::hash(inputs.auto_source.as_bytes())
                .to_hex()
                .as_str()
        );
        assert_eq!(ui_manifest.overlays.len(), 1);
        assert_eq!(ui_manifest.overlays[0].name, "auto-ui-component");
        assert_eq!(ui_manifest.overlays[0].revision, 1);
        assert_eq!(
            ui_manifest.overlays[0].blake3,
            blake3::hash(inputs.auto_ui_component.as_bytes())
                .to_hex()
                .as_str()
        );
        assert_eq!(facts_ui[0].value, ui_manifest.overlays[0].name);
        assert_eq!(
            facts_ui[1].value,
            ui_manifest.overlays[0].revision.to_string()
        );
        assert_eq!(facts_ui[2].value, ui_manifest.base_name);

        // --- Negative control: swapped expectations MUST be caught ---
        let swap_err_1 =
            verify_facts_and_slices(&inputs.auto_age, &facts_age, &EXPECTED_AUTO_UI_COMPONENT)
                .expect_err("swapping expectations for auto-age MUST fail");
        assert!(
            swap_err_1.contains("value mismatch") && swap_err_1.contains("auto-ui-component"),
            "unexpected swap error 1: {swap_err_1}"
        );
        let swap_err_2 =
            verify_facts_and_slices(&inputs.auto_ui_component, &facts_ui, &EXPECTED_AUTO_AGE)
                .expect_err("swapping expectations for auto-ui-component MUST fail");
        assert!(
            swap_err_2.contains("value mismatch") && swap_err_2.contains("auto-age"),
            "unexpected swap error 2: {swap_err_2}"
        );

        println!(
            "PLAN-028 V-02 PASS in {:.3}s (analysis_bytes={analysis_bytes}, age_blake3={}, ui_blake3={})",
            t0.elapsed().as_secs_f64(),
            &age_manifest.overlays[0].blake3[..16],
            &ui_manifest.overlays[0].blake3[..16],
        );
    });
}

#[test]
fn v03_variants_utf8_crlf_replay_and_error_recovery() {
    run_on_big_stack(|| {
        let t0 = Instant::now();
        let root = require_input_root();
        let inputs = load_verified_c4_inputs(&root).expect("load verified C4 inputs");
        let reader_src = read_overlay_reader_source();
        let (loaded, _analysis_bytes) = compile_auto_str_entry(&reader_src, "read_overlay");

        let baseline_age_raw = run_auto_str_entry(&loaded, &inputs.auto_age);
        let baseline_ui_raw = run_auto_str_entry(&loaded, &inputs.auto_ui_component);
        let baseline_ui_facts = match parse_reader_output(&baseline_ui_raw).unwrap() {
            ReaderOutcome::Ok(f) => f,
            ReaderOutcome::Err(e) => panic!("baseline ui failed: {e:?}"),
        };

        // 1. In-memory mutation: change spelling only -> spelling fact and downstream offsets change.
        let mutated_spelling = inputs.auto_age.replacen(
            "spelling: \"age_overlay\"",
            "spelling: \"age_overlay_v2\"",
            1,
        );
        assert_ne!(mutated_spelling, inputs.auto_age);
        let raw_sp = run_auto_str_entry(&loaded, &mutated_spelling);
        let facts_sp = match parse_reader_output(&raw_sp).unwrap() {
            ReaderOutcome::Ok(f) => f,
            ReaderOutcome::Err(e) => panic!("mutated spelling failed: {e:?}"),
        };
        let mut exp_sp = EXPECTED_AUTO_AGE.clone();
        exp_sp.spelling = "age_overlay_v2";
        verify_facts_and_slices(&mutated_spelling, &facts_sp, &exp_sp)
            .expect("mutated spelling facts + slices");

        // 2. In-memory mutation: rename declaration + reference together + bump revision to 2.
        let mutated_rename = inputs
            .auto_age
            .replace("age-overlay-marker", "age-custom-tag")
            .replacen("revision: 1", "revision: 2", 1);
        let raw_rn = run_auto_str_entry(&loaded, &mutated_rename);
        let facts_rn = match parse_reader_output(&raw_rn).unwrap() {
            ReaderOutcome::Ok(f) => f,
            ReaderOutcome::Err(e) => panic!("mutated rename failed: {e:?}"),
        };
        let mut exp_rn = EXPECTED_AUTO_AGE.clone();
        exp_rn.revision = 2;
        exp_rn.contextual_id = "age-custom-tag";
        exp_rn.step_of = "age-custom-tag";
        verify_facts_and_slices(&mutated_rename, &facts_rn, &exp_rn)
            .expect("synchronized decl+ref rename facts + slices");
        let (_prog_rn, man_rn) = compile_grammar_with_overlays(
            &inputs.auto_source,
            Some("age-h0"),
            &[mutated_rename.as_str()],
        )
        .expect("Rust reference accepts synchronized decl+ref rename + revision 2");
        assert_eq!(man_rn.unwrap().overlays[0].revision, 2);

        // 3. UTF-8 Chinese comments + CRLF line endings -> ONLY byte offsets change, values identical.
        let prefix = "// 中文注释：纯 Auto 直读字节偏移测试 😀\r\n// 第二行注释\r\n";
        let mutated_crlf = format!("{prefix}{}", inputs.auto_ui_component.replace('\n', "\r\n"));
        assert!(mutated_crlf.contains("\r\n"));
        let raw_crlf = run_auto_str_entry(&loaded, &mutated_crlf);
        let facts_crlf = match parse_reader_output(&raw_crlf).unwrap() {
            ReaderOutcome::Ok(f) => f,
            ReaderOutcome::Err(e) => panic!("UTF-8 comment + CRLF failed: {e:?}"),
        };
        verify_facts_and_slices(&mutated_crlf, &facts_crlf, &EXPECTED_AUTO_UI_COMPONENT)
            .expect("UTF-8 comment + CRLF facts + byte slices");
        for (orig, shifted) in baseline_ui_facts.iter().zip(facts_crlf.iter()) {
            assert_eq!(orig.key, shifted.key);
            assert_eq!(orig.value, shifted.value);
            assert!(
                shifted.start >= orig.start + prefix.len(),
                "byte offset for `{}` must shift by at least comment prefix bytes ({} vs {})",
                orig.key,
                shifted.start,
                orig.start
            );
            assert_eq!(
                shifted.end - shifted.start,
                orig.end - orig.start,
                "byte length of `{}` must stay identical across comment/CRLF edits",
                orig.key
            );
        }

        // 4. Cold start vs same-instance A -> B -> A replay consistency.
        let (cold_mod_a, _) = compile_auto_str_entry(&reader_src, "read_overlay");
        let cold_age_raw = run_auto_str_entry(&cold_mod_a, &inputs.auto_age);
        assert_eq!(cold_age_raw, baseline_age_raw, "cold A must match warm A");

        let (cold_mod_b, _) = compile_auto_str_entry(&reader_src, "read_overlay");
        let cold_ui_raw = run_auto_str_entry(&cold_mod_b, &inputs.auto_ui_component);
        assert_eq!(cold_ui_raw, baseline_ui_raw, "cold B must match warm B");

        let replay_a1 = run_auto_str_entry(&loaded, &inputs.auto_age);
        let replay_b1 = run_auto_str_entry(&loaded, &inputs.auto_ui_component);
        let replay_a2 = run_auto_str_entry(&loaded, &inputs.auto_age);
        assert_eq!(replay_a1, baseline_age_raw);
        assert_eq!(replay_b1, baseline_ui_raw);
        assert_eq!(replay_a2, baseline_age_raw);

        // 5. Consecutive errors followed by re-reading A and B must remain unpolluted.
        let broken_inputs = [
            inputs
                .auto_age
                .replacen("role: \"age overlay marker\"", "role: \"unclosed", 1),
            inputs
                .auto_age
                .replacen("revision: 1", "revision: 1, revision: 2", 1),
            inputs
                .auto_age
                .replacen("name(age-overlay-marker)", "name(renamed-only)", 1),
            format!("{} trailing_junk", inputs.auto_age),
        ];
        for (idx, bad) in broken_inputs.iter().enumerate() {
            let err_out = run_auto_str_entry(&loaded, bad);
            match parse_reader_output(&err_out).unwrap() {
                ReaderOutcome::Err(_) => {}
                ReaderOutcome::Ok(_) => panic!("broken input #{idx} unexpectedly succeeded"),
            }
        }
        let after_err_a = run_auto_str_entry(&loaded, &inputs.auto_age);
        let after_err_b = run_auto_str_entry(&loaded, &inputs.auto_ui_component);
        assert_eq!(
            after_err_a, baseline_age_raw,
            "re-reading A after consecutive errors must match clean baseline"
        );
        assert_eq!(
            after_err_b, baseline_ui_raw,
            "re-reading B after consecutive errors must match clean baseline"
        );

        println!("PLAN-028 V-03 PASS in {:.3}s", t0.elapsed().as_secs_f64());
    });
}

#[test]
fn v04_negative_controls_true_errors_and_unsupported_subset() {
    run_on_big_stack(|| {
        let t0 = Instant::now();
        let root = require_input_root();
        let inputs = load_verified_c4_inputs(&root).expect("load verified C4 inputs");
        let reader_src = read_overlay_reader_source();
        let (loaded, _analysis_bytes) = compile_auto_str_entry(&reader_src, "read_overlay");

        // =========================================================================
        // Part A: True syntax / structural / semantic errors (exact category + span)
        // =========================================================================

        // A1. Duplicate field in grammar header -> points to 2nd occurrence.
        let dup_hdr = inputs
            .auto_age
            .replacen("revision: 1", "revision: 1, revision: 2", 1);
        expect_error(
            &loaded,
            "dup-grammar-revision",
            &dup_hdr,
            "ERR_DUPLICATE_FIELD",
            find_nth_byte_span(&dup_hdr, "revision", 1),
        );

        // A2. Duplicate field in contextual.name -> points to 2nd occurrence.
        let dup_ctx = inputs.auto_age.replacen(
            "spelling: \"age_overlay\"",
            "spelling: \"age_overlay\", spelling: \"dup\"",
            1,
        );
        expect_error(
            &loaded,
            "dup-contextual-spelling",
            &dup_ctx,
            "ERR_DUPLICATE_FIELD",
            find_nth_byte_span(&dup_ctx, "spelling", 1),
        );

        // A3. Duplicate field in rule step -> points to 2nd occurrence.
        let dup_step =
            inputs
                .auto_age
                .replacen("field: \"marker\"", "field: \"marker\", field: \"dup\"", 1);
        expect_error(
            &loaded,
            "dup-step-field",
            &dup_step,
            "ERR_DUPLICATE_FIELD",
            find_nth_byte_span(&dup_step, "field", 1),
        );

        // A4. Missing field in grammar header -> points to closing `)`.
        let miss_rev = inputs.auto_age.replacen("revision: 1, ", "", 1);
        let rp_hdr = find_nth_byte_span(&miss_rev, ") {", 0);
        expect_error(
            &loaded,
            "missing-grammar-revision",
            &miss_rev,
            "ERR_MISSING_FIELD",
            (rp_hdr.0, rp_hdr.0 + 1),
        );

        // A5. Missing field in contextual.name -> points to closing `}`.
        let miss_role = inputs
            .auto_age
            .replacen(", role: \"age overlay marker\"", "", 1);
        let rb_ctx = find_nth_byte_span(&miss_role, "token: \"ident\" }", 0);
        expect_error(
            &loaded,
            "missing-contextual-role",
            &miss_role,
            "ERR_MISSING_FIELD",
            (rb_ctx.1 - 1, rb_ctx.1),
        );

        // A6. Missing field in rule step -> points to closing `)`.
        let miss_field = inputs.auto_age.replacen(", field: \"marker\"", "", 1);
        let rp_step = find_nth_byte_span(&miss_field, "age-overlay-marker\")", 0);
        expect_error(
            &loaded,
            "missing-step-field",
            &miss_field,
            "ERR_MISSING_FIELD",
            (rp_step.1 - 1, rp_step.1),
        );

        // A7. Wrong `extends` base name -> points to inner string range of wrong base.
        let wrong_base =
            inputs
                .auto_age
                .replacen("extends: \"auto-source\"", "extends: \"other-lang\"", 1);
        expect_error(
            &loaded,
            "wrong-extends-base",
            &wrong_base,
            "ERR_WRONG_BASE",
            find_nth_byte_span(&wrong_base, "other-lang", 0),
        );

        // A8. Invalid revision (0 and negative -1).
        let rev_zero = inputs.auto_age.replacen("revision: 1", "revision: 0", 1);
        let rev_zero_pos = find_nth_byte_span(&rev_zero, "revision: 0", 0);
        expect_error(
            &loaded,
            "revision-zero",
            &rev_zero,
            "ERR_INVALID_VALUE",
            (rev_zero_pos.1 - 1, rev_zero_pos.1),
        );
        let rev_neg = inputs.auto_age.replacen("revision: 1", "revision: -1", 1);
        let rev_neg_pos = find_nth_byte_span(&rev_neg, "revision: -1", 0);
        expect_error(
            &loaded,
            "revision-neg",
            &rev_neg,
            "ERR_INVALID_VALUE",
            (rev_neg_pos.1 - 2, rev_neg_pos.1),
        );
        let rev_overflow =
            inputs
                .auto_age
                .replacen("revision: 1", "revision: 99999999999999999999", 1);
        expect_error(
            &loaded,
            "revision-overflow",
            &rev_overflow,
            "ERR_INVALID_VALUE",
            find_nth_byte_span(&rev_overflow, "99999999999999999999", 0),
        );

        // A9. Dangling `of` reference (rename decl only) -> points to inner range of `of` value.
        let dangling =
            inputs
                .auto_age
                .replacen("name(age-overlay-marker)", "name(age-renamed-only)", 1);
        expect_error(
            &loaded,
            "dangling-of-ref",
            &dangling,
            "ERR_DANGLING_REF",
            find_nth_byte_span(&dangling, "age-overlay-marker", 0),
        );
        assert!(
            compile_grammar_with_overlays(
                &inputs.auto_source,
                Some("age-h0"),
                &[dangling.as_str()]
            )
            .is_err(),
            "Rust reference compiler must also reject dangling contextual reference"
        );

        // A10. Unclosed string literal -> points from opening `"` to end of line.
        let unclosed_str = inputs.auto_age.replacen(
            "role: \"age overlay marker\" }",
            "role: \"age overlay marker }",
            1,
        );
        let unclosed_span = find_nth_byte_span(&unclosed_str, "\"age overlay marker }", 0);
        expect_error(
            &loaded,
            "unclosed-string",
            &unclosed_str,
            "ERR_UNCLOSED_STRING",
            unclosed_span,
        );

        // A11. Missing final `}` at EOF -> empty EOF range `[len, len)`.
        let trimmed = inputs.auto_age.trim_end();
        assert!(trimmed.ends_with('}'));
        let missing_eof_rb = format!("{}\n", &trimmed[..trimmed.len() - 1]);
        let eof_len = missing_eof_rb.len();
        expect_error(
            &loaded,
            "missing-rbrace-eof",
            &missing_eof_rb,
            "ERR_MISSING_RBRACE",
            (eof_len, eof_len),
        );

        // A12. Missing `}` closing `contextual` before `rules` -> points to `rules` token.
        let missing_ctx_rb = inputs
            .auto_age
            .replacen("    }\n    rules {", "    rules {", 1);
        expect_error(
            &loaded,
            "missing-rbrace-contextual",
            &missing_ctx_rb,
            "ERR_MISSING_RBRACE",
            find_nth_byte_span(&missing_ctx_rb, "rules", 0),
        );

        // A13. Extra unknown block inside `grammar { ... }` -> points to block name.
        let extra_inner =
            inputs
                .auto_age
                .replacen("    rules {", "    bogus { x }\n    rules {", 1);
        expect_error(
            &loaded,
            "extra-inner-block",
            &extra_inner,
            "ERR_EXTRA_BLOCK",
            find_nth_byte_span(&extra_inner, "bogus", 0),
        );

        // A14. Extra top-level block after `grammar { ... }` -> points to extra block name.
        let extra_top = format!("{}\nextra {{ }}\n", inputs.auto_age);
        expect_error(
            &loaded,
            "extra-top-block",
            &extra_top,
            "ERR_EXTRA_BLOCK",
            find_nth_byte_span(&extra_top, "extra", 0),
        );

        // A15. Trailing garbage after `grammar { ... }` -> points to first garbage token.
        let trailing = format!("{}\n123 @@@\n", inputs.auto_age);
        expect_error(
            &loaded,
            "trailing-garbage",
            &trailing,
            "ERR_TRAILING_INPUT",
            find_nth_byte_span(&trailing, "123", 0),
        );

        // A16. Empty / comment-only input -> empty EOF range `[len, len)`.
        let empty_src = "// only comment 中文\n   \n";
        expect_error(
            &loaded,
            "empty-input",
            empty_src,
            "ERR_UNEXPECTED_EOF",
            (empty_src.len(), empty_src.len()),
        );

        // A17. Multi-fault input -> MUST report the FIRST error in source order only.
        let multi_fault = inputs
            .auto_age
            .replacen("revision: 1", "revision: 1, revision: 2", 1)
            .replacen("role: \"age overlay marker\" }", "role: \"unclosed }", 1);
        expect_error(
            &loaded,
            "first-error-order",
            &multi_fault,
            "ERR_DUPLICATE_FIELD",
            find_nth_byte_span(&multi_fault, "revision", 1),
        );

        // =========================================================================
        // Part B: Valid-but-out-of-subset syntax -> explicitly `ERR_UNSUPPORTED`
        // (separated from true errors; Rust reference is NOT required to reject these!)
        // =========================================================================

        // B1. Multiple `name(...)` declarations in `contextual { ... }` (valid Atom overlay).
        let multi_ctx = inputs.auto_age.replacen(
            "role: \"age overlay marker\" }\n    }",
            "role: \"age overlay marker\" }\n        name(extra-marker) { spelling: \"extra_kw\", token: \"ident\", role: \"extra\" }\n    }",
            1,
        );
        let extra_name_pos = find_nth_byte_span(&multi_ctx, "name(extra-marker)", 0);
        let err_b1 = expect_error(
            &loaded,
            "unsupported-multi-contextual",
            &multi_ctx,
            "ERR_UNSUPPORTED",
            (extra_name_pos.0, extra_name_pos.0 + 4),
        );
        assert_eq!(err_b1.detail, "multi-contextual-name");
        // Confirm Rust reference compiler accepts this valid multi-contextual overlay extension.
        assert!(
            compile_grammar_with_overlays(&inputs.auto_source, Some("age-h0"), &[multi_ctx.as_str()])
                .is_ok(),
            "multi-contextual overlay is valid Atom syntax; Rust reference accepts it while first-edition reader reports ERR_UNSUPPORTED"
        );

        // B2. `extend(slot: "...") { ... }` section (as used in `auto-file-mode.at`).
        let with_extend = inputs.auto_age.replacen(
            "\n}\n",
            "\n    extend(slot: \"file-mode-slot\") {\n        item { ident() {} }\n    }\n}\n",
            1,
        );
        let ext_pos = find_nth_byte_span(&with_extend, "extend(slot:", 0);
        let err_b2 = expect_error(
            &loaded,
            "unsupported-extend-section",
            &with_extend,
            "ERR_UNSUPPORTED",
            (ext_pos.0, ext_pos.0 + 6),
        );
        assert_eq!(err_b2.detail, "section:extend");

        // B3. Multiple rules inside `rules { ... }`.
        let multi_rule = inputs.auto_age.replacen(
            "        }\n    }\n}",
            "        }\n        second-rule {\n            name(of: \"age-overlay-marker\", field: \"marker\")\n        }\n    }\n}",
            1,
        );
        let err_b3 = expect_error(
            &loaded,
            "unsupported-multi-rule",
            &multi_rule,
            "ERR_UNSUPPORTED",
            find_nth_byte_span(&multi_rule, "second-rule", 0),
        );
        assert_eq!(err_b3.detail, "multi-rule");

        // B4. `alt { ... }` step inside rule body.
        let with_alt = inputs.auto_age.replacen(
            "name(of: \"age-overlay-marker\", field: \"marker\")",
            "alt { name(of: \"age-overlay-marker\", field: \"marker\") }",
            1,
        );
        let alt_pos = find_nth_byte_span(&with_alt, "alt {", 0);
        let err_b4 = expect_error(
            &loaded,
            "unsupported-alt-step",
            &with_alt,
            "ERR_UNSUPPORTED",
            (alt_pos.0, alt_pos.0 + 3),
        );
        assert_eq!(err_b4.detail, "step:alt");

        // B5. Rule parameters (`age-overlay-meta(profiles: [age-h0]) { ... }`).
        let rule_params = inputs.auto_age.replacen(
            "age-overlay-meta {",
            "age-overlay-meta(profiles: [age-h0]) {",
            1,
        );
        let rp_pos = find_nth_byte_span(&rule_params, "(profiles:", 0);
        let err_b5 = expect_error(
            &loaded,
            "unsupported-rule-params",
            &rule_params,
            "ERR_UNSUPPORTED",
            (rp_pos.0, rp_pos.0 + 1),
        );
        assert_eq!(err_b5.detail, "rule-params");

        // B6. Non-`ident` valid token kind (`token: "keyword"`).
        let other_tok = inputs
            .auto_age
            .replacen("token: \"ident\"", "token: \"keyword\"", 1);
        let err_b6 = expect_error(
            &loaded,
            "unsupported-token-kind",
            &other_tok,
            "ERR_UNSUPPORTED",
            find_nth_byte_span(&other_tok, "keyword", 0),
        );
        assert_eq!(err_b6.detail, "token-kind:keyword");

        // B7. Valid reordered header fields (`revision` before `name`).
        let reordered_hdr = inputs.auto_age.replacen(
            "grammar(name: \"auto-age\", revision: 1, extends: \"auto-source\")",
            "grammar(revision: 1, name: \"auto-age\", extends: \"auto-source\")",
            1,
        );
        let err_b7 = expect_error(
            &loaded,
            "unsupported-field-order",
            &reordered_hdr,
            "ERR_UNSUPPORTED",
            find_nth_byte_span(&reordered_hdr, "revision", 0),
        );
        assert_eq!(err_b7.detail, "field-order:grammar");

        // B8. Escaped string literal (`\"`).
        let escaped_str = inputs.auto_age.replacen(
            "role: \"age overlay marker\"",
            "role: \"age \\\"overlay\\\" marker\"",
            1,
        );
        let err_b8 = expect_error(
            &loaded,
            "unsupported-string-escape",
            &escaped_str,
            "ERR_UNSUPPORTED",
            find_nth_byte_span(&escaped_str, "\\\"", 0),
        );
        assert_eq!(err_b8.detail, "string-escape");

        // B9. Block comment (`/* ... */`).
        let block_cmt = format!("/* block */\n{}", inputs.auto_age);
        let err_b9 = expect_error(
            &loaded,
            "unsupported-block-comment",
            &block_cmt,
            "ERR_UNSUPPORTED",
            (0, 2),
        );
        assert_eq!(err_b9.detail, "block-comment");

        println!(
            "PLAN-028 V-04 PASS in {:.3}s (19 true-error checks + 9 unsupported-subset checks)",
            t0.elapsed().as_secs_f64()
        );
    });
}
