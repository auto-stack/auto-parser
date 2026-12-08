use std::fs;
use std::path::{Path, PathBuf};

use ace_syntax_runtime::cst::FLAG_ERROR;
use ace_syntax_runtime::cst::FLAG_MISSING;
use ace_syntax_runtime::program::GrammarProgram;
use serde::Serialize;

use crate::apg::ApgArtifact;
use crate::compile_grammar;
use crate::error::{CoreError, Result};
use crate::format::{format_sexpr_diff, normalize_sexpr, render_structural_sexpr};
use crate::session::{ParserSession, TextEditSpec};

/// Header format remembered so `--update` preserves original file style cleanly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeaderStyle {
    /// Tree-sitter 3-line block: `======\n<title>\n======`
    ThreeLine(String),
    /// Single-line banner: `=== <title> ===`
    SingleLine(String),
}

/// Single test case parsed from a `corpus/*.txt` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorpusCase {
    pub title: String,
    pub header_style: HeaderStyle,
    pub source: String,
    pub expected_sexpr: String,
    pub expect_error: bool,
    pub expected_outline: Option<Vec<String>>,
    pub edits: Vec<TextEditSpec>,
    pub expected_after_sexpr: Option<String>,
}

/// Parsed corpus file preserving original case sequence and trailing newline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorpusFile {
    pub cases: Vec<CorpusCase>,
}

/// Execution outcome for one corpus test case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CaseOutcome {
    pub title: String,
    pub passed: bool,
    pub updated: bool,
    pub lossless_verified: bool,
    pub eq_fresh_verified: bool,
    pub error_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
}

/// Execution report for a single `.txt` corpus file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileRunReport {
    pub file: String,
    pub passed: usize,
    pub failed: usize,
    pub updated: usize,
    pub cases: Vec<CaseOutcome>,
}

/// Execution report for one language pack directory (one `grammar.at`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PackRunReport {
    pub grammar_name: String,
    pub root_path: String,
    pub passed: usize,
    pub failed: usize,
    pub updated: usize,
    pub files: Vec<FileRunReport>,
}

/// Aggregated report across all discovered packs/files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CorpusRunSummary {
    pub total_packs: usize,
    pub total_cases: usize,
    pub passed: usize,
    pub failed: usize,
    pub updated: usize,
    pub packs: Vec<PackRunReport>,
}

fn is_equals_banner(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 3 && t.bytes().all(|b| b == b'=')
}

fn is_dash_separator(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 3 && t.bytes().all(|b| b == b'-')
}

fn parse_single_line_header(line: &str) -> Option<String> {
    let t = line.trim();
    if !t.starts_with("===") {
        return None;
    }
    let inner = t.trim_start_matches('=');
    let inner = inner.trim_end_matches('=').trim();
    if inner.is_empty() || !t.ends_with("===") {
        return None;
    }
    // Distinguish `=== outline`, `=== expect-error`, `=== after`, `=== edit ...`
    // which start with `=== ` and do not close with `===`.
    Some(inner.to_string())
}

fn detect_case_header(lines: &[&str], idx: usize) -> Option<(String, HeaderStyle, usize)> {
    let line = lines[idx];
    if is_equals_banner(line) && idx + 2 < lines.len() && is_equals_banner(lines[idx + 2]) {
        let title = lines[idx + 1].trim().to_string();
        let banner = line.trim().to_string();
        if !title.is_empty() {
            return Some((title, HeaderStyle::ThreeLine(banner), idx + 3));
        }
    }
    if let Some(title) = parse_single_line_header(line) {
        return Some((title, HeaderStyle::SingleLine(line.trim().to_string()), idx + 1));
    }
    None
}

