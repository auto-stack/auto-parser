use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use ace_core::atom_text::Span;
use ace_core::source::ast::{Item, Program};
use ace_syntax_runtime::program::GrammarProgram;
use auto_parser_core::{IncrementalStats, ParserSession, TextEditSpec};
use serde::Serialize;

use crate::domain::{shift_item_spans, DialectDomainRow, DomainDesugarTask, PluginOverrides};
use crate::error::{DialectDiagnostic, DialectError, Result};
use crate::pipeline::{lower_program_to_hir, HirArtifact};
use crate::project::{
    check_cst_syntax_ok, collect_declared_records, extract_top_unit_signature,
    project_single_top_node, top_level_nodes,
};
use crate::schema::{DialectProgram, DialectUnitKind, UnitDeclSpec};

/// Non-cryptographic FNV-1a 64-bit content fingerprint matching `auto-lang` `units.rs`.
pub fn content_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Logical incremental unit key (`module_fp + owner + kind + ordinal`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct DialectUnitKey {
    pub module_fp: u64,
    pub owner: String,
    pub kind: DialectUnitKind,
    pub ordinal: u32,
}

/// Tier A shallow signature entry extracted without projecting any cold function body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ItemTreeEntry {
    pub key: DialectUnitKey,
    pub name: String,
    pub kind: DialectUnitKind,
    pub span: (u64, u64),
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_span: Option<(u64, u64)>,
    pub sig_hash: u64,
    pub content_hash: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_hash: Option<u64>,
    pub signature_version: u64,
    pub content_version: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ret_type: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arms: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub referenced_names: Vec<String>,
}

/// Immutable Tier A skeleton index for a parsed source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DialectItemTree {
    pub module_path: String,
    pub module_fp: u64,
    pub entries: Vec<ItemTreeEntry>,
    pub exports: Vec<String>,
    pub whole_file_fallback: bool,
}

/// Observable projection accounting reported by Tier A extraction and Tier B incremental edits.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ProjectionMeter {
    pub produced_units: usize,
    pub reused_units: usize,
    pub discarded_units: usize,
    pub body_projections: usize,
    pub tier_a_only_bodies_skipped: usize,
    pub whole_file_fallback: bool,
}

/// Structural / interface change event emitted when transitioning between unit catalog snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum UnitChangeEvent {
    UnitAdded {
        key: DialectUnitKey,
    },
    UnitRemoved {
        key: DialectUnitKey,
    },
    SignatureChanged {
        key: DialectUnitKey,
        old_version: u64,
        new_version: u64,
        dependents: Vec<String>,
    },
    BodyChanged {
        key: DialectUnitKey,
    },
    TopologyReordered {
        owner: String,
        kind: DialectUnitKind,
    },
}

/// Immutable sealed unit payload stored inside an `Rc` and never mutated in place.
#[derive(Debug, Clone)]
pub struct SealedUnit {
    pub key: DialectUnitKey,
    pub sig_hash: u64,
    pub content_hash: u64,
    pub body_hash: Option<u64>,
    pub mint_span: Span,
    pub item: Option<Item>,
    pub domain_row: Option<DialectDomainRow>,
    pub domain_task: Option<DomainDesugarTask>,
    pub referenced_names: Vec<String>,
}

/// Wrapper entry associating a shared `Rc<SealedUnit>` with mutable-across-revisions wrapper spans.
#[derive(Debug, Clone)]
pub struct UnitEntry {
    pub key: DialectUnitKey,
    pub unit: Rc<SealedUnit>,
    pub current_span: Span,
    pub current_body_span: Option<Span>,
    pub signature_version: u64,
    pub content_version: u64,
}

/// Immutable snapshot published by `DialectUnitSession`.
#[derive(Debug, Clone)]
pub struct UnitCatalogSnapshot {
    pub generation: u64,
    pub source: String,
    pub module_path: String,
    pub item_tree: DialectItemTree,
    pub entries: Vec<UnitEntry>,
    pub whole_file_fallback: bool,
}

