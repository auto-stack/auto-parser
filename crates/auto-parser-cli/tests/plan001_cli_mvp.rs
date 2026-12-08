use std::fs;
use std::io::Write;
use std::process::{Command, Output, Stdio};

use auto_parser_core::{AbiVersions, ApgArtifact, APG_MAGIC};
use tempfile::TempDir;

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_auto-parser")
}

fn run_cli(args: &[&str], stdin_data: Option<&str>) -> Output {
    let mut cmd = Command::new(bin_path());
    cmd.args(args);
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    }
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    let mut child = cmd.spawn().expect("spawn auto-parser CLI");
    if let Some(input) = stdin_data {
        let stdin = child.stdin.as_mut().expect("open stdin");
        stdin.write_all(input.as_bytes()).expect("write stdin");
    }
    child.wait_with_output().expect("wait for CLI")
}

fn tree_has_error_or_missing(node: &serde_json::Value) -> bool {
    if node["error"].as_bool() == Some(true) || node["missing"].as_bool() == Some(true) {
        return true;
    }
    if let Some(children) = node["children"].as_array() {
        return children.iter().any(tree_has_error_or_missing);
    }
    false
}

#[test]
fn p001_v01_help_version_init_and_check() {
    let help = run_cli(&["--help"], None);
    assert!(help.status.success(), "--help failed");
    let help_stdout = String::from_utf8_lossy(&help.stdout);
    for cmd in ["init", "check", "compile", "parse", "outline"] {
        assert!(
            help_stdout.contains(cmd),
            "--help output missing subcommand `{cmd}`: {help_stdout}"
        );
    }

    let ver = run_cli(&["--version"], None);
    assert!(ver.status.success(), "--version failed");
    let ver_stdout = String::from_utf8_lossy(&ver.stdout);
    assert!(
        ver_stdout.trim().starts_with("auto-parser "),
        "unexpected --version output: {ver_stdout}"
    );

    let tmp = TempDir::new().expect("tempdir");
    // Test `init <name> --dir <path>` as documented in PLAN-001.
    let proj_dir = tmp.path().join("custom_dir");
    let init = run_cli(
        &["init", "mylang", "--dir", &proj_dir.to_string_lossy()],
        None,
    );
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    let grammar_path = proj_dir.join("grammar.at");
    let sample_path = proj_dir.join("samples").join("hello.src");
    let corpus_path = proj_dir.join("corpus").join("basic.txt");
    assert!(grammar_path.exists());
    assert!(sample_path.exists());
    assert!(corpus_path.exists());
    assert!(proj_dir.join("README.md").exists());

    let check = run_cli(
        &["check", &grammar_path.to_string_lossy(), "--json"],
        None,
    );
    assert!(
        check.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&check.stderr)
    );
    let check_json: serde_json::Value =
        serde_json::from_slice(&check.stdout).expect("valid JSON from check");
    assert_eq!(check_json["grammar_name"], "mylang");
    assert!(check_json["token_count"].as_u64().unwrap_or(0) > 0);
    assert!(check_json["rule_count"].as_u64().unwrap_or(0) > 0);

    // V-02 negative controls: left-recursion cycle, unknown ref, non-progressing scanner.
    let neg_cases = [
        (
            "left_recursion",
            r#"grammar(name: "leftrec", revision: 1, newline: false) {
                tokens { ws(trivia: true) { charset: " \t\r\n" } id { charset: "a-z" } }
                rules {
                    program { ref(of: "a") }
                    a { ref(of: "a") tok(of: "id") }
                }
            }"#,
        ),
        (
            "unknown_refs",
            r#"grammar(name: "unkref", revision: 1, newline: false) {
                tokens { ws(trivia: true) { charset: " \t\r\n" } id { charset: "a-z" } }
                rules {
                    program { tok(of: "missing_tok") ref(of: "missing_rule") }
                }
            }"#,
        ),
        (
            "non_progressing_scanner",
            r#"grammar(name: "emptyscan", revision: 1, newline: false) {
                tokens { bad { literal: "" } }
                rules { program { tok(of: "bad") } }
            }"#,
        ),
    ];

    for (label, grammar_src) in neg_cases {
        let gfile = tmp.path().join(format!("{label}.at"));
        fs::write(&gfile, grammar_src).expect("write negative grammar");
        let neg = run_cli(&["check", &gfile.to_string_lossy(), "--json"], None);
        assert!(
            !neg.status.success(),
            "negative grammar `{label}` unexpectedly passed check"
        );
        let err_json: serde_json::Value = serde_json::from_slice(&neg.stderr)
            .unwrap_or_else(|e| panic!("invalid JSON stderr for `{label}`: {e}"));
        assert_eq!(err_json["ok"], false);
        let diags = err_json["diagnostics"]
            .as_array()
            .expect("diagnostics array");
        assert!(!diags.is_empty(), "`{label}` produced empty diagnostics");
        assert!(
            diags.iter().any(|d| d["path"]
                .as_str()
                .is_some_and(|p| !p.is_empty())),
            "`{label}` diagnostic missing non-empty path: {diags:?}"
        );
    }
}

