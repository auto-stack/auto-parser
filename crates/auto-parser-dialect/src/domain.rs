use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::Duration;

use ace_av_core::abc::decode_abc;
use ace_av_core::abc_verify::{verify_abc, LoadedModule};
use ace_av_core::contract::{ExecOutcome, Value, LANGUAGE_VALUES_CAPABILITY, TEXT_STR_ENTRY_CAPABILITY};
use ace_av_core::mir::{MirInstr, OwnerScope};
use ace_av_core::av::execute_entry_text;
use ace_av_core::{encode_abc, verify_mir, CancelFlag, ExecLimits};
use ace_core::atom_text::Span;
use ace_core::source::adapter::{compile_program_parts, RUNTIME_TEXT_CAPABILITY};
use ace_core::source::ast::{
    AggArmBody, AggMatchArm, Arg, Block, ClosureBody, EnumItem, Expr, ExprKind, FieldDecl, FnItem,
    Ident, Item, MatchPattern, NamedCtorField, Param, ParamMode, Program, Receiver, Stmt, TypeAnn,
    TypeItem, TypeRef,
};
use ace_core::source::parse_program_with;
use ace_core::source::SourceProfile;
use ace_core::verify::verify_auto_language;
use serde::Serialize;

use crate::error::{DialectDiagnostic, DialectError, Result};
use crate::schema::{DomainDesugarSpec, DomainTemplateOp};

/// Binding connecting a domain structure row to a generated hidden evaluation function.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DomainBinding {
    pub hidden_fn: String,
    pub def_id: String,
}

/// Static domain structure side-table row (aligned with `ace_core::source::domain::DomainRow`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DialectDomainRow {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub start: u64,
    pub end: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aux_start: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aux_end: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spelling: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<DomainBinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<DialectDomainRow>,
}