/// Parses a declarative corpus file into structured test cases.
pub fn parse_corpus(raw: &str) -> Result<CorpusFile> {
    let normalized = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    let mut i = 0usize;
    let mut cases = Vec::new();

    while i < lines.len() {
        if lines[i].trim().is_empty() {
            i += 1;
            continue;
        }
        let Some((title, header_style, mut cursor)) = detect_case_header(&lines, i) else {
            return Err(CoreError::InvalidInput(format!(
                "corpus parse error at line {}: expected test case header (`=== Title ===` or 3-line `===` banner), got `{}`",
                i + 1,
                lines[i]
            )));
        };

        // Collect source lines verbatim until `---`.
        let mut src_lines = Vec::new();
        let mut found_sep = false;
        while cursor < lines.len() {
            if is_dash_separator(lines[cursor]) {
                found_sep = true;
                cursor += 1;
                break;
            }
            src_lines.push(lines[cursor]);
            cursor += 1;
        }
        if !found_sep {
            return Err(CoreError::InvalidInput(format!(
                "corpus case `{title}` is missing `---` separator"
            )));
        }
        // Trim only trailing single blank padding lines right after header / before `---`?
        // Keep exact source lines joined with `\n`, preserving meaningful indentation/newlines.
        // Drop a trailing empty line only if empty and preserve exact content otherwise.
        let source = src_lines.join("\n") + "\n";

        // Collect expected S-expr and optional `=== ...` post-directives until next header or EOF.
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum PostSection {
            Sexpr,
            Outline,
            After,
        }
        let mut section = PostSection::Sexpr;
        let mut sexpr_lines: Vec<&str> = Vec::new();
        let mut expect_error = false;
        let mut expected_outline: Option<Vec<String>> = None;
        let mut edits: Vec<TextEditSpec> = Vec::new();
        let mut after_lines: Vec<&str> = Vec::new();
        let mut has_after = false;

        while cursor < lines.len() {
            if detect_case_header(&lines, cursor).is_some() {
                break;
            }
            let trimmed = lines[cursor].trim();
            if trimmed == "=== expect-error" {
                expect_error = true;
                cursor += 1;
                continue;
            }
            if trimmed == "=== outline" {
                section = PostSection::Outline;
                expected_outline.get_or_insert_with(Vec::new);
                cursor += 1;
                continue;
            }
            if trimmed == "=== after" {
                section = PostSection::After;
                has_after = true;
                cursor += 1;
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("=== edit ") {
                let spec = TextEditSpec::parse(rest.trim())?;
                edits.push(spec);
                cursor += 1;
                continue;
            }

            match section {
                PostSection::Sexpr => sexpr_lines.push(lines[cursor]),
                PostSection::Outline => {
                    if !trimmed.is_empty() {
                        expected_outline
                            .get_or_insert_with(Vec::new)
                            .push(trimmed.to_string());
                    }
                }
                PostSection::After => after_lines.push(lines[cursor]),
            }
            cursor += 1;
        }

        let expected_sexpr = sexpr_lines.join("\n").trim().to_string();
        if expected_sexpr.is_empty() {
            return Err(CoreError::InvalidInput(format!(
                "corpus case `{title}` has empty expected S-expression"
            )));
        }
        let expected_after_sexpr = if has_after {
            Some(after_lines.join("\n").trim().to_string())
        } else {
            None
        };

        cases.push(CorpusCase {
            title,
            header_style,
            source,
            expected_sexpr,
            expect_error,
            expected_outline,
            edits,
            expected_after_sexpr,
        });
        i = cursor;
    }

    if cases.is_empty() {
        return Err(CoreError::InvalidInput(
            "corpus file contains no test cases".into(),
        ));
    }

    Ok(CorpusFile { cases })
}

/// Renders a `CorpusFile` back into canonical `.txt` format (used by `--update`).
pub fn format_corpus(file: &CorpusFile) -> String {
    let mut out = String::new();
    for (idx, case) in file.cases.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        match &case.header_style {
            HeaderStyle::ThreeLine(banner) => {
                out.push_str(banner);
                out.push('\n');
                out.push_str(&case.title);
                out.push('\n');
                out.push_str(banner);
                out.push('\n');
            }
            HeaderStyle::SingleLine(raw_banner) => {
                out.push_str(raw_banner);
                out.push('\n');
            }
        }
        out.push_str(&case.source);
        if !case.source.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("---\n");
        if case.expect_error {
            out.push_str("=== expect-error\n");
        }
        out.push_str(case.expected_sexpr.trim());
        out.push('\n');
        if let Some(items) = &case.expected_outline {
            out.push_str("=== outline\n");
            for item in items {
                out.push_str(item);
                out.push('\n');
            }
        }
        for edit in &case.edits {
            out.push_str(&format!(
                "=== edit {}:{}= {}\n",
                edit.start, edit.end, ""
            )
            .replace("= \n", &format!("={}\n", edit.insert)));
        }
        if let Some(after) = &case.expected_after_sexpr {
            out.push_str("=== after\n");
            out.push_str(after.trim());
            out.push('\n');
        }
    }
    out
}

