use std::collections::HashSet;

use ace_syntax_runtime::cst::{CstTree, FLAG_MISSING, FLAG_TRIVIA};
use ace_syntax_runtime::position::LineIndex;
use ace_syntax_runtime::program::{GrammarProgram, RULE_KIND_BASE, TOKEN_KIND_BASE};
use ace_syntax_runtime::snapshot::Snapshot;
use auto_atom::{Atom as AtomDoc, AtomParser};
use auto_val::{Kid, Node as AtomNode, Value};
use serde::Serialize;

use crate::error::{CoreError, Diagnostic, Result};
use crate::session::ParserSession;

/// Four-byte magic header identifying a compiled `SYM1` symbols rule payload.
pub const SYM_MAGIC: [u8; 4] = *b"SYM1";
/// Supported `SYM1` binary payload version.
pub const SYM_VERSION: u16 = 1;
/// Hard per-file cap on collected identifier reference occurrences.
pub const MAX_FILE_REFERENCES: usize = 16_384;

/// Standardized declaration/import classification for Layer A `symbols.at` (`SYM1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    Module,
    Class,
    Struct,
    Interface,
    Enum,
    Function,
    Method,
    Field,
    Property,
    Const,
    Variable,
    Import,
}

impl SymbolKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Module => "module",
            Self::Class => "class",
            Self::Struct => "struct",
            Self::Interface => "interface",
            Self::Enum => "enum",
            Self::Function => "function",
            Self::Method => "method",
            Self::Field => "field",
            Self::Property => "property",
            Self::Const => "const",
            Self::Variable => "variable",
            Self::Import => "import",
        }
    }

    pub fn parse(raw: &str) -> std::result::Result<Self, String> {
        match raw {
            "module" => Ok(Self::Module),
            "class" => Ok(Self::Class),
            "struct" => Ok(Self::Struct),
            "interface" => Ok(Self::Interface),
            "enum" => Ok(Self::Enum),
            "function" | "fn" => Ok(Self::Function),
            "method" => Ok(Self::Method),
            "field" => Ok(Self::Field),
            "property" => Ok(Self::Property),
            "const" => Ok(Self::Const),
            "variable" | "var" => Ok(Self::Variable),
            "import" => Ok(Self::Import),
            other => Err(format!("unknown symbol kind `{other}`")),
        }
    }

    pub fn to_u8(self) -> u8 {
        match self {
            Self::Module => 0,
            Self::Class => 1,
            Self::Struct => 2,
            Self::Interface => 3,
            Self::Enum => 4,
            Self::Function => 5,
            Self::Method => 6,
            Self::Field => 7,
            Self::Property => 8,
            Self::Const => 9,
            Self::Variable => 10,
            Self::Import => 11,
        }
    }

    pub fn from_u8(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::Module),
            1 => Some(Self::Class),
            2 => Some(Self::Struct),
            3 => Some(Self::Interface),
            4 => Some(Self::Enum),
            5 => Some(Self::Function),
            6 => Some(Self::Method),
            7 => Some(Self::Field),
            8 => Some(Self::Property),
            9 => Some(Self::Const),
            10 => Some(Self::Variable),
            11 => Some(Self::Import),
            _ => None,
        }
    }

    /// Standard LSP `SymbolKind` numeric code (File=1, Module=2, Class=5, Method=6, ...).
    pub fn to_lsp_kind(self) -> u32 {
        match self {
            Self::Module | Self::Import => 2,
            Self::Class => 5,
            Self::Method => 6,
            Self::Property => 7,
            Self::Field => 8,
            Self::Enum => 10,
            Self::Interface => 11,
            Self::Function => 12,
            Self::Variable => 13,
            Self::Const => 14,
            Self::Struct => 23,
        }
    }
}

/// Selector extracting a symbol name or import path from a matched CST rule node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolFieldSelector {
    SelfText,
    Field(u32),
}

/// Single declaration extraction rule compiled from `decl(...)` in `symbols.at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SymbolDeclRule {
    pub rule_id: u32,
    pub kind: SymbolKind,
    pub name: SymbolFieldSelector,
    pub params_field: Option<u32>,
    pub ret_field: Option<u32>,
    pub body_field: Option<u32>,
    pub capture_doc: bool,
}

/// Single import extraction rule compiled from `import(...)` in `symbols.at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SymbolImportRule {
    pub rule_id: u32,
    pub path: SymbolFieldSelector,
    pub name_field: Option<u32>,
}

/// Compiled, deterministically serializable `symbols.at` rule table (`SYM1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolProgram {
    pub decl_rules: Vec<SymbolDeclRule>,
    pub import_rules: Vec<SymbolImportRule>,
    pub ref_token_ids: Vec<u32>,
}

