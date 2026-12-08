use std::fs;
use std::path::{Path, PathBuf};

use ace_syntax_runtime::cst::FLAG_ERROR;
use ace_syntax_runtime::cst::FLAG_MISSING;
use ace_syntax_runtime::program::GrammarProgram;
use serde::Serialize;

use crate::apg::ApgArtifact;
use crate::compile_grammar;
use crate::error::{CoreError, Result};
use crate::fold::{compile_folds, fold_session, FoldProgram};
use crate::format::{format_sexpr_diff, normalize_sexpr, render_structural_sexpr};
use crate::highlight::{compile_highlights, highlight_session, HighlightProgram};
use crate::outline::{compile_outline, outline_tree_session, render_outline_tree_text, OutlineProgram};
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
    pub expected_outline_tree: Option<Vec<String>>,
    pub expected_highlights: Option<Vec<(String, String)>>,
    pub expected_folds: Option<Vec<(u64, u64, String)>>,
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
            OutlineTree,
            Highlights,
            Folds,
            After,
        }
        let mut section = PostSection::Sexpr;
        let mut sexpr_lines: Vec<&str> = Vec::new();
        let mut expect_error = false;
        let mut expected_outline: Option<Vec<String>> = None;
        let mut expected_outline_tree: Option<Vec<String>> = None;
        let mut expected_highlights: Option<Vec<(String, String)>> = None;
        let mut expected_folds: Option<Vec<(u64, u64, String)>> = None;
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
            if trimmed == "=== outline-tree" {
                section = PostSection::OutlineTree;
                expected_outline_tree.get_or_insert_with(Vec::new);
                cursor += 1;
                continue;
            }
            if trimmed == "=== highlights" {
                section = PostSection::Highlights;
                expected_highlights.get_or_insert_with(Vec::new);
                cursor += 1;
                continue;
            }
            if trimmed == "=== folds" {
                section = PostSection::Folds;
                expected_folds.get_or_insert_with(Vec::new);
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
                PostSection::OutlineTree => {
                    if !trimmed.is_empty() {
                        expected_outline_tree
                            .get_or_insert_with(Vec::new)
                            .push(lines[cursor].trim_end().to_string());
                    }
                }
                PostSection::Highlights => {
                    if !trimmed.is_empty() {
                        let item = parse_highlight_expectation(trimmed, &title)?;
                        expected_highlights.get_or_insert_with(Vec::new).push(item);
                    }
                }
                PostSection::Folds => {
                    if !trimmed.is_empty() {
                        let item = parse_fold_expectation(trimmed, &title)?;
                        expected_folds.get_or_insert_with(Vec::new).push(item);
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
            expected_outline_tree,
            expected_highlights,
            expected_folds,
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
        if let Some(tree_lines) = &case.expected_outline_tree {
            out.push_str("=== outline-tree\n");
            for line in tree_lines {
                out.push_str(line);
                out.push('\n');
            }
        }
        if let Some(hls) = &case.expected_highlights {
            out.push_str("=== highlights\n");
            for (cap, text) in hls {
                out.push_str(&format!("{cap}: \"{text}\"\n"));
            }
        }
        if let Some(flds) = &case.expected_folds {
            out.push_str("=== folds\n");
            for (sl, el, kind) in flds {
                out.push_str(&format!("{sl}..{el} {kind}\n"));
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
    run_corpus_file_with_queries(program, None, None, path, filter, update)
}

/// Runs a single corpus file with optional compiled highlight and fold query programs.
pub fn run_corpus_file_with_queries(
    program: &GrammarProgram,
    highlights: Option<&HighlightProgram>,
    folds: Option<&FoldProgram>,
    path: &Path,
    filter: Option<&str>,
    update: bool,
) -> Result<FileRunReport> {
    run_corpus_file_all(program, highlights, folds, None, path, filter, update)
}

/// Runs a single corpus file with optional highlight, fold, and hierarchical outline programs.
pub fn run_corpus_file_all(
    program: &GrammarProgram,
    highlights: Option<&HighlightProgram>,
    folds: Option<&FoldProgram>,
    outline: Option<&OutlineProgram>,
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

        let outcome = execute_case(program, highlights, folds, outline, case, update);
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

fn execute_case(
    program: &GrammarProgram,
    highlights: Option<&HighlightProgram>,
    folds: Option<&FoldProgram>,
    outline: Option<&OutlineProgram>,
    case: &mut CorpusCase,
    update: bool,
) -> CaseOutcome {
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

    if let Some(expected_tree) = &mut case.expected_outline_tree {
        let actual_nodes = match outline_tree_session(&session, outline) {
            Ok(nodes) => nodes,
            Err(err) => {
                return CaseOutcome {
                    title: case.title.clone(),
                    passed: false,
                    updated,
                    lossless_verified: true,
                    eq_fresh_verified: true,
                    error_count,
                    message: Some(format!("outline-tree extraction failed: {err}")),
                    diff: None,
                };
            }
        };
        let actual_rendered = render_outline_tree_text(&actual_nodes);
        let actual_lines: Vec<String> = actual_rendered.lines().map(str::to_string).collect();
        if &actual_lines != expected_tree {
            if update {
                *expected_tree = actual_lines;
                updated = true;
            } else {
                return CaseOutcome {
                    title: case.title.clone(),
                    passed: false,
                    updated,
                    lossless_verified: true,
                    eq_fresh_verified: true,
                    error_count,
                    message: Some(format!(
                        "outline-tree mismatch:\nexpected:\n{}\nactual:\n{}",
                        expected_tree.join("\n"),
                        actual_lines.join("\n")
                    )),
                    diff: None,
                };
            }
        }
    }

    if let Some(expected_hl) = &case.expected_highlights {
        let Some(hl_prog) = highlights else {
            return CaseOutcome {
                title: case.title.clone(),
                passed: false,
                updated,
                lossless_verified: true,
                eq_fresh_verified: true,
                error_count,
                message: Some(
                    "case declares `=== highlights` but no `highlights.at` or `.apg` highlights payload was loaded".into(),
                ),
                diff: None,
            };
        };
        let spans = match highlight_session(&session, hl_prog, None) {
            Ok(s) => s,
            Err(err) => {
                return CaseOutcome {
                    title: case.title.clone(),
                    passed: false,
                    updated,
                    lossless_verified: true,
                    eq_fresh_verified: true,
                    error_count,
                    message: Some(format!("highlight execution failed: {err}")),
                    diff: None,
                };
            }
        };
        let actual_pairs: Vec<(String, String)> = spans
            .iter()
            .filter_map(|sp| {
                let s = sp.start as usize;
                let e = sp.end as usize;
                case.source
                    .get(s..e)
                    .map(|slice| (sp.capture.as_str().to_string(), slice.to_string()))
            })
            .collect();
        let mut ai = 0usize;
        for (exp_cap, exp_text) in expected_hl {
            let mut found = false;
            while ai < actual_pairs.len() {
                if &actual_pairs[ai].0 == exp_cap && &actual_pairs[ai].1 == exp_text {
                    found = true;
                    ai += 1;
                    break;
                }
                ai += 1;
            }
            if !found {
                return CaseOutcome {
                    title: case.title.clone(),
                    passed: false,
                    updated,
                    lossless_verified: true,
                    eq_fresh_verified: true,
                    error_count,
                    message: Some(format!(
                        "highlight assertion mismatch: missing `{exp_cap}: \"{exp_text}\"` in {actual_pairs:?}"
                    )),
                    diff: None,
                };
            }
        }
    }

    if let Some(expected_flds) = &case.expected_folds {
        let Some(fld_prog) = folds else {
            return CaseOutcome {
                title: case.title.clone(),
                passed: false,
                updated,
                lossless_verified: true,
                eq_fresh_verified: true,
                error_count,
                message: Some(
                    "case declares `=== folds` but no `folds.at` or `.apg` folds payload was loaded".into(),
                ),
                diff: None,
            };
        };
        let actual_regions = match fold_session(&session, fld_prog) {
            Ok(r) => r,
            Err(err) => {
                return CaseOutcome {
                    title: case.title.clone(),
                    passed: false,
                    updated,
                    lossless_verified: true,
                    eq_fresh_verified: true,
                    error_count,
                    message: Some(format!("fold execution failed: {err}")),
                    diff: None,
                };
            }
        };
        let actual_tuples: Vec<(u64, u64, String)> = actual_regions
            .iter()
            .map(|r| (r.start_line, r.end_line, r.kind.as_str().to_string()))
            .collect();
        if &actual_tuples != expected_flds {
            return CaseOutcome {
                title: case.title.clone(),
                passed: false,
                updated,
                lossless_verified: true,
                eq_fresh_verified: true,
                error_count,
                message: Some(format!(
                    "fold mismatch: expected {expected_flds:?}, got {actual_tuples:?}"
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

        if case.expected_outline_tree.is_some() {
            if let Ok(edited_text) = session.source_text() {
                if let Ok(fresh_session) = ParserSession::new(program.clone(), &edited_text) {
                    if let (Ok(inc_nodes), Ok(fresh_nodes)) = (
                        outline_tree_session(&session, outline),
                        outline_tree_session(&fresh_session, outline),
                    ) {
                        if render_outline_tree_text(&inc_nodes)
                            != render_outline_tree_text(&fresh_nodes)
                        {
                            return CaseOutcome {
                                title: case.title.clone(),
                                passed: false,
                                updated,
                                lossless_verified: true,
                                eq_fresh_verified: false,
                                error_count,
                                message: Some(
                                    "post-edit outline-tree diverged from fresh parse".into(),
                                ),
                                diff: None,
                            };
                        }
                    }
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
    discover_and_run_corpus_with_queries(
        target,
        grammar_override,
        apg_override,
        None,
        None,
        profile,
        filter,
        update,
    )
}

/// Discovers and executes corpus tests with optional explicit `highlights.at` / `folds.at` paths.
#[allow(clippy::too_many_arguments)]
pub fn discover_and_run_corpus_with_queries(
    target: &Path,
    grammar_override: Option<&Path>,
    apg_override: Option<&Path>,
    highlights_override: Option<&Path>,
    folds_override: Option<&Path>,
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
        let (program, hl_prog, fld_prog, out_prog) = resolve_program_and_queries_for_file(
            target,
            grammar_override,
            apg_override,
            highlights_override,
            folds_override,
            profile,
        )?;
        let report = run_corpus_file_all(
            &program,
            hl_prog.as_ref(),
            fld_prog.as_ref(),
            out_prog.as_ref(),
            target,
            filter,
            update,
        )?;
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
            let pack = run_single_pack(
                target,
                grammar_override,
                apg_override,
                highlights_override,
                folds_override,
                profile,
                filter,
                update,
            )?;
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
                packs.push(run_single_pack(
                    &dir, None, None, None, None, profile, filter, update,
                )?);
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

#[allow(clippy::too_many_arguments)]
fn run_single_pack(
    pack_dir: &Path,
    grammar_override: Option<&Path>,
    apg_override: Option<&Path>,
    highlights_override: Option<&Path>,
    folds_override: Option<&Path>,
    profile: Option<&str>,
    filter: Option<&str>,
    update: bool,
) -> Result<PackRunReport> {
    let (program, embedded_hl, embedded_fld, embedded_out) = if let Some(apg) = apg_override {
        if profile.is_some() {
            return Err(CoreError::InvalidInput(
                "`--profile` cannot be combined with `--apg`".into(),
            ));
        }
        let art = ApgArtifact::read_from_file(apg)?;
        let hl = art.decode_highlights()?;
        let fld = art.decode_folds()?;
        let out_prog = art.decode_outline()?;
        (art.program, hl, fld, out_prog)
    } else {
        let default_grammar = pack_dir.join("grammar.at");
        let gpath = grammar_override.unwrap_or(&default_grammar);
        let src = fs::read_to_string(gpath)
            .map_err(|e| CoreError::io(gpath.display().to_string(), e))?;
        (compile_grammar(&src, profile)?, None, None, None)
    };

    let hl_prog = if let Some(hp) = highlights_override {
        let hsrc = fs::read_to_string(hp).map_err(|e| CoreError::io(hp.display().to_string(), e))?;
        Some(compile_highlights(&hsrc, &program)?)
    } else if embedded_hl.is_some() {
        embedded_hl
    } else {
        let sibling = pack_dir.join("highlights.at");
        if sibling.is_file() {
            let hsrc = fs::read_to_string(&sibling)
                .map_err(|e| CoreError::io(sibling.display().to_string(), e))?;
            Some(compile_highlights(&hsrc, &program)?)
        } else {
            None
        }
    };

    let fld_prog = if let Some(fp) = folds_override {
        let fsrc = fs::read_to_string(fp).map_err(|e| CoreError::io(fp.display().to_string(), e))?;
        Some(compile_folds(&fsrc, &program)?)
    } else if embedded_fld.is_some() {
        embedded_fld
    } else {
        let sibling = pack_dir.join("folds.at");
        if sibling.is_file() {
            let fsrc = fs::read_to_string(&sibling)
                .map_err(|e| CoreError::io(sibling.display().to_string(), e))?;
            Some(compile_folds(&fsrc, &program)?)
        } else {
            None
        }
    };

    let out_prog = if let Some(embedded) = embedded_out {
        Some(embedded)
    } else {
        let sibling = pack_dir.join("outline.at");
        if sibling.is_file() {
            let osrc = fs::read_to_string(&sibling)
                .map_err(|e| CoreError::io(sibling.display().to_string(), e))?;
            Some(compile_outline(&osrc, &program)?)
        } else {
            None
        }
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
        let rep = run_corpus_file_all(
            &program,
            hl_prog.as_ref(),
            fld_prog.as_ref(),
            out_prog.as_ref(),
            &txt,
            filter,
            update,
        )?;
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

fn resolve_program_and_queries_for_file(
    corpus_file: &Path,
    grammar_override: Option<&Path>,
    apg_override: Option<&Path>,
    highlights_override: Option<&Path>,
    folds_override: Option<&Path>,
    profile: Option<&str>,
) -> Result<(
    GrammarProgram,
    Option<HighlightProgram>,
    Option<FoldProgram>,
    Option<OutlineProgram>,
)> {
    let (program, embedded_hl, embedded_fld, embedded_out, base_dir) = if let Some(apg) = apg_override {
        if profile.is_some() {
            return Err(CoreError::InvalidInput(
                "`--profile` cannot be combined with `--apg`".into(),
            ));
        }
        let art = ApgArtifact::read_from_file(apg)?;
        let hl = art.decode_highlights()?;
        let fld = art.decode_folds()?;
        let out_prog = art.decode_outline()?;
        (art.program, hl, fld, out_prog, None)
    } else if let Some(gpath) = grammar_override {
        let src = fs::read_to_string(gpath)
            .map_err(|e| CoreError::io(gpath.display().to_string(), e))?;
        (
            compile_grammar(&src, profile)?,
            None,
            None,
            None,
            gpath.parent().map(Path::to_path_buf),
        )
    } else {
        let candidates = [
            corpus_file.parent().map(|p| p.join("grammar.at")),
            corpus_file
                .parent()
                .and_then(|p| p.parent())
                .map(|p| p.join("grammar.at")),
        ];
        let mut found = None;
        for cand in candidates.into_iter().flatten() {
            if cand.is_file() {
                let src = fs::read_to_string(&cand)
                    .map_err(|e| CoreError::io(cand.display().to_string(), e))?;
                found = Some((
                    compile_grammar(&src, profile)?,
                    None,
                    None,
                    None,
                    cand.parent().map(Path::to_path_buf),
                ));
                break;
            }
        }
        found.ok_or_else(|| {
            CoreError::InvalidInput(format!(
                "could not locate `grammar.at` for corpus file `{}` (pass `--grammar` or `--apg`)",
                corpus_file.display()
            ))
        })?
    };

    let hl = if let Some(hp) = highlights_override {
        let hsrc = fs::read_to_string(hp).map_err(|e| CoreError::io(hp.display().to_string(), e))?;
        Some(compile_highlights(&hsrc, &program)?)
    } else if embedded_hl.is_some() {
        embedded_hl
    } else if let Some(dir) = &base_dir {
        let sib = dir.join("highlights.at");
        if sib.is_file() {
            let hsrc = fs::read_to_string(&sib)
                .map_err(|e| CoreError::io(sib.display().to_string(), e))?;
            Some(compile_highlights(&hsrc, &program)?)
        } else {
            None
        }
    } else {
        None
    };

    let fld = if let Some(fp) = folds_override {
        let fsrc = fs::read_to_string(fp).map_err(|e| CoreError::io(fp.display().to_string(), e))?;
        Some(compile_folds(&fsrc, &program)?)
    } else if embedded_fld.is_some() {
        embedded_fld
    } else if let Some(dir) = &base_dir {
        let sib = dir.join("folds.at");
        if sib.is_file() {
            let fsrc = fs::read_to_string(&sib)
                .map_err(|e| CoreError::io(sib.display().to_string(), e))?;
            Some(compile_folds(&fsrc, &program)?)
        } else {
            None
        }
    } else {
        None
    };

    let out_prog = if embedded_out.is_some() {
        embedded_out
    } else if let Some(dir) = &base_dir {
        let sib = dir.join("outline.at");
        if sib.is_file() {
            let osrc = fs::read_to_string(&sib)
                .map_err(|e| CoreError::io(sib.display().to_string(), e))?;
            Some(compile_outline(&osrc, &program)?)
        } else {
            None
        }
    } else {
        None
    };

    Ok((program, hl, fld, out_prog))
}

fn parse_highlight_expectation(trimmed: &str, title: &str) -> Result<(String, String)> {
    let Some((cap, rest)) = trimmed.split_once(':') else {
        return Err(CoreError::InvalidInput(format!(
            "invalid `=== highlights` line `{trimmed}` in corpus case `{title}` (expected `<capture>: \"<text>\"`)"
        )));
    };
    let cap = cap.trim().to_string();
    let val = rest.trim();
    let unquoted = if val.starts_with('"') && val.ends_with('"') && val.len() >= 2 {
        val[1..val.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    } else {
        val.to_string()
    };
    Ok((cap, unquoted))
}

fn parse_fold_expectation(trimmed: &str, title: &str) -> Result<(u64, u64, String)> {
    let mut parts = trimmed.split_whitespace();
    let Some(range_part) = parts.next() else {
        return Err(CoreError::InvalidInput(format!(
            "empty `=== folds` line in corpus case `{title}`"
        )));
    };
    let Some(kind_part) = parts.next() else {
        return Err(CoreError::InvalidInput(format!(
            "invalid `=== folds` line `{trimmed}` in `{title}` (expected `<start>..<end> <kind>`)"
        )));
    };
    let Some((s_str, e_str)) = range_part.split_once("..") else {
        return Err(CoreError::InvalidInput(format!(
            "invalid `=== folds` line range `{range_part}` in `{title}`"
        )));
    };
    let start_line = s_str.parse::<u64>().map_err(|e| {
        CoreError::InvalidInput(format!("invalid fold start_line `{s_str}` in `{title}`: {e}"))
    })?;
    let end_line = e_str.parse::<u64>().map_err(|e| {
        CoreError::InvalidInput(format!("invalid fold end_line `{e_str}` in `{title}`: {e}"))
    })?;
    Ok((start_line, end_line, kind_part.to_string()))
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