fn tree_contains_error_or_missing(tree: &ace_syntax_runtime::cst::CstTree) -> bool {
    let mut stack = vec![tree.root];
    while let Some(id) = stack.pop() {
        let nd = tree.node(id);
        if nd.flags & (FLAG_ERROR | FLAG_MISSING) != 0 {
            return true;
        }
        tree.for_each_child(id, |c, _| stack.push(c));
    }
    false
}

fn outline_item_matches(expected: &str, entry: &crate::session::OutlineEntry) -> bool {
    if expected.contains('(') {
        let formatted = match &entry.params_text {
            Some(p) if !p.is_empty() => format!("{}({p})", entry.name),
            _ => entry.name.clone(),
        };
        formatted == expected
    } else {
        entry.name == expected
    }
}

/// Runs all (or filtered) test cases in a single `corpus/*.txt` file.
pub fn run_corpus_file(
    program: &GrammarProgram,
    path: &Path,
    filter: Option<&str>,
    update: bool,
) -> Result<FileRunReport> {
    let raw = fs::read_to_string(path).map_err(|e| CoreError::io(path.display().to_string(), e))?;
    let mut corpus = parse_corpus(&raw)?;
    let mut outcomes = Vec::new();
    let mut file_dirty = false;
    let mut passed_count = 0usize;
    let mut failed_count = 0usize;
    let mut updated_count = 0usize;

    for case in &mut corpus.cases {
        if let Some(pat) = filter {
            if !case.title.contains(pat) {
                continue;
            }
        }

        let outcome = execute_case(program, case, update);
        if outcome.updated {
            file_dirty = true;
            updated_count += 1;
        }
        if outcome.passed {
            passed_count += 1;
        } else {
            failed_count += 1;
        }
        outcomes.push(outcome);
    }

    if update && file_dirty {
        let updated_raw = format_corpus(&corpus);
        fs::write(path, updated_raw).map_err(|e| CoreError::io(path.display().to_string(), e))?;
    }

    Ok(FileRunReport {
        file: path.display().to_string(),
        passed: passed_count,
        failed: failed_count,
        updated: updated_count,
        cases: outcomes,
    })
}