impl SymbolProgram {
    /// Encodes this program into canonical deterministic `SYM1` v1 bytes.
    pub fn encode_canonical(&self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(
            18 + self.decl_rules.len() * 24
                + self.import_rules.len() * 16
                + self.ref_token_ids.len() * 4,
        );
        out.extend_from_slice(&SYM_MAGIC);
        out.extend_from_slice(&SYM_VERSION.to_le_bytes());

        let decl_count = u32::try_from(self.decl_rules.len())
            .map_err(|_| CoreError::InvalidContainer("symbol decl rule count overflow".into()))?;
        out.extend_from_slice(&decl_count.to_le_bytes());
        for r in &self.decl_rules {
            out.extend_from_slice(&r.rule_id.to_le_bytes());
            out.push(r.kind.to_u8());
            write_selector(&mut out, r.name);
            write_opt_u32(&mut out, r.params_field);
            write_opt_u32(&mut out, r.ret_field);
            write_opt_u32(&mut out, r.body_field);
            out.push(u8::from(r.capture_doc));
        }

        let import_count = u32::try_from(self.import_rules.len())
            .map_err(|_| CoreError::InvalidContainer("symbol import rule count overflow".into()))?;
        out.extend_from_slice(&import_count.to_le_bytes());
        for r in &self.import_rules {
            out.extend_from_slice(&r.rule_id.to_le_bytes());
            write_selector(&mut out, r.path);
            write_opt_u32(&mut out, r.name_field);
        }

        let ref_count = u32::try_from(self.ref_token_ids.len())
            .map_err(|_| CoreError::InvalidContainer("symbol ref token count overflow".into()))?;
        out.extend_from_slice(&ref_count.to_le_bytes());
        for tid in &self.ref_token_ids {
            out.extend_from_slice(&tid.to_le_bytes());
        }
        Ok(out)
    }

    /// Decodes canonical `SYM1` bytes and validates every rule/field/token ID against `program`.
    pub fn decode_canonical(bytes: &[u8], program: &GrammarProgram) -> Result<Self> {
        if bytes.len() < 18 {
            return Err(CoreError::InvalidContainer("truncated SYM1 payload".into()));
        }
        if bytes[..4] != SYM_MAGIC {
            return Err(CoreError::InvalidContainer(
                "invalid symbols payload magic (expected `SYM1`)".into(),
            ));
        }
        let ver = u16::from_le_bytes([bytes[4], bytes[5]]);
        if ver != SYM_VERSION {
            return Err(CoreError::InvalidContainer(format!(
                "unsupported symbols payload version {ver} (expected {SYM_VERSION})"
            )));
        }
        let mut cursor = 6usize;

        let decl_count = read_u32(bytes, &mut cursor)? as usize;
        let mut decl_rules = Vec::with_capacity(decl_count.min(256));
        for idx in 0..decl_count {
            let rule_id = read_u32(bytes, &mut cursor)?;
            if rule_id as usize >= program.rules.len() {
                return Err(CoreError::InvalidContainer(format!(
                    "symbol decl #{idx}: out-of-range rule id {rule_id}"
                )));
            }
            let kind_raw = read_u8(bytes, &mut cursor)?;
            let kind = SymbolKind::from_u8(kind_raw).ok_or_else(|| {
                CoreError::InvalidContainer(format!(
                    "symbol decl #{idx}: invalid kind tag {kind_raw}"
                ))
            })?;
            let name = read_selector(bytes, &mut cursor, program, "symbol decl name")?;
            let params_field = read_opt_field(bytes, &mut cursor, program, "params_field")?;
            let ret_field = read_opt_field(bytes, &mut cursor, program, "ret_field")?;
            let body_field = read_opt_field(bytes, &mut cursor, program, "body_field")?;
            let capture_doc = match read_u8(bytes, &mut cursor)? {
                0 => false,
                1 => true,
                other => {
                    return Err(CoreError::InvalidContainer(format!(
                        "symbol decl #{idx}: invalid capture_doc flag {other}"
                    )));
                }
            };
            decl_rules.push(SymbolDeclRule {
                rule_id,
                kind,
                name,
                params_field,
                ret_field,
                body_field,
                capture_doc,
            });
        }

        let import_count = read_u32(bytes, &mut cursor)? as usize;
        let mut import_rules = Vec::with_capacity(import_count.min(128));
        for idx in 0..import_count {
            let rule_id = read_u32(bytes, &mut cursor)?;
            if rule_id as usize >= program.rules.len() {
                return Err(CoreError::InvalidContainer(format!(
                    "symbol import #{idx}: out-of-range rule id {rule_id}"
                )));
            }
            let path = read_selector(bytes, &mut cursor, program, "symbol import path")?;
            let name_field = read_opt_field(bytes, &mut cursor, program, "import name_field")?;
            import_rules.push(SymbolImportRule {
                rule_id,
                path,
                name_field,
            });
        }

        let ref_count = read_u32(bytes, &mut cursor)? as usize;
        let mut ref_token_ids = Vec::with_capacity(ref_count.min(64));
        for idx in 0..ref_count {
            let tid = read_u32(bytes, &mut cursor)?;
            if tid as usize >= program.tokens.len() {
                return Err(CoreError::InvalidContainer(format!(
                    "symbol ref-token #{idx}: out-of-range token id {tid}"
                )));
            }
            ref_token_ids.push(tid);
        }

        if cursor != bytes.len() {
            return Err(CoreError::InvalidContainer(format!(
                "unexpected {} trailing bytes in SYM1 payload",
                bytes.len() - cursor
            )));
        }

        Ok(Self {
            decl_rules,
            import_rules,
            ref_token_ids,
        })
    }
}