/// Extracted payload attached to a domain row for Level 1 template desugaring.
#[derive(Debug, Clone)]
pub struct DomainTemplateFieldPayload {
    pub name: Ident,
    pub ty: TypeAnn,
    pub init: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct DomainTemplateHandlerPayload {
    pub name: Ident,
    pub params: Vec<Param>,
    pub ret: TypeAnn,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct DomainTemplateEvalPayload {
    pub row_path: Vec<usize>,
    pub name: Option<String>,
    pub expr: Expr,
    pub ret: TypeAnn,
    pub span: Span,
}

/// Work item generated during CST projection for Level 1 or Level 2 domain desugaring.
#[derive(Debug, Clone)]
pub enum DomainDesugarTask {
    Template {
        rule_kind: u32,
        node_name: Option<Ident>,
        node_span: Span,
        row_index: usize,
        fields: Vec<DomainTemplateFieldPayload>,
        handlers: Vec<DomainTemplateHandlerPayload>,
        evals: Vec<DomainTemplateEvalPayload>,
    },
    CteAbc {
        rule_kind: u32,
        node_name: Option<String>,
        role: String,
        node_span: Span,
        row_index: usize,
        attrs: BTreeMap<String, String>,
    },
}

/// Optional in-memory override map for Level 2 `.abc` plugins keyed by plugin path string.
pub type PluginOverrides = BTreeMap<String, Vec<u8>>;

const ALLOWED_CTE_CAPABILITIES: &[&str] = &[
    RUNTIME_TEXT_CAPABILITY,
    TEXT_STR_ENTRY_CAPABILITY,
    LANGUAGE_VALUES_CAPABILITY,
    "av.aggregates/1",
];

/// Validate a raw `.abc` bytecode plugin against the pure-compute AV CTE sandbox policy.
///
/// Rejects:
/// - corrupt/truncated/tampered `.abc` bytes (`dialect.cte.bad-abc`);
/// - owner mismatch if `expected_owner` is supplied (`dialect.cte.bad-owner`);
/// - any capability outside the pure-compute allowlist (`dialect.cte.unauthorized-capability`);
/// - any `PlatformCall`, `ForeignCall`, or scheduler instruction (`dialect.cte.unauthorized-host-call`).
pub fn load_and_verify_cte_plugin(
    abc_bytes: &[u8],
    expected_owner: Option<&OwnerScope>,
) -> std::result::Result<LoadedModule, DialectDiagnostic> {
    let decoded = decode_abc(abc_bytes).map_err(|e| {
        DialectDiagnostic::unspanned(
            "dialect.cte.bad-abc",
            "domain",
            format!("invalid or tampered `.abc` plugin: {e:?}"),
        )
    })?;
    let owner = match expected_owner {
        Some(o) => o.clone(),
        None => {
            let mut o = decoded.module.owner.clone();
            if let Some(rest) = o.schema.strip_prefix("auto.abc.") {
                o.schema = format!("auto.mir.{rest}");
            }
            o
        }
    };
    let loaded = verify_abc(decoded, &owner).map_err(|e| {
        DialectDiagnostic::unspanned(
            "dialect.cte.bad-abc",
            "domain",
            format!("`.abc` plugin failed verification: {e:?}"),
        )
    })?;

    for cap in &loaded.module().capabilities {
        if !ALLOWED_CTE_CAPABILITIES.contains(&cap.as_str()) {
            return Err(DialectDiagnostic::unspanned(
                "dialect.cte.unauthorized-capability",
                "domain",
                format!("`.abc` plugin requests forbidden capability `{cap}` in CTE sandbox"),
            ));
        }
    }

    for func in &loaded.module().funcs {
        for block in &func.blocks {
            for instr in &block.instrs {
                match instr {
                    MirInstr::PlatformCall { .. }
                    | MirInstr::ForeignCall { .. }
                    | MirInstr::SchedSpawn { .. }
                    | MirInstr::SchedSend { .. }
                    | MirInstr::SchedAsk { .. }
                    | MirInstr::SchedReply { .. }
                    | MirInstr::SchedStop { .. }
                    | MirInstr::SchedSleep { .. }
                    | MirInstr::SchedAwait { .. }
                    | MirInstr::SchedFuture { .. }
                    | MirInstr::SchedDetach { .. }
                    | MirInstr::SchedGo { .. }
                    | MirInstr::SchedRecv { .. }
                    | MirInstr::SchedPort { .. }
                    | MirInstr::SchedStopping { .. } => {
                        return Err(DialectDiagnostic::unspanned(
                            "dialect.cte.unauthorized-host-call",
                            "domain",
                            format!(
                                "`.abc` plugin function `{}` contains forbidden host/scheduler call in CTE sandbox",
                                func.name
                            ),
                        ));
                    }
                    _ => {}
                }
            }
        }
    }

    Ok(loaded)
}

/// Compile an Auto CTE plugin source (`fn <entry>(input str) Str`) into verified flat `.abc` bytes
/// stamped with `TEXT_STR_ENTRY_CAPABILITY`.
pub fn compile_cte_plugin_abc(auto_plugin_src: &str, entry: &str) -> Result<Vec<u8>> {
    let prog = parse_program_with(auto_plugin_src, SourceProfile::Auto).map_err(|d| {
        DialectError::Hir(vec![DialectDiagnostic::from_source_span(
            "dialect.cte.plugin-parse",
            "domain",
            d.message,
            auto_plugin_src,
            d.span.start as u64,
            d.span.end as u64,
        )])
    })?;
    let caps = vec![RUNTIME_TEXT_CAPABILITY.to_string()];
    let parts = compile_program_parts(
        &prog,
        auto_plugin_src,
        "cte_plugin",
        &caps,
        SourceProfile::Auto,
    )
    .map_err(|ds| {
        DialectError::Hir(
            ds.into_iter()
                .map(|d| {
                    DialectDiagnostic::from_source_span(
                        "dialect.cte.plugin-compile",
                        "domain",
                        d.message,
                        auto_plugin_src,
                        d.span.start as u64,
                        d.span.end as u64,
                    )
                })
                .collect(),
        )
    })?;
    let checked = verify_auto_language(parts.bundle).map_err(|ds| {
        DialectError::Hir(
            ds.into_iter()
                .map(|d| {
                    DialectDiagnostic::from_source_span(
                        "dialect.cte.plugin-verify",
                        "domain",
                        d.message,
                        auto_plugin_src,
                        d.span.start as u64,
                        d.span.end as u64,
                    )
                })
                .collect(),
        )
    })?;

    let mir_entry = checked
        .bundle()
        .modules
        .first()
        .and_then(|m| {
            let pref = format!("d_{entry}");
            m.defs.iter().find(|d| d.id_text == pref).map(|d| d.id_text.clone())
        })
        .unwrap_or_else(|| entry.to_string());

    let mut mir = ace_lowering::lower_checked_auto_language(&checked, &mir_entry, 1)
        .map_err(|e| DialectError::Lower(format!("CTE plugin lowering failed: {e:?}")))?;
    if !mir
        .capabilities
        .iter()
        .any(|c| c == RUNTIME_TEXT_CAPABILITY)
    {
        mir.capabilities.push(RUNTIME_TEXT_CAPABILITY.to_string());
    }
    if !mir
        .capabilities
        .iter()
        .any(|c| c == TEXT_STR_ENTRY_CAPABILITY)
    {
        mir.capabilities.push(TEXT_STR_ENTRY_CAPABILITY.to_string());
    }
    let checked_mir =
        verify_mir(&mir).map_err(|e| DialectError::Av(format!("CTE plugin MIR verify: {e:?}")))?;
    let abc =
        encode_abc(checked_mir.module()).map_err(|e| DialectError::Av(format!("{e:?}")))?;
    let flat = abc.to_flat();
    let _ = load_and_verify_cte_plugin(&flat, Some(&checked_mir.module().owner))
        .map_err(|d| DialectError::Project(vec![d]))?;
    Ok(flat)
}

/// Apply all Level 1 (template) and Level 2 (AV CTE `.abc`) desugaring tasks to `program`,
/// updating `domain_rows` with resolved `DomainBinding`s.
#[allow(clippy::too_many_arguments)]
pub fn apply_domain_desugaring(
    program: &mut Program,
    domain_rows: &mut [DialectDomainRow],
    tasks: &[DomainDesugarTask],
    desugars: &[DomainDesugarSpec],
    hidden_prefix: &str,
    source: &str,
    dialect_base_dir: Option<&Path>,
    plugin_overrides: Option<&PluginOverrides>,
) -> Result<()> {
    // 1. Guard against user top-level definitions colliding with the domain's hidden prefix.
    if !hidden_prefix.is_empty() {
        for item in &program.items {
            let (name, span) = match item {
                Item::Fn(f) => (&f.name.name, f.name.span),
                Item::Type(t) => (&t.name.name, t.name.span),
                Item::Enum(e) => (&e.name.name, e.name.span),
                Item::Const(c) => (&c.name.name, c.name.span),
                Item::Store(s) => (&s.name.name, s.name.span),
                _ => continue,
            };
            if name.starts_with(hidden_prefix) {
                return Err(DialectError::Project(vec![
                    DialectDiagnostic::from_source_span(
                        "dialect.domain.hidden-prefix-collision",
                        "domain",
                        format!(
                            "top-level declaration `{name}` collides with reserved domain prefix `{hidden_prefix}`"
                        ),
                        source,
                        span.start as u64,
                        span.end as u64,
                    ),
                ]));
            }
        }
    }

    let mut eval_counter = 0usize;

    for task in tasks {
        match task {
            DomainDesugarTask::Template {
                rule_kind,
                node_name,
                node_span,
                row_index,
                fields,
                handlers,
                evals,
            } => {
                let Some(spec) = desugars.iter().find(|d| match d {
                    DomainDesugarSpec::Template { rule_kind: rk, .. } => rk == rule_kind,
                    _ => false,
                }) else {
                    continue;
                };
                let DomainDesugarSpec::Template { ops, .. } = spec else {
                    continue;
                };

                let base_name = node_name
                    .as_ref()
                    .map(|id| id.name.clone())
                    .unwrap_or_else(|| "Domain".to_string());
                let name_span = node_name.as_ref().map(|id| id.span).unwrap_or(*node_span);

                let mut state_record_name: Option<String> = None;

                for op in ops {
                    match op {
                        DomainTemplateOp::StateRecord { suffix, .. } => {
                            if fields.is_empty() {
                                continue;
                            }
                            let rec_name = format!("{base_name}{suffix}");
                            let rec_ident = Ident {
                                name: rec_name.clone(),
                                span: name_span,
                            };
                            let field_decls: Vec<FieldDecl> = fields
                                .iter()
                                .map(|f| FieldDecl {
                                    name: f.name.clone(),
                                    ty: f.ty.clone(),
                                    readonly: false,
                                    span: f.span,
                                })
                                .collect();
                            program.items.push(Item::Type(TypeItem {
                                name: rec_ident.clone(),
                                type_params: Vec::new(),
                                instance: None,
                                conforms: Vec::new(),
                                spec_memberships: Vec::new(),
                                fields: field_decls,
                                methods: Vec::new(),
                                span: *node_span,
                            }));

                            let ctor_fields: Vec<NamedCtorField> = fields
                                .iter()
                                .map(|f| NamedCtorField {
                                    name: f.name.clone(),
                                    value: f.init.clone(),
                                    span: f.span,
                                })
                                .collect();
                            let init_fn_name = format!("{base_name}_init");
                            program.items.push(Item::Fn(FnItem {
                                name: Ident {
                                    name: init_fn_name,
                                    span: name_span,
                                },
                                type_params: Vec::new(),
                                params: Vec::new(),
                                ret: TypeAnn {
                                    kind: TypeRef::Record(rec_ident.clone()),
                                    span: name_span,
                                },
                                body: Block {
                                    stmts: vec![Stmt::Return {
                                        value: Expr {
                                            kind: ExprKind::CtorNamed {
                                                ty: rec_ident,
                                                args: Vec::new(),
                                                fields: ctor_fields,
                                            },
                                            span: *node_span,
                                        },
                                        span: *node_span,
                                    }],
                                    span: *node_span,
                                },
                                span: *node_span,
                                receiver: Receiver::Free,
                                owner: None,
                                script: false,
                                proto: false,
                                test_attribute: None,
                            }));
                            state_record_name = Some(rec_name);
                        }
                        DomainTemplateOp::HandlerFn { prefix, .. } => {
                            for h in handlers {
                                let fn_name = format!("{base_name}_{prefix}{}", h.name.name);
                                let mut params = Vec::new();
                                let mut body_stmts = Vec::new();
                                if let Some(ref rec_name) = state_record_name {
                                    let state_ident = Ident {
                                        name: "state".to_string(),
                                        span: h.span,
                                    };
                                    params.push(Param {
                                        name: state_ident.clone(),
                                        ty: TypeAnn {
                                            kind: TypeRef::Record(Ident {
                                                name: rec_name.clone(),
                                                span: h.span,
                                            }),
                                            span: h.span,
                                        },
                                        mode: ParamMode::Default,
                                        default: None,
                                        span: h.span,
                                    });
                                    for f in fields {
                                        body_stmts.push(Stmt::Let {
                                            kw: f.name.span,
                                            name: f.name.clone(),
                                            ann: None,
                                            mutable: true,
                                            value: Expr {
                                                kind: ExprKind::Field {
                                                    base: Box::new(Expr {
                                                        kind: ExprKind::Var(state_ident.clone()),
                                                        span: f.name.span,
                                                    }),
                                                    name: f.name.clone(),
                                                },
                                                span: f.name.span,
                                            },
                                            span: f.span,
                                        });
                                    }
                                }
                                params.extend(h.params.clone());
                                body_stmts.extend(h.body.stmts.clone());
                                program.items.push(Item::Fn(FnItem {
                                    name: Ident {
                                        name: fn_name,
                                        span: h.name.span,
                                    },
                                    type_params: Vec::new(),
                                    params,
                                    ret: h.ret.clone(),
                                    body: Block {
                                        stmts: body_stmts,
                                        span: h.body.span,
                                    },
                                    span: h.span,
                                    receiver: Receiver::Free,
                                    owner: None,
                                    script: false,
                                    proto: false,
                                    test_attribute: None,
                                }));
                            }
                        }
                        DomainTemplateOp::EvalFn { prefix, .. } => {
                            for ev in evals {
                                let hidden_name = format!("{prefix}{eval_counter}");
                                eval_counter += 1;
                                let mut params = Vec::new();
                                let mut stmts = Vec::new();
                                if let Some(ref rec_name) = state_record_name {
                                    let state_ident = Ident {
                                        name: "state".to_string(),
                                        span: ev.span,
                                    };
                                    params.push(Param {
                                        name: state_ident.clone(),
                                        ty: TypeAnn {
                                            kind: TypeRef::Record(Ident {
                                                name: rec_name.clone(),
                                                span: ev.span,
                                            }),
                                            span: ev.span,
                                        },
                                        mode: ParamMode::Default,
                                        default: None,
                                        span: ev.span,
                                    });
                                    for f in fields {
                                        stmts.push(Stmt::Let {
                                            kw: f.name.span,
                                            name: f.name.clone(),
                                            ann: None,
                                            mutable: false,
                                            value: Expr {
                                                kind: ExprKind::Field {
                                                    base: Box::new(Expr {
                                                        kind: ExprKind::Var(state_ident.clone()),
                                                        span: f.name.span,
                                                    }),
                                                    name: f.name.clone(),
                                                },
                                                span: f.name.span,
                                            },
                                            span: f.span,
                                        });
                                    }
                                }
                                stmts.push(Stmt::Return {
                                    value: ev.expr.clone(),
                                    span: ev.span,
                                });
                                program.items.push(Item::Fn(FnItem {
                                    name: Ident {
                                        name: hidden_name.clone(),
                                        span: ev.span,
                                    },
                                    type_params: Vec::new(),
                                    params,
                                    ret: ev.ret.clone(),
                                    body: Block {
                                        stmts,
                                        span: ev.span,
                                    },
                                    span: ev.span,
                                    receiver: Receiver::Free,
                                    owner: None,
                                    script: false,
                                    proto: false,
                                    test_attribute: None,
                                }));

                                let binding = DomainBinding {
                                    def_id: format!("d_{hidden_name}"),
                                    hidden_fn: hidden_name,
                                };
                                attach_binding(domain_rows, *row_index, &ev.row_path, binding);
                            }
                        }
                    }
                }
            }
            DomainDesugarTask::CteAbc {
                rule_kind,
                node_name,
                role,
                node_span,
                row_index,
                attrs,
            } => {
                let Some(DomainDesugarSpec::CteAbc {
                    plugin,
                    max_steps,
                    ..
                }) = desugars.iter().find(|d| match d {
                    DomainDesugarSpec::CteAbc { rule_kind: rk, .. } => rk == rule_kind,
                    _ => false,
                })
                else {
                    continue;
                };

                let abc_bytes = if let Some(over) = plugin_overrides.and_then(|m| m.get(plugin)) {
                    over.clone()
                } else {
                    let resolved = match dialect_base_dir {
                        Some(dir) => dir.join(plugin),
                        None => Path::new(plugin).to_path_buf(),
                    };
                    fs::read(&resolved).map_err(|e| {
                        DialectError::Project(vec![DialectDiagnostic::from_source_span(
                            "dialect.cte.missing-plugin",
                            "domain",
                            format!("failed to read CTE plugin `{}`: {e}", resolved.display()),
                            source,
                            node_span.start as u64,
                            node_span.end as u64,
                        )])
                    })?
                };

                let loaded = load_and_verify_cte_plugin(&abc_bytes, None).map_err(|mut d| {
                    let sp = DialectDiagnostic::from_source_span(
                        d.code,
                        d.stage,
                        d.message,
                        source,
                        node_span.start as u64,
                        node_span.end as u64,
                    );
                    d = sp;
                    DialectError::Project(vec![d])
                })?;

                let mut payload = String::new();
                payload.push_str(&format!("role={role}\n"));
                if let Some(n) = node_name {
                    payload.push_str(&format!("name={n}\n"));
                }
                payload.push_str(&format!("span={}..{}\n", node_span.start, node_span.end));
                for (k, v) in attrs {
                    payload.push_str(&format!("{k}={v}\n"));
                }

                let limits = ExecLimits {
                    max_steps: *max_steps,
                    max_frames: 64,
                    max_slot_bytes: 1_048_576,
                    wall: Duration::from_secs(2),
                    ..ExecLimits::default()
                };
                let cancel = CancelFlag::new(false);
                let (outcome, _trace) =
                    execute_entry_text(&loaded, &limits, &cancel, &[payload.as_bytes()]);
                let candidate_src = match outcome {
                    ExecOutcome::Success { value, .. } => extract_utf8_value(value).map_err(|msg| {
                        DialectError::Project(vec![DialectDiagnostic::from_source_span(
                            "dialect.cte.bad-output",
                            "domain",
                            msg,
                            source,
                            node_span.start as u64,
                            node_span.end as u64,
                        )])
                    })?,
                    ExecOutcome::Resource { kind, message } => {
                        return Err(DialectError::Project(vec![
                            DialectDiagnostic::from_source_span(
                                "dialect.cte.fuel-exceeded",
                                "domain",
                                format!("CTE plugin exceeded budget ({}): {message}", kind.code()),
                                source,
                                node_span.start as u64,
                                node_span.end as u64,
                            ),
                        ]));
                    }
                    other => {
                        return Err(DialectError::Project(vec![
                            DialectDiagnostic::from_source_span(
                                "dialect.cte.exec-failed",
                                "domain",
                                format!("CTE plugin failed: {other:?}"),
                                source,
                                node_span.start as u64,
                                node_span.end as u64,
                            ),
                        ]));
                    }
                };

                let mut candidate_prog =
                    parse_program_with(&candidate_src, SourceProfile::Auto).map_err(|d| {
                        DialectError::Project(vec![DialectDiagnostic::from_source_span(
                            "dialect.cte.bad-candidate",
                            "domain",
                            format!("CTE plugin emitted invalid Auto syntax: {}", d.message),
                            source,
                            node_span.start as u64,
                            node_span.end as u64,
                        )])
                    })?;

                // Map every generated AST node span back to the user's dialect declaration
                // so any resolve/typecheck/verify rejection points directly at the user source.
                remap_program_spans(&mut candidate_prog, *node_span);

                for item in candidate_prog.items {
                    if let Item::Fn(ref f) = item {
                        if let Some(row) = domain_rows.get_mut(*row_index) {
                            row.bindings.push(DomainBinding {
                                hidden_fn: f.name.name.clone(),
                                def_id: format!("d_{}", f.name.name),
                            });
                        }
                    }
                    program.items.push(item);
                }
            }
        }
    }

    Ok(())
}

fn attach_binding(
    rows: &mut [DialectDomainRow],
    root_idx: usize,
    sub_path: &[usize],
    binding: DomainBinding,
) {
    let Some(mut cur) = rows.get_mut(root_idx) else {
        return;
    };
    for &idx in sub_path {
        if let Some(next) = cur.children.get_mut(idx) {
            cur = next;
        } else {
            break;
        }
    }
    cur.bindings.push(binding);
}

fn extract_utf8_value(value: Value) -> std::result::Result<String, String> {
    match value {
        Value::Str(handle) => String::from_utf8(handle.bytes().to_vec())
            .map_err(|e| format!("CTE plugin returned non-UTF-8 string: {e}")),
        Value::StrView(view) => {
            let raw: &[u8] = match &view.src {
                ace_av_core::contract::StrViewSrc::Share(h) => h.bytes(),
                ace_av_core::contract::StrViewSrc::Static { buf } => buf,
            };
            let s = std::str::from_utf8(raw)
                .map_err(|e| format!("CTE plugin returned non-UTF-8 string view: {e}"))?;
            let start_b = s
                .char_indices()
                .nth(view.start as usize)
                .map(|(i, _)| i)
                .unwrap_or(s.len());
            let end_b = s
                .char_indices()
                .nth(view.end as usize)
                .map(|(i, _)| i)
                .unwrap_or(s.len());
            Ok(s[start_b..end_b].to_string())
        }
        other => Err(format!(
            "CTE plugin must return `Str`, got `{other:?}`"
        )),
    }
}

/// Remap every AST `Span` inside a plugin-emitted `Program` onto `target`.
pub fn remap_program_spans(program: &mut Program, target: Span) {
    for item in &mut program.items {
        map_item_spans(item, &mut |sp| *sp = target);
    }
}

pub(crate) fn map_item_spans(item: &mut Item, sp_fn: &mut impl FnMut(&mut Span)) {
    match item {
        Item::Fn(f) => remap_fn(f, sp_fn),
        Item::Type(t) => {
            sp_fn(&mut t.name.span);
            sp_fn(&mut t.span);
            for f in &mut t.fields {
                sp_fn(&mut f.name.span);
                remap_type_ann(&mut f.ty, sp_fn);
                sp_fn(&mut f.span);
            }
            for m in &mut t.methods {
                remap_fn(m, sp_fn);
            }
        }
        Item::Enum(e) => remap_enum(e, sp_fn),
        Item::Const(c) => {
            sp_fn(&mut c.name.span);
            remap_type_ann(&mut c.ty, sp_fn);
            remap_expr(&mut c.value, sp_fn);
            sp_fn(&mut c.span);
        }
        Item::Store(st) => {
            sp_fn(&mut st.name.span);
            remap_type_ann(&mut st.ty, sp_fn);
            remap_expr(&mut st.value, sp_fn);
            sp_fn(&mut st.span);
        }
        _ => {}
    }
}

fn remap_enum(e: &mut EnumItem, sp_fn: &mut impl FnMut(&mut Span)) {
    sp_fn(&mut e.name.span);
    sp_fn(&mut e.span);
    for arm in &mut e.arms {
        sp_fn(&mut arm.name.span);
        sp_fn(&mut arm.span);
        if let Some(p) = &mut arm.payload {
            remap_type_ann(p, sp_fn);
        }
        for (fid, fty) in &mut arm.fields {
            sp_fn(&mut fid.span);
            remap_type_ann(fty, sp_fn);
        }
    }
    for m in &mut e.methods {
        remap_fn(m, sp_fn);
    }
}

fn remap_fn(f: &mut FnItem, sp_fn: &mut impl FnMut(&mut Span)) {
    sp_fn(&mut f.name.span);
    sp_fn(&mut f.span);
    for p in &mut f.params {
        sp_fn(&mut p.name.span);
        sp_fn(&mut p.span);
        remap_type_ann(&mut p.ty, sp_fn);
        if let Some(d) = &mut p.default {
            remap_expr(d, sp_fn);
        }
    }
    remap_type_ann(&mut f.ret, sp_fn);
    remap_block(&mut f.body, sp_fn);
}

fn remap_type_ann(ty: &mut TypeAnn, sp_fn: &mut impl FnMut(&mut Span)) {
    sp_fn(&mut ty.span);
    match &mut ty.kind {
        TypeRef::Builtin(_) | TypeRef::Inferred => {}
        TypeRef::TyVar(id) | TypeRef::Record(id) => sp_fn(&mut id.span),
        TypeRef::Optional(inner) | TypeRef::ResultBang(inner) | TypeRef::Stream(inner) => {
            remap_type_ann(inner, sp_fn);
        }
        TypeRef::Generic { name, args } => {
            sp_fn(&mut name.span);
            for a in args {
                remap_type_ann(a, sp_fn);
            }
        }
        TypeRef::FixedArr { elem, .. } => remap_type_ann(elem, sp_fn),
        TypeRef::Tuple(items) => {
            for t in items {
                remap_type_ann(t, sp_fn);
            }
        }
        TypeRef::Function { params, result } => {
            for p in params {
                remap_type_ann(p, sp_fn);
            }
            remap_type_ann(result, sp_fn);
        }
    }
}

fn remap_block(b: &mut Block, sp_fn: &mut impl FnMut(&mut Span)) {
    sp_fn(&mut b.span);
    for st in &mut b.stmts {
        remap_stmt(st, sp_fn);
    }
}

fn remap_stmt(st: &mut Stmt, sp_fn: &mut impl FnMut(&mut Span)) {
    match st {
        Stmt::ExprStmt { value, span } => {
            sp_fn(span);
            remap_expr(value, sp_fn);
        }
        Stmt::Let {
            kw,
            name,
            ann,
            value,
            span,
            ..
        } => {
            sp_fn(kw);
            sp_fn(&mut name.span);
            sp_fn(span);
            if let Some(t) = ann {
                remap_type_ann(t, sp_fn);
            }
            remap_expr(value, sp_fn);
        }
        Stmt::VarUninit { kw, name, ann, span } => {
            sp_fn(kw);
            sp_fn(&mut name.span);
            remap_type_ann(ann, sp_fn);
            sp_fn(span);
        }
        Stmt::Assign { target, value, span } => {
            sp_fn(&mut target.base.span);
            for seg in &mut target.path {
                sp_fn(&mut seg.span);
            }
            remap_expr(value, sp_fn);
            sp_fn(span);
        }
        Stmt::IndexAssign(ia) => {
            sp_fn(&mut ia.base.span);
            remap_expr(&mut ia.index, sp_fn);
            remap_expr(&mut ia.value, sp_fn);
            sp_fn(&mut ia.span);
        }
        Stmt::PlaceAssign(pa) => {
            sp_fn(&mut pa.base.span);
            for step in &mut pa.steps {
                match step {
                    ace_core::source::ast::PlaceStep::Field(id) => sp_fn(&mut id.span),
                    ace_core::source::ast::PlaceStep::Index(e) => remap_expr(e, sp_fn),
                }
            }
            remap_expr(&mut pa.value, sp_fn);
            sp_fn(&mut pa.span);
        }
        Stmt::LetDestruct { names, value, span } => {
            for n in names {
                sp_fn(&mut n.span);
            }
            remap_expr(value, sp_fn);
            sp_fn(span);
        }
        Stmt::Hold { name, bind, body, span } => {
            sp_fn(&mut name.span);
            sp_fn(&mut bind.span);
            remap_block(body, sp_fn);
            sp_fn(span);
        }
        Stmt::Return { value, span } => {
            remap_expr(value, sp_fn);
            sp_fn(span);
        }
        Stmt::If { cond, then, els, span } => {
            remap_expr(cond, sp_fn);
            remap_block(then, sp_fn);
            if let Some(e) = els {
                remap_block(e, sp_fn);
            }
            sp_fn(span);
        }
        Stmt::While { cond, body, span } => {
            remap_expr(cond, sp_fn);
            remap_block(body, sp_fn);
            sp_fn(span);
        }
        Stmt::Loop { body, span } => {
            remap_block(body, sp_fn);
            sp_fn(span);
        }
        Stmt::Break { span } | Stmt::Continue { span } => sp_fn(span),
        Stmt::IsMatch { scrutinee, arms, span } => {
            sp_fn(&mut scrutinee.span);
            sp_fn(span);
            for a in arms {
                if let Some(q) = &mut a.qual {
                    sp_fn(&mut q.span);
                }
                sp_fn(&mut a.pattern.span);
                if let Some(b) = &mut a.binding {
                    sp_fn(&mut b.span);
                }
                remap_block(&mut a.body, sp_fn);
                sp_fn(&mut a.span);
            }
        }
        Stmt::ForIn {
            var,
            value,
            iter,
            body,
            span,
        } => {
            sp_fn(&mut var.span);
            if let Some(v) = value {
                sp_fn(&mut v.span);
            }
            remap_expr(iter, sp_fn);
            remap_block(body, sp_fn);
            sp_fn(span);
        }
        Stmt::AggIsMatch { scrutinee, arms, span } => {
            remap_expr(scrutinee, sp_fn);
            sp_fn(span);
            for a in arms {
                remap_agg_arm(a, sp_fn);
            }
        }
        Stmt::Try {
            body,
            catch,
            finally,
            span,
        } => {
            remap_block(body, sp_fn);
            if let Some(c) = catch {
                if let Some(b) = &mut c.bind {
                    sp_fn(&mut b.span);
                }
                remap_block(&mut c.body, sp_fn);
                sp_fn(&mut c.span);
            }
            if let Some(f) = finally {
                remap_block(f, sp_fn);
            }
            sp_fn(span);
        }
        Stmt::With { expr, bind, body, span } => {
            remap_expr(expr, sp_fn);
            if let Some(b) = bind {
                sp_fn(&mut b.span);
            }
            remap_block(body, sp_fn);
            sp_fn(span);
        }
        Stmt::Yield { value, span } => {
            remap_expr(value, sp_fn);
            sp_fn(span);
        }
        Stmt::NestedFn { item } => remap_fn(item, sp_fn),
        Stmt::HashIf { span, .. } | Stmt::HashFor { span, .. } | Stmt::HashIs { span, .. } => {
            sp_fn(span);
        }
    }
}

fn remap_agg_arm(a: &mut AggMatchArm, sp_fn: &mut impl FnMut(&mut Span)) {
    sp_fn(&mut a.span);
    if let MatchPattern::Variant { qual, name, bindings } = &mut a.pat {
        if let Some(q) = qual {
            sp_fn(&mut q.span);
        }
        sp_fn(&mut name.span);
        for b in bindings {
            sp_fn(&mut b.span);
        }
    }
    if let Some(g) = &mut a.guard {
        remap_expr(g, sp_fn);
    }
    match &mut a.body {
        AggArmBody::Block(b) => remap_block(b, sp_fn),
        AggArmBody::Expr(e) => remap_expr(e, sp_fn),
    }
}

fn remap_arg(a: &mut Arg, sp_fn: &mut impl FnMut(&mut Span)) {
    match a {
        Arg::Pos(e) | Arg::MovePos(e) => remap_expr(e, sp_fn),
        Arg::Named { name, value, span } => {
            sp_fn(&mut name.span);
            remap_expr(value, sp_fn);
            sp_fn(span);
        }
    }
}

fn remap_expr(e: &mut Expr, sp_fn: &mut impl FnMut(&mut Span)) {
    sp_fn(&mut e.span);
    match &mut e.kind {
        ExprKind::IntLit(_)
        | ExprKind::NilLit
        | ExprKind::TypedLit { .. }
        | ExprKind::BoolLit(_)
        | ExprKind::StrLit(_)
        | ExprKind::CharLit(_)
        | ExprKind::TypeWordArg(_) => {}
        ExprKind::Var(id) | ExprKind::ViewArg { name: id } | ExprKind::MutArg { name: id } => {
            sp_fn(&mut id.span);
        }
        ExprKind::TupleLit(es) | ExprKind::ArrayLit(es) => {
            for x in es {
                remap_expr(x, sp_fn);
            }
        }
        ExprKind::GridLit { cols, rows } => {
            for c in cols {
                sp_fn(&mut c.span);
            }
            for r in rows {
                for x in r {
                    remap_expr(x, sp_fn);
                }
            }
        }
        ExprKind::ArrayConditionalElem { cond, value } => {
            remap_expr(cond, sp_fn);
            remap_expr(value, sp_fn);
        }
        ExprKind::Index { base, index } => {
            remap_expr(base, sp_fn);
            remap_expr(index, sp_fn);
        }
        ExprKind::PySlice { base, bounds } => {
            remap_expr(base, sp_fn);
            for b in bounds.iter_mut().flatten() {
                remap_expr(b, sp_fn);
            }
        }
        ExprKind::ObjectLit { fields } => {
            for f in fields {
                remap_expr(&mut f.value, sp_fn);
                sp_fn(&mut f.span);
            }
        }
        ExprKind::TextDisplay(x)
        | ExprKind::Await(x)
        | ExprKind::Go(x)
        | ExprKind::HashExpr { expr: x }
        | ExprKind::Propagate { inner: x } => remap_expr(x, sp_fn),
        ExprKind::UnwrapOr { inner, fallback } => {
            remap_expr(inner, sp_fn);
            remap_expr(fallback, sp_fn);
        }
        ExprKind::Range { start, end, .. } => {
            remap_expr(start, sp_fn);
            remap_expr(end, sp_fn);
        }
        ExprKind::If {
            cond,
            then,
            else_chain,
            els,
            span,
        } => {
            remap_expr(cond, sp_fn);
            remap_expr(then, sp_fn);
            for (c, v) in else_chain {
                remap_expr(c, sp_fn);
                remap_expr(v, sp_fn);
            }
            if let Some(el) = els {
                remap_expr(el, sp_fn);
            }
            sp_fn(span);
        }
        ExprKind::Method { recv, name, args }
        | ExprKind::MethodCall {
            recv, name, args, ..
        } => {
            remap_expr(recv, sp_fn);
            sp_fn(&mut name.span);
            for a in args {
                remap_arg(a, sp_fn);
            }
        }
        ExprKind::Call { callee, args } | ExprKind::ConstCall { callee, args, .. } => {
            sp_fn(&mut callee.span);
            for a in args {
                remap_arg(a, sp_fn);
            }
        }
        ExprKind::CallValue { callee, args } => {
            remap_expr(callee, sp_fn);
            for a in args {
                remap_arg(a, sp_fn);
            }
        }
        ExprKind::Binary { lhs, rhs, .. } => {
            remap_expr(lhs, sp_fn);
            remap_expr(rhs, sp_fn);
        }
        ExprKind::Unary { operand, .. } => remap_expr(operand, sp_fn),
        ExprKind::CtorNamed { ty, args, fields } => {
            sp_fn(&mut ty.span);
            for a in args {
                remap_type_ann(a, sp_fn);
            }
            for f in fields {
                sp_fn(&mut f.name.span);
                remap_expr(&mut f.value, sp_fn);
                sp_fn(&mut f.span);
            }
        }
        ExprKind::Field { base, name } => {
            remap_expr(base, sp_fn);
            sp_fn(&mut name.span);
        }
        ExprKind::GenericType { name, args } => {
            sp_fn(&mut name.span);
            for a in args {
                remap_type_ann(a, sp_fn);
            }
        }
        ExprKind::Closure {
            params,
            result,
            body,
            ..
        } => {
            for p in params {
                sp_fn(&mut p.name.span);
                remap_type_ann(&mut p.ty, sp_fn);
                sp_fn(&mut p.span);
            }
            if let Some(r) = result {
                remap_type_ann(r, sp_fn);
            }
            match body.as_mut() {
                ClosureBody::Expr(ex) => remap_expr(ex, sp_fn),
                ClosureBody::Block(b) => remap_block(b, sp_fn),
            }
        }
        ExprKind::IsExpr { scrutinee, arms } => {
            remap_expr(scrutinee, sp_fn);
            for a in arms {
                remap_agg_arm(a, sp_fn);
            }
        }
    }
}

/// Shift every AST `Span` inside `item` by signed byte `delta` (saturating at 0).
pub(crate) fn shift_item_spans(item: &mut Item, delta: i64) {
    if delta == 0 {
        return;
    }
    map_item_spans(item, &mut |sp| {
        sp.start = ((sp.start as i64 + delta).max(0)) as usize;
        sp.end = ((sp.end as i64 + delta).max(0)) as usize;
    });
}
