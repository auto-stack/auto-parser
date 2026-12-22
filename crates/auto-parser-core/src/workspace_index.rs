use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use ace_syntax_runtime::program::GrammarProgram;
use serde::Serialize;

use crate::error::Result;
use crate::symbols::{
    extract_file_symbols_from_text, FileSymbolTable, SymbolEntry, SymbolKind, SymbolProgram,
};

const MAX_NAV_RESULTS: usize = 512;

/// Hard resource budget constraining an in-process `WorkspaceSymbolIndex`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct WorkspaceIndexBudget {
    pub max_files: usize,
    pub max_file_bytes: usize,
    pub max_total_bytes: usize,
}

impl Default for WorkspaceIndexBudget {
    fn default() -> Self {
        Self {
            max_files: 512,
            max_file_bytes: 512 * 1024,
            max_total_bytes: 16 * 1024 * 1024,
        }
    }
}

/// Outcome returned when upserting one file's extracted `FileSymbolTable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct WorkspaceUpdateOutcome {
    pub interface_changed: bool,
    pub cross_file_rebuilds: u64,
    pub skipped_budget: bool,
    pub cancelled: bool,
}

/// Summary returned after a lazy directory scan into `WorkspaceSymbolIndex`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ScanReport {
    pub scanned_files: usize,
    pub updated_files: usize,
    pub skipped_unchanged: usize,
    pub skipped_budget_files: usize,
    pub cancelled: bool,
}

/// Aggregate memory/cardinality metrics for a `WorkspaceSymbolIndex`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct WorkspaceIndexStats {
    pub indexed_files: usize,
    pub total_bytes: usize,
    pub total_declarations: usize,
    pub cross_file_rebuilds: u64,
}

/// 1-based UTF-8 navigation target returned by `find_definitions` / `find_references`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct NavLocation {
    pub uri: String,
    pub line: u64,
    pub col: u64,
    pub end_line: u64,
    pub end_col: u64,
}

/// Flattened declaration record indexed by name across the workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkspaceSymbolMatch {
    pub uri: String,
    pub name: String,
    pub kind: SymbolKind,
    pub scope_path: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ret_hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc_summary: Option<String>,
    pub line: u64,
    pub col: u64,
    pub end_line: u64,
    pub end_col: u64,
    pub name_line: u64,
    pub name_col: u64,
    pub name_end_line: u64,
    pub name_end_col: u64,
}

/// Lightweight signature/doc hover summary served purely from Tier A symbols.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HoverSummary {
    pub name: String,
    pub kind: SymbolKind,
    pub scope_path: Vec<String>,
    pub signature: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc_summary: Option<String>,
    pub uri: String,
    pub line: u64,
    pub col: u64,
}

struct IndexedFile {
    table: FileSymbolTable,
    text_bytes: usize,
    mtime_secs: Option<u64>,
    file_len: Option<u64>,
}

/// Pure Layer A, `Send + Sync`, bounded in-process workspace symbol & navigation index.
#[derive(Default)]
pub struct WorkspaceSymbolIndex {
    budget: WorkspaceIndexBudget,
    files: BTreeMap<String, IndexedFile>,
    by_name: HashMap<String, Vec<WorkspaceSymbolMatch>>,
    total_bytes: usize,
    cross_file_rebuilds: u64,
}

impl WorkspaceSymbolIndex {
    pub fn new(budget: WorkspaceIndexBudget) -> Self {
        Self {
            budget,
            files: BTreeMap::new(),
            by_name: HashMap::new(),
            total_bytes: 0,
            cross_file_rebuilds: 0,
        }
    }

    pub fn budget(&self) -> WorkspaceIndexBudget {
        self.budget
    }

    pub fn stats(&self) -> WorkspaceIndexStats {
        let total_declarations = self.by_name.values().map(Vec::len).sum();
        WorkspaceIndexStats {
            indexed_files: self.files.len(),
            total_bytes: self.total_bytes,
            total_declarations,
            cross_file_rebuilds: self.cross_file_rebuilds,
        }
    }

    pub fn file_symbols(&self, uri: &str) -> Option<&[SymbolEntry]> {
        self.files.get(uri).map(|f| f.table.symbols.as_slice())
    }