/// Extracted shallow symbol skeleton (pure Layer A, `Send + Sync`, zero `Rc`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SymbolEntry {
    pub name: String,
    pub kind: SymbolKind,
    pub scope_path: Vec<String>,
    pub start: u64,
    pub end: u64,
    pub line: u64,
    pub col: u64,
    pub end_line: u64,
    pub end_col: u64,
    pub name_start: u64,
    pub name_end: u64,
    pub name_line: u64,
    pub name_col: u64,
    pub name_end_line: u64,
    pub name_end_col: u64,
    pub sig_start: u64,
    pub sig_end: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_start: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_end: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ret_hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc_summary: Option<String>,
    pub sig_hash: [u8; 32],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<SymbolEntry>,
}

/// Extracted import statement metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportEntry {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imported_name: Option<String>,
    pub start: u64,
    pub end: u64,
    pub line: u64,
    pub col: u64,
}

/// Single identifier reference occurrence within a document (1-based line/col).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SymbolOccurrence {
    pub name: String,
    pub start: u64,
    pub end: u64,
    pub line: u64,
    pub col: u64,
    pub end_line: u64,
    pub end_col: u64,
}

/// Per-file Tier A symbol table extracted purely from CST without `ace-core` HIR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileSymbolTable {
    pub uri: String,
    pub content_hash: [u8; 32],
    pub interface_hash: [u8; 32],
    pub symbols: Vec<SymbolEntry>,
    pub imports: Vec<ImportEntry>,
    pub references: Vec<SymbolOccurrence>,
}

/// Compiles an Atom `symbols.at` document against `program`, validating all rules/fields/tokens.
pub fn compile_symbols(source: &str, program: &GrammarProgram) -> Result<SymbolProgram> {
    let doc = AtomParser::parse(source).map_err(|e| CoreError::Compile {
        diags: vec![diag("symbols", format!("atom parse error: {e:?}"))],
    })?;
    let root = match &doc {
        AtomDoc::Node(n) => n,
        _ => {
            return Err(CoreError::Compile {
                diags: vec![diag("symbols", "expected root `symbols(...) { ... }` node".into())],
            });
        }
    };

    let mut diags = Vec::new();
    if root.name.as_str() != "symbols" {
        diags.push(diag(
            "symbols",
            format!("expected root node `symbols`, got `{}`", root.name),
        ));
    }
    if let Some(ver) = prop_int(root, "version") {
        if ver != 1 {
            diags.push(diag(
                "symbols.version",
                format!("unsupported symbols schema version `{ver}` (expected 1)"),
            ));
        }
    }
    validate_allowed_props(root, &["version"], "symbols", &mut diags);

    let mut decl_rules = Vec::new();
    let mut import_rules = Vec::new();
    let mut ref_token_ids = Vec::new();
    let mut seen_decl_rules = HashSet::new();
    let mut seen_import_rules = HashSet::new();
    let mut seen_ref_tokens = HashSet::new();

    for (idx, (_k, kid)) in root.kids_iter().enumerate() {
        let Kid::Node(child) = kid else {
            continue;
        };
        let child = child.as_ref();
        let entry_name = child.name.as_str();
        let path = format!("symbols.{entry_name}[{idx}]");

        match entry_name {
            "decl" => {
                validate_allowed_props(
                    child,
                    &["rule", "of", "kind", "name", "params", "ret", "body", "doc"],
                    &path,
                    &mut diags,
                );
                let Some(rule_name) = prop_str(child, "rule").or_else(|| prop_str(child, "of"))
                else {
                    diags.push(diag(&path, "missing required `rule` attribute".into()));
                    continue;
                };
                let Some(rule_id) = program
                    .rules
                    .iter()
                    .position(|r| r.name == rule_name)
                    .map(|i| i as u32)
                else {
                    diags.push(diag(
                        &path,
                        format!("unknown rule `{rule_name}` in grammar `{}`", program.name),
                    ));
                    continue;
                };
                if !seen_decl_rules.insert(rule_id) {
                    diags.push(diag(
                        &path,
                        format!("duplicate decl rule for `{rule_name}`"),
                    ));
                    continue;
                }
                let kind = match prop_str(child, "kind") {
                    Some(raw) => match SymbolKind::parse(&raw) {
                        Ok(k) => k,
                        Err(msg) => {
                            diags.push(diag(&path, msg));
                            SymbolKind::Function
                        }
                    },
                    None => {
                        diags.push(diag(&path, "missing required `kind` attribute".into()));
                        SymbolKind::Function
                    }
                };
                let name = parse_selector(child, "name", program, &path, &mut diags)
                    .unwrap_or(SymbolFieldSelector::SelfText);
                let params_field = parse_opt_field(child, "params", program, &path, &mut diags);
                let ret_field = parse_opt_field(child, "ret", program, &path, &mut diags);
                let body_field = parse_opt_field(child, "body", program, &path, &mut diags);
                let capture_doc = prop_bool(child, "doc").unwrap_or(true);
                decl_rules.push(SymbolDeclRule {
                    rule_id,
                    kind,
                    name,
                    params_field,
                    ret_field,
                    body_field,
                    capture_doc,
                });
            }
            "import" => {
                validate_allowed_props(
                    child,
                    &["rule", "of", "path", "name"],
                    &path,
                    &mut diags,
                );
                let Some(rule_name) = prop_str(child, "rule").or_else(|| prop_str(child, "of"))
                else {
                    diags.push(diag(&path, "missing required `rule` attribute".into()));
                    continue;
                };
                let Some(rule_id) = program
                    .rules
                    .iter()
                    .position(|r| r.name == rule_name)
                    .map(|i| i as u32)
                else {
                    diags.push(diag(
                        &path,
                        format!("unknown rule `{rule_name}` in grammar `{}`", program.name),
                    ));
                    continue;
                };
                if !seen_import_rules.insert(rule_id) {
                    diags.push(diag(
                        &path,
                        format!("duplicate import rule for `{rule_name}`"),
                    ));
                    continue;
                }
                let path_sel = parse_selector(child, "path", program, &path, &mut diags)
                    .unwrap_or(SymbolFieldSelector::SelfText);
                let name_field = parse_opt_field(child, "name", program, &path, &mut diags);
                import_rules.push(SymbolImportRule {
                    rule_id,
                    path: path_sel,
                    name_field,
                });
            }
            "ref-token" => {
                validate_allowed_props(child, &["token", "of"], &path, &mut diags);
                let Some(tok_name) = prop_str(child, "token").or_else(|| prop_str(child, "of"))
                else {
                    diags.push(diag(&path, "missing required `token` attribute".into()));
                    continue;
                };
                let Some(tid) = program
                    .tokens
                    .iter()
                    .position(|t| t.name == tok_name)
                    .map(|i| i as u32)
                else {
                    diags.push(diag(
                        &path,
                        format!("unknown token `{tok_name}` in grammar `{}`", program.name),
                    ));
                    continue;
                };
                if seen_ref_tokens.insert(tid) {
                    ref_token_ids.push(tid);
                }
            }
            other => {
                diags.push(diag(
                    &path,
                    format!(
                        "unknown symbols entry `{other}` (expected `decl`, `import`, or `ref-token`)"
                    ),
                ));
            }
        }
    }

    if ref_token_ids.is_empty() {
        if let Some(ident_id) = program
            .tokens
            .iter()
            .position(|t| t.name == "ident")
            .map(|i| i as u32)
        {
            ref_token_ids.push(ident_id);
        }
    }

    if decl_rules.is_empty() && import_rules.is_empty() && diags.is_empty() {
        diags.push(diag(
            "symbols",
            "expected at least one `decl(...)` or `import(...)` rule".into(),
        ));
    }

    if !diags.is_empty() {
        return Err(CoreError::Compile { diags });
    }

    Ok(SymbolProgram {
        decl_rules,
        import_rules,
        ref_token_ids,
    })
}

