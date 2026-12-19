use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};

use ace_core::atom_text::Span;
use ace_core::source::ast::{
    AggArmBody, AggMatchArm, Arg, AssignTarget, Block, CatchClause, ClosureBody, ConstItem,
    EnumArm, EnumItem, Expr, ExprKind, FieldDecl, FnItem, Ident, IndexAssign, Item, MatchPattern,
    Param, ParamMode, Program, Receiver, Stmt, TypeAnn, TypeItem, TypeRef, TypeWord, UnaryOp,
};
use ace_syntax_runtime::cst::{CstTree, FLAG_ERROR, FLAG_MISSING, FLAG_TRIVIA, NO_FIELD};
use ace_syntax_runtime::position::LineIndex;
use ace_syntax_runtime::program::{
    GrammarProgram, KIND_CALL, KIND_ERROR, KIND_MISSING, KIND_POSTFIX, RULE_KIND_BASE,
    TOKEN_KIND_BASE,
};
use auto_parser_core::ParserSession;

use crate::domain::{
    DialectDomainRow, DomainDesugarTask, DomainTemplateEvalPayload, DomainTemplateFieldPayload,
    DomainTemplateHandlerPayload,
};
use crate::error::{DialectDiagnostic, DialectError, Result};
use crate::schema::{
    ConstMapping, DialectBinOp, DialectProgram, DomainDesugarSpec, DomainRowSpec, EnumMapping,
    IndexAssignMapping, IsMatchMapping, ParamItemSpec, TryMapping,
};

/// Project a parsed CST inside `session` into an `ace_core::source::ast::Program`
/// strictly governed by `dialect`, preserving exact UTF-8 byte spans into `source`.
pub fn project_cst_to_ast(
    session: &ParserSession,
    source: &str,
    dialect: &DialectProgram,
) -> Result<Program> {
    Ok(project_cst_with_domain(session, source, dialect)?.0)
}

/// Project a parsed CST into an AST plus optional `DialectDomainRow` side-table and
/// pending Level 1 / Level 2 desugaring tasks.
pub fn project_cst_with_domain(
    session: &ParserSession,
    source: &str,
    dialect: &DialectProgram,
) -> Result<(Program, Vec<DialectDomainRow>, Vec<DomainDesugarTask>)> {
    let grammar = session.program();
    let tree = &session.output().tree;
    let snap = session.snapshot();
    let index = LineIndex::build(snap);

    if !session.output().lex_diags.is_empty() || !tree.diags.is_empty() || tree.has_error_nodes() {
        let mut diags = Vec::new();
        for ld in &session.output().lex_diags {
            diags.push(DialectDiagnostic::spanned(
                "dialect.syntax-lex",
                "syntax",
                ld.message.clone(),
                snap,
                &index,
                ld.start,
                ld.end,
            ));
        }
        for sd in &tree.diags {
            diags.push(DialectDiagnostic::spanned(
                "dialect.syntax-parse",
                "syntax",
                sd.message.clone(),
                snap,
                &index,
                sd.start,
                sd.end,
            ));
        }
        if diags.is_empty() {
            diags.push(DialectDiagnostic::unspanned(
                "dialect.syntax-error-node",
                "syntax",
                "CST contains recovered ERROR/MISSING nodes",
            ));
        }
        return Err(DialectError::Syntax(diags));
    }

    let mut declared_records = HashSet::new();
    let mut top_nodes = Vec::new();
    for raw_child in tree.children(tree.root) {
        let nd = tree.node(raw_child);
        if nd.flags & (FLAG_TRIVIA | FLAG_ERROR | FLAG_MISSING) != 0 {
            continue;
        }
        top_nodes.push(raw_child);
    }

    let mut ctx = Projector {
        grammar,
        tree,
        snap,
        source,
        index: &index,
        dialect,
        declared_records: HashSet::new(),
        body_projections: Cell::new(0),
        body_depth: Cell::new(0),
    };

    if let Some(rm) = &dialect.record_rule {
        for &raw_child in &top_nodes {
            let child = ctx.unwrap_transparent(raw_child);
            if tree.kind(child) == rm.rule_kind {
                if let Ok(name) = ctx.find_ident_in_field(child, rm.name_field, "record.name") {
                    declared_records.insert(name.name);
                }
            }
        }
    }
    if let Some(em) = &dialect.enum_rule {
        for &raw_child in &top_nodes {
            let child = ctx.unwrap_transparent(raw_child);
            if tree.kind(child) == em.rule_kind {
                if let Ok(name) = ctx.find_ident_in_field(child, em.name_field, "enum.name") {
                    declared_records.insert(name.name);
                }
            }
        }
    }
    ctx.declared_records = declared_records;

    let mut items = Vec::new();
    let mut domain_rows = Vec::new();
    let mut domain_tasks = Vec::new();
    let mut diags = Vec::new();

    for raw_child in top_nodes {
        let child = ctx.unwrap_transparent(raw_child);
        let kind = tree.kind(child);
        if ctx.is_token(kind) && dialect.top_skip_tokens.contains(&kind) {
            continue;
        }
        if dialect
            .fn_rule
            .as_ref()
            .is_some_and(|fm| fm.rule_kind == kind)
        {
            match ctx.project_fn(child) {
                Ok(f) => items.push(Item::Fn(f)),
                Err(d) => diags.push(d),
            }
        } else if dialect
            .record_rule
            .as_ref()
            .is_some_and(|rm| rm.rule_kind == kind)
        {
            match ctx.project_record(child, dialect.record_rule.as_ref().unwrap()) {
                Ok(ty_item) => items.push(Item::Type(ty_item)),
                Err(d) => diags.push(d),
            }
        } else if dialect
            .enum_rule
            .as_ref()
            .is_some_and(|em| em.rule_kind == kind)
        {
            match ctx.project_enum(child, dialect.enum_rule.as_ref().unwrap()) {
                Ok(en_item) => items.push(Item::Enum(en_item)),
                Err(d) => diags.push(d),
            }
        } else if dialect
            .const_rule
            .as_ref()
            .is_some_and(|cm| cm.rule_kind == kind)
        {
            match ctx.project_const(child, dialect.const_rule.as_ref().unwrap()) {
                Ok(c_item) => items.push(Item::Const(c_item)),
                Err(d) => diags.push(d),
            }
        } else if let Some(dom) = &dialect.domain {
            if let Some(row_spec) = dom.rows.iter().find(|r| r.rule_kind == kind) {
                let row_index = domain_rows.len();
                match ctx.extract_domain_row(child, row_spec, &dom.rows, &dom.desugars, row_index) {
                    Ok((row, maybe_task)) => {
                        domain_rows.push(row);
                        if let Some(task) = maybe_task {
                            domain_tasks.push(task);
                        }
                    }
                    Err(d) => diags.push(d),
                }
            } else {
                diags.push(ctx.diag_node(
                    "dialect.unsupported-top-level",
                    child,
                    format!(
                        "top-level construct `{}` is not mapped in `{}` profile",
                        ctx.kind_name(kind),
                        dialect.profile_kind.as_str()
                    ),
                ));
            }
        } else {
            diags.push(ctx.diag_node(
                "dialect.unsupported-top-level",
                child,
                format!(
                    "top-level construct `{}` is not mapped in `{}` profile",
                    ctx.kind_name(kind),
                    dialect.profile_kind.as_str()
                ),
            ));
        }
    }

    if !diags.is_empty() {
        return Err(DialectError::Project(diags));
    }

    Ok((Program { items }, domain_rows, domain_tasks))
}

struct Projector<'a> {
    grammar: &'a GrammarProgram,
    tree: &'a CstTree,
    snap: &'a ace_syntax_runtime::snapshot::Snapshot,
    source: &'a str,
    index: &'a LineIndex,
    dialect: &'a DialectProgram,
    declared_records: HashSet<String>,
    body_projections: Cell<usize>,
    body_depth: Cell<usize>,
}

/// Fail-closed CST syntax gate shared by full projection, Tier A ItemTree, and Tier B UnitSession.
pub(crate) fn check_cst_syntax_ok(session: &ParserSession) -> Result<()> {
    let tree = &session.output().tree;
    let snap = session.snapshot();
    if !session.output().lex_diags.is_empty() || !tree.diags.is_empty() || tree.has_error_nodes() {
        let index = LineIndex::build(snap);
        let mut diags = Vec::new();
        for ld in &session.output().lex_diags {
            diags.push(DialectDiagnostic::spanned(
                "dialect.syntax-lex",
                "syntax",
                ld.message.clone(),
                snap,
                &index,
                ld.start,
                ld.end,
            ));
        }
        for sd in &tree.diags {
            diags.push(DialectDiagnostic::spanned(
                "dialect.syntax-parse",
                "syntax",
                sd.message.clone(),
                snap,
                &index,
                sd.start,
                sd.end,
            ));
        }
        if diags.is_empty() {
            diags.push(DialectDiagnostic::unspanned(
                "dialect.syntax-error-node",
                "syntax",
                "CST contains recovered ERROR/MISSING nodes",
            ));
        }
        return Err(DialectError::Syntax(diags));
    }
    Ok(())
}

/// Tier A shallow signature extracted from a single top-level CST node without projecting any body.
pub(crate) struct RawUnitSignature {
    pub name: String,
    pub span: Span,
    pub body_span: Option<Span>,
    pub params: Vec<String>,
    pub ret_type: Option<String>,
    pub fields: Vec<String>,
    pub arms: Vec<String>,
    pub referenced_names: Vec<String>,
}

/// Extract the top-level non-trivia, non-error CST nodes in source order.
pub(crate) fn top_level_nodes<'a>(
    session: &'a ParserSession,
    dialect: &DialectProgram,
) -> Vec<u32> {
    let tree = &session.output().tree;
    let mut out = Vec::new();
    for raw_child in tree.children(tree.root) {
        let nd = tree.node(raw_child);
        if nd.flags & (FLAG_TRIVIA | FLAG_ERROR | FLAG_MISSING) != 0 {
            continue;
        }
        let mut cur = raw_child;
        while dialect.unwrap_rules.contains(&tree.kind(cur)) {
            let Some(next) = tree
                .children(cur)
                .into_iter()
                .find(|&c| tree.node(c).flags & FLAG_TRIVIA == 0)
            else {
                break;
            };
            cur = next;
        }
        let kind = tree.kind(cur);
        if (TOKEN_KIND_BASE..RULE_KIND_BASE).contains(&kind)
            && dialect.top_skip_tokens.contains(&kind)
        {
            continue;
        }
        out.push(cur);
    }
    out
}