impl UnitCatalogSnapshot {
    /// Materialize a fresh `Program` + domain side-table by cloning each unit and shifting spans
    /// from `mint_span` to `current_span` without mutating any shared `Rc<SealedUnit>`.
    pub fn materialize_program(&self) -> (Program, Vec<DialectDomainRow>, Vec<DomainDesugarTask>) {
        let mut items = Vec::new();
        let mut domain_rows = Vec::new();
        let mut domain_tasks = Vec::new();
        for entry in &self.entries {
            let delta = entry.current_span.start as i64 - entry.unit.mint_span.start as i64;
            if let Some(ref item) = entry.unit.item {
                let mut cloned = item.clone();
                shift_item_spans(&mut cloned, delta);
                items.push(cloned);
            }
            if let Some(ref row) = entry.unit.domain_row {
                let mut cloned = row.clone();
                shift_domain_row_spans(&mut cloned, delta);
                domain_rows.push(cloned);
            }
            if let Some(ref task) = entry.unit.domain_task {
                let mut cloned = task.clone();
                shift_domain_task_spans(&mut cloned, delta, domain_rows.len().saturating_sub(1));
                domain_tasks.push(cloned);
            }
        }
        (Program { items }, domain_rows, domain_tasks)
    }

    /// Lower this immutable snapshot through `ace_core::verify` using its exact snapshot source.
    pub fn lower_to_hir(
        &self,
        grammar: &GrammarProgram,
        dialect: &DialectProgram,
        dialect_base_dir: Option<&Path>,
        plugin_overrides: Option<&PluginOverrides>,
    ) -> Result<HirArtifact> {
        let (program, domain_rows, domain_tasks) = self.materialize_program();
        lower_program_to_hir(
            grammar,
            dialect,
            program,
            domain_rows,
            domain_tasks,
            &self.source,
            &self.module_path,
            dialect_base_dir,
            plugin_overrides,
        )
    }
}

/// Outcome returned by `DialectUnitSession::apply_edits`.
#[derive(Debug, Clone, Serialize)]
pub struct UnitEditOutcome {
    pub generation: u64,
    pub parse_stats: IncrementalStats,
    pub meter: ProjectionMeter,
    pub events: Vec<UnitChangeEvent>,
}

/// Shift all UTF-8 byte spans inside a `DialectDomainRow` tree by `delta` (saturating at 0).
pub fn shift_domain_row_spans(row: &mut DialectDomainRow, delta: i64) {
    if delta == 0 {
        return;
    }
    row.start = shift_u64(row.start, delta);
    row.end = shift_u64(row.end, delta);
    row.aux_start = row.aux_start.map(|v| shift_u64(v, delta));
    row.aux_end = row.aux_end.map(|v| shift_u64(v, delta));
    for child in &mut row.children {
        shift_domain_row_spans(child, delta);
    }
}

fn shift_domain_task_spans(task: &mut DomainDesugarTask, delta: i64, row_index: usize) {
    let shift_span = |sp: &mut Span| {
        if delta != 0 {
            sp.start = ((sp.start as i64 + delta).max(0)) as usize;
            sp.end = ((sp.end as i64 + delta).max(0)) as usize;
        }
    };
    match task {
        DomainDesugarTask::Template {
            node_name,
            node_span,
            row_index: ri,
            fields,
            handlers,
            evals,
            ..
        } => {
            *ri = row_index;
            if let Some(id) = node_name {
                shift_span(&mut id.span);
            }
            shift_span(node_span);
            for f in fields {
                shift_span(&mut f.name.span);
                shift_span(&mut f.span);
                let mut tmp = Item::Fn(dummy_fn_for_type_and_expr(
                    f.ty.clone(),
                    f.init.clone(),
                ));
                shift_item_spans(&mut tmp, delta);
                if let Item::Fn(fn_item) = tmp {
                    f.ty = fn_item.ret;
                    if let Some(ace_core::source::ast::Stmt::Return { value, .. }) =
                        fn_item.body.stmts.first().cloned()
                    {
                        f.init = value;
                    }
                }
            }
            for h in handlers {
                shift_span(&mut h.span);
                shift_span(&mut h.name.span);
                let mut tmp = Item::Fn(ace_core::source::ast::FnItem {
                    name: h.name.clone(),
                    type_params: Vec::new(),
                    params: h.params.clone(),
                    ret: h.ret.clone(),
                    body: h.body.clone(),
                    span: h.span,
                    receiver: ace_core::source::ast::Receiver::Free,
                    owner: None,
                    script: false,
                    proto: false,
                    test_attribute: None,
                });
                shift_item_spans(&mut tmp, delta);
                if let Item::Fn(fn_item) = tmp {
                    h.params = fn_item.params;
                    h.ret = fn_item.ret;
                    h.body = fn_item.body;
                }
            }
            for ev in evals {
                shift_span(&mut ev.span);
                let mut tmp = Item::Fn(dummy_fn_for_type_and_expr(
                    ev.ret.clone(),
                    ev.expr.clone(),
                ));
                shift_item_spans(&mut tmp, delta);
                if let Item::Fn(fn_item) = tmp {
                    ev.ret = fn_item.ret;
                    if let Some(ace_core::source::ast::Stmt::Return { value, .. }) =
                        fn_item.body.stmts.first().cloned()
                    {
                        ev.expr = value;
                    }
                }
            }
        }
        DomainDesugarTask::CteAbc {
            node_span,
            row_index: ri,
            ..
        } => {
            *ri = row_index;
            shift_span(node_span);
        }
    }
}