/// Extracts a pure Layer A `FileSymbolTable` from an active incremental `ParserSession`.
pub fn extract_file_symbols(
    uri: &str,
    session: &ParserSession,
    sym_prog: &SymbolProgram,
) -> Result<FileSymbolTable> {
    extract_file_symbols_from_cst(
        uri,
        session.program(),
        &session.output().tree,
        session.snapshot(),
        sym_prog,
    )
}

/// Parses `text` cleanly with `program` and extracts a `FileSymbolTable`.
pub fn extract_file_symbols_from_text(
    uri: &str,
    program: &GrammarProgram,
    sym_prog: &SymbolProgram,
    text: &str,
) -> Result<FileSymbolTable> {
    let session = ParserSession::new(program.clone(), text)?;
    extract_file_symbols(uri, &session, sym_prog)
}

/// Extracts a pure Layer A `FileSymbolTable` from a parsed `CstTree` and `Snapshot`.
///
/// Cold-body skipping rule: when a matched `SymbolDeclRule` specifies `body_field: Some(bf)`,
/// extraction skips recursing into that body subtree so local statements do not leak into the
/// skeleton and editing inside a function body leaves `interface_hash` unchanged.
pub fn extract_file_symbols_from_cst(
    uri: &str,
    program: &GrammarProgram,
    tree: &CstTree,
    snap: &Snapshot,
    sym_prog: &SymbolProgram,
) -> Result<FileSymbolTable> {
    let full_text = snap.read_str(0, snap.len())?;
    let content_hash = *blake3::hash(full_text.as_bytes()).as_bytes();
    let line_index = LineIndex::build(snap);

    let mut decl_lookup: Vec<Option<usize>> = vec![None; program.rules.len()];
    for (idx, r) in sym_prog.decl_rules.iter().enumerate() {
        if let Some(slot) = decl_lookup.get_mut(r.rule_id as usize) {
            *slot = Some(idx);
        }
    }
    let mut import_lookup: Vec<Option<usize>> = vec![None; program.rules.len()];
    for (idx, r) in sym_prog.import_rules.iter().enumerate() {
        if let Some(slot) = import_lookup.get_mut(r.rule_id as usize) {
            *slot = Some(idx);
        }
    }
    let ref_tokens: HashSet<u32> = sym_prog.ref_token_ids.iter().copied().collect();

    struct ScopeFrame {
        entry: Option<SymbolEntry>,
        children: Vec<SymbolEntry>,
    }

    enum WalkStep {
        Enter(u32),
        Exit { opens_scope: bool },
    }

    let mut scopes = vec![ScopeFrame {
        entry: None,
        children: Vec::new(),
    }];
    let mut imports = Vec::new();
    let mut references = Vec::new();
    let mut dfs = vec![WalkStep::Enter(tree.root)];

    while let Some(step) = dfs.pop() {
        match step {
            WalkStep::Enter(nid) => {
                let nd = tree.node(nid);
                if tree.child_count(nid) == 0 {
                    if (nd.flags & (FLAG_TRIVIA | FLAG_MISSING)) == 0
                        && nd.len > 0
                        && (TOKEN_KIND_BASE..RULE_KIND_BASE).contains(&nd.kind)
                        && references.len() < MAX_FILE_REFERENCES
                    {
                        let tid = nd.kind - TOKEN_KIND_BASE;
                        if ref_tokens.contains(&tid) {
                            let (s, e) = tree.abs_range(nid);
                            if let Some(text) = slice_utf8(&full_text, s, e) {
                                let name = text.trim();
                                if !name.is_empty() {
                                    let (line, col) = line_index.line_col_utf8(snap, s);
                                    let (end_line, end_col) = line_index.line_col_utf8(snap, e);
                                    references.push(SymbolOccurrence {
                                        name: name.to_string(),
                                        start: s,
                                        end: e,
                                        line,
                                        col,
                                        end_line,
                                        end_col,
                                    });
                                }
                            }
                        }
                    }
                    continue;
                }

                let mut opens_scope = false;
                let mut skip_child: Option<u32> = None;

                if nd.kind >= RULE_KIND_BASE {
                    let rid = (nd.kind - RULE_KIND_BASE) as usize;

                    if let Some(imp_idx) = import_lookup.get(rid).and_then(|o| *o) {
                        let rule = &sym_prog.import_rules[imp_idx];
                        let path_node = match rule.path {
                            SymbolFieldSelector::SelfText => Some(nid),
                            SymbolFieldSelector::Field(fid) => {
                                find_field_shallow(tree, nid, fid, &decl_lookup)
                            }
                        };
                        if let Some(pn) = path_node {
                            let (ps, pe) = tree.abs_range(pn);
                            if let Some(raw_path) = slice_utf8(&full_text, ps, pe) {
                                let path_str = raw_path
                                    .trim()
                                    .trim_matches(|c| c == '"' || c == '\'')
                                    .to_string();
                                if !path_str.is_empty() {
                                    let imported_name = rule.name_field.and_then(|nf| {
                                        let nn = find_field_shallow(tree, nid, nf, &decl_lookup)?;
                                        let (ns, ne) = tree.abs_range(nn);
                                        let txt = slice_utf8(&full_text, ns, ne)?.trim().to_string();
                                        (!txt.is_empty()).then_some(txt)
                                    });
                                    let (line, col) = line_index.line_col_utf8(snap, ps);
                                    imports.push(ImportEntry {
                                        path: path_str,
                                        imported_name,
                                        start: ps,
                                        end: pe,
                                        line,
                                        col,
                                    });
                                }
                            }
                        }
                    }

                    if let Some(decl_idx) = decl_lookup.get(rid).and_then(|o| *o) {
                        let rule = &sym_prog.decl_rules[decl_idx];
                        let name_node = match rule.name {
                            SymbolFieldSelector::SelfText => Some(nid),
                            SymbolFieldSelector::Field(fid) => {
                                find_field_shallow(tree, nid, fid, &decl_lookup)
                            }
                        };
                        if let Some(nn) = name_node {
                            let (ns, ne) = semantic_byte_range(tree, nn)
                                .unwrap_or_else(|| tree.abs_range(nn));
                            if let Some(raw_name) = slice_utf8(&full_text, ns, ne) {
                                let name = raw_name.trim().to_string();
                                if !name.is_empty() {
                                    let (decl_s, decl_e) = semantic_byte_range(tree, nid)
                                        .unwrap_or_else(|| tree.abs_range(nid));
                                    let body_node = rule
                                        .body_field
                                        .and_then(|bf| find_field_shallow(tree, nid, bf, &decl_lookup));
                                    let (body_start, body_end) = match body_node {
                                        Some(bn) => {
                                            skip_child = Some(bn);
                                            let (bs, be) = tree.abs_range(bn);
                                            (Some(bs), Some(be))
                                        }
                                        None => (None, None),
                                    };
                                    let sig_start = decl_s;
                                    let sig_end = body_start.unwrap_or(decl_e).max(sig_start);

                                    let params_node = rule
                                        .params_field
                                        .and_then(|pf| find_field_shallow(tree, nid, pf, &decl_lookup));
                                    let (params, params_end) = match params_node {
                                        Some(pn) => {
                                            let (ps, pe) = tree.abs_range(pn);
                                            let ptxt = slice_utf8(&full_text, ps, pe)
                                                .map(|s| collapse_ws(s))
                                                .filter(|s| !s.is_empty());
                                            (ptxt, Some(pe))
                                        }
                                        None => (None, None),
                                    };

                                    let ret_hint = if let Some(rf) = rule.ret_field {
                                        find_field_shallow(tree, nid, rf, &decl_lookup)
                                            .and_then(|rn| {
                                                let (rs, re) = tree.abs_range(rn);
                                                let txt = slice_utf8(&full_text, rs, re)?;
                                                clean_ret_hint(txt)
                                            })
                                    } else if let Some(pe) = params_end {
                                        let gap_end = body_start.unwrap_or(decl_e);
                                        if gap_end > pe {
                                            slice_utf8(&full_text, pe, gap_end)
                                                .and_then(infer_ret_hint_from_gap)
                                        } else {
                                            None
                                        }
                                    } else {
                                        None
                                    };

                                    let doc_summary = if rule.capture_doc {
                                        extract_doc_summary(&full_text, decl_s)
                                    } else {
                                        None
                                    };

                                    let scope_path: Vec<String> = scopes
                                        .iter()
                                        .filter_map(|f| f.entry.as_ref().map(|e| e.name.clone()))
                                        .collect();
                                    let sig_hash = compute_sig_hash(
                                        rule.kind,
                                        &name,
                                        &scope_path,
                                        params.as_deref(),
                                        ret_hint.as_deref(),
                                        doc_summary.as_deref(),
                                    );
                                    let (line, col) = line_index.line_col_utf8(snap, decl_s);
                                    let (end_line, end_col) = line_index.line_col_utf8(snap, decl_e);
                                    let (name_line, name_col) = line_index.line_col_utf8(snap, ns);
                                    let (name_end_line, name_end_col) = line_index.line_col_utf8(snap, ne);

                                    opens_scope = true;
                                    scopes.push(ScopeFrame {
                                        entry: Some(SymbolEntry {
                                            name,
                                            kind: rule.kind,
                                            scope_path,
                                            start: decl_s,
                                            end: decl_e,
                                            line,
                                            col,
                                            end_line,
                                            end_col,
                                            name_start: ns,
                                            name_end: ne,
                                            name_line,
                                            name_col,
                                            name_end_line,
                                            name_end_col,
                                            sig_start,
                                            sig_end,
                                            body_start,
                                            body_end,
                                            params,
                                            ret_hint,
                                            doc_summary,
                                            sig_hash,
                                            children: Vec::new(),
                                        }),
                                        children: Vec::new(),
                                    });
                                }
                            }
                        }
                    }
                }

                dfs.push(WalkStep::Exit { opens_scope });
                let kids = tree.children(nid);
                for &child_id in kids.iter().rev() {
                    if Some(child_id) == skip_child {
                        // Still collect identifier references inside cold bodies for Find References,
                        // without recursing into nested declaration scopes.
                        collect_references_in_subtree(
                            tree,
                            child_id,
                            snap,
                            &full_text,
                            &line_index,
                            &ref_tokens,
                            &mut references,
                        );
                        continue;
                    }
                    dfs.push(WalkStep::Enter(child_id));
                }
            }
            WalkStep::Exit { opens_scope } => {
                if opens_scope {
                    let frame = scopes.pop().unwrap();
                    let mut entry = frame.entry.unwrap();
                    entry.children = frame.children;
                    scopes.last_mut().unwrap().children.push(entry);
                }
            }
        }
    }

    let root_frame = scopes.pop().unwrap();
    let symbols = root_frame.children;
    let interface_hash = compute_interface_hash(&symbols, &imports);

    Ok(FileSymbolTable {
        uri: uri.to_string(),
        content_hash,
        interface_hash,
        symbols,
        imports,
        references,
    })
}

