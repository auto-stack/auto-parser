use std::fs;
use std::path::{Path, PathBuf};

use ace_syntax_runtime::program::GrammarProgram;
use serde::Serialize;

use crate::error::{DialectError, Result};
use crate::oracle::{normalize_trap_name, run_differential_oracle, DiffOracleReport};
use crate::pipeline::{lower_to_hir, run_av};
use crate::schema::DialectProgram;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExpectedOutcome {
    Value(i32),
    Trap(String),
    Error {
        stage: String,
        code: Option<String>,
        line: Option<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialectTestCase {
    pub title: String,
    pub source: String,
    pub expected: ExpectedOutcome,
    pub entry: Option<String>,
    pub diff: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DialectCaseReport {
    pub file: String,
    pub title: String,
    pub passed: bool,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<DiffOracleReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DialectTestSummary {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub diff_checked: usize,
    pub cases: Vec<DialectCaseReport>,
}

/// Parse a declarative `.dtest` corpus file containing `=== / ---` test cases.
pub fn parse_dialect_corpus(raw: &str, path_hint: &str) -> Result<Vec<DialectTestCase>> {
    let normalized = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    let mut i = 0usize;
    let mut cases = Vec::new();

    while i < lines.len() {
        while i < lines.len() && lines[i].trim().is_empty() {
            i += 1;
        }
        if i >= lines.len() {
            break;
        }
        if !is_eq_banner(lines[i]) {
            return Err(DialectError::Emit(format!(
                "{path_hint}:{}: expected `===` test header banner",
                i + 1
            )));
        }
        i += 1;
        let mut title_lines = Vec::new();
        while i < lines.len() && !is_eq_banner(lines[i]) {
            title_lines.push(lines[i].trim());
            i += 1;
        }
        if i >= lines.len() {
            return Err(DialectError::Emit(format!(
                "{path_hint}: unterminated `===` test title"
            )));
        }
        let title = title_lines.join(" ").trim().to_string();
        if title.is_empty() {
            return Err(DialectError::Emit(format!(
                "{path_hint}:{}: empty test case title",
                i + 1
            )));
        }
        i += 1; // skip closing `===`

        let mut src_lines = Vec::new();
        while i < lines.len() && lines[i].trim() != "---" {
            src_lines.push(lines[i]);
            i += 1;
        }
        if i >= lines.len() {
            return Err(DialectError::Emit(format!(
                "{path_hint}: case `{title}` missing `---` expectation separator"
            )));
        }
        i += 1; // skip `---`

        let mut exp_lines = Vec::new();
        while i < lines.len() && !is_eq_banner(lines[i]) {
            let trimmed = lines[i].trim();
            if !trimmed.is_empty() {
                exp_lines.push(trimmed);
            }
            i += 1;
        }

        let (expected, entry, diff) = parse_directives(&exp_lines, &title, path_hint)?;
        let mut source = src_lines.join("\n");
        if !source.ends_with('\n') {
            source.push('\n');
        }
        cases.push(DialectTestCase {
            title,
            source,
            expected,
            entry,
            diff,
        });
    }

    if cases.is_empty() {
        return Err(DialectError::Emit(format!(
            "{path_hint}: no test cases found in `.dtest` file"
        )));
    }
    Ok(cases)
}

fn parse_directives(
    lines: &[&str],
    title: &str,
    path_hint: &str,
) -> Result<(ExpectedOutcome, Option<String>, bool)> {
    let mut expect_raw: Option<&str> = None;
    let mut code: Option<String> = None;
    let mut line: Option<u64> = None;
    let mut entry: Option<String> = None;
    let mut diff = false;

    for raw in lines {
        let Some((k, v)) = raw.split_once(':') else {
            return Err(DialectError::Emit(format!(
                "{path_hint} ({title}): invalid directive `{raw}` (expected `key: value`)"
            )));
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "expect" => expect_raw = Some(val),
            "code" => code = Some(val.to_string()),
            "line" => {
                let parsed = val.parse::<u64>().map_err(|e| {
                    DialectError::Emit(format!(
                        "{path_hint} ({title}): invalid `line: {val}`: {e}"
                    ))
                })?;
                line = Some(parsed);
            }
            "entry" => entry = Some(val.to_string()),
            "diff" => {
                diff = match val {
                    "true" => true,
                    "false" => false,
                    _ => {
                        return Err(DialectError::Emit(format!(
                            "{path_hint} ({title}): `diff:` must be `true` or `false`, got `{val}`"
                        )));
                    }
                };
            }
            other => {
                return Err(DialectError::Emit(format!(
                    "{path_hint} ({title}): unknown `.dtest` directive `{other}`"
                )));
            }
        }
    }

    let Some(exp) = expect_raw else {
        return Err(DialectError::Emit(format!(
            "{path_hint} ({title}): missing required `expect:` directive"
        )));
    };
    let mut parts = exp.split_whitespace();
    let kind = parts.next().unwrap_or("");
    let arg = parts.next().unwrap_or("");
    if parts.next().is_some() || arg.is_empty() {
        return Err(DialectError::Emit(format!(
            "{path_hint} ({title}): malformed `expect: {exp}` (expected `<value|trap|error> <arg>`)"
        )));
    }

    let expected = match kind {
        "value" => {
            let v = arg.parse::<i32>().map_err(|e| {
                DialectError::Emit(format!(
                    "{path_hint} ({title}): invalid i32 in `expect: value {arg}`: {e}"
                ))
            })?;
            ExpectedOutcome::Value(v)
        }
        "trap" => ExpectedOutcome::Trap(normalize_trap_name(arg)),
        "error" => match arg {
            "schema" | "syntax" | "project" | "hir" => ExpectedOutcome::Error {
                stage: arg.to_string(),
                code,
                line,
            },
            other => {
                return Err(DialectError::Emit(format!(
                    "{path_hint} ({title}): unknown error stage `{other}` (expected `schema|syntax|project|hir`)"
                )));
            }
        },
        other => {
            return Err(DialectError::Emit(format!(
                "{path_hint} ({title}): unknown expectation kind `{other}` (expected `value|trap|error`)"
            )));
        }
    };

    Ok((expected, entry, diff))
}

fn is_eq_banner(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 3 && t.bytes().all(|b| b == b'=')
}

/// Execute all cases inside a single `.dtest` file.
pub fn run_dialect_test_file(
    dtest_path: &Path,
    grammar: &GrammarProgram,
    dialect: &DialectProgram,
    force_diff: bool,
    require_c: bool,
) -> Result<DialectTestSummary> {
    let raw = fs::read_to_string(dtest_path)
        .map_err(|e| DialectError::io(dtest_path.display().to_string(), e))?;
    let file_label = dtest_path.display().to_string();
    let cases = parse_dialect_corpus(&raw, &file_label)?;

    let mut reports = Vec::with_capacity(cases.len());
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut diff_checked = 0usize;

    for (idx, case) in cases.iter().enumerate() {
        let mod_name = format!("dtest_{}_{}", grammar.name, idx);
        let report = evaluate_case(
            &file_label,
            case,
            grammar,
            dialect,
            &mod_name,
            force_diff,
            require_c,
        );
        if report.diff.is_some() {
            diff_checked += 1;
        }
        if report.passed {
            passed += 1;
        } else {
            failed += 1;
        }
        reports.push(report);
    }

    Ok(DialectTestSummary {
        total: reports.len(),
        passed,
        failed,
        diff_checked,
        cases: reports,
    })
}

/// Execute one `.dtest` file or recursively discover sorted `*.dtest` files in a directory.
pub fn run_dialect_test_path(
    target_path: &Path,
    grammar: &GrammarProgram,
    dialect: &DialectProgram,
    force_diff: bool,
    require_c: bool,
) -> Result<DialectTestSummary> {
    let files = collect_dtest_files(target_path)?;
    let mut all_cases = Vec::new();
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut diff_checked = 0usize;

    for file in files {
        let sub = run_dialect_test_file(&file, grammar, dialect, force_diff, require_c)?;
        passed += sub.passed;
        failed += sub.failed;
        diff_checked += sub.diff_checked;
        all_cases.extend(sub.cases);
    }

    Ok(DialectTestSummary {
        total: all_cases.len(),
        passed,
        failed,
        diff_checked,
        cases: all_cases,
    })
}

fn collect_dtest_files(path: &Path) -> Result<Vec<PathBuf>> {
    if path.is_file() {
        return Ok(vec![path.to_path_buf()]);
    }
    if !path.is_dir() {
        return Err(DialectError::Emit(format!(
            "dialect test path `{}` does not exist",
            path.display()
        )));
    }
    let mut out = Vec::new();
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries =
            fs::read_dir(&dir).map_err(|e| DialectError::io(dir.display().to_string(), e))?;
        for entry in entries {
            let entry = entry.map_err(|e| DialectError::io(dir.display().to_string(), e))?;
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("dtest"))
            {
                out.push(p);
            }
        }
    }
    out.sort();
    if out.is_empty() {
        return Err(DialectError::Emit(format!(
            "no `.dtest` files found under `{}`",
            path.display()
        )));
    }
    Ok(out)
}

fn evaluate_case(
    file: &str,
    case: &DialectTestCase,
    grammar: &GrammarProgram,
    dialect: &DialectProgram,
    module_path: &str,
    force_diff: bool,
    require_c: bool,
) -> DialectCaseReport {
    let entry_override = case.entry.as_deref();
    match &case.expected {
        ExpectedOutcome::Value(want) => {
            if force_diff || case.diff {
                match run_differential_oracle(
                    grammar,
                    dialect,
                    &case.source,
                    module_path,
                    entry_override,
                    require_c,
                ) {
                    Ok(diff) => {
                        let ok = diff.matched && diff.av.value_i32 == Some(*want);
                        let detail = if ok {
                            format!(
                                "diff ok: AV==Rust{} == value:{}",
                                diff.c_compiler
                                    .as_deref()
                                    .map(|c| format!("=={c}"))
                                    .unwrap_or_default(),
                                want
                            )
                        } else if !diff.matched {
                            format!(
                                "backend mismatch: {}",
                                diff.mismatch_reason.as_deref().unwrap_or("unknown")
                            )
                        } else {
                            format!("expected value:{want}, got {}", diff.av.raw_output)
                        };
                        DialectCaseReport {
                            file: file.to_string(),
                            title: case.title.clone(),
                            passed: ok,
                            detail,
                            diff: Some(diff),
                        }
                    }
                    Err(e) => DialectCaseReport {
                        file: file.to_string(),
                        title: case.title.clone(),
                        passed: false,
                        detail: format!("differential run failed: {e}"),
                        diff: None,
                    },
                }
            } else {
                match run_av(
                    grammar,
                    dialect,
                    &case.source,
                    module_path,
                    entry_override,
                    None,
                ) {
                    Ok(av) => {
                        let ok = av.status == "ok" && av.value_i32 == Some(*want);
                        DialectCaseReport {
                            file: file.to_string(),
                            title: case.title.clone(),
                            passed: ok,
                            detail: if ok {
                                format!("av ok: value:{want}")
                            } else {
                                format!(
                                    "expected value:{want}, got status={} value={:?} trap={:?}",
                                    av.status, av.value_i32, av.trap
                                )
                            },
                            diff: None,
                        }
                    }
                    Err(e) => DialectCaseReport {
                        file: file.to_string(),
                        title: case.title.clone(),
                        passed: false,
                        detail: format!("AV execution failed: {e}"),
                        diff: None,
                    },
                }
            }
        }
        ExpectedOutcome::Trap(want_trap) => {
            if force_diff || case.diff {
                match run_differential_oracle(
                    grammar,
                    dialect,
                    &case.source,
                    module_path,
                    entry_override,
                    require_c,
                ) {
                    Ok(diff) => {
                        let ok = diff.matched
                            && diff.av.status == "trap"
                            && diff.av.trap.as_deref() == Some(want_trap.as_str());
                        DialectCaseReport {
                            file: file.to_string(),
                            title: case.title.clone(),
                            passed: ok,
                            detail: if ok {
                                format!("diff ok: trap:{want_trap}")
                            } else {
                                format!(
                                    "expected trap:{want_trap}, got av={} rust={} c={:?}",
                                    diff.av.raw_output,
                                    diff.rust.raw_output,
                                    diff.c.as_ref().map(|o| o.raw_output.as_str())
                                )
                            },
                            diff: Some(diff),
                        }
                    }
                    Err(e) => DialectCaseReport {
                        file: file.to_string(),
                        title: case.title.clone(),
                        passed: false,
                        detail: format!("differential trap check failed: {e}"),
                        diff: None,
                    },
                }
            } else {
                match run_av(
                    grammar,
                    dialect,
                    &case.source,
                    module_path,
                    entry_override,
                    None,
                ) {
                    Ok(av) => {
                        let got = av.trap.as_deref().map(normalize_trap_name);
                        let ok = av.status == "trap" && got.as_deref() == Some(want_trap.as_str());
                        DialectCaseReport {
                            file: file.to_string(),
                            title: case.title.clone(),
                            passed: ok,
                            detail: if ok {
                                format!("av ok: trap:{want_trap}")
                            } else {
                                format!("expected trap:{want_trap}, got status={} trap={got:?}", av.status)
                            },
                            diff: None,
                        }
                    }
                    Err(e) => DialectCaseReport {
                        file: file.to_string(),
                        title: case.title.clone(),
                        passed: false,
                        detail: format!("AV trap run failed: {e}"),
                        diff: None,
                    },
                }
            }
        }
        ExpectedOutcome::Error {
            stage: want_stage,
            code: want_code,
            line: want_line,
        } => match lower_to_hir(grammar, dialect, &case.source, module_path) {
            Ok(_) => DialectCaseReport {
                file: file.to_string(),
                title: case.title.clone(),
                passed: false,
                detail: format!("expected error at stage `{want_stage}`, but lowered and verified cleanly"),
                diff: None,
            },
            Err(err) => {
                let actual_stage = match &err {
                    DialectError::Schema(_) => "schema",
                    DialectError::Syntax(_) => "syntax",
                    DialectError::Project(_) => "project",
                    DialectError::Hir(_) => "hir",
                    DialectError::Lower(_) => "lower",
                    DialectError::Av(_) => "av",
                    DialectError::Emit(_) => "emit",
                    DialectError::Core(_) => "syntax",
                    DialectError::Io { .. } => "io",
                };
                let diags = err.diagnostics();
                let stage_ok = actual_stage == want_stage;
                let code_ok = want_code
                    .as_ref()
                    .is_none_or(|c| diags.iter().any(|d| d.code == *c));
                let line_ok = want_line
                    .is_none_or(|l| diags.iter().any(|d| d.line == Some(l)));
                let ok = stage_ok && code_ok && line_ok;
                DialectCaseReport {
                    file: file.to_string(),
                    title: case.title.clone(),
                    passed: ok,
                    detail: if ok {
                        format!("error matched stage={actual_stage}")
                    } else {
                        format!(
                            "expected stage={want_stage} code={want_code:?} line={want_line:?}, got stage={actual_stage} diags={diags:?}"
                        )
                    },
                    diff: None,
                }
            }
        },
    }
}