fn dummy_fn_for_type_and_expr(
    ty: ace_core::source::ast::TypeAnn,
    expr: ace_core::source::ast::Expr,
) -> ace_core::source::ast::FnItem {
    ace_core::source::ast::FnItem {
        name: ace_core::source::ast::Ident {
            name: String::new(),
            span: Span { start: 0, end: 0 },
        },
        type_params: Vec::new(),
        params: Vec::new(),
        ret: ty,
        body: ace_core::source::ast::Block {
            stmts: vec![ace_core::source::ast::Stmt::Return {
                value: expr,
                span: Span { start: 0, end: 0 },
            }],
            span: Span { start: 0, end: 0 },
        },
        span: Span { start: 0, end: 0 },
        receiver: ace_core::source::ast::Receiver::Free,
        owner: None,
        script: false,
        proto: false,
        test_attribute: None,
    }
}

fn shift_u64(v: u64, delta: i64) -> u64 {
    ((v as i64 + delta).max(0)) as u64
}

fn find_unit_spec(dialect: &DialectProgram, rule_kind: u32) -> Option<&UnitDeclSpec> {
    dialect.units.iter().find(|u| u.rule_kind == rule_kind)
}

fn build_item_tree_internal(
    session: &ParserSession,
    source: &str,
    dialect: &DialectProgram,
    module_path: &str,
) -> Result<(DialectItemTree, Vec<(u32, DialectUnitKey)>, ProjectionMeter)> {
    check_cst_syntax_ok(session)?;
    let module_fp = content_hash(module_path.as_bytes());
    let top_nodes = top_level_nodes(session, dialect);
    let tree = &session.output().tree;

    if dialect.units.is_empty() {
        let mut meter = ProjectionMeter {
            whole_file_fallback: true,
            ..ProjectionMeter::default()
        };
        meter.tier_a_only_bodies_skipped = 0;
        return Ok((
            DialectItemTree {
                module_path: module_path.to_string(),
                module_fp,
                entries: Vec::new(),
                exports: Vec::new(),
                whole_file_fallback: true,
            },
            top_nodes
                .into_iter()
                .enumerate()
                .map(|(i, nid)| {
                    (
                        nid,
                        DialectUnitKey {
                            module_fp,
                            owner: format!("__fallback_{i}"),
                            kind: DialectUnitKind::Domain,
                            ordinal: i as u32,
                        },
                    )
                })
                .collect(),
            meter,
        ));
    }

    let mut ordinals: HashMap<(String, DialectUnitKind), u32> = HashMap::new();
    let mut entries = Vec::with_capacity(top_nodes.len());
    let mut node_keys = Vec::with_capacity(top_nodes.len());
    let mut exports = Vec::new();
    let mut total_body_proj = 0usize;
    let mut skipped_bodies = 0usize;
    let mut whole_file_fallback = false;

    for nid in top_nodes {
        let kind = tree.kind(nid);
        let Some(spec) = find_unit_spec(dialect, kind) else {
            whole_file_fallback = true;
            continue;
        };
        let (raw_sig, bp) = extract_top_unit_signature(session, source, dialect, nid, spec)
            .map_err(|d| DialectError::Project(vec![d]))?;
        total_body_proj += bp;
        if raw_sig.body_span.is_some() {
            skipped_bodies += 1;
        }
        let ord_slot = ordinals
            .entry((raw_sig.name.clone(), spec.kind))
            .or_insert(0);
        let ordinal = *ord_slot;
        *ord_slot += 1;
        let key = DialectUnitKey {
            module_fp,
            owner: raw_sig.name.clone(),
            kind: spec.kind,
            ordinal,
        };
        let full_slice = source
            .get(raw_sig.span.start..raw_sig.span.end)
            .unwrap_or("");
        let body_hash = raw_sig
            .body_span
            .and_then(|bs| source.get(bs.start..bs.end))
            .map(|s| content_hash(s.as_bytes()));
        let sig_bytes = format!(
            "{:?}|{}|({}){}|{:?}|{:?}",
            spec.kind,
            raw_sig.name,
            raw_sig.params.join(","),
            raw_sig.ret_type.as_deref().unwrap_or(""),
            raw_sig.fields,
            raw_sig.arms
        );
        let sig_hash = content_hash(sig_bytes.as_bytes());
        let c_hash = content_hash(full_slice.as_bytes());

        exports.push(raw_sig.name.clone());
        node_keys.push((nid, key.clone()));
        entries.push(ItemTreeEntry {
            key,
            name: raw_sig.name,
            kind: spec.kind,
            span: (raw_sig.span.start as u64, raw_sig.span.end as u64),
            body_span: raw_sig
                .body_span
                .map(|bs| (bs.start as u64, bs.end as u64)),
            sig_hash,
            content_hash: c_hash,
            body_hash,
            signature_version: 1,
            content_version: 1,
            params: raw_sig.params,
            ret_type: raw_sig.ret_type,
            fields: raw_sig.fields,
            arms: raw_sig.arms,
            referenced_names: raw_sig.referenced_names,
        });
    }

    let meter = ProjectionMeter {
        produced_units: 0,
        reused_units: 0,
        discarded_units: 0,
        body_projections: total_body_proj,
        tier_a_only_bodies_skipped: skipped_bodies,
        whole_file_fallback,
    };

    Ok((
        DialectItemTree {
            module_path: module_path.to_string(),
            module_fp,
            entries,
            exports,
            whole_file_fallback,
        },
        node_keys,
        meter,
    ))
}