fn collect_references_in_subtree(
    tree: &CstTree,
    root: u32,
    snap: &Snapshot,
    full_text: &str,
    line_index: &LineIndex,
    ref_tokens: &HashSet<u32>,
    out: &mut Vec<SymbolOccurrence>,
) {
    if ref_tokens.is_empty() || out.len() >= MAX_FILE_REFERENCES {
        return;
    }
    let mut stack = vec![root];
    while let Some(nid) = stack.pop() {
        if out.len() >= MAX_FILE_REFERENCES {
            break;
        }
        if tree.child_count(nid) == 0 {
            let nd = tree.node(nid);
            if (nd.flags & (FLAG_TRIVIA | FLAG_MISSING)) == 0
                && nd.len > 0
                && (TOKEN_KIND_BASE..RULE_KIND_BASE).contains(&nd.kind)
            {
                let tid = nd.kind - TOKEN_KIND_BASE;
                if ref_tokens.contains(&tid) {
                    let (s, e) = tree.abs_range(nid);
                    if let Some(txt) = slice_utf8(full_text, s, e) {
                        let name = txt.trim();
                        if !name.is_empty() {
                            let (line, col) = line_index.line_col_utf8(snap, s);
                            let (end_line, end_col) = line_index.line_col_utf8(snap, e);
                            out.push(SymbolOccurrence {
                                name: name.to_string(),
                                start: s,
                                end: e,
                                line,
                                col,
                                end_line,
                                end_col,
                            });
                        }
                    }
                }
            }
        } else {
            for &c in tree.children(nid).iter().rev() {
                stack.push(c);
            }
        }
    }
}