    /// Upserts one file's extracted symbol table, enforcing budgets and avoiding cross-file
    /// rebuilds when only cold function bodies or byte offsets changed.
    pub fn upsert_file_table(
        &mut self,
        table: FileSymbolTable,
        text_bytes: usize,
    ) -> WorkspaceUpdateOutcome {
        self.upsert_file_table_with_meta(table, text_bytes, None, None)
    }

    fn upsert_file_table_with_meta(
        &mut self,
        table: FileSymbolTable,
        text_bytes: usize,
        mtime_secs: Option<u64>,
        file_len: Option<u64>,
    ) -> WorkspaceUpdateOutcome {
        if text_bytes > self.budget.max_file_bytes {
            return WorkspaceUpdateOutcome {
                interface_changed: false,
                cross_file_rebuilds: self.cross_file_rebuilds,
                skipped_budget: true,
                cancelled: false,
            };
        }

        let prev_bytes = self.files.get(&table.uri).map_or(0, |f| f.text_bytes);
        let is_new = !self.files.contains_key(&table.uri);
        let projected_total = self.total_bytes.saturating_sub(prev_bytes).saturating_add(text_bytes);
        if (is_new && self.files.len() >= self.budget.max_files)
            || projected_total > self.budget.max_total_bytes
        {
            return WorkspaceUpdateOutcome {
                interface_changed: false,
                cross_file_rebuilds: self.cross_file_rebuilds,
                skipped_budget: true,
                cancelled: false,
            };
        }

        let interface_changed = self
            .files
            .get(&table.uri)
            .is_none_or(|prev| prev.table.interface_hash != table.interface_hash);

        let uri = table.uri.clone();
        if interface_changed {
            self.remove_name_entries(&uri);
            self.insert_name_entries(&uri, &table.symbols);
            self.cross_file_rebuilds += 1;
        } else {
            // Refresh line/col spans in place without counting a cross-file rebuild.
            self.refresh_name_locations(&uri, &table.symbols);
        }

        self.total_bytes = projected_total;
        self.files.insert(
            uri,
            IndexedFile {
                table,
                text_bytes,
                mtime_secs,
                file_len,
            },
        );

        WorkspaceUpdateOutcome {
            interface_changed,
            cross_file_rebuilds: self.cross_file_rebuilds,
            skipped_budget: false,
            cancelled: false,
        }
    }

    pub fn remove_file(&mut self, uri: &str) -> bool {
        let Some(removed) = self.files.remove(uri) else {
            return false;
        };
        self.total_bytes = self.total_bytes.saturating_sub(removed.text_bytes);
        self.remove_name_entries(uri);
        self.cross_file_rebuilds += 1;
        true
    }