/// Extract Tier A `DialectItemTree` from an already-parsed `ParserSession` (ZERO cold body projections).
pub fn extract_item_tree(
    session: &ParserSession,
    source: &str,
    dialect: &DialectProgram,
    module_path: &str,
) -> Result<(DialectItemTree, ProjectionMeter)> {
    let (tree, _keys, meter) = build_item_tree_internal(session, source, dialect, module_path)?;
    Ok((tree, meter))
}

/// Positive control for Tier A: explicitly project ONLY the unit identified by `key`.
pub fn project_unit_body_by_key(
    session: &ParserSession,
    source: &str,
    dialect: &DialectProgram,
    item_tree: &DialectItemTree,
    key: &DialectUnitKey,
) -> Result<(Item, ProjectionMeter)> {
    check_cst_syntax_ok(session)?;
    let (_tree, node_keys, _) =
        build_item_tree_internal(session, source, dialect, &item_tree.module_path)?;
    let top_nodes = top_level_nodes(session, dialect);
    let declared_records = collect_declared_records(session, source, dialect, &top_nodes);
    let (nid, _) = node_keys
        .into_iter()
        .find(|(_, k)| k == key)
        .ok_or_else(|| {
            DialectError::Project(vec![DialectDiagnostic::unspanned(
                "dialect.unit-not-found",
                "units",
                format!("unit `{}` ({:?}#{}) not found", key.owner, key.kind, key.ordinal),
            )])
        })?;
    let (item_opt, _row, _task, bp) =
        project_single_top_node(session, source, dialect, &declared_records, nid, 0)
            .map_err(|d| DialectError::Project(vec![d]))?;
    let item = item_opt.ok_or_else(|| {
        DialectError::Project(vec![DialectDiagnostic::unspanned(
            "dialect.unit-no-ast-item",
            "units",
            format!("unit `{}` produced no AST item", key.owner),
        )])
    })?;
    Ok((
        item,
        ProjectionMeter {
            produced_units: 1,
            reused_units: 0,
            discarded_units: 0,
            body_projections: bp,
            tier_a_only_bodies_skipped: 0,
            whole_file_fallback: item_tree.whole_file_fallback,
        },
    ))
}