fn compute_sig_hash(
    kind: SymbolKind,
    name: &str,
    scope_path: &[String],
    params: Option<&str>,
    ret_hint: Option<&str>,
    doc_summary: Option<&str>,
) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&[kind.to_u8()]);
    hash_str(&mut hasher, name);
    hasher.update(&(scope_path.len() as u32).to_le_bytes());
    for seg in scope_path {
        hash_str(&mut hasher, seg);
    }
    hash_opt_str(&mut hasher, params);
    hash_opt_str(&mut hasher, ret_hint);
    hash_opt_str(&mut hasher, doc_summary);
    *hasher.finalize().as_bytes()
}

fn compute_interface_hash(symbols: &[SymbolEntry], imports: &[ImportEntry]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    fn feed_symbols(hasher: &mut blake3::Hasher, items: &[SymbolEntry]) {
        hasher.update(&(items.len() as u32).to_le_bytes());
        for s in items {
            hasher.update(&s.sig_hash);
            feed_symbols(hasher, &s.children);
        }
    }
    feed_symbols(&mut hasher, symbols);
    hasher.update(&(imports.len() as u32).to_le_bytes());
    for imp in imports {
        hash_str(&mut hasher, &imp.path);
        hash_opt_str(&mut hasher, imp.imported_name.as_deref());
    }
    *hasher.finalize().as_bytes()
}

