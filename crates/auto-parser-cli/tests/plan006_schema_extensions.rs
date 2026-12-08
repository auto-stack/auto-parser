use std::fs;
use std::path::{Path, PathBuf};

use auto_parser_core::{
    check_grammar_file, compile_grammar, discover_and_run_corpus_with_queries,
    starter_grammar_source, AbiVersions, ApgArtifact, CoreError, ParserSession, TextEditSpec,
};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

#[test]
fn p006_v01_sql_case_insensitive_and_toml_multiline_strings() {
    let root = workspace_root();

    let sql_report = discover_and_run_corpus_with_queries(
        &root.join("grammars/sql"),
        None,
        None,
        None,
        None,
        None,
        None,
        false,
    )
    .expect("run sql corpus");
    assert_eq!(sql_report.failed, 0, "sql corpus failed: {sql_report:#?}");
    assert!(sql_report.total_cases >= 5);

    let sql_src = fs::read_to_string(root.join("grammars/sql/grammar.at")).unwrap();
    let sql_prog = compile_grammar(&sql_src, None).unwrap();
    let mut sql_session = ParserSession::new(
        sql_prog,
        "sElEcT id, $$raw $$ FROM users wHeRe active = tRuE;",
    )
    .unwrap();
    // Ensure case-insensitive SQL keywords & delimiter strings stay lossless even on edit.
    assert!(sql_session.diagnostics().is_empty());
    sql_session.verify_lossless().unwrap();
    let pos = sql_session.source_text().unwrap().find("tRuE").unwrap() as u64;
    let st = sql_session
        .apply_edits_verified(&[TextEditSpec {
            start: pos,
            end: pos + 4,
            insert: "FaLsE".to_string(),
        }])
        .unwrap();
    assert!(st.verified_eq_fresh);
    sql_session.verify_lossless().unwrap();

    let toml_report = discover_and_run_corpus_with_queries(
        &root.join("grammars/toml"),
        None,
        None,
        None,
        None,
        None,
        None,
        false,
    )
    .expect("run toml corpus");
    assert_eq!(toml_report.failed, 0, "toml corpus failed: {toml_report:#?}");
    assert!(toml_report.total_cases >= 5);

    let toml_src = fs::read_to_string(root.join("grammars/toml/grammar.at")).unwrap();
    let toml_prog = compile_grammar(&toml_src, None).unwrap();
    let toml_session = ParserSession::new(
        toml_prog,
        "msg = \"\"\"multi\nline \\\"quoted\\\" text\"\"\"\npath = '''C:\\raw\\path'''\n",
    )
    .unwrap();
    assert!(toml_session.diagnostics().is_empty());
    toml_session.verify_lossless().unwrap();
}

#[test]
fn p006_v02_json_100kb_local_edit_nonzero_reuse() {
    let root = workspace_root();
    let json_report = discover_and_run_corpus_with_queries(
        &root.join("grammars/json"),
        None,
        None,
        None,
        None,
        None,
        None,
        false,
    )
    .expect("run json corpus");
    assert_eq!(json_report.failed, 0, "json corpus failed: {json_report:#?}");

    let json_src = fs::read_to_string(root.join("grammars/json/grammar.at")).unwrap();
    let json_prog = compile_grammar(&json_src, None).unwrap();

    // Generate >100 KiB single-root JSON object.
    let mut big_json = String::from("{\n");
    let count = 2400usize;
    for i in 0..count {
        let comma = if i + 1 < count { "," } else { "" };
        big_json.push_str(&format!(
            "  \"key_{i:04}\": {{\"id\": {i}, \"tag\": \"item_{i:04}\"}}{comma}\n"
        ));
    }
    big_json.push_str("}\n");
    assert!(
        big_json.len() >= 100 * 1024,
        "expected >= 100 KiB sample, got {} bytes",
        big_json.len()
    );

    let mut session = ParserSession::new(json_prog, &big_json).unwrap();
    assert!(session.diagnostics().is_empty());
    session.verify_lossless().unwrap();

    let edit_needle = "\"id\": 1200";
    let pos = big_json.find(edit_needle).unwrap() as u64 + 6;
    let stats = session
        .apply_edits_verified(&[TextEditSpec {
            start: pos,
            end: pos + 4,
            insert: "9999".to_string(),
        }])
        .unwrap();
    assert!(stats.verified_eq_fresh);
    assert!(stats.fallback.is_none(), "unexpected fallback: {:?}", stats.fallback);
    assert!(stats.reused_decls > 0, "expected non-zero container @reuse");
    let total = stats.reused_decls + stats.reparsed_decls;
    let ratio = stats.reused_decls as f64 / total.max(1) as f64;
    assert!(
        ratio >= 0.80,
        "expected >=80% subtree reuse on >100KB JSON local edit, got {ratio:.3} (reused={}, reparsed={})",
        stats.reused_decls,
        stats.reparsed_decls
    );
    session.verify_lossless().unwrap();
}