/// Stateful Tier B incremental unit projection session backed by `ParserSession` and immutable
/// `Rc<SealedUnit>` snapshots.
pub struct DialectUnitSession {
    grammar: GrammarProgram,
    dialect: DialectProgram,
    parser: ParserSession,
    snapshot: Rc<UnitCatalogSnapshot>,
    last_discarded_units: usize,
}

impl DialectUnitSession {
    /// Parse `source` from scratch and populate the initial immutable `UnitCatalogSnapshot`.
    pub fn new(
        grammar: GrammarProgram,
        dialect: DialectProgram,
        source: &str,
        module_path: &str,
    ) -> Result<(Self, ProjectionMeter)> {
        let parser = ParserSession::new(grammar.clone(), source)?;
        let (snap, meter, _events) =
            build_snapshot(&parser, source, &dialect, module_path, 1, None)?;
        Ok((
            Self {
                grammar,
                dialect,
                parser,
                snapshot: Rc::new(snap),
                last_discarded_units: 0,
            },
            meter,
        ))
    }

    pub fn snapshot(&self) -> Rc<UnitCatalogSnapshot> {
        Rc::clone(&self.snapshot)
    }

    pub fn last_discarded_units(&self) -> usize {
        self.last_discarded_units
    }

    pub fn materialize_program(&self) -> (Program, Vec<DialectDomainRow>, Vec<DomainDesugarTask>) {
        self.snapshot.materialize_program()
    }

    pub fn lower_to_hir(
        &self,
        dialect_base_dir: Option<&Path>,
        plugin_overrides: Option<&PluginOverrides>,
    ) -> Result<HirArtifact> {
        self.snapshot.lower_to_hir(
            &self.grammar,
            &self.dialect,
            dialect_base_dir,
            plugin_overrides,
        )
    }

    /// Apply edits transactionally: on syntax or projection failure, the previous CST and
    /// `Rc<UnitCatalogSnapshot>` are preserved untouched and `last_discarded_units` is updated.
    pub fn apply_edits(&mut self, edits: &[TextEditSpec]) -> Result<UnitEditOutcome> {
        let prev = Rc::clone(&self.snapshot);
        let dialect = &self.dialect;
        let module_path = prev.module_path.clone();
        let next_gen = prev.generation + 1;
        let mut discarded = 0usize;

        let res: Result<(IncrementalStats, (UnitCatalogSnapshot, ProjectionMeter, Vec<UnitChangeEvent>))> =
            self.parser.apply_edits_transactional(edits, |session, _stats| {
                let new_source = session.source_text()?;
                match build_snapshot(session, &new_source, dialect, &module_path, next_gen, Some(&prev)) {
                    Ok(ok) => Ok(ok),
                    Err(err) => {
                        discarded = 1;
                        Err(err)
                    }
                }
            });

        match res {
            Ok((parse_stats, (new_snap, meter, events))) => {
                self.last_discarded_units = 0;
                self.snapshot = Rc::new(new_snap);
                Ok(UnitEditOutcome {
                    generation: next_gen,
                    parse_stats,
                    meter,
                    events,
                })
            }
            Err(err) => {
                self.last_discarded_units = discarded.max(1);
                Err(err)
            }
        }
    }
}