fn hash_str(hasher: &mut blake3::Hasher, s: &str) {
    hasher.update(&(s.len() as u32).to_le_bytes());
    hasher.update(s.as_bytes());
}

fn hash_opt_str(hasher: &mut blake3::Hasher, s: Option<&str>) {
    match s {
        None => {
            hasher.update(&[0]);
        }
        Some(v) => {
            hasher.update(&[1]);
            hash_str(hasher, v);
        }
    }
}

fn find_field_shallow(
    tree: &CstTree,
    root: u32,
    field_id: u32,
    decl_lookup: &[Option<usize>],
) -> Option<u32> {
    if let Some(hit) = tree.field_child(root, field_id) {
        return Some(hit);
    }
    let mut stack: Vec<u32> = tree.children(root).iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let nd = tree.node(id);
        if nd.kind >= RULE_KIND_BASE {
            let rid = (nd.kind - RULE_KIND_BASE) as usize;
            if decl_lookup.get(rid).and_then(|o| *o).is_some() {
                continue;
            }
        }
        if let Some(hit) = tree.field_child(id, field_id) {
            return Some(hit);
        }
        for &c in tree.children(id).iter().rev() {
            stack.push(c);
        }
    }
    None
}

fn semantic_byte_range(tree: &CstTree, root: u32) -> Option<(u64, u64)> {
    let mut min_s: Option<u64> = None;
    let mut max_e: Option<u64> = None;
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if tree.child_count(id) == 0 {
            let nd = tree.node(id);
            if (nd.flags & (FLAG_TRIVIA | FLAG_MISSING)) == 0 && nd.len > 0 {
                let (s, e) = tree.abs_range(id);
                min_s = Some(min_s.map_or(s, |m| m.min(s)));
                max_e = Some(max_e.map_or(e, |m| m.max(e)));
            }
        } else {
            for &c in tree.children(id).iter().rev() {
                stack.push(c);
            }
        }
    }
    Some((min_s?, max_e?))
}

fn slice_utf8(text: &str, start: u64, end: u64) -> Option<&str> {
    let s = usize::try_from(start).ok()?.min(text.len());
    let e = usize::try_from(end).ok()?.min(text.len());
    if s > e || !text.is_char_boundary(s) || !text.is_char_boundary(e) {
        return None;
    }
    Some(&text[s..e])
}