fn execute_case(program: &GrammarProgram, case: &mut CorpusCase, update: bool) -> CaseOutcome {
    let mut session = match ParserSession::new(program.clone(), &case.source) {
        Ok(s) => s,
        Err(err) => {
            return CaseOutcome {
                title: case.title.clone(),
                passed: false,
                updated: false,
                lossless_verified: false,
                eq_fresh_verified: false,
                error_count: 1,
                message: Some(err.to_string()),
                diff: None,
            };
        }
    };

    if let Err(err) = session.verify_lossless() {
        return CaseOutcome {
            title: case.title.clone(),
            passed: false,
            updated: false,
            lossless_verified: false,
            eq_fresh_verified: false,
            error_count: session.diagnostics().len(),
            message: Some(format!("lossless verification failed: {err}")),
            diff: None,
        };
    }

    let error_count = session.diagnostics().len();
    let has_error_node = tree_contains_error_or_missing(&session.output().tree);
    let expected_has_error = case.expect_error
        || case.expected_sexpr.contains("ERROR")
        || case.expected_sexpr.contains("MISSING");

    if expected_has_error {
        if error_count == 0 && !has_error_node {
            return CaseOutcome {
                title: case.title.clone(),
                passed: false,
                updated: false,
                lossless_verified: true,
                eq_fresh_verified: true,
                error_count,
                message: Some("expected syntax/error-recovery error, but source parsed with 0 errors".into()),
                diff: None,
            };
        }
    } else if error_count > 0 || has_error_node {
        let diags: Vec<String> = session
            .diagnostics()
            .into_iter()
            .map(|d| d.message)
            .collect();
        return CaseOutcome {
            title: case.title.clone(),
            passed: false,
            updated: false,
            lossless_verified: true,
            eq_fresh_verified: true,
            error_count,
            message: Some(format!(
                "unexpected parse error(s): {}",
                if diags.is_empty() {
                    "CST contains ERROR/MISSING node".to_string()
                } else {
                    diags.join("; ")
                }
            )),
            diff: Some(render_structural_sexpr(
                session.program(),
                &session.output().tree,
                false,
            )),
        };
    }

    let actual_sexpr = render_structural_sexpr(session.program(), &session.output().tree, false);
    let mut updated = false;

    let sexpr_matches = match (
        normalize_sexpr(&case.expected_sexpr),
        normalize_sexpr(&actual_sexpr),
    ) {
        (Ok(exp_toks), Ok(act_toks)) => exp_toks == act_toks,
        (Err(e), _) if !update => {
            return CaseOutcome {
                title: case.title.clone(),
                passed: false,
                updated: false,
                lossless_verified: true,
                eq_fresh_verified: true,
                error_count,
                message: Some(e.to_string()),
                diff: None,
            };
        }
        _ => false,
    };

    if !sexpr_matches {
        if update {
            case.expected_sexpr = actual_sexpr.clone();
            updated = true;
        } else {
            let diff = format_sexpr_diff(&case.expected_sexpr, &actual_sexpr);
            return CaseOutcome {
                title: case.title.clone(),
                passed: false,
                updated: false,
                lossless_verified: true,
                eq_fresh_verified: true,
                error_count,
                message: Some("CST S-expression mismatch".into()),
                diff: Some(diff),
            };
        }
    }

    if let Some(expected_outline) = &case.expected_outline {
        let actual_outline = match session.outline() {
            Ok(items) => items,
            Err(err) => {
                return CaseOutcome {
                    title: case.title.clone(),
                    passed: false,
                    updated,
                    lossless_verified: true,
                    eq_fresh_verified: true,
                    error_count,
                    message: Some(format!("outline extraction failed: {err}")),
                    diff: None,
                };
            }
        };
        let actual_labels: Vec<String> = actual_outline
            .iter()
            .map(|e| match &e.params_text {
                Some(p) if !p.is_empty() => format!("{}({p})", e.name),
                _ => e.name.clone(),
            })
            .collect();
        let matched = expected_outline.len() == actual_outline.len()
            && expected_outline
                .iter()
                .zip(actual_outline.iter())
                .all(|(exp, act)| outline_item_matches(exp, act));
        if !matched {
            return CaseOutcome {
                title: case.title.clone(),
                passed: false,
                updated,
                lossless_verified: true,
                eq_fresh_verified: true,
                error_count,
                message: Some(format!(
                    "outline mismatch: expected {expected_outline:?}, got {actual_labels:?}"
                )),
                diff: None,
            };
        }
    }

    let mut eq_fresh_verified = true;
    if !case.edits.is_empty() {
        for edit in &case.edits {
            if let Err(err) = session.apply_edits_verified(&[edit.clone()]) {
                eq_fresh_verified = false;
                return CaseOutcome {
                    title: case.title.clone(),
                    passed: false,
                    updated,
                    lossless_verified: true,
                    eq_fresh_verified,
                    error_count,
                    message: Some(format!("incremental edit oracle failed: {err}")),
                    diff: None,
                };
            }
        }
        if let Err(err) = session.verify_lossless() {
            return CaseOutcome {
                title: case.title.clone(),
                passed: false,
                updated,
                lossless_verified: false,
                eq_fresh_verified,
                error_count,
                message: Some(format!("post-edit lossless check failed: {err}")),
                diff: None,
            };
        }

        if let Some(expected_after) = &mut case.expected_after_sexpr {
            let actual_after =
                render_structural_sexpr(session.program(), &session.output().tree, false);
            let after_matches = match (
                normalize_sexpr(expected_after),
                normalize_sexpr(&actual_after),
            ) {
                (Ok(a), Ok(b)) => a == b,
                _ => false,
            };
            if !after_matches {
                if update {
                    *expected_after = actual_after;
                    updated = true;
                } else {
                    let diff = format_sexpr_diff(expected_after, &actual_after);
                    return CaseOutcome {
                        title: case.title.clone(),
                        passed: false,
                        updated,
                        lossless_verified: true,
                        eq_fresh_verified: true,
                        error_count,
                        message: Some("post-edit CST S-expression mismatch".into()),
                        diff: Some(diff),
                    };
                }
            }
        }
    }

    CaseOutcome {
        title: case.title.clone(),
        passed: true,
        updated,
        lossless_verified: true,
        eq_fresh_verified,
        error_count,
        message: None,
        diff: None,
    }
}