#[test]
fn p006_v03_pymini_indent_lossless_and_incremental_parity() {
    let root = workspace_root();
    let pymini_dir = root.join("grammars/pymini");
    let report = discover_and_run_corpus_with_queries(
        &pymini_dir,
        None,
        None,
        None,
        None,
        None,
        None,
        false,
    )
    .expect("run pymini corpus");
    assert_eq!(report.failed, 0, "pymini corpus failed: {report:#?}");
    assert!(report.total_cases >= 2);

    let grammar_src = fs::read_to_string(pymini_dir.join("grammar.at")).unwrap();
    let program = compile_grammar(&grammar_src, None).unwrap();
    let sample = fs::read_to_string(pymini_dir.join("samples/sample.py")).unwrap();

    let mut session = ParserSession::new(program, &sample).unwrap();
    assert!(
        session.diagnostics().is_empty(),
        "unexpected pymini sample diags: {:?}",
        session.diagnostics()
    );
    session.verify_lossless().unwrap();

    // Edit 1: modify expression inside an indented elif branch.
    let needle1 = "return 1";
    let pos1 = session.source_text().unwrap().find(needle1).unwrap() as u64;
    let st1 = session
        .apply_edits_verified(&[TextEditSpec {
            start: pos1,
            end: pos1 + needle1.len() as u64,
            insert: "return 42".to_string(),
        }])
        .unwrap();
    assert!(st1.verified_eq_fresh);
    session.verify_lossless().unwrap();

    // Edit 2: change indentation structure by inserting a nested if block + blank line.
    let needle2 = "pass";
    let pos2 = session.source_text().unwrap().find(needle2).unwrap() as u64;
    let st2 = session
        .apply_edits_verified(&[TextEditSpec {
            start: pos2,
            end: pos2 + needle2.len() as u64,
            insert: "if item == 0:\n                total = total + 1\n".to_string(),
        }])
        .unwrap();
    assert!(st2.verified_eq_fresh);
    session.verify_lossless().unwrap();
}

#[test]
fn p006_v04_apg_abi_v1_v2_compatibility_gate() {
    let root = workspace_root();

    // Baseline v1 grammar keeps Schema v1 / Scanner v2 / Parser v3.
    let v1_prog = compile_grammar(&starter_grammar_source("demo_v1"), None).unwrap();
    assert!(!v1_prog.uses_v2_extensions());
    let v1_artifact = ApgArtifact::new(v1_prog, None, None, None);
    assert_eq!(v1_artifact.header.abi, AbiVersions::v1());
    let v1_bytes = v1_artifact.encode().unwrap();
    assert_eq!(ApgArtifact::decode(&v1_bytes).unwrap().header.abi, AbiVersions::v1());

    // All four v2 grammars resolve to Schema v2 / Scanner v3 / Parser v4.
    for g in ["sql", "toml", "json", "pymini"] {
        let gpath = root.join(format!("grammars/{g}/grammar.at"));
        let summary = check_grammar_file(&gpath, None).unwrap();
        assert_eq!(
            summary.abi,
            AbiVersions::v2(),
            "grammar {g} should report Schema v2 ABI"
        );
    }

    let pymini_src = fs::read_to_string(root.join("grammars/pymini/grammar.at")).unwrap();
    let v2_prog = compile_grammar(&pymini_src, None).unwrap();
    assert!(v2_prog.uses_v2_extensions());
    let v2_artifact = ApgArtifact::new(v2_prog, None, None, None);
    assert_eq!(v2_artifact.header.abi, AbiVersions::v2());
    let v2_bytes = v2_artifact.encode().unwrap();

    // Valid v2 artifact decodes cleanly.
    assert_eq!(
        ApgArtifact::decode(&v2_bytes).unwrap().header.abi,
        AbiVersions::v2()
    );

    // An older v1 runtime strictly rejects v2 artifacts with AbiMismatch.
    let err_old = ApgArtifact::decode_with_expected_abi(&v2_bytes, &AbiVersions::v1())
        .expect_err("v1 runtime must reject v2 artifact");
    assert!(
        matches!(
            err_old,
            CoreError::AbiMismatch {
                ref field,
                ref expected,
                ref actual,
            } if field == "schema_version"
                && expected == &AbiVersions::v1().schema_version
                && actual == &AbiVersions::v2().schema_version
        ),
        "unexpected error: {err_old:?}"
    );

    // A forged v1 header wrapping a v2 program is also rejected with AbiMismatch.
    let forged_bytes = v2_artifact.encode_with_abi(&AbiVersions::v1()).unwrap();
    let err_forged = ApgArtifact::decode(&forged_bytes)
        .expect_err("forged v1 header on v2 program must fail ABI gate");
    assert!(
        matches!(err_forged, CoreError::AbiMismatch { .. }),
        "expected AbiMismatch on forged header, got {err_forged:?}"
    );
}
