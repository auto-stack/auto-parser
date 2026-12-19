use std::rc::Rc;

use ace_syntax_runtime::cst::reconstruct;
use ace_syntax_runtime::edit::{incremental_reparse, FallbackReason};
use ace_syntax_runtime::lexer::CompiledScanner;
use ace_syntax_runtime::outline::{outline as extract_outline, OutlineItem};
use ace_syntax_runtime::parse::{parse_snapshot_with_ctx, CtxTokenText, ParseOutput};
use ace_syntax_runtime::position::LineIndex;
use ace_syntax_runtime::program::{Budget, GrammarProgram};
use ace_syntax_runtime::snapshot::{Edit, EditRequest, PageStore, Snapshot};
use serde::Serialize;

use crate::error::{CoreError, Diagnostic, Result};

/// Byte-range edit specification parsed from CLI `--edit <start:end=text>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEditSpec {
    pub start: u64,
    pub end: u64,
    pub insert: String,
}

impl TextEditSpec {
    /// Parses `<start>:<end>=<text>` where `start <= end` and `<text>` may contain arbitrary UTF-8.
    pub fn parse(raw: &str) -> Result<Self> {
        let Some((range_part, text_part)) = raw.split_once('=') else {
            return Err(CoreError::InvalidEdit(format!(
                "expected `<start>:<end>=<text>`, got `{raw}`"
            )));
        };
        let Some((start_str, end_str)) = range_part.split_once(':') else {
            return Err(CoreError::InvalidEdit(format!(
                "expected `<start>:<end>` before `=`, got `{range_part}`"
            )));
        };
        let start = start_str.parse::<u64>().map_err(|e| {
            CoreError::InvalidEdit(format!("invalid start offset `{start_str}`: {e}"))
        })?;
        let end = end_str.parse::<u64>().map_err(|e| {
            CoreError::InvalidEdit(format!("invalid end offset `{end_str}`: {e}"))
        })?;
        if end < start {
            return Err(CoreError::InvalidEdit(format!(
                "edit end ({end}) < start ({start})"
            )));
        }
        Ok(Self {
            start,
            end,
            insert: text_part.to_string(),
        })
    }
}

/// Effective byte span recorded for a single applied edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppliedEdit {
    pub start: u64,
    pub end: u64,
    pub inserted_bytes: u64,
    pub byte_delta: i64,
}

/// Metrics produced by an incremental reparse step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IncrementalStats {
    pub applied_edits: Vec<AppliedEdit>,
    pub rescan_bytes: u64,
    pub reparsed_decls: usize,
    pub reused_decls: usize,
    pub verified_eq_fresh: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
}

/// Structural outline candidate enriched with 1-based UTF-8 line/column coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OutlineEntry {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params_text: Option<String>,
    pub start: u64,
    pub end: u64,
    pub line: u64,
    pub col: u64,
    pub end_line: u64,
    pub end_col: u64,
    pub syntax_ok: bool,
}

/// Stateful incremental parsing session over an immutable `Snapshot` + `CstTree`.
pub struct ParserSession {
    program: GrammarProgram,
    scanner: CompiledScanner,
    #[allow(dead_code)]
    store: Rc<PageStore>,
    snapshot: Snapshot,
    output: ParseOutput,
    budget: Budget,
}

struct SnapshotCtxSource<'s> {
    snap: &'s Snapshot,
}

impl<'s> CtxTokenText for SnapshotCtxSource<'s> {
    fn token_equals(&self, start: u64, end: u64, want: &str) -> bool {
        self.snap
            .read_bytes(start, end)
            .map(|b| b == want.as_bytes())
            .unwrap_or(false)
    }
}

fn parse_with_program_ctx(
    program: &GrammarProgram,
    scanner: &CompiledScanner,
    snapshot: &Snapshot,
    budget: &Budget,
) -> std::result::Result<ParseOutput, ace_syntax_runtime::program::RtError> {
    if program.ctx_names.is_empty() {
        parse_snapshot_with_ctx(program, scanner, snapshot, budget, None)
    } else {
        let src = SnapshotCtxSource { snap: snapshot };
        parse_snapshot_with_ctx(program, scanner, snapshot, budget, Some(&src))
    }
}

impl ParserSession {
    /// Initializes a parse session for `source_text` using `program`.
    pub fn new(program: GrammarProgram, source_text: &str) -> Result<Self> {
        program.validate_references()?;
        let scanner = CompiledScanner::compile(&program)?;
        let store = Rc::new(PageStore::new());
        let snapshot = Snapshot::from_text(&store, source_text);
        let budget = Budget::default();
        let output = parse_with_program_ctx(&program, &scanner, &snapshot, &budget)?;
        Ok(Self {
            program,
            scanner,
            store,
            snapshot,
            output,
            budget,
        })
    }