#[test]
fn p001_v02_compile_deterministic_apg_and_rejects_corruption() {
    let tmp = TempDir::new().expect("tempdir");
    let proj_dir = tmp.path().join("demo");
    let init = run_cli(&["init", &proj_dir.to_string_lossy()], None);
    assert!(init.status.success());

    let grammar_path = proj_dir.join("grammar.at");
    let sample_path = proj_dir.join("samples").join("hello.src");
    let apg_a = tmp.path().join("out_a.apg");
    let apg_b = tmp.path().join("out_b.apg");

    let comp_a = run_cli(
        &[
            "compile",
            &grammar_path.to_string_lossy(),
            "-o",
            &apg_a.to_string_lossy(),
            "--json",
        ],
        None,
    );
    assert!(
        comp_a.status.success(),
        "compile A failed: {}",
        String::from_utf8_lossy(&comp_a.stderr)
    );
    let comp_b = run_cli(
        &[
            "compile",
            &grammar_path.to_string_lossy(),
            "-o",
            &apg_b.to_string_lossy(),
        ],
        None,
    );
    assert!(comp_b.status.success());

    let bytes_a = fs::read(&apg_a).expect("read apg A");
    let bytes_b = fs::read(&apg_b).expect("read apg B");
    assert_eq!(bytes_a.get(..4), Some(&APG_MAGIC[..]));
    assert_eq!(bytes_a, bytes_b, ".apg build must be deterministic");

    // Remove the original `.at` source file to prove `.apg` works completely standalone.
    fs::remove_file(&grammar_path).expect("delete grammar.at");
    let standalone_parse = run_cli(
        &[
            "parse",
            "--apg",
            &apg_a.to_string_lossy(),
            &sample_path.to_string_lossy(),
            "--verify-lossless",
            "--json",
        ],
        None,
    );
    assert!(
        standalone_parse.status.success(),
        "standalone parse --apg failed after deleting grammar.at: {}",
        String::from_utf8_lossy(&standalone_parse.stderr)
    );
    let standalone_json: serde_json::Value =
        serde_json::from_slice(&standalone_parse.stdout).expect("standalone parse json");
    assert_eq!(standalone_json["lossless_verified"], true);
    assert_eq!(standalone_json["error_count"], 0);

    // Flip 1 byte inside payload and ensure CLI rejects it via BLAKE3.
    let mut corrupted = bytes_a;
    corrupted[16] ^= 0x04;
    let bad_apg = tmp.path().join("corrupted.apg");
    fs::write(&bad_apg, corrupted).expect("write corrupted apg");

    let fail_parse = run_cli(
        &[
            "parse",
            "--apg",
            &bad_apg.to_string_lossy(),
            &sample_path.to_string_lossy(),
        ],
        None,
    );
    assert!(
        !fail_parse.status.success(),
        "corrupted .apg must be rejected"
    );
    let err_text = String::from_utf8_lossy(&fail_parse.stderr);
    assert!(
        err_text.contains("BLAKE3") || err_text.contains("integrity"),
        "expected integrity error, got: {err_text}"
    );

    // ABI mismatch check through CLI (valid BLAKE3 checksum, wrong parser ABI version).
    let artifact = ApgArtifact::read_from_file(&apg_a).expect("read valid artifact");
    let mut wrong_abi = AbiVersions::current();
    wrong_abi.parser_abi_version = "ac-syntax-parser/999".to_string();
    let wrong_abi_bytes = artifact
        .encode_with_abi(&wrong_abi)
        .expect("encode wrong ABI");
    let abi_apg = tmp.path().join("wrong_abi.apg");
    fs::write(&abi_apg, wrong_abi_bytes).expect("write wrong ABI apg");

    let fail_abi = run_cli(
        &[
            "parse",
            "--apg",
            &abi_apg.to_string_lossy(),
            &sample_path.to_string_lossy(),
        ],
        None,
    );
    assert!(!fail_abi.status.success(), "ABI mismatch must be rejected");
    let abi_err = String::from_utf8_lossy(&fail_abi.stderr);
    assert!(
        abi_err.contains("ABI mismatch"),
        "expected ABI mismatch message, got: {abi_err}"
    );
}

