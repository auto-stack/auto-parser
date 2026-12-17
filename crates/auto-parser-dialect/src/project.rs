use std::collections::HashSet;

use ace_core::atom_text::Span;
use ace_core::source::ast::{
    Arg, AssignTarget, Block, Expr, ExprKind, FnItem, Ident, Item, Param, ParamMode, Program,
    Receiver, Stmt, TypeAnn, TypeRef, UnaryOp,
};
use ace_syntax_runtime::cst::{CstTree, FLAG_ERROR, FLAG_MISSING, FLAG_TRIVIA, NO_FIELD};
use ace_syntax_runtime::position::LineIndex;
use ace_syntax_runtime::program::{
    GrammarProgram, KIND_CALL, KIND_ERROR, KIND_MISSING, KIND_POSTFIX, RULE_KIND_BASE,
    TOKEN_KIND_BASE,
};
use auto_parser_core::ParserSession;

use crate::error::{DialectDiagnostic, DialectError, Result};
use crate::schema::{DialectBinOp, DialectProgram, ParamItemSpec};

/// Project a parsed CST inside `session` into an `ace_core::source::ast::Program`
/// strictly governed by `dialect`, preserving exact UTF-8 byte spans into `source`.
pub fn project_cst_to_ast(
    session: &ParserSession,
    source: &str,
    dialect: &DialectProgram,
) -> Result<Program> {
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

    let ctx = Projector {
        grammar,
        tree,
        snap,
        source,
        index: &index,
        dialect,
    };

    let mut items = Vec::new();
    let mut diags = Vec::new();

    for raw_child in ctx.non_trivia_children(tree.root) {
        let child = ctx.unwrap_transparent(raw_child);
        let kind = tree.kind(child);
        if ctx.is_token(kind) && dialect.top_skip_tokens.contains(&kind) {
            continue;
        }
        if kind == dialect.fn_rule.rule_kind {
            match ctx.project_fn(child) {
                Ok(f) => items.push(Item::Fn(f)),
                Err(d) => diags.push(d),
            }
        } else {
            diags.push(ctx.diag_node(
                "dialect.unsupported-top-level",
                child,
                format!(
                    "top-level construct `{}` is not mapped to `fn` in `scalar-i32`",
                    ctx.kind_name(kind)
                ),
            ));
        }
    }

    if !diags.is_empty() {
        return Err(DialectError::Project(diags));
    }

    Ok(Program { items })
}