/// Collect declared record/enum type names across top-level nodes without projecting any body.
pub(crate) fn collect_declared_records(
    session: &ParserSession,
    source: &str,
    dialect: &DialectProgram,
    top_nodes: &[u32],
) -> HashSet<String> {
    let index = LineIndex::build(session.snapshot());
    let ctx = Projector {
        grammar: session.program(),
        tree: &session.output().tree,
        snap: session.snapshot(),
        source,
        index: &index,
        dialect,
        declared_records: HashSet::new(),
        body_projections: Cell::new(0),
        body_depth: Cell::new(0),
    };
    let mut out = HashSet::new();
    if let Some(rm) = &dialect.record_rule {
        for &child in top_nodes {
            if ctx.tree.kind(child) == rm.rule_kind {
                if let Ok(name) = ctx.find_ident_in_field(child, rm.name_field, "record.name") {
                    out.insert(name.name);
                }
            }
        }
    }
    if let Some(em) = &dialect.enum_rule {
        for &child in top_nodes {
            if ctx.tree.kind(child) == em.rule_kind {
                if let Ok(name) = ctx.find_ident_in_field(child, em.name_field, "enum.name") {
                    out.insert(name.name);
                }
            }
        }
    }
    out
}

/// Extract Tier A shallow signature for a single top-level CST node (ZERO `project_block` calls).
pub(crate) fn extract_top_unit_signature(
    session: &ParserSession,
    source: &str,
    dialect: &DialectProgram,
    node_id: u32,
    spec: &crate::schema::UnitDeclSpec,
) -> std::result::Result<(RawUnitSignature, usize), DialectDiagnostic> {
    let index = LineIndex::build(session.snapshot());
    let ctx = Projector {
        grammar: session.program(),
        tree: &session.output().tree,
        snap: session.snapshot(),
        source,
        index: &index,
        dialect,
        declared_records: HashSet::new(),
        body_projections: Cell::new(0),
        body_depth: Cell::new(0),
    };
    let span = ctx.node_span(node_id);
    let name = ctx
        .find_ident_in_field(node_id, spec.name_field, "unit.name")?
        .name;
    let body_span = spec
        .body_field
        .and_then(|bf| ctx.field_child(node_id, bf))
        .map(|bn| ctx.node_span(bn));

    let mut params = Vec::new();
    let mut ret_type = None;
    let mut fields = Vec::new();
    let mut arms = Vec::new();

    match spec.kind {
        crate::schema::DialectUnitKind::Fn => {
            if let Some(fm) = &dialect.fn_rule {
                if let Some(pn) = ctx.field_child(node_id, fm.params_field) {
                    for p in ctx.project_params(pn)? {
                        params.push(format!("{}: {}", p.name.name, format_type_ann(&p.ty)));
                    }
                }
                if let Some(rt) = ctx.extract_type_ann_child(node_id, fm.ret_type_rule, fm.ret_type_field)? {
                    ret_type = Some(format_type_ann(&rt));
                }
            }
        }
        crate::schema::DialectUnitKind::Record => {
            if let Some(rm) = &dialect.record_rule {
                for raw in ctx.non_trivia_children(node_id) {
                    let ch = ctx.unwrap_transparent(raw);
                    if ctx.tree.kind(ch) == rm.rule_kind {
                        continue;
                    }
                    if ctx.tree.kind(ch) == rm.field_rule {
                        if let Ok(fnm) = ctx.find_ident_in_field(ch, rm.field_name, "record.field") {
                            let ty_s = ctx
                                .extract_type_ann_child(ch, Some(rm.field_type_rule), Some(rm.field_type_field))
                                .ok()
                                .flatten()
                                .map(|t| format_type_ann(&t))
                                .unwrap_or_default();
                            fields.push(format!("{}: {}", fnm.name, ty_s));
                        }
                    }
                }
            }
        }
        crate::schema::DialectUnitKind::Enum => {
            if let Some(em) = &dialect.enum_rule {
                for raw in ctx.non_trivia_children(node_id) {
                    let ch = ctx.unwrap_transparent(raw);
                    if ctx.tree.kind(ch) == em.arm_rule {
                        if let Ok(an) = ctx.find_ident_in_field(ch, em.arm_name_field, "enum.arm") {
                            arms.push(an.name);
                        }
                    }
                }
            }
        }
        crate::schema::DialectUnitKind::Const => {
            if let Some(cm) = &dialect.const_rule {
                if let Some(ct) = ctx.extract_type_ann_child(node_id, cm.type_rule, cm.type_field)? {
                    ret_type = Some(format_type_ann(&ct));
                }
            }
        }
        crate::schema::DialectUnitKind::Domain => {}
    }

    // Lightweight lexical scan of type/record identifier mentions in this unit's slice (no body projection).
    let raw_slice = source
        .get(span.start..span.end)
        .unwrap_or("");
    let referenced_names = collect_ident_tokens(raw_slice);

    let bp = ctx.body_projections.get();
    Ok((
        RawUnitSignature {
            name,
            span,
            body_span,
            params,
            ret_type,
            fields,
            arms,
            referenced_names,
        },
        bp,
    ))
}

/// Project a single top-level CST node with precomputed `declared_records`, returning its body projection count.
pub(crate) fn project_single_top_node(
    session: &ParserSession,
    source: &str,
    dialect: &DialectProgram,
    declared_records: &HashSet<String>,
    node_id: u32,
    domain_row_index: usize,
) -> std::result::Result<(Option<Item>, Option<DialectDomainRow>, Option<DomainDesugarTask>, usize), DialectDiagnostic> {
    let index = LineIndex::build(session.snapshot());
    let ctx = Projector {
        grammar: session.program(),
        tree: &session.output().tree,
        snap: session.snapshot(),
        source,
        index: &index,
        dialect,
        declared_records: declared_records.clone(),
        body_projections: Cell::new(0),
        body_depth: Cell::new(0),
    };
    let kind = ctx.tree.kind(node_id);
    let result = if dialect.fn_rule.as_ref().is_some_and(|fm| fm.rule_kind == kind) {
        (Some(Item::Fn(ctx.project_fn(node_id)?)), None, None)
    } else if dialect.record_rule.as_ref().is_some_and(|rm| rm.rule_kind == kind) {
        let rm = dialect.record_rule.as_ref().unwrap();
        (Some(Item::Type(ctx.project_record(node_id, rm)?)), None, None)
    } else if dialect.enum_rule.as_ref().is_some_and(|em| em.rule_kind == kind) {
        let em = dialect.enum_rule.as_ref().unwrap();
        (Some(Item::Enum(ctx.project_enum(node_id, em)?)), None, None)
    } else if dialect.const_rule.as_ref().is_some_and(|cm| cm.rule_kind == kind) {
        let cm = dialect.const_rule.as_ref().unwrap();
        (Some(Item::Const(ctx.project_const(node_id, cm)?)), None, None)
    } else if let Some(dom) = &dialect.domain {
        if let Some(row_spec) = dom.rows.iter().find(|r| r.rule_kind == kind) {
            let (row, task) = ctx.extract_domain_row(
                node_id,
                row_spec,
                &dom.rows,
                &dom.desugars,
                domain_row_index,
            )?;
            (None, Some(row), task)
        } else {
            return Err(ctx.diag_node(
                "dialect.unsupported-top-level",
                node_id,
                format!(
                    "top-level construct `{}` is not mapped in `{}` profile",
                    ctx.kind_name(kind),
                    dialect.profile_kind.as_str()
                ),
            ));
        }
    } else {
        return Err(ctx.diag_node(
            "dialect.unsupported-top-level",
            node_id,
            format!(
                "top-level construct `{}` is not mapped in `{}` profile",
                ctx.kind_name(kind),
                dialect.profile_kind.as_str()
            ),
        ));
    };
    Ok((result.0, result.1, result.2, ctx.body_projections.get()))
}

fn format_type_ann(ann: &TypeAnn) -> String {
    match &ann.kind {
        TypeRef::Builtin(w) => format!("{w:?}"),
        TypeRef::Record(id) => id.name.clone(),
        TypeRef::TyVar(id) => id.name.clone(),
        TypeRef::Optional(inner) => format!("?{}", format_type_ann(inner)),
        TypeRef::ResultBang(inner) => format!("!{}", format_type_ann(inner)),
        TypeRef::Stream(inner) => format!("stream {}", format_type_ann(inner)),
        TypeRef::FixedArr { elem, len } => format!("[{len}]{}", format_type_ann(elem)),
        TypeRef::Tuple(args) => {
            let inner: Vec<String> = args.iter().map(format_type_ann).collect();
            format!("({})", inner.join(", "))
        }
        TypeRef::Generic { name, args } => {
            let inner: Vec<String> = args.iter().map(format_type_ann).collect();
            format!("{}<{}>", name.name, inner.join(", "))
        }
        TypeRef::Function { params, result } => {
            let ps: Vec<String> = params.iter().map(format_type_ann).collect();
            format!("fn({}) -> {}", ps.join(", "), format_type_ann(result))
        }
        TypeRef::Inferred => "_".to_string(),
    }
}

fn collect_ident_tokens(src: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let bytes = src.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &src[start..i];
            if seen.insert(word.to_string()) {
                out.push(word.to_string());
            }
        } else {
            i += 1;
        }
    }
    out
}

impl<'a> Projector<'a> {
    fn is_token(&self, kind: u32) -> bool {
        (TOKEN_KIND_BASE..RULE_KIND_BASE).contains(&kind)
    }

    fn kind_name(&self, kind: u32) -> String {
        match kind {
            KIND_ERROR => "ERROR".to_string(),
            KIND_MISSING => "MISSING".to_string(),
            KIND_CALL => "CALL".to_string(),
            KIND_POSTFIX => "POSTFIX".to_string(),
            k if (TOKEN_KIND_BASE..RULE_KIND_BASE).contains(&k) => {
                let idx = (k - TOKEN_KIND_BASE) as usize;
                self.grammar
                    .tokens
                    .get(idx)
                    .map(|t| t.name.clone())
                    .unwrap_or_else(|| format!("TOKEN({idx})"))
            }
            k if k >= RULE_KIND_BASE => {
                let idx = (k - RULE_KIND_BASE) as usize;
                self.grammar
                    .rules
                    .get(idx)
                    .map(|r| r.name.clone())
                    .unwrap_or_else(|| format!("RULE({idx})"))
            }
            k => format!("KIND({k})"),
        }
    }