#[test]
fn p001_v03_parse_formats_trivia_stdin_and_json_grammar_lossless() {
    let tmp = TempDir::new().expect("tempdir");
    let proj_dir = tmp.path().join("langv3");
    assert!(run_cli(&["init", &proj_dir.to_string_lossy()], None)
        .status
        .success());

    let grammar_path = proj_dir.join("grammar.at");
    let sample_path = proj_dir.join("samples").join("hello.src");
    let apg_path = tmp.path().join("langv3.apg");
    assert!(run_cli(
        &[
            "compile",
            &grammar_path.to_string_lossy(),
            "-o",
            &apg_path.to_string_lossy()
        ],
        None
    )
    .status
    .success());

    let sexpr_no_triv = run_cli(
        &[
            "parse",
            "--apg",
            &apg_path.to_string_lossy(),
            &sample_path.to_string_lossy(),
            "--format",
            "sexpr",
            "--verify-lossless",
        ],
        None,
    );
    assert!(
        sexpr_no_triv.status.success(),
        "sexpr parse failed: {}",
        String::from_utf8_lossy(&sexpr_no_triv.stderr)
    );
    let sexpr_stdout = String::from_utf8_lossy(&sexpr_no_triv.stdout);
    assert!(!sexpr_stdout.contains("TRIVIA"));
    assert!(sexpr_stdout.contains("(program "));

    let sexpr_triv = run_cli(
        &[
            "parse",
            "--apg",
            &apg_path.to_string_lossy(),
            &sample_path.to_string_lossy(),
            "--format",
            "sexpr",
            "--trivia",
            "--verify-lossless",
        ],
        None,
    );
    assert!(sexpr_triv.status.success());
    assert!(String::from_utf8_lossy(&sexpr_triv.stdout).contains("TRIVIA"));

    let tree = run_cli(
        &[
            "parse",
            "--apg",
            &apg_path.to_string_lossy(),
            &sample_path.to_string_lossy(),
            "--format",
            "tree",
        ],
        None,
    );
    assert!(tree.status.success());
    let tree_stdout = String::from_utf8_lossy(&tree.stdout);
    assert!(
        tree_stdout.contains("program [") && tree_stdout.contains("fn-decl ["),
        "unexpected tree stdout:\n{tree_stdout}"
    );

    let sample_text = fs::read_to_string(&sample_path).expect("read sample");
    let json_stdin = run_cli(
        &[
            "parse",
            "--apg",
            &apg_path.to_string_lossy(),
            "-",
            "--json",
            "--verify-lossless",
        ],
        Some(&sample_text),
    );
    assert!(json_stdin.status.success());
    let json_val: serde_json::Value =
        serde_json::from_slice(&json_stdin.stdout).expect("valid JSON parse result");
    assert_eq!(json_val["lossless_verified"], true);
    assert_eq!(json_val["error_count"], 0);
    assert_eq!(json_val["grammar"], "langv3");

    // T-05: minimal `json` grammar compiled to `.apg` and lossless-parsed.
    let json_grammar_at = tmp.path().join("mini_json.at");
    let json_grammar_src = r#"grammar(name: "mini-json", revision: 1, newline: false) {
        tokens {
            ws(trivia: true) { charset: " \t\r\n" }
            lbrace { literal: "{" }
            rbrace { literal: "}" }
            lbracket { literal: "[" }
            rbracket { literal: "]" }
            colon { literal: ":" }
            comma { literal: "," }
            kw_true { literal: "true" }
            kw_false { literal: "false" }
            kw_null { literal: "null" }
            string { quote: "\"", escape: true }
            number { charset: "0-9", cont: "0-9." }
        }
        rules {
            program { ref(of: "value") }
            value {
                alt { ref(of: "object") }
                alt { ref(of: "array") }
                alt { tok(of: "string") }
                alt { tok(of: "number") }
                alt { tok(of: "kw_true") }
                alt { tok(of: "kw_false") }
                alt { tok(of: "kw_null") }
            }
            object {
                tok(of: "lbrace")
                opt { ref(of: "members") }
                tok(of: "rbrace")
            }
            members {
                ref(of: "pair")
                many { ref(of: "comma-pair") }
            }
            comma-pair {
                tok(of: "comma")
                ref(of: "pair")
            }
            pair {
                tok(of: "string", field: "key")
                tok(of: "colon")
                ref(of: "value", field: "value")
            }
            array {
                tok(of: "lbracket")
                opt { ref(of: "elements") }
                tok(of: "rbracket")
            }
            elements {
                ref(of: "value")
                many { ref(of: "comma-elem") }
            }
            comma-elem {
                tok(of: "comma")
                ref(of: "value")
            }
        }
    }"#;
    fs::write(&json_grammar_at, json_grammar_src).expect("write mini_json.at");
    let json_apg = tmp.path().join("mini_json.apg");
    let compile_mini_json = run_cli(
        &[
            "compile",
            &json_grammar_at.to_string_lossy(),
            "-o",
            &json_apg.to_string_lossy(),
        ],
        None,
    );
    assert!(
        compile_mini_json.status.success(),
        "mini_json compile failed: {}",
        String::from_utf8_lossy(&compile_mini_json.stderr)
    );

    let mini_json_input = r#"{"tool": "auto-parser", "items": [1, 2, true, null]}"#;
    let json_parse = run_cli(
        &[
            "parse",
            "--apg",
            &json_apg.to_string_lossy(),
            "-",
            "--verify-lossless",
            "--json",
        ],
        Some(mini_json_input),
    );
    assert!(
        json_parse.status.success(),
        "mini-json parse failed: {}",
        String::from_utf8_lossy(&json_parse.stderr)
    );
    let mini_json_val: serde_json::Value =
        serde_json::from_slice(&json_parse.stdout).expect("valid mini-json CST JSON");
    assert_eq!(mini_json_val["lossless_verified"], true);
    assert_eq!(mini_json_val["error_count"], 0);
}