fn collapse_ws(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_ws = false;
    for ch in raw.trim().chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

fn clean_ret_hint(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .strip_prefix("->")
        .or_else(|| raw.trim().strip_prefix(':'))
        .unwrap_or(raw.trim())
        .trim();
    let collapsed = collapse_ws(trimmed);
    if collapsed.is_empty() || collapsed.len() > 128 {
        None
    } else {
        Some(collapsed)
    }
}

fn infer_ret_hint_from_gap(gap: &str) -> Option<String> {
    let trimmed = gap.trim();
    // Skip past closing paren of parameter list if `params_end` ended before `)`.
    let after_rparen = if let Some(idx) = trimmed.find(')') {
        trimmed[idx + 1..].trim()
    } else {
        trimmed
    };
    if let Some(rest) = after_rparen
        .strip_prefix("->")
        .or_else(|| after_rparen.strip_prefix(':'))
    {
        let cleaned = collapse_ws(rest);
        if !cleaned.is_empty() && cleaned.len() <= 128 && !cleaned.contains('{') {
            return Some(cleaned);
        }
    }
    None
}

fn extract_doc_summary(text: &str, decl_start: u64) -> Option<String> {
    let mut end = usize::try_from(decl_start).ok()?.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let prefix = &text[..end];
    let mut lines = prefix.lines().rev();
    // If declaration starts mid-line (indentation), skip the current partial line first.
    if !prefix.ends_with('\n') && !prefix.ends_with('\r') {
        let _ = lines.next();
    }
    let mut doc_line = None;
    for raw in lines {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        if let Some(rest) = t.strip_prefix("///") {
            doc_line = Some(rest.trim());
        } else if let Some(rest) = t.strip_prefix("//") {
            doc_line = Some(rest.trim());
        } else if let Some(rest) = t.strip_prefix('#') {
            doc_line = Some(rest.trim());
        } else if let Some(rest) = t.strip_prefix("/*").and_then(|s| s.strip_suffix("*/")) {
            doc_line = Some(rest.trim());
        } else if let Some(rest) = t.strip_suffix("*/") {
            doc_line = Some(rest.trim_start_matches('*').trim());
        }
        break;
    }
    let mut s = doc_line?.to_string();
    if s.is_empty() {
        return None;
    }
    if s.len() > 256 {
        let mut cut = 256;
        while cut > 0 && !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
    }
    Some(s)
}

fn write_selector(out: &mut Vec<u8>, sel: SymbolFieldSelector) {
    match sel {
        SymbolFieldSelector::SelfText => out.push(0),
        SymbolFieldSelector::Field(fid) => {
            out.push(1);
            out.extend_from_slice(&fid.to_le_bytes());
        }
    }
}

fn write_opt_u32(out: &mut Vec<u8>, val: Option<u32>) {
    match val {
        None => out.push(0),
        Some(v) => {
            out.push(1);
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
}

fn read_u8(bytes: &[u8], cursor: &mut usize) -> Result<u8> {
    let b = *bytes
        .get(*cursor)
        .ok_or_else(|| CoreError::InvalidContainer("unexpected EOF in SYM1 payload".into()))?;
    *cursor += 1;
    Ok(b)
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32> {
    let slice = bytes
        .get(*cursor..*cursor + 4)
        .ok_or_else(|| CoreError::InvalidContainer("unexpected EOF in SYM1 payload".into()))?;
    *cursor += 4;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_selector(
    bytes: &[u8],
    cursor: &mut usize,
    program: &GrammarProgram,
    label: &str,
) -> Result<SymbolFieldSelector> {
    match read_u8(bytes, cursor)? {
        0 => Ok(SymbolFieldSelector::SelfText),
        1 => {
            let fid = read_u32(bytes, cursor)?;
            if fid as usize >= program.field_names.len() {
                return Err(CoreError::InvalidContainer(format!(
                    "{label}: out-of-range field id {fid}"
                )));
            }
            Ok(SymbolFieldSelector::Field(fid))
        }
        other => Err(CoreError::InvalidContainer(format!(
            "{label}: invalid selector tag {other}"
        ))),
    }
}

fn read_opt_field(
    bytes: &[u8],
    cursor: &mut usize,
    program: &GrammarProgram,
    label: &str,
) -> Result<Option<u32>> {
    match read_u8(bytes, cursor)? {
        0 => Ok(None),
        1 => {
            let fid = read_u32(bytes, cursor)?;
            if fid as usize >= program.field_names.len() {
                return Err(CoreError::InvalidContainer(format!(
                    "{label}: out-of-range field id {fid}"
                )));
            }
            Ok(Some(fid))
        }
        other => Err(CoreError::InvalidContainer(format!(
            "{label}: invalid option tag {other}"
        ))),
    }
}

fn parse_selector(
    node: &AtomNode,
    prop: &str,
    program: &GrammarProgram,
    path: &str,
    diags: &mut Vec<Diagnostic>,
) -> Option<SymbolFieldSelector> {
    let Some(raw) = prop_str(node, prop) else {
        diags.push(diag(path, format!("missing required `{prop}` attribute")));
        return None;
    };
    if raw == "self" {
        return Some(SymbolFieldSelector::SelfText);
    }
    let field_name = raw.strip_prefix('@').unwrap_or(&raw);
    match program.field_id(field_name) {
        Some(fid) => Some(SymbolFieldSelector::Field(fid)),
        None => {
            diags.push(diag(
                path,
                format!("unknown field `{field_name}` in grammar `{}`", program.name),
            ));
            None
        }
    }
}

fn parse_opt_field(
    node: &AtomNode,
    prop: &str,
    program: &GrammarProgram,
    path: &str,
    diags: &mut Vec<Diagnostic>,
) -> Option<u32> {
    let raw = prop_str(node, prop)?;
    let field_name = raw.strip_prefix('@').unwrap_or(&raw);
    match program.field_id(field_name) {
        Some(fid) => Some(fid),
        None => {
            diags.push(diag(
                path,
                format!("unknown field `{field_name}` in grammar `{}`", program.name),
            ));
            None
        }
    }
}

fn validate_allowed_props(
    node: &AtomNode,
    allowed: &[&str],
    path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    for (k, _) in node.props_iter() {
        let Some(key) = k.name() else {
            continue;
        };
        if !allowed.contains(&key) {
            diags.push(diag(
                path,
                format!("unknown attribute `{key}` on `{}`", node.name),
            ));
        }
    }
}

fn prop_str(node: &AtomNode, key: &str) -> Option<String> {
    match node.get_prop(key) {
        Value::Str(s) => Some(s.to_string()),
        _ => None,
    }
}

fn prop_int(node: &AtomNode, key: &str) -> Option<i64> {
    match node.get_prop(key) {
        Value::Int(i) => Some(i as i64),
        Value::Uint(u) => Some(u as i64),
        _ => None,
    }
}

fn prop_bool(node: &AtomNode, key: &str) -> Option<bool> {
    match node.get_prop(key) {
        Value::Bool(b) => Some(b),
        _ => None,
    }
}

fn diag(path: &str, message: String) -> Diagnostic {
    Diagnostic {
        severity: "compile-error",
        message,
        path: Some(path.to_string()),
        start: None,
        end: None,
        line: None,
        col: None,
    }
}