    fn node_span(&self, nid: u32) -> Span {
        let (s, e) = self.tree.abs_range(nid);
        Span {
            start: s as usize,
            end: e as usize,
        }
    }

    fn node_text(&self, nid: u32) -> &str {
        let (s, e) = self.tree.abs_range(nid);
        let len = self.source.len();
        &self.source[(s as usize).min(len)..(e as usize).min(len)]
    }

    fn diag_node(&self, code: &str, nid: u32, message: impl Into<String>) -> DialectDiagnostic {
        let (s, e) = self.tree.abs_range(nid);
        DialectDiagnostic::spanned(code, "project", message, self.snap, self.index, s, e)
    }

    fn non_trivia_children(&self, nid: u32) -> Vec<u32> {
        let mut out = Vec::new();
        self.tree.for_each_child(nid, |c, _| {
            let nd = self.tree.node(c);
            if nd.flags & (FLAG_TRIVIA | FLAG_ERROR | FLAG_MISSING) == 0 {
                out.push(c);
            }
        });
        out
    }

    fn unwrap_transparent(&self, mut nid: u32) -> u32 {
        loop {
            let kind = self.tree.kind(nid);
            if !self.dialect.unwrap_rules.contains(&kind) {
                break;
            }
            let kids = self.non_trivia_children(nid);
            if kids.len() == 1 {
                nid = kids[0];
                continue;
            }
            if let Some(grp) = self.dialect.group {
                if kids.len() == 3
                    && self.tree.kind(kids[0]) == grp.open_token
                    && self.tree.kind(kids[2]) == grp.close_token
                {
                    nid = kids[1];
                    continue;
                }
            }
            break;
        }
        nid
    }

    fn field_child(&self, nid: u32, field_id: u32) -> Option<u32> {
        if field_id == NO_FIELD {
            return None;
        }
        let mut hit = None;
        self.tree.for_each_child(nid, |c, f| {
            if f == field_id && hit.is_none() {
                let nd = self.tree.node(c);
                if nd.flags & FLAG_TRIVIA == 0 {
                    hit = Some(c);
                }
            }
        });
        hit
    }

    fn find_ident_in_field(&self, parent: u32, field_id: u32, ctx: &str) -> std::result::Result<Ident, DialectDiagnostic> {
        let child = self.field_child(parent, field_id).ok_or_else(|| {
            self.diag_node(
                "dialect.missing-field",
                parent,
                format!("missing expected field `{ctx}` on `{}`", self.kind_name(self.tree.kind(parent))),
            )
        })?;
        let un = self.unwrap_transparent(child);
        let text = self.node_text(un).trim().to_string();
        if text.is_empty() {
            return Err(self.diag_node(
                "dialect.empty-ident",
                un,
                format!("empty identifier in `{ctx}`"),
            ));
        }
        Ok(Ident {
            name: text,
            span: self.node_span(un),
        })
    }