fn build_snapshot(
    session: &ParserSession,
    source: &str,
    dialect: &DialectProgram,
    module_path: &str,
    generation: u64,
    prev: Option<&UnitCatalogSnapshot>,
) -> Result<(UnitCatalogSnapshot, ProjectionMeter, Vec<UnitChangeEvent>)> {
    let (mut item_tree, node_keys, _tier_a_meter) =
        build_item_tree_internal(session, source, dialect, module_path)?;
    let whole_file_fallback = item_tree.whole_file_fallback
        || prev.is_some_and(|p| p.whole_file_fallback);
    item_tree.whole_file_fallback = whole_file_fallback;

    let top_nodes = top_level_nodes(session, dialect);
    let declared_records = collect_declared_records(session, source, dialect, &top_nodes);

    let mut events = Vec::new();
    let mut prev_by_key: HashMap<&DialectUnitKey, &UnitEntry> = HashMap::new();
    let mut prev_tree_by_key: HashMap<&DialectUnitKey, &ItemTreeEntry> = HashMap::new();
    let mut prev_counts: BTreeMap<(String, DialectUnitKind), usize> = BTreeMap::new();
    if let Some(p) = prev {
        for e in &p.entries {
            prev_by_key.insert(&e.key, e);
            *prev_counts
                .entry((e.key.owner.clone(), e.key.kind))
                .or_insert(0) += 1;
        }
        for te in &p.item_tree.entries {
            prev_tree_by_key.insert(&te.key, te);
        }
    }

    let mut new_counts: BTreeMap<(String, DialectUnitKind), usize> = BTreeMap::new();
    for te in &item_tree.entries {
        *new_counts
            .entry((te.key.owner.clone(), te.key.kind))
            .or_insert(0) += 1;
    }

    let mut reordered_groups: HashSet<(String, DialectUnitKind)> = HashSet::new();
    if prev.is_some() {
        let mut all_groups: HashSet<(String, DialectUnitKind)> = HashSet::new();
        for k in prev_counts.keys().chain(new_counts.keys()) {
            all_groups.insert(k.clone());
        }
        for g in all_groups {
            let pc = prev_counts.get(&g).copied().unwrap_or(0);
            let nc = new_counts.get(&g).copied().unwrap_or(0);
            if pc != nc && pc > 0 && nc > 0 {
                reordered_groups.insert(g.clone());
                events.push(UnitChangeEvent::TopologyReordered {
                    owner: g.0,
                    kind: g.1,
                });
            }
        }
    }

    // Track changed type/enum/record names to invalidate referencing dependents.
    let mut changed_types: HashSet<String> = HashSet::new();
    let ref_snapshot: Vec<(DialectUnitKey, String, Vec<String>)> = item_tree
        .entries
        .iter()
        .map(|e| (e.key.clone(), e.name.clone(), e.referenced_names.clone()))
        .collect();
    if prev.is_some() {
        for te in &mut item_tree.entries {
            if let Some(old_te) = prev_tree_by_key.get(&te.key) {
                if te.sig_hash != old_te.sig_hash {
                    te.signature_version = old_te.signature_version + 1;
                    te.content_version = old_te.content_version + 1;
                    if matches!(te.kind, DialectUnitKind::Record | DialectUnitKind::Enum) {
                        changed_types.insert(te.name.clone());
                    }
                    let deps: Vec<String> = ref_snapshot
                        .iter()
                        .filter(|(ok, _, refs)| ok != &te.key && refs.iter().any(|n| n == &te.name))
                        .map(|(_, oname, _)| oname.clone())
                        .collect();
                    events.push(UnitChangeEvent::SignatureChanged {
                        key: te.key.clone(),
                        old_version: old_te.signature_version,
                        new_version: te.signature_version,
                        dependents: deps,
                    });
                } else if te.content_hash != old_te.content_hash {
                    te.signature_version = old_te.signature_version;
                    te.content_version = old_te.content_version + 1;
                    events.push(UnitChangeEvent::BodyChanged {
                        key: te.key.clone(),
                    });
                } else {
                    te.signature_version = old_te.signature_version;
                    te.content_version = old_te.content_version;
                }
            } else {
                if matches!(te.kind, DialectUnitKind::Record | DialectUnitKind::Enum) {
                    changed_types.insert(te.name.clone());
                }
                events.push(UnitChangeEvent::UnitAdded {
                    key: te.key.clone(),
                });
            }
        }
        let new_keys: HashSet<&DialectUnitKey> =
            item_tree.entries.iter().map(|e| &e.key).collect();
        if let Some(p) = prev {
            for old_e in &p.entries {
                if !new_keys.contains(&old_e.key) {
                    if matches!(
                        old_e.key.kind,
                        DialectUnitKind::Record | DialectUnitKind::Enum
                    ) {
                        changed_types.insert(old_e.key.owner.clone());
                    }
                    events.push(UnitChangeEvent::UnitRemoved {
                        key: old_e.key.clone(),
                    });
                }
            }
        }
    }

    let mut entries = Vec::with_capacity(node_keys.len());
    let mut produced = 0usize;
    let mut reused = 0usize;
    let mut total_body_projections = 0usize;
    let mut domain_row_idx = 0usize;
    let mut diags = Vec::new();

    for (idx, (nid, key)) in node_keys.iter().enumerate() {
        let te = item_tree.entries.get(idx);
        let can_reuse = !whole_file_fallback
            && prev.is_some()
            && !reordered_groups.contains(&(key.owner.clone(), key.kind))
            && te.is_some_and(|t| {
                !t.referenced_names.iter().any(|n| changed_types.contains(n))
            });

        if can_reuse {
            if let (Some(old_entry), Some(new_te)) = (prev_by_key.get(key), te) {
                if old_entry.unit.sig_hash == new_te.sig_hash
                    && old_entry.unit.content_hash == new_te.content_hash
                {
                    let has_domain_row = old_entry.unit.domain_row.is_some();
                    if has_domain_row {
                        domain_row_idx += 1;
                    }
                    entries.push(UnitEntry {
                        key: key.clone(),
                        unit: Rc::clone(&old_entry.unit),
                        current_span: Span {
                            start: new_te.span.0 as usize,
                            end: new_te.span.1 as usize,
                        },
                        current_body_span: new_te.body_span.map(|(s, e)| Span {
                            start: s as usize,
                            end: e as usize,
                        }),
                        signature_version: new_te.signature_version,
                        content_version: new_te.content_version,
                    });
                    reused += 1;
                    continue;
                }
            }
        }

        match project_single_top_node(session, source, dialect, &declared_records, *nid, domain_row_idx) {
            Ok((item, domain_row, domain_task, bp)) => {
                total_body_projections += bp;
                if domain_row.is_some() {
                    domain_row_idx += 1;
                }
                let (ns, ne) = session.output().tree.abs_range(*nid);
                let cur_span = Span {
                    start: ns as usize,
                    end: ne as usize,
                };
                let cur_body = te.and_then(|t| {
                    t.body_span.map(|(s, e)| Span {
                        start: s as usize,
                        end: e as usize,
                    })
                });
                let (sig_hash, c_hash, body_hash, sig_ver, c_ver, refs) = match te {
                    Some(t) => (
                        t.sig_hash,
                        t.content_hash,
                        t.body_hash,
                        t.signature_version,
                        t.content_version,
                        t.referenced_names.clone(),
                    ),
                    None => (
                        0,
                        content_hash(
                            source
                                .get(cur_span.start..cur_span.end)
                                .unwrap_or("")
                                .as_bytes(),
                        ),
                        None,
                        1,
                        1,
                        Vec::new(),
                    ),
                };
                let sealed = Rc::new(SealedUnit {
                    key: key.clone(),
                    sig_hash,
                    content_hash: c_hash,
                    body_hash,
                    mint_span: cur_span,
                    item,
                    domain_row,
                    domain_task,
                    referenced_names: refs,
                });
                entries.push(UnitEntry {
                    key: key.clone(),
                    unit: sealed,
                    current_span: cur_span,
                    current_body_span: cur_body,
                    signature_version: sig_ver,
                    content_version: c_ver,
                });
                produced += 1;
            }
            Err(d) => diags.push(d),
        }
    }

    if !diags.is_empty() {
        return Err(DialectError::Project(diags));
    }

    let meter = ProjectionMeter {
        produced_units: produced,
        reused_units: reused,
        discarded_units: 0,
        body_projections: total_body_projections,
        tier_a_only_bodies_skipped: 0,
        whole_file_fallback,
    };

    Ok((
        UnitCatalogSnapshot {
            generation,
            source: source.to_string(),
            module_path: module_path.to_string(),
            item_tree,
            entries,
            whole_file_fallback,
        },
        meter,
        events,
    ))
}