#[test]
fn p001_v04_config_countercontrol_incremental_edit_and_outline() {
    let tmp = TempDir::new().expect("tempdir");
    let proj_dir = tmp.path().join("langv4");
    assert!(run_cli(&["init", &proj_dir.to_string_lossy()], None)
        .status
        .success());

    let grammar_path = proj_dir.join("grammar.at");
    let sample_path = proj_dir.join("samples").join("hello.src");
    let apg_path = tmp.path().join("langv4.apg");
    assert!(run_cli(
        &[
            "compile",
            &grammar_path.to_string_lossy(),
            "-o",
            &apg_path.to_string_lossy()
        ],
        None
    )
    .status
    .success());

    // V-04 part 1: config counter-control (swap keyword `fn`->`def` and Pratt `+` vs `*` binding).
    let original_grammar = fs::read_to_string(&grammar_path).expect("read starter grammar");
    let swapped_grammar = original_grammar
        .replace(r#"literal: "fn""#, r#"literal: "def""#)
        .replace(
            "op(binding: 2, assoc: \"left\") { of: \"+\" }",
            "op(binding: 3, assoc: \"left\") { of: \"+\" }",
        )
        .replace(
            "op(binding: 3, assoc: \"left\") { of: \"*\" }",
            "op(binding: 2, assoc: \"left\") { of: \"*\" }",
        );
    assert_ne!(original_grammar, swapped_grammar);

    let swapped_at = tmp.path().join("swapped.at");
    let swapped_apg = tmp.path().join("swapped.apg");
    fs::write(&swapped_at, swapped_grammar).expect("write swapped grammar");
    assert!(run_cli(
        &[
            "compile",
            &swapped_at.to_string_lossy(),
            "-o",
            &swapped_apg.to_string_lossy()
        ],
        None
    )
    .status
    .success());

    let def_code = "def calc() { let out = a + b * c; }\n";
    let parse_orig = run_cli(
        &["parse", "--apg", &apg_path.to_string_lossy(), "-", "--json"],
        Some(def_code),
    );
    let parse_swap = run_cli(
        &[
            "parse",
            "--apg",
            &swapped_apg.to_string_lossy(),
            "-",
            "--json",
        ],
        Some(def_code),
    );
    let json_orig: serde_json::Value = serde_json::from_slice(&parse_orig.stdout).expect("orig");
    let json_swap: serde_json::Value = serde_json::from_slice(&parse_swap.stdout).expect("swap");
    assert!(
        json_orig["error_count"].as_u64().unwrap_or(0) > 0,
        "original `fn` grammar should reject `def`"
    );
    assert_eq!(
        json_swap["error_count"], 0,
        "swapped `def` grammar should accept `def` cleanly: {}",
        String::from_utf8_lossy(&parse_swap.stdout)
    );
    assert_ne!(json_orig["tree"], json_swap["tree"]);

    // Verify swapped Pratt binding changes expression grouping even with identical declaration keyword!
    let orig_expr = "let out = a + b * c;\n";
    let expr_a: serde_json::Value = serde_json::from_slice(
        &run_cli(
            &["parse", "--apg", &apg_path.to_string_lossy(), "-", "--json"],
            Some(orig_expr),
        )
        .stdout,
    )
    .expect("expr A");
    let expr_b: serde_json::Value = serde_json::from_slice(
        &run_cli(
            &[
                "parse",
                "--apg",
                &swapped_apg.to_string_lossy(),
                "-",
                "--json",
            ],
            Some(orig_expr),
        )
        .stdout,
    )
    .expect("expr B");
    assert_eq!(expr_a["error_count"], 0);
    assert_eq!(expr_b["error_count"], 0);
    assert_ne!(
        expr_a["tree"], expr_b["tree"],
        "swapping Pratt precedence must alter parsed expression CST"
    );

    // V-04 part 2: `--edit` incremental parse equals fresh parse and reports offsets/reuse stats.
    let sample_text = fs::read_to_string(&sample_path).expect("read sample");
    let start = sample_text.find("alpha").expect("alpha present");
    let end = start + "alpha".len();
    let edit_arg = format!("{start}:{end}=omega");

    let edited_parse = run_cli(
        &[
            "parse",
            "--apg",
            &apg_path.to_string_lossy(),
            &sample_path.to_string_lossy(),
            "--edit",
            &edit_arg,
            "--verify-lossless",
            "--json",
        ],
        None,
    );
    assert!(
        edited_parse.status.success(),
        "incremental edit parse failed: {}",
        String::from_utf8_lossy(&edited_parse.stderr)
    );
    let parse_json: serde_json::Value =
        serde_json::from_slice(&edited_parse.stdout).expect("parse json");
    assert_eq!(parse_json["lossless_verified"], true);
    assert_eq!(parse_json["error_count"], 0);
    assert_eq!(parse_json["incremental"]["verified_eq_fresh"], true);
    assert_eq!(parse_json["incremental"]["applied_edits"][0]["start"], start as u64);
    assert_eq!(parse_json["incremental"]["applied_edits"][0]["end"], end as u64);
    assert!(parse_json["incremental"]["reused_decls"].is_number());
    assert!(parse_json["incremental"]["reparsed_decls"].is_number());
    assert!(parse_json["incremental"]["rescan_bytes"].is_number());

    let mut fresh_text = sample_text.clone();
    fresh_text.replace_range(start..end, "omega");
    let fresh_parse: serde_json::Value = serde_json::from_slice(
        &run_cli(
            &[
                "parse",
                "--apg",
                &apg_path.to_string_lossy(),
                "-",
                "--verify-lossless",
                "--json",
            ],
            Some(&fresh_text),
        )
        .stdout,
    )
    .expect("fresh edited parse json");
    assert_eq!(
        parse_json["tree"], fresh_parse["tree"],
        "incremental CST JSON must equal fresh parse CST JSON"
    );

    let outline = run_cli(
        &[
            "outline",
            "--apg",
            &apg_path.to_string_lossy(),
            &sample_path.to_string_lossy(),
            "--edit",
            &edit_arg,
            "--json",
        ],
        None,
    );
    assert!(
        outline.status.success(),
        "outline failed: {}",
        String::from_utf8_lossy(&outline.stderr)
    );
    let outline_json: serde_json::Value =
        serde_json::from_slice(&outline.stdout).expect("outline json");
    let names: Vec<&str> = outline_json["items"]
        .as_array()
        .expect("items array")
        .iter()
        .filter_map(|item| item["name"].as_str())
        .collect();
    assert!(names.contains(&"omega"), "outline missing `omega`: {names:?}");
    assert!(names.contains(&"beta"), "outline missing `beta`: {names:?}");

    // T-05: interface-mini style grammar outline verification (self-contained fixture).
    let iface_at = tmp.path().join("interface_mini.at");
    fs::write(
        &iface_at,
        r#"grammar(name: "interface-mini", revision: 1, newline: false, stmt-end: ["semi"], sync: ["semi"]) {
            tokens {
                ws(trivia: true) { charset: " \t\r\n" }
                api { literal: "api" }
                note { literal: "note" }
                ident { charset: "a-zA-Z_", cont: "a-zA-Z0-9_" }
                lparen { literal: "(" }
                rparen { literal: ")" }
                semi { literal: ";" }
            }
            rules {
                program { list { ref(of: "decl") } }
                decl(recover: true) {
                    alt { ref(of: "api-decl") }
                    alt { ref(of: "note-decl") }
                }
                api-decl {
                    tok(of: "api", field: "kw")
                    tok(of: "ident", field: "name")
                    tok(of: "lparen")
                    opt { tok(of: "ident", field: "params") }
                    tok(of: "rparen")
                }
                note-decl {
                    tok(of: "note", field: "kw")
                    tok(of: "ident", field: "name")
                }
            }
            outline {
                decl-rule: "decl"
                name-field: "name"
                params-field: "params"
            }
        }"#,
    )
    .expect("write interface_mini.at");
    let iface_apg = tmp.path().join("interface_mini.apg");
    assert!(run_cli(
        &[
            "compile",
            &iface_at.to_string_lossy(),
            "-o",
            &iface_apg.to_string_lossy(),
        ],
        None
    )
    .status
    .success());
    let iface_outline = run_cli(
        &["outline", "--apg", &iface_apg.to_string_lossy(), "-", "--json"],
        Some("api greet(user); note intro;"),
    );
    assert!(iface_outline.status.success());
    let iface_val: serde_json::Value =
        serde_json::from_slice(&iface_outline.stdout).expect("iface outline json");
    let iface_names: Vec<&str> = iface_val["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|i| i["name"].as_str())
        .collect();
    assert_eq!(iface_names, vec!["greet", "intro"]);
}

#[test]
fn p001_v05_error_recovery_lossless_outline_and_clean_artifacts() {
    let tmp = TempDir::new().expect("tempdir");
    let proj_dir = tmp.path().join("clean");
    assert!(run_cli(&["init", &proj_dir.to_string_lossy()], None)
        .status
        .success());

    let out_dir = tmp.path().join("artifacts");
    fs::create_dir_all(&out_dir).expect("create out dir");
    let out_file = out_dir.join("clean.apg");

    let compile = Command::new(bin_path())
        .current_dir(&out_dir)
        .args([
            "compile",
            &proj_dir.join("grammar.at").to_string_lossy(),
            "-o",
            &out_file.to_string_lossy(),
        ])
        .output()
        .expect("run compile");
    assert!(compile.status.success());

    let entries: Vec<String> = fs::read_dir(&out_dir)
        .expect("read out_dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(entries, vec!["clean.apg".to_string()]);

    // V-05: incomplete / broken syntax still reconstructs losslessly, marks Error/Missing nodes,
    // and extracts surviving declarations via `outline`.
    let broken_src = "fn broken(x { let bad = 1 + ;\nfn survivor(a) { let ok = 1; }\n";
    let bad_parse = run_cli(
        &[
            "parse",
            "--apg",
            &out_file.to_string_lossy(),
            "-",
            "--verify-lossless",
            "--json",
        ],
        Some(broken_src),
    );
    assert!(
        bad_parse.status.success(),
        "lossless parse of broken input failed: {}",
        String::from_utf8_lossy(&bad_parse.stderr)
    );
    let bad_json: serde_json::Value =
        serde_json::from_slice(&bad_parse.stdout).expect("valid JSON on error recovery");
    assert_eq!(bad_json["lossless_verified"], true);
    assert!(
        bad_json["error_count"].as_u64().unwrap_or(0) > 0,
        "broken source must report diagnostics"
    );
    assert!(
        tree_has_error_or_missing(&bad_json["tree"]),
        "recovered CST must contain ERROR or MISSING node: {}",
        bad_json["tree"]
    );

    let bad_outline = run_cli(
        &["outline", "--apg", &out_file.to_string_lossy(), "-", "--json"],
        Some(broken_src),
    );
    assert!(
        bad_outline.status.success(),
        "outline failed on malformed input: {}",
        String::from_utf8_lossy(&bad_outline.stderr)
    );
    let outline_json: serde_json::Value =
        serde_json::from_slice(&bad_outline.stdout).expect("outline json on malformed input");
    let names: Vec<&str> = outline_json["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|i| i["name"].as_str())
        .collect();
    assert!(
        names.contains(&"survivor"),
        "outline should recover surviving declaration `survivor`, got: {names:?}"
    );
}