    fn find_first_token_kind(&self, root: u32) -> Option<u32> {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let nd = self.tree.node(id);
            if nd.flags & FLAG_TRIVIA != 0 {
                continue;
            }
            if self.is_token(nd.kind) && self.tree.child_count(id) == 0 {
                return Some(nd.kind);
            }
            let kids = self.non_trivia_children(id);
            for &c in kids.iter().rev() {
                stack.push(c);
            }
        }
        None
    }

    fn map_type_ident(&self, ident: &Ident) -> std::result::Result<TypeAnn, DialectDiagnostic> {
        if let Some(dt) = self.dialect.type_aliases.get(&ident.name) {
            return Ok(TypeAnn {
                kind: TypeRef::Builtin(dt.to_type_word()),
                span: ident.span,
            });
        }
        if self.dialect.profile_kind.allows_records()
            && self.declared_records.contains(&ident.name)
        {
            return Ok(TypeAnn {
                kind: TypeRef::Record(ident.clone()),
                span: ident.span,
            });
        }
        Err(DialectDiagnostic::spanned(
            "dialect.unknown-type",
            "project",
            format!(
                "type `{}` is not mapped under `{}` profile",
                ident.name,
                self.dialect.profile_kind.as_str()
            ),
            self.snap,
            self.index,
            ident.span.start as u64,
            ident.span.end as u64,
        ))
    }

    fn project_record(
        &self,
        nid: u32,
        rm: &crate::schema::RecordMapping,
    ) -> std::result::Result<TypeItem, DialectDiagnostic> {
        let name = self.find_ident_in_field(nid, rm.name_field, "record.name")?;
        let mut fields = Vec::new();
        for raw_child in self.non_trivia_children(nid) {
            let child = self.unwrap_transparent(raw_child);
            if self.tree.kind(child) != rm.field_rule {
                continue;
            }
            let fname = self.find_ident_in_field(child, rm.field_name, "field.name")?;
            let fty = self
                .extract_type_ann_child(child, Some(rm.field_type_rule), Some(rm.field_type_field))?
                .ok_or_else(|| {
                    self.diag_node(
                        "dialect.missing-field-type",
                        child,
                        format!("record field `{}` missing type annotation", fname.name),
                    )
                })?;
            fields.push(FieldDecl {
                name: fname,
                ty: fty,
                readonly: false,
                span: self.node_span(child),
            });
        }
        Ok(TypeItem {
            name,
            type_params: Vec::new(),
            instance: None,
            conforms: Vec::new(),
            spec_memberships: Vec::new(),
            fields,
            methods: Vec::new(),
            span: self.node_span(nid),
        })
    }

    fn extract_type_ann_child(
        &self,
        parent: u32,
        type_rule: Option<u32>,
        type_field: Option<u32>,
    ) -> std::result::Result<Option<TypeAnn>, DialectDiagnostic> {
        let (Some(tr), Some(tf)) = (type_rule, type_field) else {
            return Ok(None);
        };
        for child in self.non_trivia_children(parent) {
            if self.tree.kind(child) == tr {
                if self.dialect.profile_kind.allows_auto() {
                    if let Some(tn) = self.field_child(child, tf) {
                        let span = self.node_span(tn);
                        let raw = self.node_text(tn).trim();
                        return self.parse_auto_type_text(raw, span, tn).map(Some);
                    }
                    // Fall back to full type-rule text if field wasn't attached directly on child.
                    let span = self.node_span(child);
                    let raw = self.node_text(child).trim();
                    if !raw.is_empty() {
                        return self.parse_auto_type_text(raw, span, child).map(Some);
                    }
                }
                let tid = self.find_ident_in_field(child, tf, "type")?;
                return self.map_type_ident(&tid).map(Some);
            }
        }
        Ok(None)
    }

    fn parse_auto_type_text(
        &self,
        raw: &str,
        span: Span,
        nid: u32,
    ) -> std::result::Result<TypeAnn, DialectDiagnostic> {
        let s = raw.trim();
        if s.is_empty() {
            return Err(self.diag_node("dialect.empty-type", nid, "empty type annotation"));
        }
        if let Some(rest) = s.strip_prefix('?') {
            let inner = self.parse_auto_type_text(rest, span, nid)?;
            return Ok(TypeAnn {
                kind: TypeRef::Optional(Box::new(inner)),
                span,
            });
        }
        if let Some(rest) = s.strip_prefix('!') {
            let inner = self.parse_auto_type_text(rest, span, nid)?;
            return Ok(TypeAnn {
                kind: TypeRef::ResultBang(Box::new(inner)),
                span,
            });
        }
        if let Some(after_open) = s.strip_prefix('[') {
            if let Some((len_part, elem_part)) = after_open.split_once(']') {
                let len_s = len_part.trim();
                let elem = self.parse_auto_type_text(elem_part, span, nid)?;
                if len_s.is_empty() {
                    return Ok(TypeAnn {
                        kind: TypeRef::Generic {
                            name: Ident {
                                name: "List".to_string(),
                                span,
                            },
                            args: vec![elem],
                        },
                        span,
                    });
                }
                let len = len_s.parse::<u32>().map_err(|_| {
                    self.diag_node(
                        "dialect.invalid-array-len",
                        nid,
                        format!("invalid fixed array length `{len_s}`"),
                    )
                })?;
                return Ok(TypeAnn {
                    kind: TypeRef::FixedArr {
                        len,
                        elem: Box::new(elem),
                    },
                    span,
                });
            }
        }
        if let Some(rest) = s.strip_prefix("fn(") {
            if let Some((params_s, ret_s)) = rest.split_once(')') {
                let ret_clean = ret_s.trim().strip_prefix("->").map(str::trim).unwrap_or("void");
                let mut params = Vec::new();
                if !params_s.trim().is_empty() {
                    for p in split_top_level_commas(params_s) {
                        params.push(self.parse_auto_type_text(p, span, nid)?);
                    }
                }
                let result = self.parse_auto_type_text(ret_clean, span, nid)?;
                return Ok(TypeAnn {
                    kind: TypeRef::Function {
                        params,
                        result: Box::new(result),
                    },
                    span,
                });
            }
        }
        if let Some(lt) = s.find('<') {
            if s.ends_with('>') {
                let gname = s[..lt].trim();
                let inner = &s[lt + 1..s.len() - 1];
                let mut args = Vec::new();
                for part in split_top_level_commas(inner) {
                    args.push(self.parse_auto_type_text(part, span, nid)?);
                }
                return Ok(TypeAnn {
                    kind: TypeRef::Generic {
                        name: Ident {
                            name: gname.to_string(),
                            span,
                        },
                        args,
                    },
                    span,
                });
            }
        }
        let ident = Ident {
            name: s.to_string(),
            span,
        };
        if let Some(dt) = self.dialect.type_aliases.get(&ident.name) {
            return Ok(TypeAnn {
                kind: TypeRef::Builtin(dt.to_type_word()),
                span,
            });
        }
        Ok(TypeAnn {
            kind: TypeRef::Record(ident),
            span,
        })
    }

    fn project_enum(
        &self,
        nid: u32,
        em: &EnumMapping,
    ) -> std::result::Result<EnumItem, DialectDiagnostic> {
        let name = self.find_ident_in_field(nid, em.name_field, "enum.name")?;
        let mut arms = Vec::new();
        for raw in self.non_trivia_children(nid) {
            let child = self.unwrap_transparent(raw);
            if self.tree.kind(child) != em.arm_rule {
                continue;
            }
            let arm_name = self.find_ident_in_field(child, em.arm_name_field, "enum.arm-name")?;
            let payload =
                self.extract_type_ann_child(child, em.arm_payload_rule, em.arm_payload_field)?;
            arms.push(EnumArm {
                name: arm_name,
                payload,
                fields: Vec::new(),
                disc: None,
                span: self.node_span(child),
            });
        }
        Ok(EnumItem {
            name,
            type_params: Vec::new(),
            instance: None,
            spec_witnesses: false,
            arms,
            methods: Vec::new(),
            span: self.node_span(nid),
        })
    }

    fn project_const(
        &self,
        nid: u32,
        cm: &ConstMapping,
    ) -> std::result::Result<ConstItem, DialectDiagnostic> {
        let name = self.find_ident_in_field(nid, cm.name_field, "const.name")?;
        let ty = self
            .extract_type_ann_child(nid, cm.type_rule, cm.type_field)?
            .unwrap_or(TypeAnn {
                kind: TypeRef::Builtin(self.dialect.default_type.to_type_word()),
                span: name.span,
            });
        let val_nid = self.field_child(nid, cm.value_field).ok_or_else(|| {
            self.diag_node("dialect.missing-const-value", nid, "`const` missing value")
        })?;
        let value = self.project_expr(val_nid)?;
        Ok(ConstItem {
            name,
            ty,
            value,
            span: self.node_span(nid),
        })
    }

    fn project_fn(&self, nid: u32) -> std::result::Result<FnItem, DialectDiagnostic> {
        let fn_map = self.dialect.fn_rule.as_ref().ok_or_else(|| {
            self.diag_node("dialect.missing-fn", nid, "dialect has no `fn` rule mapping")
        })?;
        let name = self.find_ident_in_field(nid, fn_map.name_field, "fn.name")?;
        let params = match self.field_child(nid, fn_map.params_field) {
            Some(pnode) => self.project_params(pnode)?,
            None => Vec::new(),
        };
        let ret = match self.extract_type_ann_child(
            nid,
            fn_map.ret_type_rule,
            fn_map.ret_type_field,
        )? {
            Some(ty) => ty,
            None => TypeAnn {
                kind: TypeRef::Builtin(self.dialect.default_type.to_type_word()),
                span: name.span,
            },
        };
        let body_node = self.field_child(nid, fn_map.body_field).ok_or_else(|| {
            self.diag_node("dialect.missing-fn-body", nid, "function is missing `body`")
        })?;
        let body_node = self.unwrap_transparent(body_node);
        let expected_block = self.dialect.block_rule.ok_or_else(|| {
            self.diag_node("dialect.missing-block", body_node, "dialect has no `block` rule mapping")
        })?;
        if self.tree.kind(body_node) != expected_block {
            return Err(self.diag_node(
                "dialect.invalid-fn-body",
                body_node,
                format!(
                    "expected block rule `{}`, found `{}`",
                    self.kind_name(expected_block),
                    self.kind_name(self.tree.kind(body_node))
                ),
            ));
        }

        let mut scopes: Vec<HashSet<String>> = vec![params.iter().map(|p| p.name.name.clone()).collect()];
        let body = self.project_block(body_node, &mut scopes)?;

        Ok(FnItem {
            name,
            type_params: Vec::new(),
            params,
            ret,
            body,
            span: self.node_span(nid),
            receiver: Receiver::Free,
            owner: None,
            script: false,
            proto: false,
            test_attribute: None,
        })
    }

    fn project_params(&self, pnode: u32) -> std::result::Result<Vec<Param>, DialectDiagnostic> {
        let Some(pl) = &self.dialect.param_list_rule else {
            return Err(self.diag_node(
                "dialect.missing-param-list-mapping",
                pnode,
                "parameters are present in CST, but `rules.param-list` is not configured",
            ));
        };
        let root = self.unwrap_transparent(pnode);
        let mut params = Vec::new();
        let mut stack = vec![root];
        while let Some(cur) = stack.pop() {
            let k = self.tree.kind(cur);
            match &pl.item {
                ParamItemSpec::Token { token_kind } => {
                    if k == *token_kind && self.tree.child_count(cur) == 0 {
                        let span = self.node_span(cur);
                        let name = Ident {
                            name: self.node_text(cur).trim().to_string(),
                            span,
                        };
                        params.push(Param {
                            name,
                            ty: TypeAnn {
                                kind: TypeRef::Builtin(self.dialect.default_type.to_type_word()),
                                span,
                            },
                            mode: ParamMode::Default,
                            default: None,
                            span,
                        });
                    } else if k >= RULE_KIND_BASE {
                        let kids = self.non_trivia_children(cur);
                        for &c in kids.iter().rev() {
                            stack.push(c);
                        }
                    }
                }
                ParamItemSpec::Rule {
                    rule_kind,
                    name_field,
                    type_rule,
                    type_field,
                } => {
                    if k == *rule_kind {
                        let name = self.find_ident_in_field(cur, *name_field, "param.name")?;
                        let ty = match self.extract_type_ann_child(cur, *type_rule, *type_field)? {
                            Some(t) => t,
                            None => TypeAnn {
                                kind: TypeRef::Builtin(self.dialect.default_type.to_type_word()),
                                span: name.span,
                            },
                        };
                        let span = self.node_span(cur);
                        params.push(Param {
                            name,
                            ty,
                            mode: ParamMode::Default,
                            default: None,
                            span,
                        });
                    } else if k >= RULE_KIND_BASE {
                        let kids = self.non_trivia_children(cur);
                        for &c in kids.iter().rev() {
                            stack.push(c);
                        }
                    }
                }
            }
        }
        Ok(params)
    }

    fn project_block(
        &self,
        block_nid: u32,
        scopes: &mut Vec<HashSet<String>>,
    ) -> std::result::Result<Block, DialectDiagnostic> {
        let depth = self.body_depth.get();
        if depth == 0 {
            self.body_projections.set(self.body_projections.get() + 1);
        }
        self.body_depth.set(depth + 1);
        let res = self.project_block_inner(block_nid, scopes);
        self.body_depth.set(depth);
        res
    }

    fn project_block_inner(
        &self,
        block_nid: u32,
        scopes: &mut Vec<HashSet<String>>,
    ) -> std::result::Result<Block, DialectDiagnostic> {
        let block_nid = self.unwrap_transparent(block_nid);
        let expected_block = self.dialect.block_rule.ok_or_else(|| {
            self.diag_node("dialect.missing-block", block_nid, "dialect has no `block` rule mapping")
        })?;
        if self.tree.kind(block_nid) != expected_block {
            return Err(self.diag_node(
                "dialect.expected-block",
                block_nid,
                format!(
                    "expected block `{}` but found `{}`",
                    self.kind_name(expected_block),
                    self.kind_name(self.tree.kind(block_nid))
                ),
            ));
        }

        scopes.push(HashSet::new());
        let mut stmts = Vec::new();
        for raw_child in self.non_trivia_children(block_nid) {
            let child = self.unwrap_transparent(raw_child);
            let kind = self.tree.kind(child);
            if self.is_token(kind) && self.dialect.block_skip_tokens.contains(&kind) {
                continue;
            }
            if self.dialect.noop_rules.contains(&kind) {
                continue;
            }
            stmts.push(self.project_stmt(child, scopes)?);
        }
        scopes.pop();

        Ok(Block {
            stmts,
            span: self.node_span(block_nid),
        })
    }

    fn project_stmt(
        &self,
        nid: u32,
        scopes: &mut Vec<HashSet<String>>,
    ) -> std::result::Result<Stmt, DialectDiagnostic> {
        let nid = self.unwrap_transparent(nid);
        let kind = self.tree.kind(nid);
        let span = self.node_span(nid);

        if let Some(lm) = &self.dialect.let_rule {
            if kind == lm.rule_kind {
                let name = self.find_ident_in_field(nid, lm.name_field, "let.name")?;
                let ann = self.extract_type_ann_child(nid, lm.type_rule, lm.type_field)?;
                let mutable = match lm.kw_field {
                    Some(kf) => {
                        if let Some(kw_nid) = self.field_child(nid, kf) {
                            let kw_tok = self.find_first_token_kind(kw_nid);
                            if kw_tok.is_some() && kw_tok == lm.mutable_token {
                                true
                            } else if kw_tok.is_some() && kw_tok == lm.immutable_token {
                                false
                            } else if lm.mutable_token.is_some() || lm.immutable_token.is_some() {
                                return Err(self.diag_node(
                                    "dialect.unknown-let-kw",
                                    kw_nid,
                                    "unrecognized variable binding keyword",
                                ));
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    }
                    None => false,
                };
                let init_nid = self.field_child(nid, lm.init_field).ok_or_else(|| {
                    self.diag_node("dialect.missing-let-init", nid, "variable binding missing initializer")
                })?;
                let value = self.project_expr(init_nid)?;
                if let Some(top) = scopes.last_mut() {
                    top.insert(name.name.clone());
                }
                return Ok(Stmt::Let {
                    kw: name.span,
                    name,
                    ann,
                    mutable,
                    value,
                    span,
                });
            }
        }

        if let Some(am) = &self.dialect.assign_rule {
            if kind == am.rule_kind {
                let target = self.find_ident_in_field(nid, am.target_field, "assign.target")?;
                let val_nid = self.field_child(nid, am.value_field).ok_or_else(|| {
                    self.diag_node("dialect.missing-assign-value", nid, "assignment missing value")
                })?;
                let value = self.project_expr(val_nid)?;
                let exists = scopes.iter().any(|s| s.contains(&target.name));
                if self.dialect.implicit_var_on_assign && !exists {
                    if let Some(top) = scopes.last_mut() {
                        top.insert(target.name.clone());
                    }
                    return Ok(Stmt::Let {
                        kw: target.span,
                        name: target,
                        ann: None,
                        mutable: true,
                        value,
                        span,
                    });
                }
                return Ok(Stmt::Assign {
                    target: AssignTarget {
                        base: target,
                        path: Vec::new(),
                    },
                    value,
                    span,
                });
            }
        }

        if let Some(im) = &self.dialect.if_rule {
            if kind == im.rule_kind {
                let cond_nid = self.field_child(nid, im.cond_field).ok_or_else(|| {
                    self.diag_node("dialect.missing-if-cond", nid, "`if` statement missing condition")
                })?;
                let cond = self.project_expr(cond_nid)?;
                let then_nid = self.field_child(nid, im.then_field).ok_or_else(|| {
                    self.diag_node("dialect.missing-if-then", nid, "`if` statement missing `then` block")
                })?;
                let then = self.project_block(then_nid, scopes)?;

                let mut elif_clauses: Vec<(Expr, Block, Span)> = Vec::new();
                let mut else_block: Option<Block> = None;

                for c in self.non_trivia_children(nid) {
                    let ck = self.tree.kind(c);
                    if Some(ck) == im.elif_rule {
                        let econd_nid = self
                            .field_child(c, im.elif_cond_field.expect("validated"))
                            .ok_or_else(|| {
                                self.diag_node(
                                    "dialect.missing-elif-cond",
                                    c,
                                    "`elif` clause missing condition",
                                )
                            })?;
                        let ebody_nid = self
                            .field_child(c, im.elif_body_field.expect("validated"))
                            .ok_or_else(|| {
                                self.diag_node(
                                    "dialect.missing-elif-body",
                                    c,
                                    "`elif` clause missing body",
                                )
                            })?;
                        let econd = self.project_expr(econd_nid)?;
                        let ebody = self.project_block(ebody_nid, scopes)?;
                        elif_clauses.push((econd, ebody, self.node_span(c)));
                    } else if Some(ck) == im.else_rule {
                        let obody_nid = self
                            .field_child(c, im.else_body_field.expect("validated"))
                            .ok_or_else(|| {
                                self.diag_node(
                                    "dialect.missing-else-body",
                                    c,
                                    "`else` clause missing body",
                                )
                            })?;
                        else_block = Some(self.project_block(obody_nid, scopes)?);
                    }
                }

                let mut els = else_block;
                for (econd, ebody, espan) in elif_clauses.into_iter().rev() {
                    let nested = Stmt::If {
                        cond: econd,
                        then: ebody,
                        els,
                        span: espan,
                    };
                    els = Some(Block {
                        stmts: vec![nested],
                        span: espan,
                    });
                }

                return Ok(Stmt::If {
                    cond,
                    then,
                    els,
                    span,
                });
            }
        }

        if let Some(wm) = &self.dialect.while_rule {
            if kind == wm.rule_kind {
                let cond_nid = self.field_child(nid, wm.cond_field).ok_or_else(|| {
                    self.diag_node("dialect.missing-while-cond", nid, "`while` loop missing condition")
                })?;
                let cond = self.project_expr(cond_nid)?;
                let body_nid = self.field_child(nid, wm.body_field).ok_or_else(|| {
                    self.diag_node("dialect.missing-while-body", nid, "`while` loop missing body")
                })?;
                let body = self.project_block(body_nid, scopes)?;
                return Ok(Stmt::While { cond, body, span });
            }
        }

        if let Some(fm) = &self.dialect.for_in_rule {
            if kind == fm.rule_kind {
                let var = self.find_ident_in_field(nid, fm.var_field, "for-in.var")?;
                let iter_nid = self.field_child(nid, fm.iter_field).ok_or_else(|| {
                    self.diag_node("dialect.missing-for-iter", nid, "`for` loop missing iterable")
                })?;
                let iter = self.project_expr(iter_nid)?;
                let body_nid = self.field_child(nid, fm.body_field).ok_or_else(|| {
                    self.diag_node("dialect.missing-for-body", nid, "`for` loop missing body")
                })?;
                let mut loop_frame = HashSet::new();
                loop_frame.insert(var.name.clone());
                scopes.push(loop_frame);
                let body_res = self.project_block(body_nid, scopes);
                scopes.pop();
                let body = body_res?;
                return Ok(Stmt::ForIn {
                    var,
                    value: None,
                    iter,
                    body,
                    span,
                });
            }
        }

        if let Some(iam) = &self.dialect.index_assign_rule {
            if kind == iam.rule_kind {
                return self.project_index_assign(nid, iam, span);
            }
        }

        if let Some(mm) = &self.dialect.is_match_rule {
            if kind == mm.rule_kind {
                let (scrutinee, arms) = self.project_is_match(nid, mm, scopes)?;
                return Ok(Stmt::AggIsMatch {
                    scrutinee,
                    arms,
                    span,
                });
            }
        }

        if let Some(tm) = &self.dialect.try_rule {
            if kind == tm.rule_kind {
                return self.project_try_stmt(nid, tm, scopes, span);
            }
        }

        if self
            .dialect
            .return_rule
            .as_ref()
            .is_some_and(|rm| rm.rule_kind == kind)
        {
            let rm = self.dialect.return_rule.as_ref().unwrap();
            let val_nid = match rm.value_field {
                Some(vf) => self.field_child(nid, vf),
                None => self
                    .non_trivia_children(nid)
                    .into_iter()
                    .find(|&c| {
                        let ck = self.tree.kind(c);
                        !(self.is_token(ck) && rm.direct_tokens.contains(&ck))
                    }),
            };
            let Some(val_nid) = val_nid else {
                return Err(self.diag_node(
                    "dialect.missing-return-value",
                    nid,
                    format!(
                        "bare `return` without a value is not supported in `{}`",
                        self.dialect.profile_kind.as_str()
                    ),
                ));
            };
            let value = self.project_expr(val_nid)?;
            return Ok(Stmt::Return { value, span });
        }

        if Some(kind) == self.dialect.expr_stmt_rule {
            let expr_child = self
                .non_trivia_children(nid)
                .into_iter()
                .find(|&c| {
                    let ck = self.tree.kind(c);
                    !(self.is_token(ck) && self.dialect.top_skip_tokens.contains(&ck))
                })
                .ok_or_else(|| {
                    self.diag_node("dialect.empty-expr-stmt", nid, "empty expression statement")
                })?;
            let expr_child = self.unwrap_transparent(expr_child);
            let ek = self.tree.kind(expr_child);
            if self.dialect.binops.get(&ek) == Some(&DialectBinOp::Assign) {
                let kids = self.non_trivia_children(expr_child);
                if kids.len() != 3 {
                    return Err(self.diag_node(
                        "dialect.malformed-assign-expr",
                        expr_child,
                        "expected `lhs = rhs` assignment expression",
                    ));
                }
                let lhs = self.project_expr(kids[0])?;
                let target = self.extract_assign_target(&lhs, kids[0])?;
                let value = self.project_expr(kids[2])?;
                return Ok(Stmt::Assign { target, value, span });
            }
            if self.dialect.profile_kind.allows_collections() {
                let value = self.project_expr(expr_child)?;
                return Ok(Stmt::ExprStmt { value, span });
            }
            return Err(self.diag_node(
                "dialect.unsupported-expr-stmt",
                expr_child,
                format!(
                    "expression statements other than variable assignment are not supported in `{}`",
                    self.dialect.profile_kind.as_str()
                ),
            ));
        }

        Err(self.diag_node(
            "dialect.unsupported-stmt",
            nid,
            format!(
                "statement `{}` is not mapped in `{}` dialect",
                self.kind_name(kind),
                self.dialect.profile_kind.as_str()
            ),
        ))
    }

    fn extract_assign_target(
        &self,
        lhs: &Expr,
        lhs_nid: u32,
    ) -> std::result::Result<AssignTarget, DialectDiagnostic> {
        let mut rev_path = Vec::new();
        let mut cur = lhs;
        loop {
            match &cur.kind {
                ExprKind::Var(ident) => {
                    rev_path.reverse();
                    return Ok(AssignTarget {
                        base: ident.clone(),
                        path: rev_path,
                    });
                }
                ExprKind::Field { base, name } if self.dialect.profile_kind.allows_records() => {
                    rev_path.push(name.clone());
                    cur = base;
                }
                _ => {
                    return Err(self.diag_node(
                        "dialect.invalid-assign-target",
                        lhs_nid,
                        format!(
                            "invalid assignment target under `{}` profile",
                            self.dialect.profile_kind.as_str()
                        ),
                    ));
                }
            }
        }
    }

    fn project_expr(&self, nid: u32) -> std::result::Result<Expr, DialectDiagnostic> {
        let nid = self.unwrap_transparent(nid);
        let kind = self.tree.kind(nid);
        let span = self.node_span(nid);
        let kids = self.non_trivia_children(nid);

        // 1. Non-leaf Pratt binary expression node (kind is operator token kind).
        if !kids.is_empty() {
            if let Some(&bop) = self.dialect.binops.get(&kind) {
                if kids.len() != 3 {
                    return Err(self.diag_node(
                        "dialect.malformed-binop",
                        nid,
                        format!(
                            "expected 3 children in Pratt binop `{}`, found {}",
                            self.kind_name(kind),
                            kids.len()
                        ),
                    ));
                }
                let Some(ast_op) = bop.to_ast_binop() else {
                    return Err(self.diag_node(
                        "dialect.assign-in-expr",
                        nid,
                        "assignment operator `=` cannot be used inside an expression",
                    ));
                };
                let lhs = self.project_expr(kids[0])?;
                let rhs = self.project_expr(kids[2])?;
                return Ok(Expr {
                    kind: ExprKind::Binary {
                        op: ast_op,
                        lhs: Box::new(lhs),
                        rhs: Box::new(rhs),
                    },
                    span,
                });
            }
        }

        // 2. Parenthesized grouping.
        if let Some(grp) = self.dialect.group {
            if kids.len() == 3
                && self.tree.kind(kids[0]) == grp.open_token
                && self.tree.kind(kids[2]) == grp.close_token
            {
                return self.project_expr(kids[1]);
            }
        }

        // 3. Unary expression (`-x`, `not x`, `!x`).
        if let Some(um) = self.dialect.unary_rules.get(&kind) {
            let operand_nid = kids
                .iter()
                .copied()
                .find(|&c| {
                    let ck = self.tree.kind(c);
                    !(self.is_token(ck) && um.op_tokens.contains(&ck))
                })
                .ok_or_else(|| {
                    self.diag_node(
                        "dialect.missing-unary-operand",
                        nid,
                        "unary expression missing operand",
                    )
                })?;

            // Fold `-2147483648` into `i32::MIN` before positive `i32::parse`.
            if um.op == UnaryOp::Neg {
                let unwrapped_op = self.unwrap_transparent(operand_nid);
                if self.dialect.int_lit_tokens.contains(&self.tree.kind(unwrapped_op))
                    && self.node_text(unwrapped_op).trim() == "2147483648"
                {
                    return Ok(Expr {
                        kind: ExprKind::IntLit(i32::MIN),
                        span,
                    });
                }
            }

            let operand = self.project_expr(operand_nid)?;
            return Ok(Expr {
                kind: ExprKind::Unary {
                    op: um.op,
                    operand: Box::new(operand),
                },
                span,
            });
        }

        // 4. List literal (`[a, b, c]`).
        if let Some(lm) = &self.dialect.list_lit_rule {
            if kind == lm.rule_kind {
                let elems = self.collect_separated_exprs(
                    nid,
                    lm.items_rule,
                    lm.item_sep_rule,
                    &lm.punct_tokens,
                )?;
                return Ok(Expr {
                    kind: ExprKind::ArrayLit(elems),
                    span,
                });
            }
        }

        // 4b. Closure expression (`(x int) => expr` or `(x int) => { ... }`).
        if let Some(clm) = &self.dialect.closure_rule {
            if kind == clm.rule_kind {
                let params = match self.field_child(nid, clm.params_field) {
                    Some(pn) => self.project_params(pn)?,
                    None => Vec::new(),
                };
                let result = self.extract_type_ann_child(
                    nid,
                    clm.ret_type_rule,
                    clm.ret_type_field,
                )?;
                let body_nid = self.field_child(nid, clm.body_field).ok_or_else(|| {
                    self.diag_node("dialect.missing-closure-body", nid, "closure missing body")
                })?;
                let body_un = self.unwrap_transparent(body_nid);
                let body = if Some(self.tree.kind(body_un)) == self.dialect.block_rule {
                    let mut scopes =
                        vec![params.iter().map(|p| p.name.name.clone()).collect()];
                    ClosureBody::Block(self.project_block(body_un, &mut scopes)?)
                } else {
                    ClosureBody::Expr(self.project_expr(body_un)?)
                };
                return Ok(Expr {
                    kind: ExprKind::Closure {
                        move_capture: false,
                        params,
                        result,
                        body: Box::new(body),
                    },
                    span,
                });
            }
        }

        // 4c. `is` match expression.
        if let Some(mm) = &self.dialect.is_match_rule {
            if kind == mm.rule_kind {
                let mut scopes = Vec::new();
                let (scrutinee, arms) = self.project_is_match(nid, mm, &mut scopes)?;
                return Ok(Expr {
                    kind: ExprKind::IsExpr {
                        scrutinee: Box::new(scrutinee),
                        arms,
                    },
                    span,
                });
            }
        }

        // 5. Call, field access, method call, or variable reference.
        if let Some(cvm) = self.dialect.call_or_var_rules.get(&kind) {
            let ident_nid = kids
                .iter()
                .copied()
                .find(|&c| self.tree.kind(c) == cvm.ident_token)
                .ok_or_else(|| {
                    self.diag_node(
                        "dialect.missing-callee-ident",
                        nid,
                        "expected identifier inside call/variable node",
                    )
                })?;
            let head = Ident {
                name: self.node_text(ident_nid).trim().to_string(),
                span: self.node_span(ident_nid),
            };
            let rest: Vec<u32> = kids
                .into_iter()
                .filter(|&c| c != ident_nid)
                .map(|c| self.unwrap_transparent(c))
                .collect();

            return self.project_postfix_chain(head, &rest, cvm, span);
        }

        // 6. Literals (`number`, `float`, `string`, `True`/`true`, `False`/`false`).
        if self.dialect.float_lit_tokens.contains(&kind) {
            let raw = self.node_text(nid).trim();
            let looks_float = raw.contains('.')
                || raw.ends_with("f32")
                || raw.ends_with("f64")
                || !self.dialect.int_lit_tokens.contains(&kind);
            if looks_float {
                return self.parse_float_lit(raw, nid, span);
            }
        }
        if self.dialect.int_lit_tokens.contains(&kind) {
            let raw = self.node_text(nid).trim();
            if self.dialect.profile_kind.allows_auto() {
                if let Some(typed) = self.try_parse_typed_int_lit(raw, nid, span)? {
                    return Ok(typed);
                }
            }
            let val = raw.parse::<i32>().map_err(|_| {
                self.diag_node(
                    "dialect.invalid-int-literal",
                    nid,
                    format!(
                        "literal `{raw}` is not a valid signed 32-bit integer in `{}`",
                        self.dialect.profile_kind.as_str()
                    ),
                )
            })?;
            return Ok(Expr {
                kind: ExprKind::IntLit(val),
                span,
            });
        }
        if self.dialect.str_lit_tokens.contains(&kind) {
            let raw = self.node_text(nid);
            let decoded = self.decode_string_literal(raw, nid)?;
            return Ok(Expr {
                kind: ExprKind::StrLit(decoded),
                span,
            });
        }
        if self.dialect.bool_true_tokens.contains(&kind) {
            return Ok(Expr {
                kind: ExprKind::BoolLit(true),
                span,
            });
        }
        if self.dialect.bool_false_tokens.contains(&kind) {
            return Ok(Expr {
                kind: ExprKind::BoolLit(false),
                span,
            });
        }

        Err(self.diag_node(
            "dialect.unsupported-expr",
            nid,
            format!(
                "expression `{}` is not supported in `{}` dialect",
                self.kind_name(kind),
                self.dialect.profile_kind.as_str()
            ),
        ))
    }

    fn project_postfix_chain(
        &self,
        head: Ident,
        rest: &[u32],
        cvm: &crate::schema::CallOrVarMapping,
        full_span: Span,
    ) -> std::result::Result<Expr, DialectDiagnostic> {
        let head_span = head.span;
        let mut expr = Expr {
            kind: ExprKind::Var(head),
            span: if rest.is_empty() { full_span } else { head_span },
        };
        if rest.is_empty() {
            expr.span = full_span;
            return Ok(expr);
        }

        let mut i = 0usize;
        while i < rest.len() {
            let cur = rest[i];
            let cur_kind = self.tree.kind(cur);

            if Some(cur_kind) == cvm.member_rule {
                let mem_tok = cvm.member_token.expect("validated pair");
                let member = self.extract_member_ident(cur, mem_tok)?;
                if let Some(&next) = rest.get(i + 1) {
                    if self.tree.kind(next) == cvm.call_rule {
                        let args = self.project_call_args(next, cvm)?;
                        let call_span = expr.span.join(self.node_span(next));
                        expr = Expr {
                            kind: ExprKind::MethodCall {
                                recv: Box::new(expr),
                                name: member,
                                args,
                                instance: None,
                            },
                            span: call_span,
                        };
                        i += 2;
                        continue;
                    }
                }
                let fld_span = expr.span.join(self.node_span(cur));
                expr = Expr {
                    kind: ExprKind::Field {
                        base: Box::new(expr),
                        name: member,
                    },
                    span: fld_span,
                };
                i += 1;
                continue;
            }

            if Some(cur_kind) == cvm.index_rule {
                let idx_nid = cvm
                    .index_field
                    .and_then(|f| self.field_child(cur, f))
                    .or_else(|| {
                        self.non_trivia_children(cur)
                            .into_iter()
                            .find(|&c| !self.is_token(self.tree.kind(c)))
                    })
                    .ok_or_else(|| {
                        self.diag_node(
                            "dialect.missing-index-expr",
                            cur,
                            "index suffix missing index expression",
                        )
                    })?;
                let index = self.project_expr(idx_nid)?;
                let ix_span = expr.span.join(self.node_span(cur));
                expr = Expr {
                    kind: ExprKind::Index {
                        base: Box::new(expr),
                        index: Box::new(index),
                    },
                    span: ix_span,
                };
                i += 1;
                continue;
            }

            if Some(cur_kind) == cvm.propagate_rule {
                let prop_span = expr.span.join(self.node_span(cur));
                if let Some(fb_nid) = cvm.propagate_fallback_field.and_then(|f| {
                    self.field_child(cur, f).or_else(|| {
                        self.non_trivia_children(cur)
                            .into_iter()
                            .find_map(|sub| self.field_child(self.unwrap_transparent(sub), f))
                    })
                }) {
                    let fallback = self.project_expr(fb_nid)?;
                    expr = Expr {
                        kind: ExprKind::UnwrapOr {
                            inner: Box::new(expr),
                            fallback: Box::new(fallback),
                        },
                        span: prop_span,
                    };
                } else {
                    expr = Expr {
                        kind: ExprKind::Propagate {
                            inner: Box::new(expr),
                        },
                        span: prop_span,
                    };
                }
                i += 1;
                continue;
            }

            if cur_kind == cvm.call_rule {
                let args = self.project_call_args(cur, cvm)?;
                if let ExprKind::Var(ref callee) = expr.kind {
                    let call_span = callee.span.join(self.node_span(cur));
                    expr = Expr {
                        kind: ExprKind::Call {
                            callee: callee.clone(),
                            args,
                        },
                        span: call_span,
                    };
                    i += 1;
                    continue;
                }
                if self.dialect.profile_kind.allows_auto() {
                    let call_span = expr.span.join(self.node_span(cur));
                    expr = Expr {
                        kind: ExprKind::CallValue {
                            callee: Box::new(expr),
                            args,
                        },
                        span: call_span,
                    };
                    i += 1;
                    continue;
                }
            }

            return Err(self.diag_node(
                "dialect.unsupported-postfix",
                cur,
                format!(
                    "postfix operation `{}` is not supported in `{}`",
                    self.kind_name(cur_kind),
                    self.dialect.profile_kind.as_str()
                ),
            ));
        }

        expr.span = full_span;
        Ok(expr)
    }

    fn extract_member_ident(
        &self,
        member_nid: u32,
        member_token: u32,
    ) -> std::result::Result<Ident, DialectDiagnostic> {
        let mut stack = vec![member_nid];
        while let Some(cur) = stack.pop() {
            if self.tree.kind(cur) == member_token && self.tree.child_count(cur) == 0 {
                return Ok(Ident {
                    name: self.node_text(cur).trim().to_string(),
                    span: self.node_span(cur),
                });
            }
            for &c in self.non_trivia_children(cur).iter().rev() {
                stack.push(c);
            }
        }
        Err(self.diag_node(
            "dialect.missing-member-ident",
            member_nid,
            "member access missing identifier token",
        ))
    }

    fn project_call_args(
        &self,
        call_nid: u32,
        cvm: &crate::schema::CallOrVarMapping,
    ) -> std::result::Result<Vec<Arg>, DialectDiagnostic> {
        let exprs = self.collect_separated_exprs(
            call_nid,
            cvm.args_rule,
            cvm.arg_sep_rule,
            &cvm.arg_punct_tokens,
        )?;
        Ok(exprs.into_iter().map(Arg::Pos).collect())
    }

    fn collect_separated_exprs(
        &self,
        container_nid: u32,
        items_rule: u32,
        sep_rule: Option<u32>,
        punct_tokens: &HashSet<u32>,
    ) -> std::result::Result<Vec<Expr>, DialectDiagnostic> {
        let Some(items_nid) = self
            .non_trivia_children(container_nid)
            .into_iter()
            .find(|&c| self.tree.kind(c) == items_rule)
        else {
            return Ok(Vec::new());
        };

        let mut exprs = Vec::new();
        let mut stack = Vec::new();
        for c in self.non_trivia_children(items_nid).into_iter().rev() {
            stack.push(c);
        }
        while let Some(cur) = stack.pop() {
            let ck = self.tree.kind(cur);
            if self.is_token(ck) && punct_tokens.contains(&ck) {
                continue;
            }
            if Some(ck) == sep_rule {
                for c in self.non_trivia_children(cur).into_iter().rev() {
                    stack.push(c);
                }
                continue;
            }
            exprs.push(self.project_expr(cur)?);
        }
        Ok(exprs)
    }

    fn decode_string_literal(
        &self,
        raw: &str,
        nid: u32,
    ) -> std::result::Result<String, DialectDiagnostic> {
        let (inner, is_triple) = if raw.starts_with("\"\"\"") && raw.ends_with("\"\"\"") && raw.len() >= 6 {
            (&raw[3..raw.len() - 3], true)
        } else if (raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2)
            || (raw.starts_with('\'') && raw.ends_with('\'') && raw.len() >= 2)
        {
            (&raw[1..raw.len() - 1], false)
        } else {
            return Err(self.diag_node(
                "dialect.invalid-str-literal",
                nid,
                format!("malformed string literal `{raw}`"),
            ));
        };

        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch != '\\' {
                out.push(ch);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('\'') => out.push('\''),
                Some('0') => out.push('\0'),
                Some(other) if is_triple => {
                    out.push('\\');
                    out.push(other);
                }
                Some(other) => {
                    return Err(self.diag_node(
                        "dialect.invalid-str-escape",
                        nid,
                        format!("unsupported escape `\\{other}` in string literal"),
                    ));
                }
                None => {
                    return Err(self.diag_node(
                        "dialect.invalid-str-escape",
                        nid,
                        "trailing `\\` in string literal",
                    ));
                }
            }
        }
        Ok(out)
    }

    fn parse_float_lit(
        &self,
        raw: &str,
        nid: u32,
        span: Span,
    ) -> std::result::Result<Expr, DialectDiagnostic> {
        let (num_s, ty) = if let Some(s) = raw.strip_suffix("f32") {
            (s, TypeWord::Float)
        } else if let Some(s) = raw.strip_suffix("f64") {
            (s, TypeWord::F64)
        } else if let Some(s) = raw.strip_suffix('d') {
            (s, TypeWord::F64)
        } else {
            (raw, TypeWord::F64)
        };
        let bits = match ty {
            TypeWord::Float => num_s
                .parse::<f32>()
                .map(|v| v.to_bits() as u64)
                .map_err(|_| {
                    self.diag_node(
                        "dialect.invalid-float-literal",
                        nid,
                        format!("invalid f32 literal `{raw}`"),
                    )
                })?,
            _ => num_s
                .parse::<f64>()
                .map(f64::to_bits)
                .map_err(|_| {
                    self.diag_node(
                        "dialect.invalid-float-literal",
                        nid,
                        format!("invalid f64 literal `{raw}`"),
                    )
                })?,
        };
        Ok(Expr {
            kind: ExprKind::TypedLit { ty, bits },
            span,
        })
    }

    fn try_parse_typed_int_lit(
        &self,
        raw: &str,
        nid: u32,
        span: Span,
    ) -> std::result::Result<Option<Expr>, DialectDiagnostic> {
        let suffixes: &[(&str, TypeWord)] = &[
            ("i64", TypeWord::I64),
            ("u64", TypeWord::U64),
            ("u32", TypeWord::U32),
            ("i8", TypeWord::I8),
            ("u8", TypeWord::U8),
            ("b", TypeWord::U8),
        ];
        for &(suf, ty) in suffixes {
            if let Some(num_s) = raw.strip_suffix(suf) {
                let bits = match ty {
                    TypeWord::I64 => num_s.parse::<i64>().map(|v| v as u64),
                    TypeWord::U64 => num_s.parse::<u64>(),
                    TypeWord::U32 => num_s.parse::<u32>().map(|v| v as u64),
                    TypeWord::I8 => num_s.parse::<i8>().map(|v| v as i64 as u64),
                    TypeWord::U8 => num_s.parse::<u8>().map(|v| v as u64),
                    _ => unreachable!(),
                }
                .map_err(|_| {
                    self.diag_node(
                        "dialect.invalid-typed-int",
                        nid,
                        format!("invalid typed integer literal `{raw}`"),
                    )
                })?;
                return Ok(Some(Expr {
                    kind: ExprKind::TypedLit { ty, bits },
                    span,
                }));
            }
        }
        Ok(None)
    }

    fn project_index_assign(
        &self,
        nid: u32,
        iam: &IndexAssignMapping,
        span: Span,
    ) -> std::result::Result<Stmt, DialectDiagnostic> {
        let base = self.find_ident_in_field(nid, iam.base_field, "index-assign.base")?;
        let idx_nid = self.field_child(nid, iam.index_field).ok_or_else(|| {
            self.diag_node("dialect.missing-index-assign-index", nid, "index assign missing index")
        })?;
        let val_nid = self.field_child(nid, iam.value_field).ok_or_else(|| {
            self.diag_node("dialect.missing-index-assign-value", nid, "index assign missing value")
        })?;
        let index = self.project_expr(idx_nid)?;
        let value = self.project_expr(val_nid)?;
        Ok(Stmt::IndexAssign(IndexAssign {
            base,
            index,
            value,
            span,
        }))
    }

    fn project_is_match(
        &self,
        nid: u32,
        mm: &IsMatchMapping,
        scopes: &mut Vec<HashSet<String>>,
    ) -> std::result::Result<(Expr, Vec<AggMatchArm>), DialectDiagnostic> {
        let scrut_nid = self.field_child(nid, mm.scrutinee_field).ok_or_else(|| {
            self.diag_node("dialect.missing-is-scrutinee", nid, "`is` missing scrutinee")
        })?;
        let scrutinee = self.project_expr(scrut_nid)?;
        let mut arms = Vec::new();
        for raw in self.non_trivia_children(nid) {
            let mut child = self.unwrap_transparent(raw);
            if self.tree.kind(child) != mm.arm_rule {
                continue;
            }
            if self.field_child(child, mm.arm_pat_field).is_none() {
                if let Some(inner) = self
                    .non_trivia_children(child)
                    .into_iter()
                    .find(|&c| self.field_child(self.unwrap_transparent(c), mm.arm_pat_field).is_some())
                {
                    child = self.unwrap_transparent(inner);
                }
            }
            let pat_nid = self.field_child(child, mm.arm_pat_field).ok_or_else(|| {
                self.diag_node("dialect.missing-is-pat", child, "`is` arm missing pattern")
            })?;
            let pat_un = self.unwrap_transparent(pat_nid);
            let pat_kind = self.tree.kind(pat_un);
            let pat_text = self.node_text(pat_un).trim();
            let mut bindings = Vec::new();
            let pat = if Some(pat_kind) == mm.else_token
                || pat_text == "else"
                || pat_text == "_"
            {
                MatchPattern::Else
            } else if self.dialect.int_lit_tokens.contains(&pat_kind) {
                let v = pat_text.parse::<i32>().map_err(|_| {
                    self.diag_node(
                        "dialect.invalid-is-int",
                        pat_un,
                        format!("invalid int pattern `{pat_text}`"),
                    )
                })?;
                MatchPattern::IntLit(v)
            } else if self.dialect.bool_true_tokens.contains(&pat_kind) {
                MatchPattern::BoolLit(true)
            } else if self.dialect.bool_false_tokens.contains(&pat_kind) {
                MatchPattern::BoolLit(false)
            } else if self.dialect.str_lit_tokens.contains(&pat_kind) {
                MatchPattern::StrLit(self.decode_string_literal(pat_text, pat_un)?)
            } else {
                let find_nested = |field: u32, label: &str| -> Option<Ident> {
                    if let Ok(id) = self.find_ident_in_field(child, field, label) {
                        return Some(id);
                    }
                    for sub in self.non_trivia_children(child) {
                        let sub_un = self.unwrap_transparent(sub);
                        if let Ok(id) = self.find_ident_in_field(sub_un, field, label) {
                            return Some(id);
                        }
                    }
                    None
                };
                let second = mm
                    .arm_qual_field
                    .and_then(|f| find_nested(f, "is.arm.qual"));
                let first = Ident {
                    name: pat_text.to_string(),
                    span: self.node_span(pat_un),
                };
                let (qual, name) = match second {
                    Some(arm_ident) => (Some(first), arm_ident),
                    None => (None, first),
                };
                if let Some(bf) = mm.arm_bind_field {
                    if let Some(b) = find_nested(bf, "is.arm.bind") {
                        bindings.push(b);
                    }
                }
                MatchPattern::Variant {
                    qual,
                    name,
                    bindings: bindings.clone(),
                }
            };
            let body_nid = self.field_child(child, mm.arm_body_field).ok_or_else(|| {
                self.diag_node("dialect.missing-is-body", child, "`is` arm missing body")
            })?;
            let body_un = self.unwrap_transparent(body_nid);
            let mut arm_scope = HashSet::new();
            for b in &bindings {
                arm_scope.insert(b.name.clone());
            }
            scopes.push(arm_scope);
            let body_res = if Some(self.tree.kind(body_un)) == self.dialect.block_rule {
                self.project_block(body_un, scopes).map(AggArmBody::Block)
            } else {
                self.project_expr(body_un).map(AggArmBody::Expr)
            };
            scopes.pop();
            arms.push(AggMatchArm {
                pat,
                body: body_res?,
                guard: None,
                span: self.node_span(child),
            });
        }
        Ok((scrutinee, arms))
    }

    fn project_try_stmt(
        &self,
        nid: u32,
        tm: &TryMapping,
        scopes: &mut Vec<HashSet<String>>,
        span: Span,
    ) -> std::result::Result<Stmt, DialectDiagnostic> {
        let body_nid = self.field_child(nid, tm.body_field).ok_or_else(|| {
            self.diag_node("dialect.missing-try-body", nid, "`try` missing body")
        })?;
        let body = self.project_block(body_nid, scopes)?;
        let mut catch = None;
        let mut finally = None;
        for c in self.non_trivia_children(nid) {
            let ck = self.tree.kind(c);
            if Some(ck) == tm.catch_rule {
                let bind = tm
                    .catch_var_field
                    .and_then(|f| self.find_ident_in_field(c, f, "catch.var").ok());
                let cb_nid = tm
                    .catch_body_field
                    .and_then(|f| self.field_child(c, f))
                    .ok_or_else(|| {
                        self.diag_node("dialect.missing-catch-body", c, "`catch` missing body")
                    })?;
                let mut cs = HashSet::new();
                if let Some(ref b) = bind {
                    cs.insert(b.name.clone());
                }
                scopes.push(cs);
                let cb_res = self.project_block(cb_nid, scopes);
                scopes.pop();
                catch = Some(CatchClause {
                    bind,
                    body: cb_res?,
                    span: self.node_span(c),
                });
            } else if Some(ck) == tm.finally_rule {
                let fb_nid = tm
                    .finally_body_field
                    .and_then(|f| self.field_child(c, f))
                    .ok_or_else(|| {
                        self.diag_node("dialect.missing-finally-body", c, "`finally` missing body")
                    })?;
                finally = Some(self.project_block(fb_nid, scopes)?);
            }
        }
        Ok(Stmt::Try {
            body,
            catch,
            finally,
            span,
        })
    }

    fn extract_domain_row(
        &self,
        nid: u32,
        spec: &DomainRowSpec,
        all_specs: &[DomainRowSpec],
        desugars: &[DomainDesugarSpec],
        root_row_index: usize,
    ) -> std::result::Result<(DialectDomainRow, Option<DomainDesugarTask>), DialectDiagnostic> {
        let mut fields_out = Vec::new();
        let mut handlers_out = Vec::new();
        let mut evals_out = Vec::new();
        let mut attrs_out = BTreeMap::new();
        let mut path = Vec::new();

        let row = self.extract_domain_row_rec(
            nid,
            spec,
            all_specs,
            &mut path,
            &mut fields_out,
            &mut handlers_out,
            &mut evals_out,
        )?;

        let node_span = self.node_span(nid);
        let node_name_ident = spec
            .name_field
            .and_then(|f| self.find_ident_in_field(nid, f, "domain.name").ok());

        let task = if let Some(ds) = desugars.iter().find(|d| match d {
            DomainDesugarSpec::Template { rule_kind, .. }
            | DomainDesugarSpec::CteAbc { rule_kind, .. } => *rule_kind == spec.rule_kind,
        }) {
            match ds {
                DomainDesugarSpec::Template { .. } => Some(DomainDesugarTask::Template {
                    rule_kind: spec.rule_kind,
                    node_name: node_name_ident,
                    node_span,
                    row_index: root_row_index,
                    fields: fields_out,
                    handlers: handlers_out,
                    evals: evals_out,
                }),
                DomainDesugarSpec::CteAbc { .. } => {
                    self.tree.for_each_child(nid, |c, fid| {
                        if fid != NO_FIELD {
                            let nd = self.tree.node(c);
                            if nd.flags & FLAG_TRIVIA == 0 {
                                if let Some(fname) = self.grammar.field_names.get(fid as usize) {
                                    attrs_out.insert(
                                        fname.clone(),
                                        self.node_text(c).trim().to_string(),
                                    );
                                }
                            }
                        }
                    });
                    Some(DomainDesugarTask::CteAbc {
                        rule_kind: spec.rule_kind,
                        node_name: node_name_ident.map(|i| i.name),
                        role: spec.role.clone(),
                        node_span,
                        row_index: root_row_index,
                        attrs: attrs_out,
                    })
                }
            }
        } else {
            None
        };

        Ok((row, task))
    }

    #[allow(clippy::too_many_arguments)]
    fn extract_domain_row_rec(
        &self,
        nid: u32,
        spec: &DomainRowSpec,
        all_specs: &[DomainRowSpec],
        sub_path: &mut Vec<usize>,
        fields_out: &mut Vec<DomainTemplateFieldPayload>,
        handlers_out: &mut Vec<DomainTemplateHandlerPayload>,
        evals_out: &mut Vec<DomainTemplateEvalPayload>,
    ) -> std::result::Result<DialectDomainRow, DialectDiagnostic> {
        let span = self.node_span(nid);
        let name_ident = spec
            .name_field
            .and_then(|f| self.find_ident_in_field(nid, f, "domain.name").ok());
        let spelling = spec
            .spelling_field
            .and_then(|f| self.field_child(nid, f))
            .map(|c| self.node_text(c).trim().to_string());
        let aux_span = spec
            .aux_field
            .and_then(|f| self.field_child(nid, f))
            .map(|c| self.node_span(c));

        // Capture template payloads based on row role / declared fields.
        if let (Some(fname), Some(val_f)) = (&name_ident, spec.value_field) {
            if let Some(val_nid) = self.field_child(nid, val_f) {
                let expr = self.project_expr(val_nid)?;
                let explicit_ty =
                    self.extract_type_ann_child(nid, spec.type_rule, spec.type_field)?;
                if spec.role == "field" {
                    let ty = explicit_ty.unwrap_or_else(|| TypeAnn {
                        kind: TypeRef::Builtin(self.dialect.default_type.to_type_word()),
                        span: fname.span,
                    });
                    fields_out.push(DomainTemplateFieldPayload {
                        name: fname.clone(),
                        ty,
                        init: expr,
                        span,
                    });
                } else {
                    let ret = self
                        .extract_type_ann_child(nid, spec.ret_type_rule, spec.ret_type_field)?
                        .or(explicit_ty)
                        .unwrap_or_else(|| infer_literal_return_type(&expr, self.dialect.default_type.to_type_word()));
                    evals_out.push(DomainTemplateEvalPayload {
                        row_path: sub_path.clone(),
                        name: Some(fname.name.clone()),
                        expr,
                        ret,
                        span,
                    });
                }
            }
        } else if let (None, Some(val_f)) = (&name_ident, spec.value_field) {
            if let Some(val_nid) = self.field_child(nid, val_f) {
                let expr = self.project_expr(val_nid)?;
                let ret = self
                    .extract_type_ann_child(nid, spec.ret_type_rule, spec.ret_type_field)?
                    .unwrap_or_else(|| infer_literal_return_type(&expr, self.dialect.default_type.to_type_word()));
                evals_out.push(DomainTemplateEvalPayload {
                    row_path: sub_path.clone(),
                    name: None,
                    expr,
                    ret,
                    span,
                });
            }
        }

        if let (Some(hname), Some(body_f)) = (&name_ident, spec.body_field) {
            if spec.role == "handler" || spec.role == "on" {
                let body_nid = self.field_child(nid, body_f).ok_or_else(|| {
                    self.diag_node("dialect.domain-missing-body", nid, "handler row missing body")
                })?;
                let params = match spec.params_field.and_then(|f| self.field_child(nid, f)) {
                    Some(pn) => self.project_params(pn)?,
                    None => Vec::new(),
                };
                let ret = self
                    .extract_type_ann_child(nid, spec.ret_type_rule, spec.ret_type_field)?
                    .unwrap_or(TypeAnn {
                        kind: TypeRef::Builtin(self.dialect.default_type.to_type_word()),
                        span: hname.span,
                    });
                let mut scopes = vec![params.iter().map(|p| p.name.name.clone()).collect()];
                let body = self.project_block(body_nid, &mut scopes)?;
                handlers_out.push(DomainTemplateHandlerPayload {
                    name: hname.clone(),
                    params,
                    ret,
                    body,
                    span,
                });
            }
        }

        // Recursively collect matching descendant domain rows in source order.
        let mut children = Vec::new();
        let mut stack: Vec<u32> = self.non_trivia_children(nid).into_iter().rev().collect();
        while let Some(cur) = stack.pop() {
            let un = self.unwrap_transparent(cur);
            let ck = self.tree.kind(un);
            if let Some(child_spec) = all_specs.iter().find(|r| r.rule_kind == ck) {
                let idx = children.len();
                sub_path.push(idx);
                let child_row = self.extract_domain_row_rec(
                    un,
                    child_spec,
                    all_specs,
                    sub_path,
                    fields_out,
                    handlers_out,
                    evals_out,
                )?;
                sub_path.pop();
                children.push(child_row);
            } else if ck >= RULE_KIND_BASE {
                for &k in self.non_trivia_children(un).iter().rev() {
                    stack.push(k);
                }
            }
        }

        Ok(DialectDomainRow {
            role: spec.role.clone(),
            name: name_ident.map(|i| i.name),
            start: span.start as u64,
            end: span.end as u64,
            aux_start: aux_span.map(|s| s.start as u64),
            aux_end: aux_span.map(|s| s.end as u64),
            spelling,
            bindings: Vec::new(),
            children,
        })
    }
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, ch) in s.char_indices() {
        match ch {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

fn infer_literal_return_type(expr: &Expr, default_word: TypeWord) -> TypeAnn {
    let word = match &expr.kind {
        ExprKind::IntLit(_) => TypeWord::Int,
        ExprKind::BoolLit(_) => TypeWord::Bool,
        ExprKind::StrLit(_) => TypeWord::Str,
        ExprKind::TypedLit { ty, .. } => *ty,
        _ => default_word,
    };
    TypeAnn {
        kind: TypeRef::Builtin(word),
        span: expr.span,
    }
}