/// Discovers and executes corpus tests given a `.txt` file, pack directory (`grammar.at` +
/// `corpus/`), or parent directory containing multiple packs (e.g. `grammars/`).
pub fn discover_and_run_corpus(
    target: &Path,
    grammar_override: Option<&Path>,
    apg_override: Option<&Path>,
    profile: Option<&str>,
    filter: Option<&str>,
    update: bool,
) -> Result<CorpusRunSummary> {
    if grammar_override.is_some() && apg_override.is_some() {
        return Err(CoreError::InvalidInput(
            "pass either `--grammar` or `--apg`, not both".into(),
        ));
    }

    let mut packs = Vec::new();
    if target.is_file() {
        let program = resolve_program_for_file(target, grammar_override, apg_override, profile)?;
        let report = run_corpus_file(&program, target, filter, update)?;
        packs.push(PackRunReport {
            grammar_name: program.name.clone(),
            root_path: target.display().to_string(),
            passed: report.passed,
            failed: report.failed,
            updated: report.updated,
            files: vec![report],
        });
    } else if target.is_dir() {
        let direct_grammar = target.join("grammar.at");
        if grammar_override.is_some() || apg_override.is_some() || direct_grammar.is_file() {
            let pack = run_single_pack(target, grammar_override, apg_override, profile, filter, update)?;
            packs.push(pack);
        } else {
            let mut subdirs: Vec<PathBuf> = fs::read_dir(target)
                .map_err(|e| CoreError::io(target.display().to_string(), e))?
                .filter_map(|e| e.ok().map(|ent| ent.path()))
                .filter(|p| p.is_dir() && p.join("grammar.at").is_file())
                .collect();
            subdirs.sort();
            if subdirs.is_empty() {
                return Err(CoreError::InvalidInput(format!(
                    "no `grammar.at` or grammar subpackages found under `{}`",
                    target.display()
                )));
            }
            for dir in subdirs {
                packs.push(run_single_pack(&dir, None, None, profile, filter, update)?);
            }
        }
    } else {
        return Err(CoreError::InvalidInput(format!(
            "corpus target `{}` does not exist",
            target.display()
        )));
    }

    let total_packs = packs.len();
    let passed: usize = packs.iter().map(|p| p.passed).sum();
    let failed: usize = packs.iter().map(|p| p.failed).sum();
    let updated: usize = packs.iter().map(|p| p.updated).sum();
    let total_cases = passed + failed;

    Ok(CorpusRunSummary {
        total_packs,
        total_cases,
        passed,
        failed,
        updated,
        packs,
    })
}

fn run_single_pack(
    pack_dir: &Path,
    grammar_override: Option<&Path>,
    apg_override: Option<&Path>,
    profile: Option<&str>,
    filter: Option<&str>,
    update: bool,
) -> Result<PackRunReport> {
    let program = if let Some(apg) = apg_override {
        if profile.is_some() {
            return Err(CoreError::InvalidInput(
                "`--profile` cannot be combined with `--apg`".into(),
            ));
        }
        ApgArtifact::read_from_file(apg)?.program
    } else {
        let default_grammar = pack_dir.join("grammar.at");
        let gpath = grammar_override.unwrap_or(&default_grammar);
        let src = fs::read_to_string(gpath)
            .map_err(|e| CoreError::io(gpath.display().to_string(), e))?;
        compile_grammar(&src, profile)?
    };

    let corpus_dir = pack_dir.join("corpus");
    let search_dir = if corpus_dir.is_dir() {
        corpus_dir
    } else {
        pack_dir.to_path_buf()
    };
    let mut txt_files: Vec<PathBuf> = fs::read_dir(&search_dir)
        .map_err(|e| CoreError::io(search_dir.display().to_string(), e))?
        .filter_map(|e| e.ok().map(|ent| ent.path()))
        .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("txt"))
        .collect();
    txt_files.sort();
    if txt_files.is_empty() {
        return Err(CoreError::InvalidInput(format!(
            "no `.txt` corpus files found under `{}`",
            search_dir.display()
        )));
    }

    let mut files = Vec::with_capacity(txt_files.len());
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut updated_total = 0usize;
    for txt in txt_files {
        let rep = run_corpus_file(&program, &txt, filter, update)?;
        passed += rep.passed;
        failed += rep.failed;
        updated_total += rep.updated;
        files.push(rep);
    }

    Ok(PackRunReport {
        grammar_name: program.name.clone(),
        root_path: pack_dir.display().to_string(),
        passed,
        failed,
        updated: updated_total,
        files,
    })
}

