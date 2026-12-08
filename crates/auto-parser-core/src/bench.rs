use std::time::Instant;

use ace_syntax_runtime::lexer::CompiledScanner;
use ace_syntax_runtime::parse::parse_snapshot;
use ace_syntax_runtime::program::Budget;
use ace_syntax_runtime::snapshot::{PageStore, Snapshot};
use serde::Serialize;

use crate::apg::ApgArtifact;
use crate::compile_grammar;
use crate::error::{CoreError, Result};
use crate::session::{ParserSession, TextEditSpec};

/// Real timing, throughput, P95 edit latency, and reuse benchmark report.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BenchReport {
    pub grammar_name: String,
    pub grammar_id: String,
    pub input_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compile_us: Option<u64>,
    pub load_us: u64,
    pub full_parse_runs: usize,
    pub full_parse_mean_us: u64,
    pub full_parse_min_us: u64,
    pub throughput_mb_per_sec: f64,
    pub edit_count: usize,
    pub edit_mean_us: u64,
    pub edit_p50_us: u64,
    pub edit_p95_us: u64,
    pub edit_max_us: u64,
    pub avg_rescan_bytes: f64,
    pub avg_reused_decls: f64,
    pub avg_reparsed_decls: f64,
    pub decl_reuse_ratio: f64,
    pub fallback_count: usize,
    pub final_lossless_verified: bool,
    pub final_eq_fresh_verified: bool,
}

/// Executes cold compile/load, repeated full parses, and incremental hot-edit latency
/// measurements over `source_text` using real wall-clock timers.
pub fn run_benchmark(
    grammar_source: Option<&str>,
    apg_bytes: Option<&[u8]>,
    profile: Option<&str>,
    source_text: &str,
    edit_count: usize,
    warmup_runs: usize,
) -> Result<BenchReport> {
    if grammar_source.is_some() && apg_bytes.is_some() {
        return Err(CoreError::InvalidInput(
            "pass either grammar source or .apg bytes to benchmark, not both".into(),
        ));
    }

    let (compile_us, encoded_apg) = match (grammar_source, apg_bytes) {
        (Some(src), None) => {
            let t0 = Instant::now();
            let program = compile_grammar(src, profile)?;
            let artifact = ApgArtifact::new(program, profile.map(str::to_string), None, None);
            let bytes = artifact.encode()?;
            (Some(t0.elapsed().as_micros() as u64), bytes)
        }
        (None, Some(bytes)) => {
            if profile.is_some() {
                return Err(CoreError::InvalidInput(
                    "`--profile` cannot be combined with `--apg`".into(),
                ));
            }
            (None, bytes.to_vec())
        }
        (None, None) => {
            return Err(CoreError::InvalidInput(
                "benchmark requires either `.at` grammar or `.apg` bundle".into(),
            ));
        }
        (Some(_), Some(_)) => unreachable!(),
    };

    let t_load = Instant::now();
    let artifact = ApgArtifact::decode(&encoded_apg)?;
    let program = artifact.program;
    let scanner = CompiledScanner::compile(&program)?;
    let load_us = t_load.elapsed().as_micros() as u64;

    let store = std::rc::Rc::new(PageStore::new());
    let snap = Snapshot::from_text(&store, source_text);
    let budget = Budget::default();

    for _ in 0..warmup_runs {
        let _ = parse_snapshot(&program, &scanner, &snap, &budget)?;
    }

    let measured_runs = if source_text.len() > 512 * 1024 { 3 } else { 5 };
    let mut full_latencies = Vec::with_capacity(measured_runs);
    for _ in 0..measured_runs {
        let t = Instant::now();
        let out = parse_snapshot(&program, &scanner, &snap, &budget)?;
        full_latencies.push(t.elapsed().as_micros() as u64);
        let _ = out.tree.node_total();
    }
    let full_parse_mean_us =
        full_latencies.iter().sum::<u64>() / (full_latencies.len().max(1) as u64);
    let full_parse_min_us = *full_latencies.iter().min().unwrap_or(&0);
    let input_bytes = source_text.len() as u64;
    let secs = (full_parse_mean_us.max(1) as f64) / 1_000_000.0;
    let throughput_mb_per_sec = (input_bytes as f64 / (1024.0 * 1024.0)) / secs;

    // Hot incremental edit loop: sample ASCII alphanumeric slots evenly across the document
    // so byte lengths stay identical and token boundaries stay valid UTF-8.
    let mut session = ParserSession::new(program.clone(), source_text)?;
    let mut edit_offsets = pick_safe_edit_offsets(source_text.as_bytes(), edit_count);
    let actual_edits = edit_offsets.len();
    let mut edit_latencies = Vec::with_capacity(actual_edits);
    let mut sum_rescan = 0u64;
    let mut sum_reused = 0usize;
    let mut sum_reparsed = 0usize;
    let mut fallback_count = 0usize;

    for pos in edit_offsets.drain(..) {
        let cur_byte = session
            .snapshot()
            .read_bytes(pos as u64, pos as u64 + 1)?
            .into_iter()
            .next()
            .unwrap_or(b'a');
        let replacement = next_ascii_alnum(cur_byte);
        let spec = TextEditSpec {
            start: pos as u64,
            end: pos as u64 + 1,
            insert: (replacement as char).to_string(),
        };
        let t = Instant::now();
        let stats = session.apply_edits(&[spec])?;
        let elapsed = (t.elapsed().as_micros() as u64).max(1);
        edit_latencies.push(elapsed);
        sum_rescan += stats.rescan_bytes;
        sum_reused += stats.reused_decls;
        sum_reparsed += stats.reparsed_decls;
        if stats.fallback.is_some() {
            fallback_count += 1;
        }
    }

    session.verify_lossless()?;
    session.verify_eq_fresh()?;

    edit_latencies.sort_unstable();
    let edit_mean_us = if actual_edits == 0 {
        0
    } else {
        edit_latencies.iter().sum::<u64>() / (actual_edits as u64)
    };
    let edit_p50_us = percentile(&edit_latencies, 50);
    let edit_p95_us = percentile(&edit_latencies, 95);
    let edit_max_us = *edit_latencies.last().unwrap_or(&0);

    let denom_edits = actual_edits.max(1) as f64;
    let avg_rescan_bytes = (sum_rescan as f64) / denom_edits;
    let avg_reused_decls = (sum_reused as f64) / denom_edits;
    let avg_reparsed_decls = (sum_reparsed as f64) / denom_edits;
    let total_decls = sum_reused + sum_reparsed;
    let decl_reuse_ratio = if total_decls == 0 {
        0.0
    } else {
        (sum_reused as f64) / (total_decls as f64)
    };

    Ok(BenchReport {
        grammar_name: program.name.clone(),
        grammar_id: program.grammar_id().as_str().to_string(),
        input_bytes,
        compile_us,
        load_us,
        full_parse_runs: measured_runs,
        full_parse_mean_us,
        full_parse_min_us,
        throughput_mb_per_sec,
        edit_count: actual_edits,
        edit_mean_us,
        edit_p50_us,
        edit_p95_us,
        edit_max_us,
        avg_rescan_bytes,
        avg_reused_decls,
        avg_reparsed_decls,
        decl_reuse_ratio,
        fallback_count,
        final_lossless_verified: true,
        final_eq_fresh_verified: true,
    })
}