struct Projector<'a> {
    grammar: &'a GrammarProgram,
    tree: &'a CstTree,
    snap: &'a ace_syntax_runtime::snapshot::Snapshot,
    source: &'a str,
    index: &'a LineIndex,
    dialect: &'a DialectProgram,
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
        match self.dialect.type_aliases.get(&ident.name) {
            Some(dt) => Ok(TypeAnn {
                kind: TypeRef::Builtin(dt.to_type_word()),
                span: ident.span,
            }),
            None => Err(DialectDiagnostic::spanned(
                "dialect.unknown-type",
                "project",
                format!(
                    "type `{}` is outside `scalar-i32` (expected `int` or `bool`)",
                    ident.name
                ),
                self.snap,
                self.index,
                ident.span.start as u64,
                ident.span.end as u64,
            )),
        }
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
                let tid = self.find_ident_in_field(child, tf, "type")?;
                return self.map_type_ident(&tid).map(Some);
            }
        }
        Ok(None)
    }

    fn project_fn(&self, nid: u32) -> std::result::Result<FnItem, DialectDiagnostic> {
        let fn_map = &self.dialect.fn_rule;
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
        if self.tree.kind(body_node) != self.dialect.block_rule {
            return Err(self.diag_node(
                "dialect.invalid-fn-body",
                body_node,
                format!(
                    "expected block rule `{}`, found `{}`",
                    self.kind_name(self.dialect.block_rule),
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
        let block_nid = self.unwrap_transparent(block_nid);
        if self.tree.kind(block_nid) != self.dialect.block_rule {
            return Err(self.diag_node(
                "dialect.expected-block",
                block_nid,
                format!(
                    "expected block `{}` but found `{}`",
                    self.kind_name(self.dialect.block_rule),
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

        if kind == self.dialect.return_rule.rule_kind {
            let rm = &self.dialect.return_rule;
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
                    "bare `return` without a value is not supported in `scalar-i32`",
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
                let target = match lhs.kind {
                    ExprKind::Var(ref ident) => ident.clone(),
                    _ => {
                        return Err(self.diag_node(
                            "dialect.invalid-assign-target",
                            kids[0],
                            "assignment target must be an identifier in `scalar-i32`",
                        ));
                    }
                };
                let value = self.project_expr(kids[2])?;
                return Ok(Stmt::Assign {
                    target: AssignTarget {
                        base: target,
                        path: Vec::new(),
                    },
                    value,
                    span,
                });
            }
            return Err(self.diag_node(
                "dialect.unsupported-expr-stmt",
                expr_child,
                "expression statements other than variable assignment are not supported in `scalar-i32`",
            ));
        }

        Err(self.diag_node(
            "dialect.unsupported-stmt",
            nid,
            format!(
                "statement `{}` is not mapped in `scalar-i32` dialect",
                self.kind_name(kind)
            ),
        ))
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
                        format!("expected 3 children in Pratt binop `{}`, found {}", self.kind_name(kind), kids.len()),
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
                    self.diag_node("dialect.missing-unary-operand", nid, "unary expression missing operand")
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

        // 4. Call or variable reference (`call-or-var` / `postfix-expr`).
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
            let callee = Ident {
                name: self.node_text(ident_nid).trim().to_string(),
                span: self.node_span(ident_nid),
            };
            let rest: Vec<u32> = kids
                .into_iter()
                .filter(|&c| c != ident_nid)
                .map(|c| self.unwrap_transparent(c))
                .collect();

            if rest.is_empty() {
                return Ok(Expr {
                    kind: ExprKind::Var(callee),
                    span,
                });
            }
            if rest.len() == 1 && self.tree.kind(rest[0]) == cvm.call_rule {
                let args = self.project_call_args(rest[0], cvm)?;
                return Ok(Expr {
                    kind: ExprKind::Call { callee, args },
                    span,
                });
            }
            return Err(self.diag_node(
                "dialect.unsupported-postfix",
                rest[0],
                format!(
                    "postfix operation `{}` is not supported in `scalar-i32`",
                    self.kind_name(self.tree.kind(rest[0]))
                ),
            ));
        }

        // 5. Literals (`number`, `True`/`true`, `False`/`false`).
        if self.dialect.int_lit_tokens.contains(&kind) {
            let raw = self.node_text(nid).trim();
            let val = raw.parse::<i32>().map_err(|_| {
                self.diag_node(
                    "dialect.invalid-int-literal",
                    nid,
                    format!("literal `{raw}` is not a valid signed 32-bit integer in `scalar-i32`"),
                )
            })?;
            return Ok(Expr {
                kind: ExprKind::IntLit(val),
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
                "expression `{}` is not supported in `scalar-i32` dialect",
                self.kind_name(kind)
            ),
        ))
    }

    fn project_call_args(
        &self,
        call_nid: u32,
        cvm: &crate::schema::CallOrVarMapping,
    ) -> std::result::Result<Vec<Arg>, DialectDiagnostic> {
        let mut args = Vec::new();
        let Some(args_nid) = self
            .non_trivia_children(call_nid)
            .into_iter()
            .find(|&c| self.tree.kind(c) == cvm.args_rule)
        else {
            return Ok(args);
        };

        let mut stack = Vec::new();
        for c in self.non_trivia_children(args_nid).into_iter().rev() {
            stack.push(c);
        }
        while let Some(cur) = stack.pop() {
            let ck = self.tree.kind(cur);
            if self.is_token(ck) && cvm.arg_punct_tokens.contains(&ck) {
                continue;
            }
            if Some(ck) == cvm.arg_sep_rule {
                for c in self.non_trivia_children(cur).into_iter().rev() {
                    stack.push(c);
                }
                continue;
            }
            args.push(Arg::Pos(self.project_expr(cur)?));
        }
        Ok(args)
    }
}