fn resolve_program_for_file(
    corpus_file: &Path,
    grammar_override: Option<&Path>,
    apg_override: Option<&Path>,
    profile: Option<&str>,
) -> Result<GrammarProgram> {
    if let Some(apg) = apg_override {
        if profile.is_some() {
            return Err(CoreError::InvalidInput(
                "`--profile` cannot be combined with `--apg`".into(),
            ));
        }
        return Ok(ApgArtifact::read_from_file(apg)?.program);
    }
    if let Some(gpath) = grammar_override {
        let src = fs::read_to_string(gpath)
            .map_err(|e| CoreError::io(gpath.display().to_string(), e))?;
        return compile_grammar(&src, profile);
    }
    // Look in parent dir (`corpus/../grammar.at`) or same dir (`./grammar.at`).
    let candidates = [
        corpus_file.parent().map(|p| p.join("grammar.at")),
        corpus_file
            .parent()
            .and_then(|p| p.parent())
            .map(|p| p.join("grammar.at")),
    ];
    for cand in candidates.into_iter().flatten() {
        if cand.is_file() {
            let src = fs::read_to_string(&cand)
                .map_err(|e| CoreError::io(cand.display().to_string(), e))?;
            return compile_grammar(&src, profile);
        }
    }
    Err(CoreError::InvalidInput(format!(
        "could not locate `grammar.at` for corpus file `{}` (pass `--grammar` or `--apg`)",
        corpus_file.display()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scaffold::starter_grammar_source;

    #[test]
    fn parses_both_header_styles_and_directives() {
        let raw = r#"
==================
Valid function decl
==================
fn id(x) { let a = 1; }
---
(program
  (decl))
=== outline
id(x)

=== single banner ===
fn foo() { let y = 2; }
---
=== expect-error
(program)
=== edit 0:1=x
=== after
(program)
"#;
        let parsed = parse_corpus(raw).expect("parse corpus");
        assert_eq!(parsed.cases.len(), 2);
        assert_eq!(parsed.cases[0].title, "Valid function decl");
        assert_eq!(parsed.cases[0].expected_outline, Some(vec!["id(x)".into()]));
        assert!(!parsed.cases[0].expect_error);
        assert_eq!(parsed.cases[1].title, "single banner");
        assert!(parsed.cases[1].expect_error);
        assert_eq!(parsed.cases[1].edits.len(), 1);
        assert_eq!(parsed.cases[1].expected_after_sexpr.as_deref(), Some("(program)"));
    }

    #[test]
    fn corpus_runner_detects_mismatch_and_updates_baseline() {
        let prog = compile_grammar(&starter_grammar_source("demo"), None).expect("compile");
        let tmp_dir = std::env::temp_dir().join(format!(
            "auto_parser_corpus_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(&tmp_dir).expect("mkdir");
        let file_path = tmp_dir.join("case.txt");
        let content = "=== basic ===\nfn id(x) { let out = x + 1; }\n---\n(wrong-node)\n=== outline\nid(x)\n";
        fs::write(&file_path, content).expect("write corpus");

        let failed_rep = run_corpus_file(&prog, &file_path, None, false).expect("run fail");
        assert_eq!(failed_rep.failed, 1);
        assert!(failed_rep.cases[0].diff.is_some());

        let updated_rep = run_corpus_file(&prog, &file_path, None, true).expect("run update");
        assert_eq!(updated_rep.passed, 1);
        assert_eq!(updated_rep.updated, 1);

        let recheck_rep = run_corpus_file(&prog, &file_path, None, false).expect("recheck");
        assert_eq!(recheck_rep.passed, 1);
        assert_eq!(recheck_rep.failed, 0);

        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
