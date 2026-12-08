use std::fs;
use std::path::PathBuf;
use std::process::Command;

use auto_parser_core::{
    compile_folds, compile_grammar, compile_highlights, fold_session, highlight_session,
    ApgArtifact, FoldKind, FoldProgram, FoldRegion, HighlightKind, HighlightProgram,
    HighlightSpan, LineRange, ParserSession,
};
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

#[test]
fn p003_v01_static_validation_negative_controls() {
    let tmp = TempDir::new().expect("tempdir");
    let json_grammar = repo_root().join("grammars").join("json").join("grammar.at");

    let bad_highlights = [
        (
            "bad_hl_tok",
            r#"highlights { token(of: "no_such_tok", capture: "keyword") }"#,
        ),
        (
            "bad_hl_rule",
            r#"highlights { rule(of: "no_such_rule", capture: "keyword") }"#,
        ),
        (
            "bad_hl_field",
            r#"highlights { field(of: "no_such_field", capture: "property") }"#,
        ),
        (
            "bad_hl_capture",
            r#"highlights { token(of: "string", capture: "neon_pink") }"#,
        ),
    ];

    for (name, src) in bad_highlights {
        let p = tmp.path().join(format!("{name}.at"));
        fs::write(&p, src).expect("write bad highlights");
        let out = Command::new(bin_path())
            .args([
                "check",
                &json_grammar.to_string_lossy(),
                "--highlights",
                &p.to_string_lossy(),
                "--json",
            ])
            .output()
            .expect("run check");
        assert!(
            !out.status.success(),
            "negative highlight `{name}` must fail check"
        );
        let err: serde_json::Value =
            serde_json::from_slice(&out.stderr).expect("JSON error envelope");
        let diags = err["diagnostics"].as_array().expect("diagnostics");
        assert!(!diags.is_empty());
        assert!(
            diags.iter().any(|d| d["path"]
                .as_str()
                .is_some_and(|s| s.starts_with("highlights."))),
            "`{name}` missing highlights node path diagnostic: {diags:?}"
        );
    }

    let bad_folds = [
        ("bad_fld_rule", r#"folds { rule(of: "nope") }"#),
        ("bad_fld_tok", r#"folds { token(of: "nope") }"#),
        ("bad_fld_kind", r#"folds { rule(of: "object", kind: "weird") }"#),
        ("bad_fld_min", r#"folds { rule(of: "object", min-lines: 0) }"#),
    ];

    for (name, src) in bad_folds {
        let p = tmp.path().join(format!("{name}.at"));
        fs::write(&p, src).expect("write bad folds");
        let out = Command::new(bin_path())
            .args([
                "check",
                &json_grammar.to_string_lossy(),
                "--folds",
                &p.to_string_lossy(),
                "--json",
            ])
            .output()
            .expect("run check");
        assert!(
            !out.status.success(),
            "negative fold `{name}` must fail check"
        );
        let err: serde_json::Value =
            serde_json::from_slice(&out.stderr).expect("JSON error envelope");
        let diags = err["diagnostics"].as_array().expect("diagnostics");
        assert!(!diags.is_empty());
        assert!(
            diags.iter().any(|d| d["path"]
                .as_str()
                .is_some_and(|s| s.starts_with("folds."))),
            "`{name}` missing folds node path diagnostic: {diags:?}"
        );
    }
}

#[test]
fn p003_v02_viewport_slice_and_incremental_consistency() {
    let sql_dir = repo_root().join("grammars").join("sql");
    let grammar = sql_dir.join("grammar.at");
    let hl = sql_dir.join("highlights.at");
    let fld = sql_dir.join("folds.at");

    let mut big_sql = String::new();
    for i in 0..45 {
        big_sql.push_str(&format!(
            "-- query {i}\nCREATE TABLE tbl_{i} (\n    id INT PRIMARY KEY,\n    val TEXT NOT NULL\n);\n"
        ));
    }
    let tmp = TempDir::new().expect("tempdir");
    let src_file = tmp.path().join("many.sql");
    fs::write(&src_file, &big_sql).expect("write big sql");

    let full_out = Command::new(bin_path())
        .args([
            "highlight",
            "--grammar",
            &grammar.to_string_lossy(),
            "--highlights",
            &hl.to_string_lossy(),
            &src_file.to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("full highlight");
    assert!(full_out.status.success());
    let full_json: serde_json::Value =
        serde_json::from_slice(&full_out.stdout).expect("full json");

    let slice_out = Command::new(bin_path())
        .args([
            "highlight",
            "--grammar",
            &grammar.to_string_lossy(),
            "--highlights",
            &hl.to_string_lossy(),
            &src_file.to_string_lossy(),
            "--lines",
            "50..120",
            "--json",
        ])
        .output()
        .expect("viewport highlight");
    assert!(slice_out.status.success());
    let slice_json: serde_json::Value =
        serde_json::from_slice(&slice_out.stdout).expect("slice json");

    let expected_slice: Vec<&serde_json::Value> = full_json["spans"]
        .as_array()
        .expect("full spans")
        .iter()
        .filter(|s| {
            let line = s["line"].as_u64().unwrap_or(0);
            let end_line = s["end_line"].as_u64().unwrap_or(0);
            end_line >= 50 && line <= 120
        })
        .collect();
    let actual_slice: Vec<&serde_json::Value> = slice_json["spans"]
        .as_array()
        .expect("slice spans")
        .iter()
        .collect();
    assert!(!actual_slice.is_empty());
    assert_eq!(actual_slice, expected_slice);

    // Incremental highlight & fold with `--edit` match fresh full execution.
    let needle = "tbl_20";
    let pos = big_sql.find(needle).expect("needle present");
    let edit_arg = format!("{}:{}={}", pos, pos + needle.len(), "tbl_99");

    let inc_hl: serde_json::Value = serde_json::from_slice(
        &Command::new(bin_path())
            .args([
                "highlight",
                "--grammar",
                &grammar.to_string_lossy(),
                "--highlights",
                &hl.to_string_lossy(),
                &src_file.to_string_lossy(),
                "--edit",
                &edit_arg,
                "--json",
            ])
            .output()
            .expect("inc hl")
            .stdout,
    )
    .expect("inc hl json");

    let inc_fld: serde_json::Value = serde_json::from_slice(
        &Command::new(bin_path())
            .args([
                "fold",
                "--grammar",
                &grammar.to_string_lossy(),
                "--folds",
                &fld.to_string_lossy(),
                &src_file.to_string_lossy(),
                "--edit",
                &edit_arg,
                "--json",
            ])
            .output()
            .expect("inc fld")
            .stdout,
    )
    .expect("inc fld json");

    let mut fresh_sql = big_sql;
    fresh_sql.replace_range(pos..pos + needle.len(), "tbl_99");
    let fresh_file = tmp.path().join("fresh.sql");
    fs::write(&fresh_file, fresh_sql).expect("write fresh sql");

    let fresh_hl: serde_json::Value = serde_json::from_slice(
        &Command::new(bin_path())
            .args([
                "highlight",
                "--grammar",
                &grammar.to_string_lossy(),
                "--highlights",
                &hl.to_string_lossy(),
                &fresh_file.to_string_lossy(),
                "--json",
            ])
            .output()
            .expect("fresh hl")
            .stdout,
    )
    .expect("fresh hl json");

    let fresh_fld: serde_json::Value = serde_json::from_slice(
        &Command::new(bin_path())
            .args([
                "fold",
                "--grammar",
                &grammar.to_string_lossy(),
                "--folds",
                &fld.to_string_lossy(),
                &fresh_file.to_string_lossy(),
                "--json",
            ])
            .output()
            .expect("fresh fld")
            .stdout,
    )
    .expect("fresh fld json");

    assert_eq!(inc_hl["spans"], fresh_hl["spans"]);
    assert_eq!(inc_fld["regions"], fresh_fld["regions"]);
}

#[test]
fn p003_v03_apg_embedded_queries_standalone_and_tamper_rejection() {
    let sql_dir = repo_root().join("grammars").join("sql");
    let tmp = TempDir::new().expect("tempdir");

    let apg_file = tmp.path().join("sql_with_queries.apg");
    let comp = Command::new(bin_path())
        .args([
            "compile",
            &sql_dir.join("grammar.at").to_string_lossy(),
            "--highlights",
            &sql_dir.join("highlights.at").to_string_lossy(),
            "--folds",
            &sql_dir.join("folds.at").to_string_lossy(),
            "-o",
            &apg_file.to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("compile with queries");
    assert!(
        comp.status.success(),
        "compile with queries failed: {}",
        String::from_utf8_lossy(&comp.stderr)
    );
    let comp_json: serde_json::Value =
        serde_json::from_slice(&comp.stdout).expect("compile json");
    assert_eq!(comp_json["has_highlights"], true);
    assert_eq!(comp_json["has_folds"], true);

    let sample_copy = tmp.path().join("query.sql");
    fs::copy(sql_dir.join("samples").join("sample.sql"), &sample_copy).expect("copy sample");

    // Standalone highlight (JSON + ANSI) and fold from `.apg` with zero `.at` sources in `tmp`.
    let hl_json_out = Command::new(bin_path())
        .current_dir(tmp.path())
        .args([
            "highlight",
            "--apg",
            &apg_file.to_string_lossy(),
            &sample_copy.to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("highlight --apg");
    assert!(
        hl_json_out.status.success(),
        "standalone highlight --apg failed: {}",
        String::from_utf8_lossy(&hl_json_out.stderr)
    );
    let hl_val: serde_json::Value =
        serde_json::from_slice(&hl_json_out.stdout).expect("hl json");
    assert!(hl_val["span_count"].as_u64().unwrap_or(0) > 10);

    let hl_ansi_out = Command::new(bin_path())
        .current_dir(tmp.path())
        .args([
            "highlight",
            "--apg",
            &apg_file.to_string_lossy(),
            &sample_copy.to_string_lossy(),
            "--format",
            "ansi",
        ])
        .output()
        .expect("highlight --apg --format ansi");
    assert!(hl_ansi_out.status.success());
    assert!(String::from_utf8_lossy(&hl_ansi_out.stdout).contains("\x1b["));

    let fld_json_out = Command::new(bin_path())
        .current_dir(tmp.path())
        .args([
            "fold",
            "--apg",
            &apg_file.to_string_lossy(),
            &sample_copy.to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("fold --apg");
    assert!(fld_json_out.status.success());
    let fld_val: serde_json::Value =
        serde_json::from_slice(&fld_json_out.stdout).expect("fld json");
    assert!(fld_val["region_count"].as_u64().unwrap_or(0) >= 3);

    // Tamper 1 byte inside the embedded query payload (before the 32-byte BLAKE3 tail).
    let mut apg_bytes = fs::read(&apg_file).expect("read apg");
    let tamper_idx = apg_bytes.len() - 40;
    apg_bytes[tamper_idx] ^= 0x01;
    let tampered_apg = tmp.path().join("tampered.apg");
    fs::write(&tampered_apg, apg_bytes).expect("write tampered");

    let bad_hl = Command::new(bin_path())
        .args([
            "highlight",
            "--apg",
            &tampered_apg.to_string_lossy(),
            &sample_copy.to_string_lossy(),
        ])
        .output()
        .expect("tampered highlight");
    assert!(!bad_hl.status.success());
    assert!(String::from_utf8_lossy(&bad_hl.stderr).contains("BLAKE3"));

    let bad_fld = Command::new(bin_path())
        .args([
            "fold",
            "--apg",
            &tampered_apg.to_string_lossy(),
            &sample_copy.to_string_lossy(),
        ])
        .output()
        .expect("tampered fold");
    assert!(!bad_fld.status.success());
    assert!(String::from_utf8_lossy(&bad_fld.stderr).contains("BLAKE3"));
}

#[test]
fn p003_v04_starter_grammars_highlights_and_folds() {
    let grammars = repo_root().join("grammars");
    let test_out = Command::new(bin_path())
        .args(["test", &grammars.to_string_lossy(), "--json"])
        .output()
        .expect("test grammars");
    assert!(
        test_out.status.success(),
        "test grammars/ failed: {}",
        String::from_utf8_lossy(&test_out.stdout)
    );
    let summary: serde_json::Value =
        serde_json::from_slice(&test_out.stdout).expect("summary json");
    assert!(summary["total_packs"].as_u64().unwrap_or(0) >= 3);
    assert_eq!(summary["failed"], 0);
    assert!(summary["total_cases"].as_u64().unwrap_or(0) >= 16);

    // Check sample highlights & folds directly for json, toml, sql.
    let json_hl: serde_json::Value = serde_json::from_slice(
        &Command::new(bin_path())
            .args([
                "highlight",
                "--grammar",
                &grammars.join("json").join("grammar.at").to_string_lossy(),
                &grammars
                    .join("json")
                    .join("samples")
                    .join("sample.json")
                    .to_string_lossy(),
                "--json",
            ])
            .output()
            .expect("json hl")
            .stdout,
    )
    .expect("json hl parsed");
    let json_caps: Vec<&str> = json_hl["spans"]
        .as_array()
        .expect("spans")
        .iter()
        .filter_map(|s| s["capture"].as_str())
        .collect();
    assert!(json_caps.contains(&"property"));
    assert!(json_caps.contains(&"string"));
    assert!(json_caps.contains(&"number"));
    assert!(json_caps.contains(&"constant"));

    let toml_fld: serde_json::Value = serde_json::from_slice(
        &Command::new(bin_path())
            .args([
                "fold",
                "--grammar",
                &grammars.join("toml").join("grammar.at").to_string_lossy(),
                &grammars
                    .join("toml")
                    .join("samples")
                    .join("sample.toml")
                    .to_string_lossy(),
                "--json",
            ])
            .output()
            .expect("toml fld")
            .stdout,
    )
    .expect("toml fld parsed");
    assert_eq!(toml_fld["region_count"], 4);

    let sql_fld: serde_json::Value = serde_json::from_slice(
        &Command::new(bin_path())
            .args([
                "fold",
                "--grammar",
                &grammars.join("sql").join("grammar.at").to_string_lossy(),
                &grammars
                    .join("sql")
                    .join("samples")
                    .join("sample.sql")
                    .to_string_lossy(),
                "--json",
            ])
            .output()
            .expect("sql fld")
            .stdout,
    )
    .expect("sql fld parsed");
    let fold_kinds: Vec<&str> = sql_fld["regions"]
        .as_array()
        .expect("regions")
        .iter()
        .filter_map(|r| r["kind"].as_str())
        .collect();
    assert!(fold_kinds.contains(&"comment"));
    assert!(fold_kinds.contains(&"region"));
}

#[test]
fn p003_v05_phase1_to_phase2_rust_api_surface() {
    let json_dir = repo_root().join("grammars").join("json");
    let gsrc = fs::read_to_string(json_dir.join("grammar.at")).expect("read grammar");
    let hsrc = fs::read_to_string(json_dir.join("highlights.at")).expect("read highlights");
    let fsrc = fs::read_to_string(json_dir.join("folds.at")).expect("read folds");
    let sample = fs::read_to_string(json_dir.join("samples").join("sample.json")).expect("read sample");

    let program = compile_grammar(&gsrc, None).expect("compile grammar");
    let hl_prog: HighlightProgram = compile_highlights(&hsrc, &program).expect("compile highlights");
    let fld_prog: FoldProgram = compile_folds(&fsrc, &program).expect("compile folds");

    let bundle = ApgArtifact::new(
        program,
        None,
        Some(hl_prog.encode_canonical().expect("encode hl")),
        Some(fld_prog.encode_canonical().expect("encode fld")),
    );
    let bytes = bundle.encode().expect("encode bundle");
    let decoded = ApgArtifact::decode(&bytes).expect("decode bundle");
    let dec_hl = decoded.decode_highlights().expect("decode hl").expect("hl present");
    let dec_fld = decoded.decode_folds().expect("decode fld").expect("fld present");

    let session = ParserSession::new(decoded.program, &sample).expect("parse sample");
    let spans: Vec<HighlightSpan> =
        highlight_session(&session, &dec_hl, Some(LineRange::parse("1..5").expect("range")))
            .expect("highlight");
    let folds: Vec<FoldRegion> = fold_session(&session, &dec_fld).expect("fold");

    assert!(spans.iter().any(|s| s.capture == HighlightKind::Property));
    assert!(folds.iter().any(|f| f.kind == FoldKind::Region));
}