fn pick_safe_edit_offsets(bytes: &[u8], count: usize) -> Vec<usize> {
    if count == 0 || bytes.is_empty() {
        return Vec::new();
    }
    // Prefer numeric digit slots when abundant so keyword literals (`true`/`false`/`null`)
    // are not accidentally turned into invalid identifiers during syntax-preserving edits.
    let digit_candidates: Vec<usize> = (0..bytes.len())
        .filter(|&i| bytes[i].is_ascii_digit())
        .collect();
    let mut candidates = if digit_candidates.len() >= count {
        digit_candidates
    } else {
        (1..bytes.len().saturating_sub(1))
            .filter(|&i| {
                bytes[i].is_ascii_digit()
                    || (bytes[i].is_ascii_lowercase() && bytes[i - 1].is_ascii_alphanumeric())
            })
            .collect()
    };
    if candidates.is_empty() {
        candidates = (0..bytes.len())
            .filter(|&i| bytes[i].is_ascii_alphanumeric())
            .collect();
    }
    if candidates.is_empty() {
        return Vec::new();
    }

    let step = (candidates.len() / count).max(1);
    let mut chosen = Vec::with_capacity(count.min(candidates.len()));
    let mut idx = step / 2;
    while chosen.len() < count && idx < candidates.len() {
        chosen.push(candidates[idx]);
        idx += step;
    }
    if chosen.is_empty() {
        chosen.push(candidates[0]);
    }
    chosen
}

fn next_ascii_alnum(b: u8) -> u8 {
    match b {
        b'a'..=b'y' => b + 1,
        b'z' => b'a',
        b'A'..=b'Y' => b + 1,
        b'Z' => b'A',
        b'0'..=b'8' => b + 1,
        b'9' => b'0',
        _ => b'1',
    }
}

fn percentile(sorted: &[u64], pct: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() - 1) * pct) / 100;
    sorted[idx]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scaffold::starter_grammar_source;

    #[test]
    fn benchmark_measures_multi_decl_throughput_and_reuse() {
        let g = starter_grammar_source("demo");
        let mut src = String::new();
        for i in 0..40 {
            src.push_str(&format!("fn f_{i}(x) {{ let v = x + {i}; }}\n"));
        }
        let report = run_benchmark(Some(&g), None, None, &src, 10, 1).expect("benchmark");
        assert!(report.input_bytes > 1000);
        assert!(report.compile_us.is_some());
        assert!(report.throughput_mb_per_sec > 0.0);
        assert_eq!(report.edit_count, 10);
        assert!(report.final_lossless_verified);
        assert!(report.final_eq_fresh_verified);
        assert!(
            report.decl_reuse_ratio > 0.5,
            "expected >50% decl reuse across 40 functions, got {}",
            report.decl_reuse_ratio
        );
    }
}