    pub fn program(&self) -> &GrammarProgram {
        &self.program
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    pub fn output(&self) -> &ParseOutput {
        &self.output
    }

    /// Returns the full reconstructed UTF-8 source text stored in the current snapshot.
    pub fn source_text(&self) -> Result<String> {
        self.snapshot
            .read_str(0, self.snapshot.len())
            .map_err(CoreError::from)
    }

    /// Applies one or more edits relative to the current snapshot and incrementally updates the CST.
    pub fn apply_edits(&mut self, edits: &[TextEditSpec]) -> Result<IncrementalStats> {
        let applied_edits: Vec<AppliedEdit> = edits
            .iter()
            .map(|e| {
                let inserted_bytes = e.insert.len() as u64;
                let removed_bytes = e.end.saturating_sub(e.start);
                let byte_delta = inserted_bytes as i64 - removed_bytes as i64;
                AppliedEdit {
                    start: e.start,
                    end: e.end,
                    inserted_bytes,
                    byte_delta,
                }
            })
            .collect();
        let raw_edits: Vec<Edit> = edits
            .iter()
            .map(|e| Edit {
                start: e.start,
                end: e.end,
                insert: e.insert.as_bytes().to_vec(),
            })
            .collect();
        let req = EditRequest {
            base_revision: self.snapshot.revision(),
            edits: raw_edits.clone(),
        };
        let new_snap = self.snapshot.edit(&req)?;
        let inc = incremental_reparse(
            &self.program,
            &self.scanner,
            &self.output,
            &self.snapshot,
            &new_snap,
            &raw_edits,
            &self.budget,
        )?;
        self.snapshot = new_snap;
        self.output = ParseOutput {
            tree: inc.tree,
            tokens: inc.tokens,
            lex_diags: inc.lex_diags,
            grafted_decls: inc.reused_decls,
        };
        Ok(IncrementalStats {
            applied_edits,
            rescan_bytes: inc.rescan_bytes,
            reparsed_decls: inc.reparsed_decls,
            reused_decls: inc.reused_decls,
            verified_eq_fresh: false,
            fallback: inc.fallback.map(fallback_label),
        })
    }

    /// Applies edits incrementally and verifies canonical equivalence against a fresh full parse.
    pub fn apply_edits_verified(&mut self, edits: &[TextEditSpec]) -> Result<IncrementalStats> {
        let mut stats = self.apply_edits(edits)?;
        self.verify_eq_fresh()?;
        stats.verified_eq_fresh = true;
        Ok(stats)
    }

    /// Applies edits inside a transaction: if `validate` returns `Err`, both `snapshot` and
    /// `output` are rolled back to their exact pre-edit state before returning the error.
    pub fn apply_edits_transactional<F, T, E>(
        &mut self,
        edits: &[TextEditSpec],
        validate: F,
    ) -> std::result::Result<(IncrementalStats, T), E>
    where
        F: FnOnce(&ParserSession, &IncrementalStats) -> std::result::Result<T, E>,
        E: From<CoreError>,
    {
        let prev_snapshot = self.snapshot.clone();
        let prev_output = self.output.clone();
        let stats = self.apply_edits(edits).map_err(E::from)?;
        match validate(self, &stats) {
            Ok(val) => Ok((stats, val)),
            Err(err) => {
                self.snapshot = prev_snapshot;
                self.output = prev_output;
                Err(err)
            }
        }
    }

    /// Re-parses the current snapshot from scratch and asserts identical canonical CST structure.
    pub fn verify_eq_fresh(&self) -> Result<()> {
        let fresh = parse_with_program_ctx(&self.program, &self.scanner, &self.snapshot, &self.budget)?;
        let inc_canon = self.output.tree.canonical();
        let fresh_canon = fresh.tree.canonical();
        if inc_canon != fresh_canon {
            return Err(CoreError::Runtime(
                "incremental CST diverged from fresh full parse".into(),
            ));
        }
        Ok(())
    }

    /// Verifies strict lossless CST roundtrip against the current snapshot bytes.
    pub fn verify_lossless(&self) -> Result<()> {
        self.output
            .tree
            .assert_lossless(&self.snapshot)
            .map_err(CoreError::Runtime)?;
        let rebuilt = reconstruct(&self.output.tree, &self.snapshot)?;
        let expected = self.snapshot.read_bytes(0, self.snapshot.len())?;
        if rebuilt != expected {
            return Err(CoreError::Runtime(format!(
                "lossless reconstruction mismatch: rebuilt {} bytes vs snapshot {} bytes",
                rebuilt.len(),
                expected.len()
            )));
        }
        Ok(())
    }

    /// Collects lex and syntax diagnostics mapped to 1-based UTF-8 line/column positions.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let index = LineIndex::build(&self.snapshot);
        let mut out =
            Vec::with_capacity(self.output.lex_diags.len() + self.output.tree.diags.len());
        for ld in &self.output.lex_diags {
            let (line, col) = index.line_col_utf8(&self.snapshot, ld.start);
            out.push(Diagnostic {
                severity: "lex-error",
                message: ld.message.clone(),
                path: None,
                start: Some(ld.start),
                end: Some(ld.end),
                line: Some(line),
                col: Some(col),
            });
        }
        for sd in &self.output.tree.diags {
            let (line, col) = index.line_col_utf8(&self.snapshot, sd.start);
            out.push(Diagnostic {
                severity: "syntax-error",
                message: sd.message.clone(),
                path: None,
                start: Some(sd.start),
                end: Some(sd.end),
                line: Some(line),
                col: Some(col),
            });
        }
        out
    }