    /// Deterministically scans `root` for files matching `suffixes`, skipping `open_uris`,
    /// unchanged `(mtime, len)` entries, build/vcs directories, and stopping cleanly on `cancel`.
    #[allow(clippy::too_many_arguments)]
    pub fn scan_workspace_dir(
        &mut self,
        root: &Path,
        suffixes: &[String],
        program: &GrammarProgram,
        sym_prog: &SymbolProgram,
        open_uris: &HashSet<String>,
        cancel: &AtomicBool,
    ) -> Result<ScanReport> {
        let mut report = ScanReport {
            scanned_files: 0,
            updated_files: 0,
            skipped_unchanged: 0,
            skipped_budget_files: 0,
            cancelled: false,
        };
        if !root.is_dir() || suffixes.is_empty() {
            return Ok(report);
        }
        let mut pending = vec![root.to_path_buf()];
        while let Some(dir) = pending.pop() {
            if cancel.load(Ordering::Acquire) {
                report.cancelled = true;
                return Ok(report);
            }
            let Ok(rd) = fs::read_dir(&dir) else {
                continue;
            };
            let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                if cancel.load(Ordering::Acquire) {
                    report.cancelled = true;
                    return Ok(report);
                }
                let path = entry.path();
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if ft.is_symlink() {
                    continue;
                }
                if ft.is_dir() {
                    let name = entry.file_name();
                    let name_s = name.to_string_lossy();
                    if matches!(
                        name_s.as_ref(),
                        ".git" | "target" | "node_modules" | ".worktree" | ".wt"
                    ) {
                        continue;
                    }
                    pending.push(path);
                    continue;
                }
                if !ft.is_file() {
                    continue;
                }
                let file_name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if !suffixes
                    .iter()
                    .any(|sfx| file_name.ends_with(&sfx.to_ascii_lowercase()))
                {
                    continue;
                }
                let uri = file_path_to_uri(&path);
                if open_uris.contains(&uri) {
                    report.skipped_unchanged += 1;
                    continue;
                }
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let file_len = meta.len();
                let mtime_secs = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs());

                if file_len as usize > self.budget.max_file_bytes {
                    report.skipped_budget_files += 1;
                    continue;
                }
                if let Some(existing) = self.files.get(&uri) {
                    if existing.file_len == Some(file_len) && existing.mtime_secs == mtime_secs {
                        report.skipped_unchanged += 1;
                        continue;
                    }
                }
                report.scanned_files += 1;
                let Ok(text) = fs::read_to_string(&path) else {
                    continue;
                };
                let text_bytes = text.len();
                let Ok(table) = extract_file_symbols_from_text(&uri, program, sym_prog, &text)
                else {
                    continue;
                };
                let outcome =
                    self.upsert_file_table_with_meta(table, text_bytes, mtime_secs, Some(file_len));
                if outcome.skipped_budget {
                    report.skipped_budget_files += 1;
                } else {
                    report.updated_files += 1;
                }
            }
        }
        Ok(report)
    }

    /// Resolves the identifier token or declaration name at 1-based `(line_1, col_1)`.
    pub fn identifier_at(&self, uri: &str, line_1: u64, col_1: u64) -> Option<String> {
        let file = self.files.get(uri)?;
        for occ in &file.table.references {
            if pos_in_span(line_1, col_1, occ.line, occ.col, occ.end_line, occ.end_col, false) {
                return Some(occ.name.clone());
            }
        }
        if let Some(sym) = find_symbol_name_at(&file.table.symbols, line_1, col_1, false) {
            return Some(sym.name.clone());
        }
        for occ in &file.table.references {
            if pos_in_span(line_1, col_1, occ.line, occ.col, occ.end_line, occ.end_col, true) {
                return Some(occ.name.clone());
            }
        }
        find_symbol_name_at(&file.table.symbols, line_1, col_1, true).map(|s| s.name.clone())
    }

    /// Ranks definitions for the identifier at 1-based `(line_1, col_1)`:
    /// same-file declarations first, imported-module matches second, other workspace files third.
    pub fn find_definitions(&self, uri: &str, line_1: u64, col_1: u64) -> Vec<NavLocation> {
        let Some(name) = self.identifier_at(uri, line_1, col_1) else {
            return Vec::new();
        };
        let Some(matches) = self.by_name.get(&name) else {
            return Vec::new();
        };
        let imported_paths: Vec<&str> = self
            .files
            .get(uri)
            .map(|f| f.table.imports.iter().map(|i| i.path.as_str()).collect())
            .unwrap_or_default();

        let mut ranked: Vec<(u8, NavLocation)> = matches
            .iter()
            .map(|m| {
                let rank = if m.uri == uri {
                    0u8
                } else if imported_paths.iter().any(|p| uri_matches_import(&m.uri, p)) {
                    1u8
                } else {
                    2u8
                };
                (
                    rank,
                    NavLocation {
                        uri: m.uri.clone(),
                        line: m.name_line,
                        col: m.name_col,
                        end_line: m.name_end_line,
                        end_col: m.name_end_col,
                    },
                )
            })
            .collect();
        ranked.sort();
        ranked.dedup_by(|a, b| a.1 == b.1);
        ranked
            .into_iter()
            .take(MAX_NAV_RESULTS)
            .map(|(_, loc)| loc)
            .collect()
    }

    /// Returns deduplicated references for the identifier at 1-based `(line_1, col_1)`.
    pub fn find_references(
        &self,
        uri: &str,
        line_1: u64,
        col_1: u64,
        include_decl: bool,
    ) -> Vec<NavLocation> {
        let Some(name) = self.identifier_at(uri, line_1, col_1) else {
            return Vec::new();
        };
        let mut decl_locs = HashSet::new();
        if !include_decl {
            if let Some(matches) = self.by_name.get(&name) {
                for m in matches {
                    decl_locs.insert((m.uri.clone(), m.name_line, m.name_col));
                }
            }
        }
        let mut out = Vec::new();
        for (file_uri, file) in &self.files {
            for occ in &file.table.references {
                if occ.name != name {
                    continue;
                }
                if !include_decl
                    && decl_locs.contains(&(file_uri.clone(), occ.line, occ.col))
                {
                    continue;
                }
                out.push(NavLocation {
                    uri: file_uri.clone(),
                    line: occ.line,
                    col: occ.col,
                    end_line: occ.end_line,
                    end_col: occ.end_col,
                });
            }
        }
        if include_decl {
            if let Some(matches) = self.by_name.get(&name) {
                for m in matches {
                    out.push(NavLocation {
                        uri: m.uri.clone(),
                        line: m.name_line,
                        col: m.name_col,
                        end_line: m.name_end_line,
                        end_col: m.name_end_col,
                    });
                }
            }
        }
        out.sort();
        out.dedup();
        out.truncate(MAX_NAV_RESULTS);
        out
    }

    /// Builds a concise signature/doc hover summary for the symbol at 1-based `(line_1, col_1)`.
    pub fn hover_at(&self, uri: &str, line_1: u64, col_1: u64) -> Option<HoverSummary> {
        let name = self.identifier_at(uri, line_1, col_1)?;
        let matches = self.by_name.get(&name)?;
        let imported_paths: Vec<&str> = self
            .files
            .get(uri)
            .map(|f| f.table.imports.iter().map(|i| i.path.as_str()).collect())
            .unwrap_or_default();

        let best = matches.iter().min_by_key(|m| {
            let rank = if m.uri == uri {
                0u8
            } else if imported_paths.iter().any(|p| uri_matches_import(&m.uri, p)) {
                1u8
            } else {
                2u8
            };
            (rank, &m.uri, m.name_line, m.name_col)
        })?;
        Some(HoverSummary {
            name: best.name.clone(),
            kind: best.kind,
            scope_path: best.scope_path.clone(),
            signature: format_signature(best),
            doc_summary: best.doc_summary.clone(),
            uri: best.uri.clone(),
            line: best.name_line,
            col: best.name_col,
        })
    }

    /// Searches workspace symbols by case-insensitive substring match (empty query returns all up to `limit`).
    pub fn workspace_symbols(&self, query: &str, limit: usize) -> Vec<WorkspaceSymbolMatch> {
        let q = query.trim().to_ascii_lowercase();
        let mut out = Vec::new();
        for matches in self.by_name.values() {
            for m in matches {
                if q.is_empty() || m.name.to_ascii_lowercase().contains(&q) {
                    out.push(m.clone());
                }
            }
        }
        out.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then(a.uri.cmp(&b.uri))
                .then(a.name_line.cmp(&b.name_line))
                .then(a.name_col.cmp(&b.name_col))
        });
        out.truncate(limit);
        out
    }

    fn remove_name_entries(&mut self, uri: &str) {
        self.by_name.retain(|_, list| {
            list.retain(|m| m.uri != uri);
            !list.is_empty()
        });
    }

    fn insert_name_entries(&mut self, uri: &str, symbols: &[SymbolEntry]) {
        for sym in symbols {
            let rec = symbol_to_match(uri, sym);
            self.by_name.entry(sym.name.clone()).or_default().push(rec);
            self.insert_name_entries(uri, &sym.children);
        }
    }

    fn refresh_name_locations(&mut self, uri: &str, symbols: &[SymbolEntry]) {
        let mut fresh: HashMap<(String, Vec<String>, SymbolKind), Vec<&SymbolEntry>> =
            HashMap::new();
        fn collect<'a>(
            items: &'a [SymbolEntry],
            out: &mut HashMap<(String, Vec<String>, SymbolKind), Vec<&'a SymbolEntry>>,
        ) {
            for s in items {
                out.entry((s.name.clone(), s.scope_path.clone(), s.kind))
                    .or_default()
                    .push(s);
                collect(&s.children, out);
            }
        }
        collect(symbols, &mut fresh);
        for (name, list) in &mut self.by_name {
            let mut seen_counts: HashMap<(Vec<String>, SymbolKind), usize> = HashMap::new();
            for m in list.iter_mut() {
                if m.uri != uri {
                    continue;
                }
                let idx_ref = seen_counts
                    .entry((m.scope_path.clone(), m.kind))
                    .or_insert(0);
                let key = (name.clone(), m.scope_path.clone(), m.kind);
                if let Some(bucket) = fresh.get(&key) {
                    if let Some(sym) = bucket.get(*idx_ref) {
                        m.line = sym.line;
                        m.col = sym.col;
                        m.end_line = sym.end_line;
                        m.end_col = sym.end_col;
                        m.name_line = sym.name_line;
                        m.name_col = sym.name_col;
                        m.name_end_line = sym.name_end_line;
                        m.name_end_col = sym.name_end_col;
                    }
                }
                *idx_ref += 1;
            }
        }
    }
}