    /// Extracts structural outline candidates defined by the grammar's `outline` section.
    pub fn outline(&self) -> Result<Vec<OutlineEntry>> {
        let items: Vec<OutlineItem> =
            extract_outline(&self.program, &self.output.tree, &self.snapshot)?;
        let index = LineIndex::build(&self.snapshot);
        Ok(items
            .into_iter()
            .filter(|item| !item.name.is_empty())
            .map(|item| {
                let (line, col) = index.line_col_utf8(&self.snapshot, item.start);
                let (end_line, end_col) = index.line_col_utf8(&self.snapshot, item.end);
                OutlineEntry {
                    name: item.name,
                    params_text: item.params_text,
                    start: item.start,
                    end: item.end,
                    line,
                    col,
                    end_line,
                    end_col,
                    syntax_ok: item.syntax_ok,
                }
            })
            .collect())
    }
}

fn fallback_label(reason: FallbackReason) -> String {
    match reason {
        FallbackReason::UnterminatedAtCheckpoint => "unterminated-at-checkpoint",
        FallbackReason::NoConvergence => "no-convergence",
        FallbackReason::ComplexEdits => "complex-edits",
        FallbackReason::ContextualLineText => "contextual-line-text",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile_grammar;
    use crate::scaffold::{starter_grammar_source, starter_sample_source};

    #[test]
    fn incremental_edit_matches_fresh_parse_and_stays_lossless() {
        let grammar_src = starter_grammar_source("demo");
        let prog = compile_grammar(&grammar_src, None).expect("compile starter grammar");
        let initial_src = starter_sample_source();

        let mut inc = ParserSession::new(prog.clone(), &initial_src).expect("initial parse");
        inc.verify_lossless().expect("initial lossless");
        assert!(
            inc.diagnostics().is_empty(),
            "starter sample should parse cleanly: {:?}",
            inc.diagnostics()
        );
        let initial_outline = inc.outline().expect("outline");
        assert!(
            initial_outline.len() >= 2,
            "expected >= 2 outline entries, got {initial_outline:?}"
        );

        let needle = "alpha";
        let pos = initial_src.find(needle).expect("needle present") as u64;
        let edit = TextEditSpec {
            start: pos,
            end: pos + needle.len() as u64,
            insert: "gamma".to_string(),
        };
        let _stats = inc.apply_edits(&[edit]).expect("apply edit");
        inc.verify_lossless().expect("edited lossless");

        let edited_text = inc.source_text().expect("read edited text");
        assert!(edited_text.contains("gamma"));
        let fresh = ParserSession::new(prog, &edited_text).expect("fresh parse");
        assert_eq!(inc.output().tree.canonical(), fresh.output().tree.canonical());
    }

    #[test]
    fn edit_spec_parser_handles_equals_and_validates_bounds() {
        let parsed = TextEditSpec::parse("10:15=a=b+1").expect("valid edit");
        assert_eq!(parsed.start, 10);
        assert_eq!(parsed.end, 15);
        assert_eq!(parsed.insert, "a=b+1");

        assert!(TextEditSpec::parse("10:5=abc").is_err());
        assert!(TextEditSpec::parse("10=abc").is_err());
        assert!(TextEditSpec::parse("bad").is_err());
    }
}