fn symbol_to_match(uri: &str, sym: &SymbolEntry) -> WorkspaceSymbolMatch {
    WorkspaceSymbolMatch {
        uri: uri.to_string(),
        name: sym.name.clone(),
        kind: sym.kind,
        scope_path: sym.scope_path.clone(),
        params: sym.params.clone(),
        ret_hint: sym.ret_hint.clone(),
        doc_summary: sym.doc_summary.clone(),
        line: sym.line,
        col: sym.col,
        end_line: sym.end_line,
        end_col: sym.end_col,
        name_line: sym.name_line,
        name_col: sym.name_col,
        name_end_line: sym.name_end_line,
        name_end_col: sym.name_end_col,
    }
}

fn format_signature(m: &WorkspaceSymbolMatch) -> String {
    let mut sig = format!("{} {}", m.kind.as_str(), m.name);
    if let Some(params) = &m.params {
        sig.push('(');
        sig.push_str(params);
        sig.push(')');
    } else if matches!(m.kind, SymbolKind::Function | SymbolKind::Method) {
        sig.push_str("()");
    }
    if let Some(ret) = &m.ret_hint {
        sig.push_str(": ");
        sig.push_str(ret);
    }
    sig
}

fn find_symbol_name_at<'a>(
    symbols: &'a [SymbolEntry],
    line_1: u64,
    col_1: u64,
    inclusive_end: bool,
) -> Option<&'a SymbolEntry> {
    for sym in symbols {
        if pos_in_span(
            line_1,
            col_1,
            sym.name_line,
            sym.name_col,
            sym.name_end_line,
            sym.name_end_col,
            inclusive_end,
        ) {
            return Some(sym);
        }
        if let Some(child_hit) = find_symbol_name_at(&sym.children, line_1, col_1, inclusive_end) {
            return Some(child_hit);
        }
    }
    None
}

fn pos_in_span(
    line: u64,
    col: u64,
    s_line: u64,
    s_col: u64,
    e_line: u64,
    e_col: u64,
    inclusive_end: bool,
) -> bool {
    if line < s_line || line > e_line {
        return false;
    }
    if line == s_line && col < s_col {
        return false;
    }
    if line == e_line {
        if inclusive_end {
            col <= e_col
        } else {
            col < e_col
        }
    } else {
        true
    }
}

fn uri_matches_import(uri: &str, import_path: &str) -> bool {
    let norm_imp = import_path
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_matches('/')
        .replace('.', "/");
    if norm_imp.is_empty() {
        return false;
    }
    let norm_uri = uri.replace('\\', "/").to_ascii_lowercase();
    let stem = norm_imp.to_ascii_lowercase();
    norm_uri.contains(&format!("/{stem}.")) || norm_uri.ends_with(&format!("/{stem}"))
}

fn file_path_to_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let stripped = raw.strip_prefix("//?/").unwrap_or(&raw);
    if stripped.starts_with('/') {
        format!("file://{stripped}")
    } else {
        format!("file:///{stripped}")
    }
}
