use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::rc::Rc;

use ace_syntax_runtime::cst::{
    reconstruct, CstTree, FLAG_ERROR, FLAG_MISSING, FLAG_TRIVIA, NO_FIELD,
};
use ace_syntax_runtime::lexer::CompiledScanner;
use ace_syntax_runtime::parse::{parse_snapshot, ParseOutput};
use ace_syntax_runtime::position::LineIndex;
use ace_syntax_runtime::program::{Budget, GrammarProgram};
use ace_syntax_runtime::snapshot::{PageStore, Snapshot};
use auto_atom::{Atom as AtomDoc, AtomParser};
use auto_val::{Kid, Node as AtomNode, Value};
use serde::Serialize;

use crate::apg::ApgArtifact;
use crate::compile_grammar;
use crate::error::{CoreError, Diagnostic, Result};
use crate::fold::{compile_folds, FoldProgram};
use crate::format::{
    build_json_tree, build_json_tree_at, escape_preview, filtered_children, resolve_field,
    safe_kind_name, JsonNode, OutputFormat, RenderOptions,
};
use crate::highlight::{
    compile_highlights, highlight_tree_with_program, line_range_byte_bounds,
    render_ansi_highlights, rule_id, rule_id_from_kind, token_id, token_id_from_kind,
    HighlightKind, HighlightProgram, HighlightSpan, LineRange, PathStep,
};
use crate::session::{IncrementalStats, ParserSession, TextEditSpec};

const INJ_MAGIC: [u8; 4] = *b"INJ1";
const INJ_VERSION: u16 = 1;

/// CST selector identifying where an embedded child language occurs in a parent document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InjectionMatcher {
    Token(u32),
    Rule(u32),
    Path { steps: Vec<PathStep> },
}

/// How the child language label is derived for a matched injection site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InjectionLangSource {
    /// Fixed lowercase language identifier (e.g. `lang: "sql"`).
    Static(String),
    /// First line of the matched content after optional `strip_open` prefix.
    FirstLine,
    /// Named CST field inside the matched rule node (`lang-field: "lang"`).
    Field(u32),
}

/// One validated injection rule bound to a parent `GrammarProgram`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InjectionRule {
    pub matcher: InjectionMatcher,
    pub lang: InjectionLangSource,
    pub content_field: Option<u32>,
    pub strip_open: String,
    pub strip_close: String,
    pub skip_first_line: bool,
    pub trim_close_line: bool,
    pub order: u32,
}

/// Validated, deterministically serializable `injections.at` program (`INJ1` v1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InjectionProgram {
    pub rules: Vec<InjectionRule>,
    pub aliases: BTreeMap<String, String>,
}

impl InjectionProgram {
    /// Normalizes a raw language label and applies configured alias mappings.
    pub fn resolve_alias(&self, raw: &str) -> String {
        let lower = raw.trim().to_ascii_lowercase();
        self.aliases.get(&lower).cloned().unwrap_or(lower)
    }

    /// Serializes into canonical deterministic `INJ1` v1 binary bytes.
    pub fn encode_canonical(&self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(64 + self.rules.len() * 32 + self.aliases.len() * 24);
        out.extend_from_slice(&INJ_MAGIC);
        out.extend_from_slice(&INJ_VERSION.to_le_bytes());

        let rule_count = u32::try_from(self.rules.len())
            .map_err(|_| CoreError::InvalidContainer("injection rule count overflow".into()))?;
        out.extend_from_slice(&rule_count.to_le_bytes());

        for r in &self.rules {
            match &r.matcher {
                InjectionMatcher::Token(tid) => {
                    out.push(0);
                    out.extend_from_slice(&tid.to_le_bytes());
                }
                InjectionMatcher::Rule(rid) => {
                    out.push(1);
                    out.extend_from_slice(&rid.to_le_bytes());
                }
                InjectionMatcher::Path { steps } => {
                    out.push(2);
                    let slen = u32::try_from(steps.len()).map_err(|_| {
                        CoreError::InvalidContainer("injection path length overflow".into())
                    })?;
                    out.extend_from_slice(&slen.to_le_bytes());
                    for step in steps {
                        match *step {
                            PathStep::Rule(id) => {
                                out.push(0);
                                out.extend_from_slice(&id.to_le_bytes());
                            }
                            PathStep::Field(id) => {
                                out.push(1);
                                out.extend_from_slice(&id.to_le_bytes());
                            }
                            PathStep::Token(id) => {
                                out.push(2);
                                out.extend_from_slice(&id.to_le_bytes());
                            }
                        }
                    }
                }
            }

            match &r.lang {
                InjectionLangSource::Static(lang) => {
                    out.push(0);
                    write_len_str(&mut out, lang)?;
                }
                InjectionLangSource::FirstLine => {
                    out.push(1);
                }
                InjectionLangSource::Field(fid) => {
                    out.push(2);
                    out.extend_from_slice(&fid.to_le_bytes());
                }
            }

            match r.content_field {
                None => out.push(0),
                Some(fid) => {
                    out.push(1);
                    out.extend_from_slice(&fid.to_le_bytes());
                }
            }

            write_len_str(&mut out, &r.strip_open)?;
            write_len_str(&mut out, &r.strip_close)?;
            out.push(u8::from(r.skip_first_line));
            out.push(u8::from(r.trim_close_line));
            out.extend_from_slice(&r.order.to_le_bytes());
        }

        let alias_count = u32::try_from(self.aliases.len())
            .map_err(|_| CoreError::InvalidContainer("injection alias count overflow".into()))?;
        out.extend_from_slice(&alias_count.to_le_bytes());
        for (from, to) in &self.aliases {
            write_len_str(&mut out, from)?;
            write_len_str(&mut out, to)?;
        }

        Ok(out)
    }

    /// Decodes canonical `INJ1` bytes and validates every referenced ID against `program`.
    pub fn decode_canonical(bytes: &[u8], program: &GrammarProgram) -> Result<Self> {
        let mut cur = ByteCursor::new(bytes);
        let magic = cur.read_exact(4)?;
        if magic != INJ_MAGIC {
            return Err(CoreError::InvalidContainer(
                "invalid injection payload magic (expected `INJ1`)".into(),
            ));
        }
        let ver = cur.read_u16()?;
        if ver != INJ_VERSION {
            return Err(CoreError::InvalidContainer(format!(
                "unsupported injection payload version {ver}"
            )));
        }

        let rule_count = cur.read_u32()? as usize;
        let mut rules = Vec::with_capacity(rule_count.min(1024));
        for _ in 0..rule_count {
            let matcher_tag = cur.read_u8()?;
            let matcher = match matcher_tag {
                0 => {
                    let tid = cur.read_u32()?;
                    validate_token_id(program, tid)?;
                    InjectionMatcher::Token(tid)
                }
                1 => {
                    let rid = cur.read_u32()?;
                    validate_rule_id(program, rid)?;
                    InjectionMatcher::Rule(rid)
                }
                2 => {
                    let slen = cur.read_u32()? as usize;
                    if slen == 0 {
                        return Err(CoreError::InvalidContainer(
                            "empty path in injection payload".into(),
                        ));
                    }
                    let mut steps = Vec::with_capacity(slen.min(64));
                    for idx in 0..slen {
                        let stag = cur.read_u8()?;
                        let id = cur.read_u32()?;
                        match stag {
                            0 => {
                                validate_rule_id(program, id)?;
                                steps.push(PathStep::Rule(id));
                            }
                            1 => {
                                validate_field_id(program, id)?;
                                steps.push(PathStep::Field(id));
                            }
                            2 => {
                                if idx + 1 != slen {
                                    return Err(CoreError::InvalidContainer(
                                        "token path step must be last in injection payload".into(),
                                    ));
                                }
                                validate_token_id(program, id)?;
                                steps.push(PathStep::Token(id));
                            }
                            other => {
                                return Err(CoreError::InvalidContainer(format!(
                                    "unknown injection path step tag {other}"
                                )));
                            }
                        }
                    }
                    InjectionMatcher::Path { steps }
                }
                other => {
                    return Err(CoreError::InvalidContainer(format!(
                        "unknown injection matcher tag {other}"
                    )));
                }
            };

            let lang_tag = cur.read_u8()?;
            let lang = match lang_tag {
                0 => {
                    let s = cur.read_len_str()?;
                    if s.is_empty() {
                        return Err(CoreError::InvalidContainer(
                            "empty static lang in injection payload".into(),
                        ));
                    }
                    InjectionLangSource::Static(s)
                }
                1 => InjectionLangSource::FirstLine,
                2 => {
                    let fid = cur.read_u32()?;
                    validate_field_id(program, fid)?;
                    if matches!(matcher, InjectionMatcher::Token(_)) {
                        return Err(CoreError::InvalidContainer(
                            "lang-field cannot be combined with token matcher".into(),
                        ));
                    }
                    InjectionLangSource::Field(fid)
                }
                other => {
                    return Err(CoreError::InvalidContainer(format!(
                        "unknown injection lang source tag {other}"
                    )));
                }
            };

            let cf_tag = cur.read_u8()?;
            let content_field = match cf_tag {
                0 => None,
                1 => {
                    let fid = cur.read_u32()?;
                    validate_field_id(program, fid)?;
                    if matches!(matcher, InjectionMatcher::Token(_)) {
                        return Err(CoreError::InvalidContainer(
                            "content-field cannot be combined with token matcher".into(),
                        ));
                    }
                    Some(fid)
                }
                other => {
                    return Err(CoreError::InvalidContainer(format!(
                        "unknown injection content-field tag {other}"
                    )));
                }
            };

            let strip_open = cur.read_len_str()?;
            let strip_close = cur.read_len_str()?;
            let skip_first_line = cur.read_bool()?;
            let trim_close_line = cur.read_bool()?;
            let order = cur.read_u32()?;

            rules.push(InjectionRule {
                matcher,
                lang,
                content_field,
                strip_open,
                strip_close,
                skip_first_line,
                trim_close_line,
                order,
            });
        }

        let alias_count = cur.read_u32()? as usize;
        let mut aliases = BTreeMap::new();
        for _ in 0..alias_count {
            let from = cur.read_len_str()?;
            let to = cur.read_len_str()?;
            if from.is_empty() || to.is_empty() {
                return Err(CoreError::InvalidContainer(
                    "empty alias entry in injection payload".into(),
                ));
            }
            if aliases.insert(from, to).is_some() {
                return Err(CoreError::InvalidContainer(
                    "duplicate alias key in injection payload".into(),
                ));
            }
        }

        if !cur.is_empty() {
            return Err(CoreError::InvalidContainer(
                "unexpected trailing bytes in injection payload".into(),
            ));
        }

        Ok(Self { rules, aliases })
    }
}

/// Compiles and statically validates an `injections.at` Atom document against `program`.
pub fn compile_injections(source: &str, program: &GrammarProgram) -> Result<InjectionProgram> {
    let atom = AtomParser::parse(source).map_err(|e| CoreError::Compile {
        diags: vec![compile_diag("<document>", format!("atom parse error: {e:?}"))],
    })?;
    let AtomDoc::Node(root) = atom else {
        return Err(CoreError::Compile {
            diags: vec![compile_diag(
                "<document>",
                "injections document must be an `injections(...)` node".into(),
            )],
        });
    };

    let mut diags = Vec::new();
    if root.name.as_str() != "injections" {
        diags.push(compile_diag(
            "<document>",
            format!("root node must be `injections`, found `{}`", root.name),
        ));
        return Err(CoreError::Compile { diags });
    }
    if let Some(ver) = prop_int(&root, "version") {
        if ver != i64::from(INJ_VERSION) {
            diags.push(compile_diag(
                "injections.version",
                format!("unsupported injections schema version {ver} (expected {INJ_VERSION})"),
            ));
        }
    }

    let mut rules = Vec::new();
    let mut aliases = BTreeMap::new();

    for (idx, (_k, kid)) in root.kids_iter().enumerate() {
        let Kid::Node(node) = kid else {
            continue;
        };
        let node = node.as_ref();
        let entry_name = node.name.as_str();
        let node_path = format!("injections.{entry_name}[{idx}]");

        match entry_name {
            "inject" => {
                let tok_prop = prop_str(node, "token");
                let rule_prop = prop_str(node, "rule");
                let path_prop = prop_str(node, "path");
                let matcher_count = usize::from(tok_prop.is_some())
                    + usize::from(rule_prop.is_some())
                    + usize::from(path_prop.is_some());

                let matcher = if matcher_count == 0 {
                    diags.push(compile_diag(
                        &node_path,
                        "`inject(...)` requires one selector: `token`, `rule`, or `path`".into(),
                    ));
                    None
                } else if matcher_count > 1 {
                    diags.push(compile_diag(
                        &node_path,
                        "`inject(...)` accepts only one of `token`, `rule`, or `path`".into(),
                    ));
                    None
                } else if let Some(tname) = tok_prop {
                    match token_id(program, &tname) {
                        Some(tid) => Some(InjectionMatcher::Token(tid)),
                        None => {
                            diags.push(compile_diag(
                                &node_path,
                                format!("unknown token `{tname}` in grammar `{}`", program.name),
                            ));
                            None
                        }
                    }
                } else if let Some(rname) = rule_prop {
                    match rule_id(program, &rname) {
                        Some(rid) => Some(InjectionMatcher::Rule(rid)),
                        None => {
                            diags.push(compile_diag(
                                &node_path,
                                format!("unknown rule `{rname}` in grammar `{}`", program.name),
                            ));
                            None
                        }
                    }
                } else if let Some(raw_path) = path_prop {
                    parse_injection_path(&raw_path, program, &node_path, &mut diags)
                } else {
                    None
                };

                let static_lang = prop_str(node, "lang");
                let lang_from = prop_str(node, "lang-from");
                let lang_field = prop_str(node, "lang-field");
                let lang_count = usize::from(static_lang.is_some())
                    + usize::from(lang_from.is_some())
                    + usize::from(lang_field.is_some());

                let lang_source = if lang_count == 0 {
                    diags.push(compile_diag(
                        &node_path,
                        "`inject(...)` requires one language source: `lang`, `lang-from`, or `lang-field`"
                            .into(),
                    ));
                    None
                } else if lang_count > 1 {
                    diags.push(compile_diag(
                        &node_path,
                        "`inject(...)` accepts only one of `lang`, `lang-from`, or `lang-field`"
                            .into(),
                    ));
                    None
                } else if let Some(raw) = static_lang {
                    let norm = raw.trim().to_ascii_lowercase();
                    if norm.is_empty() {
                        diags.push(compile_diag(&node_path, "`lang` cannot be empty".into()));
                        None
                    } else {
                        Some(InjectionLangSource::Static(norm))
                    }
                } else if let Some(mode) = lang_from {
                    if mode == "first-line" {
                        Some(InjectionLangSource::FirstLine)
                    } else {
                        diags.push(compile_diag(
                            &node_path,
                            format!(
                                "unsupported `lang-from` mode `{mode}` (expected `first-line`)"
                            ),
                        ));
                        None
                    }
                } else if let Some(fname) = lang_field {
                    let clean = fname.strip_prefix('@').unwrap_or(&fname);
                    if matches!(matcher, Some(InjectionMatcher::Token(_))) {
                        diags.push(compile_diag(
                            &node_path,
                            "`lang-field` requires a `rule` or `path` selector, not `token`".into(),
                        ));
                        None
                    } else {
                        match program.field_id(clean) {
                            Some(fid) => Some(InjectionLangSource::Field(fid)),
                            None => {
                                diags.push(compile_diag(
                                    &node_path,
                                    format!(
                                        "unknown `lang-field` `{fname}` in grammar `{}`",
                                        program.name
                                    ),
                                ));
                                None
                            }
                        }
                    }
                } else {
                    None
                };

                let content_field = match prop_str(node, "content-field") {
                    Some(fname) => {
                        let clean = fname.strip_prefix('@').unwrap_or(&fname);
                        if matches!(matcher, Some(InjectionMatcher::Token(_))) {
                            diags.push(compile_diag(
                                &node_path,
                                "`content-field` requires a `rule` or `path` selector, not `token`"
                                    .into(),
                            ));
                            None
                        } else {
                            match program.field_id(clean) {
                                Some(fid) => Some(fid),
                                None => {
                                    diags.push(compile_diag(
                                        &node_path,
                                        format!(
                                            "unknown `content-field` `{fname}` in grammar `{}`",
                                            program.name
                                        ),
                                    ));
                                    None
                                }
                            }
                        }
                    }
                    None => None,
                };

                let strip_open = prop_str(node, "strip-open").unwrap_or_default();
                let strip_close = prop_str(node, "strip-close").unwrap_or_default();
                let default_skip_first = matches!(lang_source, Some(InjectionLangSource::FirstLine));
                let skip_first_line = prop_bool(node, "skip-first-line").unwrap_or(default_skip_first);
                let default_trim_close = !strip_close.is_empty() && skip_first_line;
                let trim_close_line =
                    prop_bool(node, "trim-close-line").unwrap_or(default_trim_close);

                if let (Some(matcher), Some(lang)) = (matcher, lang_source) {
                    rules.push(InjectionRule {
                        matcher,
                        lang,
                        content_field,
                        strip_open,
                        strip_close,
                        skip_first_line,
                        trim_close_line,
                        order: rules.len() as u32,
                    });
                }
            }
            "alias" => {
                let from = prop_str(node, "from")
                    .map(|s| s.trim().to_ascii_lowercase())
                    .unwrap_or_default();
                let to = prop_str(node, "to")
                    .map(|s| s.trim().to_ascii_lowercase())
                    .unwrap_or_default();
                if from.is_empty() || to.is_empty() {
                    diags.push(compile_diag(
                        &node_path,
                        "`alias(...)` requires non-empty `from` and `to` attributes".into(),
                    ));
                } else if aliases.insert(from.clone(), to).is_some() {
                    diags.push(compile_diag(
                        &node_path,
                        format!("duplicate injection alias for `{from}`"),
                    ));
                }
            }
            other => {
                diags.push(compile_diag(
                    &node_path,
                    format!("unknown injection entry `{other}` (expected `inject` or `alias`)"),
                ));
            }
        }
    }

    if !diags.is_empty() {
        return Err(CoreError::Compile { diags });
    }
    Ok(InjectionProgram { rules, aliases })
}

/// Loaded child grammar bundle cached inside `LanguageRegistry`.
pub struct LoadedLanguage {
    pub name: String,
    pub program: Rc<GrammarProgram>,
    pub scanner: Rc<CompiledScanner>,
    pub highlights: Option<Rc<HighlightProgram>>,
    pub folds: Option<Rc<FoldProgram>>,
}

/// Registry mapping normalized language names to loaded child grammars.
#[derive(Clone, Default)]
pub struct LanguageRegistry {
    languages: BTreeMap<String, Rc<LoadedLanguage>>,
}

impl LanguageRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.languages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.languages.is_empty()
    }

    pub fn names(&self) -> Vec<String> {
        self.languages.keys().cloned().collect()
    }

    pub fn get(&self, lang: &str) -> Option<Rc<LoadedLanguage>> {
        self.languages.get(&lang.trim().to_ascii_lowercase()).cloned()
    }

    /// Registers a compiled `GrammarProgram` and optional query programs under a normalized language name.
    pub fn register_program(
        &mut self,
        lang_override: Option<&str>,
        program: GrammarProgram,
        highlights: Option<HighlightProgram>,
        folds: Option<FoldProgram>,
    ) -> Result<()> {
        program.validate_references()?;
        let scanner = CompiledScanner::compile(&program)?;
        let name = lang_override
            .unwrap_or(&program.name)
            .trim()
            .to_ascii_lowercase();
        if name.is_empty() {
            return Err(CoreError::InvalidInput(
                "registered child language name cannot be empty".into(),
            ));
        }
        let loaded = Rc::new(LoadedLanguage {
            name: name.clone(),
            program: Rc::new(program),
            scanner: Rc::new(scanner),
            highlights: highlights.map(Rc::new),
            folds: folds.map(Rc::new),
        });
        self.languages.insert(name, loaded);
        Ok(())
    }

    /// Loads a `.apg` bundle (including any embedded highlights/folds) into the registry.
    pub fn register_apg_file(&mut self, lang_override: Option<&str>, path: &Path) -> Result<()> {
        let artifact = ApgArtifact::read_from_file(path)?;
        let highlights = artifact.decode_highlights()?;
        let folds = artifact.decode_folds()?;
        self.register_program(lang_override, artifact.program, highlights, folds)
    }

    /// Compiles a `.at` grammar file (and optional sibling `highlights.at`/`folds.at`) into the registry.
    pub fn register_grammar_file(
        &mut self,
        lang_override: Option<&str>,
        grammar_path: &Path,
    ) -> Result<()> {
        let src = fs::read_to_string(grammar_path)
            .map_err(|e| CoreError::io(grammar_path.display().to_string(), e))?;
        let program = compile_grammar(&src, None)?;
        let parent = grammar_path.parent();

        let highlights = if let Some(hp) = parent.map(|d| d.join("highlights.at")).filter(|p| p.is_file()) {
            let hsrc = fs::read_to_string(&hp)
                .map_err(|e| CoreError::io(hp.display().to_string(), e))?;
            Some(compile_highlights(&hsrc, &program)?)
        } else {
            None
        };
        let folds = if let Some(fp) = parent.map(|d| d.join("folds.at")).filter(|p| p.is_file()) {
            let fsrc = fs::read_to_string(&fp)
                .map_err(|e| CoreError::io(fp.display().to_string(), e))?;
            Some(compile_folds(&fsrc, &program)?)
        } else {
            None
        };
        self.register_program(lang_override, program, highlights, folds)
    }

    /// Loads a grammar pack directory (`<dir>/grammar.at` + optional queries) into the registry.
    pub fn register_grammar_dir(&mut self, lang_override: Option<&str>, dir: &Path) -> Result<()> {
        let gpath = dir.join("grammar.at");
        if !gpath.is_file() {
            return Err(CoreError::InvalidInput(format!(
                "grammar pack directory `{}` is missing `grammar.at`",
                dir.display()
            )));
        }
        self.register_grammar_file(lang_override, &gpath)
    }

    /// Scans `dir` for child grammar packs (`<dir>/<pack>/grammar.at`) and `.apg` files.
    pub fn load_directory(&mut self, dir: &Path) -> Result<usize> {
        if !dir.is_dir() {
            return Err(CoreError::InvalidInput(format!(
                "injection directory `{}` does not exist or is not a directory",
                dir.display()
            )));
        }
        let mut entries: Vec<_> = fs::read_dir(dir)
            .map_err(|e| CoreError::io(dir.display().to_string(), e))?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| CoreError::io(dir.display().to_string(), e))?;
        entries.sort_by_key(|e| e.file_name());

        let mut loaded = 0usize;
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                if path.join("grammar.at").is_file() {
                    self.register_grammar_dir(None, &path)?;
                    loaded += 1;
                }
            } else if path.extension().and_then(|e| e.to_str()) == Some("apg") {
                self.register_apg_file(None, &path)?;
                loaded += 1;
            }
        }
        Ok(loaded)
    }

    /// Parses a CLI `--inject <lang>=<path>` (or `--inject <path>`) specification and registers it.
    pub fn register_cli_spec(&mut self, spec: &str) -> Result<()> {
        let (lang_override, raw_path) = if let Some((lhs, rhs)) = spec.split_once('=') {
            let lang = lhs.trim();
            let p = rhs.trim();
            if lang.is_empty() || p.is_empty() {
                return Err(CoreError::InvalidInput(format!(
                    "invalid `--inject` spec `{spec}` (expected `<lang>=<path>` or `<path>`)"
                )));
            }
            (Some(lang), Path::new(p))
        } else {
            let p = spec.trim();
            if p.is_empty() {
                return Err(CoreError::InvalidInput(
                    "`--inject` spec cannot be empty".into(),
                ));
            }
            (None, Path::new(p))
        };

        if raw_path.is_dir() {
            self.register_grammar_dir(lang_override, raw_path)
        } else if raw_path.extension().and_then(|e| e.to_str()) == Some("apg") {
            self.register_apg_file(lang_override, raw_path)
        } else {
            self.register_grammar_file(lang_override, raw_path)
        }
    }
}

/// Immutable child parse tree shared via `Rc` across edits whenever content & language are unchanged.
pub struct EmbeddedParse {
    pub lang: String,
    pub content_hash: [u8; 32],
    pub content_len: u64,
    pub language: Rc<LoadedLanguage>,
    pub snapshot: Snapshot,
    pub output: ParseOutput,
}

/// One resolved child-language injection interval anchored to parent UTF-8 byte offsets.
#[derive(Clone)]
pub struct InjectionRegion {
    pub rule_index: usize,
    pub parent_start: u64,
    pub parent_end: u64,
    pub content_start: u64,
    pub content_end: u64,
    pub raw_lang: String,
    pub resolved_lang: String,
    pub content_hash: [u8; 32],
    pub embedded: Option<Rc<EmbeddedParse>>,
}

impl InjectionRegion {
    pub fn is_loaded(&self) -> bool {
        self.embedded.is_some()
    }

    pub fn content_hash_hex(&self) -> String {
        let mut hex = String::with_capacity(64);
        for b in self.content_hash {
            let _ = write!(&mut hex, "{b:02x}");
        }
        hex
    }
}

/// Metrics returned after incrementally editing an `InjectionSession`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InjectionEditStats {
    pub parent: IncrementalStats,
    pub total_regions: usize,
    pub loaded_regions: usize,
    pub reused_children: usize,
    pub reparsed_children: usize,
    pub child_reuse_ratio: f64,
}

/// Joint highlight span mapped to parent document absolute UTF-8 coordinates and tagged with language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JointHighlightSpan {
    pub start: u64,
    pub end: u64,
    pub line: u64,
    pub col: u64,
    pub end_line: u64,
    pub end_col: u64,
    pub capture: HighlightKind,
    pub language: String,
}

/// Stateful parent-child multi-language parsing session with `Rc` child-tree reuse.
pub struct InjectionSession {
    parent: ParserSession,
    parent_highlights: Option<HighlightProgram>,
    injections: InjectionProgram,
    registry: LanguageRegistry,
    regions: Vec<InjectionRegion>,
    child_cache: HashMap<(String, [u8; 32]), Rc<EmbeddedParse>>,
    child_store: Rc<PageStore>,
    budget: Budget,
}

impl InjectionSession {
    /// Initializes a parent-child injection session and parses all registered child regions.
    pub fn new(
        parent_program: GrammarProgram,
        parent_highlights: Option<HighlightProgram>,
        injections: InjectionProgram,
        registry: LanguageRegistry,
        source_text: &str,
    ) -> Result<Self> {
        let parent = ParserSession::new(parent_program, source_text)?;
        let mut session = Self {
            parent,
            parent_highlights,
            injections,
            registry,
            regions: Vec::new(),
            child_cache: HashMap::new(),
            child_store: Rc::new(PageStore::new()),
            budget: Budget::default(),
        };
        let _ = session.sync_regions()?;
        Ok(session)
    }

    pub fn parent(&self) -> &ParserSession {
        &self.parent
    }

    pub fn parent_highlights(&self) -> Option<&HighlightProgram> {
        self.parent_highlights.as_ref()
    }

    pub fn injections(&self) -> &InjectionProgram {
        &self.injections
    }

    pub fn registry(&self) -> &LanguageRegistry {
        &self.registry
    }

    pub fn regions(&self) -> &[InjectionRegion] {
        &self.regions
    }

    pub fn source_text(&self) -> Result<String> {
        self.parent.source_text()
    }

    /// Returns the active language at parent byte `offset` (child language inside `[content_start, content_end)`).
    pub fn language_at(&self, offset: u64) -> &str {
        for r in &self.regions {
            if (r.content_start < r.content_end && offset >= r.content_start && offset < r.content_end)
                || (r.content_start == r.content_end && offset == r.content_start)
            {
                if r.embedded.is_some() {
                    return &r.resolved_lang;
                }
            }
        }
        &self.parent.program().name
    }

    /// Incrementally updates the parent CST and reuses `Rc<EmbeddedParse>` subtrees for untouched child regions.
    pub fn apply_edits(&mut self, edits: &[TextEditSpec]) -> Result<InjectionEditStats> {
        let parent_stats = self.parent.apply_edits_verified(edits)?;
        let (reused_children, reparsed_children) = self.sync_regions()?;
        let total_regions = self.regions.len();
        let loaded_regions = self.regions.iter().filter(|r| r.embedded.is_some()).count();
        let child_reuse_ratio = if loaded_regions == 0 {
            1.0
        } else {
            reused_children as f64 / loaded_regions as f64
        };
        Ok(InjectionEditStats {
            parent: parent_stats,
            total_regions,
            loaded_regions,
            reused_children,
            reparsed_children,
            child_reuse_ratio,
        })
    }

    /// Verifies lossless byte reconstruction across the parent CST and every loaded child CST.
    pub fn verify_lossless(&self) -> Result<()> {
        self.parent.verify_lossless()?;
        let snap = self.parent.snapshot();
        for (idx, r) in self.regions.iter().enumerate() {
            if let Some(child) = &r.embedded {
                child
                    .output
                    .tree
                    .assert_lossless(&child.snapshot)
                    .map_err(CoreError::Runtime)?;
                let rebuilt = reconstruct(&child.output.tree, &child.snapshot)?;
                let expected = snap.read_bytes(r.content_start, r.content_end)?;
                if rebuilt != expected {
                    return Err(CoreError::Runtime(format!(
                        "injected child #{idx} (`{}`) lossless mismatch at {}..{}",
                        r.resolved_lang, r.content_start, r.content_end
                    )));
                }
            }
        }
        Ok(())
    }

    /// Verifies full structural equivalence against a fresh `InjectionSession` built from the current source.
    pub fn verify_eq_fresh(&self) -> Result<()> {
        self.parent.verify_eq_fresh()?;
        let src = self.source_text()?;
        let fresh = InjectionSession::new(
            self.parent.program().clone(),
            self.parent_highlights.clone(),
            self.injections.clone(),
            self.registry.clone(),
            &src,
        )?;
        if self.regions.len() != fresh.regions.len() {
            return Err(CoreError::Runtime(format!(
                "injected region count diverged: {} vs fresh {}",
                self.regions.len(),
                fresh.regions.len()
            )));
        }
        for (idx, (a, b)) in self.regions.iter().zip(fresh.regions.iter()).enumerate() {
            if a.parent_start != b.parent_start
                || a.parent_end != b.parent_end
                || a.content_start != b.content_start
                || a.content_end != b.content_end
                || a.resolved_lang != b.resolved_lang
                || a.content_hash != b.content_hash
                || a.embedded.is_some() != b.embedded.is_some()
            {
                return Err(CoreError::Runtime(format!(
                    "injected region #{idx} diverged from fresh session"
                )));
            }
            if let (Some(ca), Some(cb)) = (&a.embedded, &b.embedded) {
                if ca.output.tree.canonical() != cb.output.tree.canonical() {
                    return Err(CoreError::Runtime(format!(
                        "injected child CST #{idx} (`{}`) diverged from fresh parse",
                        a.resolved_lang
                    )));
                }
            }
        }
        Ok(())
    }

    fn sync_regions(&mut self) -> Result<(usize, usize)> {
        let sites = extract_injection_sites(
            self.parent.program(),
            &self.parent.output().tree,
            self.parent.snapshot(),
            &self.injections,
        )?;

        let snap = self.parent.snapshot();
        let mut next_regions = Vec::with_capacity(sites.len());
        let mut active_keys: HashSet<(String, [u8; 32])> = HashSet::with_capacity(sites.len());
        let mut reused = 0usize;
        let mut reparsed = 0usize;

        for site in sites {
            let slice_bytes = snap.read_bytes(site.content_start, site.content_end)?;
            let content_hash = *blake3::hash(&slice_bytes).as_bytes();
            let cache_key = (site.resolved_lang.clone(), content_hash);

            let embedded = if let Some(lang) = self.registry.get(&site.resolved_lang) {
                active_keys.insert(cache_key.clone());
                if let Some(cached) = self.child_cache.get(&cache_key) {
                    reused += 1;
                    Some(Rc::clone(cached))
                } else {
                    let content_str = String::from_utf8(slice_bytes).map_err(|e| {
                        CoreError::Runtime(format!("injected slice is not valid UTF-8: {e}"))
                    })?;
                    let child_snap = Snapshot::from_text(&self.child_store, &content_str);
                    let output = parse_snapshot(
                        &lang.program,
                        &lang.scanner,
                        &child_snap,
                        &self.budget,
                    )?;
                    let parsed = Rc::new(EmbeddedParse {
                        lang: site.resolved_lang.clone(),
                        content_hash,
                        content_len: site.content_end.saturating_sub(site.content_start),
                        language: lang,
                        snapshot: child_snap,
                        output,
                    });
                    self.child_cache.insert(cache_key, Rc::clone(&parsed));
                    reparsed += 1;
                    Some(parsed)
                }
            } else {
                None
            };

            next_regions.push(InjectionRegion {
                rule_index: site.rule_index,
                parent_start: site.parent_start,
                parent_end: site.parent_end,
                content_start: site.content_start,
                content_end: site.content_end,
                raw_lang: site.raw_lang,
                resolved_lang: site.resolved_lang,
                content_hash,
                embedded,
            });
        }

        self.child_cache.retain(|k, _| active_keys.contains(k));
        self.regions = next_regions;
        Ok((reused, reparsed))
    }
}

#[derive(Debug, Clone)]
struct ExtractedSite {
    rule_index: usize,
    parent_start: u64,
    parent_end: u64,
    content_start: u64,
    content_end: u64,
    raw_lang: String,
    resolved_lang: String,
}

#[derive(Clone, Copy)]
struct AncestorRef {
    rule: Option<u32>,
    field: Option<u32>,
}

fn extract_injection_sites(
    program: &GrammarProgram,
    tree: &CstTree,
    snap: &Snapshot,
    injections: &InjectionProgram,
) -> Result<Vec<ExtractedSite>> {
    if injections.rules.is_empty() {
        return Ok(Vec::new());
    }

    enum Frame {
        Enter { id: u32, field: u32 },
        Exit { pushed: bool },
    }

    let mut stack = vec![Frame::Enter {
        id: tree.root,
        field: NO_FIELD,
    }];
    let mut ancestors: Vec<AncestorRef> = Vec::new();
    let mut candidates: Vec<ExtractedSite> = Vec::new();

    while let Some(frame) = stack.pop() {
        match frame {
            Frame::Exit { pushed } => {
                if pushed {
                    ancestors.pop();
                }
            }
            Frame::Enter { id, field } => {
                let nd = tree.node(id);
                let is_leaf = tree.child_count(id) == 0;
                let edge_field = (field != NO_FIELD).then_some(field);
                let tok_opt = if is_leaf {
                    token_id_from_kind(program, nd.kind)
                } else {
                    None
                };
                let rule_opt = if !is_leaf {
                    rule_id_from_kind(nd.kind)
                } else {
                    None
                };

                for (rule_index, rule) in injections.rules.iter().enumerate() {
                    if matcher_hits(&rule.matcher, tok_opt, rule_opt, edge_field, &ancestors) {
                        if let Some(site) =
                            build_site(rule_index, rule, injections, tree, snap, id)?
                        {
                            candidates.push(site);
                            break;
                        }
                    }
                }

                if !is_leaf {
                    let pushed = rule_opt.is_some() || edge_field.is_some();
                    if pushed {
                        ancestors.push(AncestorRef {
                            rule: rule_opt,
                            field: edge_field,
                        });
                    }
                    stack.push(Frame::Exit { pushed });
                    let children = tree.children(id);
                    let fields = tree.child_fields(id);
                    for (&c, &f) in children.iter().zip(fields.iter()).rev() {
                        stack.push(Frame::Enter { id: c, field: f });
                    }
                }
            }
        }
    }

    candidates.sort_by_key(|c| (c.content_start, c.parent_start, c.rule_index));
    let mut disjoint: Vec<ExtractedSite> = Vec::with_capacity(candidates.len());
    for site in candidates {
        if let Some(prev) = disjoint.last() {
            if site.content_start < prev.content_end
                || (site.parent_start == prev.parent_start && site.parent_end == prev.parent_end)
            {
                continue;
            }
        }
        disjoint.push(site);
    }
    Ok(disjoint)
}

fn matcher_hits(
    matcher: &InjectionMatcher,
    tok_opt: Option<u32>,
    rule_opt: Option<u32>,
    edge_field: Option<u32>,
    ancestors: &[AncestorRef],
) -> bool {
    match matcher {
        InjectionMatcher::Token(tid) => tok_opt == Some(*tid),
        InjectionMatcher::Rule(rid) => rule_opt == Some(*rid),
        InjectionMatcher::Path { steps } => {
            let Some((last, prefix)) = steps.split_last() else {
                return false;
            };
            let last_ok = match *last {
                PathStep::Token(tid) => tok_opt == Some(tid),
                PathStep::Rule(rid) => rule_opt == Some(rid),
                PathStep::Field(fid) => edge_field == Some(fid),
            };
            if !last_ok {
                return false;
            }
            match_ancestors_prefix(prefix, ancestors)
        }
    }
}

fn match_ancestors_prefix(prefix: &[PathStep], ancestors: &[AncestorRef]) -> bool {
    if prefix.is_empty() {
        return true;
    }
    let mut ai = ancestors.len();
    for step in prefix.iter().rev() {
        let mut found = false;
        while ai > 0 {
            ai -= 1;
            let a = ancestors[ai];
            let hit = match *step {
                PathStep::Rule(rid) => a.rule == Some(rid),
                PathStep::Field(fid) => a.field == Some(fid),
                PathStep::Token(_) => false,
            };
            if hit {
                found = true;
                break;
            }
        }
        if !found {
            return false;
        }
    }
    true
}

fn build_site(
    rule_index: usize,
    rule: &InjectionRule,
    injections: &InjectionProgram,
    tree: &CstTree,
    snap: &Snapshot,
    node_id: u32,
) -> Result<Option<ExtractedSite>> {
    let (parent_start, parent_end) = tree.abs_range(node_id);
    if parent_end <= parent_start {
        return Ok(None);
    }

    let (raw_cstart, raw_cend) = if let Some(fid) = rule.content_field {
        let Some(cid) = find_field_descendant(tree, node_id, fid) else {
            return Ok(None);
        };
        tree.abs_range(cid)
    } else {
        (parent_start, parent_end)
    };

    let raw_text = snap.read_str(raw_cstart, raw_cend)?;

    let raw_lang = match &rule.lang {
        InjectionLangSource::Static(s) => s.clone(),
        InjectionLangSource::Field(fid) => {
            let Some(lid) = find_field_descendant(tree, node_id, *fid) else {
                return Ok(None);
            };
            let (ls, le) = tree.abs_range(lid);
            snap.read_str(ls, le)?.trim().to_string()
        }
        InjectionLangSource::FirstLine => {
            let first_raw = raw_text.split('\n').next().unwrap_or("");
            let first_line = first_raw.strip_suffix('\r').unwrap_or(first_raw);
            let after_open = if !rule.strip_open.is_empty() {
                first_line.strip_prefix(&rule.strip_open).unwrap_or(first_line)
            } else {
                first_line
            };
            after_open
                .trim()
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_string()
        }
    };

    if raw_lang.is_empty() {
        return Ok(None);
    }

    let mut rel_start = 0usize;
    if !rule.strip_open.is_empty() && raw_text.starts_with(&rule.strip_open) {
        rel_start += rule.strip_open.len();
    }
    if rule.skip_first_line {
        if let Some(nl_offset) = raw_text[rel_start..].find('\n') {
            rel_start += nl_offset + 1;
        } else {
            rel_start = raw_text.len();
        }
    }

    let mut rel_end = raw_text.len();
    if !rule.strip_close.is_empty() && rel_end > rel_start {
        let body = &raw_text[rel_start..rel_end];
        if rule.trim_close_line {
            let last_line_start = body.rfind('\n').map_or(0, |p| p + 1);
            let last_line = body[last_line_start..]
                .strip_suffix('\r')
                .unwrap_or(&body[last_line_start..]);
            if last_line.trim_matches(|c| c == ' ' || c == '\t') == rule.strip_close {
                rel_end = rel_start + last_line_start;
            } else if body.ends_with(&rule.strip_close) {
                rel_end -= rule.strip_close.len();
            }
        } else if body.ends_with(&rule.strip_close) {
            rel_end -= rule.strip_close.len();
        }
    }

    let rel_end = rel_end.max(rel_start);
    let content_start = raw_cstart + rel_start as u64;
    let content_end = raw_cstart + rel_end as u64;
    let resolved_lang = injections.resolve_alias(&raw_lang);

    Ok(Some(ExtractedSite {
        rule_index,
        parent_start,
        parent_end,
        content_start,
        content_end,
        raw_lang,
        resolved_lang,
    }))
}

fn find_field_descendant(tree: &CstTree, root: u32, target_field: u32) -> Option<u32> {
    let mut stack = Vec::new();
    let children = tree.children(root);
    let fields = tree.child_fields(root);
    for (&c, &f) in children.iter().zip(fields.iter()).rev() {
        stack.push((c, f));
    }
    while let Some((id, field)) = stack.pop() {
        if field == target_field {
            return Some(id);
        }
        let ch = tree.children(id);
        let cf = tree.child_fields(id);
        for (&c, &f) in ch.iter().zip(cf.iter()).rev() {
            stack.push((c, f));
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Joint CST Rendering
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct JsonInjectedRegion {
    language: String,
    raw_lang: String,
    parent_start: u64,
    parent_end: u64,
    content_start: u64,
    content_end: u64,
    loaded: bool,
    error_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    tree: Option<JsonNode>,
}

#[derive(Serialize)]
struct JsonInjectedParseDocument {
    grammar: String,
    grammar_id: String,
    revision: u32,
    bytes: u64,
    lossless_verified: bool,
    error_count: usize,
    diagnostics: Vec<Diagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    incremental: Option<InjectionEditStats>,
    injections: Vec<JsonInjectedRegion>,
    tree: JsonNode,
}

/// Renders a joint parent+child CST view in `sexpr`, `tree`, or `json` format with parent-absolute coordinates.
pub fn render_injected_parse_output(
    session: &InjectionSession,
    opts: RenderOptions,
    incremental: Option<InjectionEditStats>,
) -> Result<String> {
    let parent = session.parent();
    match opts.format {
        OutputFormat::Sexpr => render_injected_sexpr(session, opts.include_trivia),
        OutputFormat::Tree => render_injected_tree(session, opts.include_trivia),
        OutputFormat::Json => {
            let parent_snap = parent.snapshot();
            let parent_index = LineIndex::build(parent_snap);
            let root = build_json_tree(
                parent.program(),
                &parent.output().tree,
                parent_snap,
                opts.include_trivia,
            )?;

            let mut inj_json = Vec::with_capacity(session.regions.len());
            for r in &session.regions {
                let (error_count, child_tree) = if let Some(child) = &r.embedded {
                    let errs = child.output.lex_diags.len() + child.output.tree.diags.len();
                    let jnode = build_json_tree_at(
                        &child.language.program,
                        &child.output.tree,
                        &child.snapshot,
                        parent_snap,
                        &parent_index,
                        r.content_start,
                        opts.include_trivia,
                    )?;
                    (errs, Some(jnode))
                } else {
                    (0, None)
                };
                inj_json.push(JsonInjectedRegion {
                    language: r.resolved_lang.clone(),
                    raw_lang: r.raw_lang.clone(),
                    parent_start: r.parent_start,
                    parent_end: r.parent_end,
                    content_start: r.content_start,
                    content_end: r.content_end,
                    loaded: r.embedded.is_some(),
                    error_count,
                    tree: child_tree,
                });
            }

            let diags = parent.diagnostics();
            let doc = JsonInjectedParseDocument {
                grammar: parent.program().name.clone(),
                grammar_id: parent.program().grammar_id().as_str().to_string(),
                revision: parent_snap.revision(),
                bytes: parent_snap.len(),
                lossless_verified: opts.lossless_verified,
                error_count: diags.len(),
                diagnostics: diags,
                incremental,
                injections: inj_json,
                tree: root,
            };
            serde_json::to_string_pretty(&doc)
                .map_err(|e| CoreError::Runtime(format!("JSON serialization failed: {e}")))
        }
    }
}

fn render_injected_sexpr(session: &InjectionSession, include_trivia: bool) -> Result<String> {
    let parent = session.parent();
    let program = parent.program();
    let tree = &parent.output().tree;
    let snap = parent.snapshot();

    let mut by_parent_range: HashMap<(u64, u64), Vec<usize>> = HashMap::new();
    for (idx, r) in session.regions.iter().enumerate() {
        if r.embedded.is_some() {
            by_parent_range
                .entry((r.parent_start, r.parent_end))
                .or_default()
                .push(idx);
        }
    }

    let mut out = String::new();
    let mut emitted_regions: HashSet<usize> = HashSet::new();
    write_sexpr_node_with_injections(
        program,
        tree,
        snap,
        tree.root,
        NO_FIELD,
        0,
        0,
        include_trivia,
        Some((session, &by_parent_range, &mut emitted_regions)),
        &mut out,
    )?;
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn write_sexpr_node_with_injections(
    program: &GrammarProgram,
    tree: &CstTree,
    snap: &Snapshot,
    id: u32,
    field: u32,
    depth: usize,
    base_offset: u64,
    include_trivia: bool,
    mut inj_ctx: Option<(
        &InjectionSession,
        &HashMap<(u64, u64), Vec<usize>>,
        &mut HashSet<usize>,
    )>,
    out: &mut String,
) -> Result<()> {
    if depth > 0 {
        out.push('\n');
        for _ in 0..depth {
            out.push_str("  ");
        }
    }
    if let Some(fname) = resolve_field(program, field) {
        let _ = write!(out, "{fname}: ");
    }
    let nd = tree.node(id);
    let (s, e) = tree.abs_range(id);
    let abs_s = base_offset + s;
    let abs_e = base_offset + e;
    let kind = safe_kind_name(program, nd.kind);
    let children = filtered_children(tree, id, include_trivia);

    let _ = write!(out, "({kind}");
    if nd.flags & FLAG_MISSING != 0 {
        out.push_str(" MISSING");
    }
    if nd.flags & FLAG_ERROR != 0 {
        out.push_str(" ERROR");
    }
    if nd.flags & FLAG_TRIVIA != 0 {
        out.push_str(" TRIVIA");
    }
    let _ = write!(out, " [{abs_s}..{abs_e}]");

    let matching_indices: Vec<usize> = if let Some((_, map, emitted)) = inj_ctx.as_mut() {
        map.get(&(abs_s, abs_e))
            .map(|list| {
                list.iter()
                    .copied()
                    .filter(|idx| emitted.insert(*idx))
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    if children.is_empty() && matching_indices.is_empty() {
        if tree.child_count(id) == 0 && e > s {
            let snippet = snap.read_str(s, e)?;
            let escaped = escape_preview(&snippet, 48);
            let _ = write!(out, " \"{escaped}\"");
        }
        out.push(')');
        return Ok(());
    }

    for &(child, cfield) in &children {
        let sub_ctx = inj_ctx
            .as_mut()
            .map(|(sess, map, emitted)| (*sess, *map, &mut **emitted));
        write_sexpr_node_with_injections(
            program,
            tree,
            snap,
            child,
            cfield,
            depth + 1,
            base_offset,
            include_trivia,
            sub_ctx,
            out,
        )?;
    }

    if let Some((sess, _, _)) = inj_ctx {
        for ridx in matching_indices {
            let r = &sess.regions[ridx];
            if let Some(child) = &r.embedded {
                out.push('\n');
                for _ in 0..(depth + 1) {
                    out.push_str("  ");
                }
                let _ = write!(
                    out,
                    "(injection :lang \"{}\" :range {}..{}",
                    r.resolved_lang, r.content_start, r.content_end
                );
                write_sexpr_node_with_injections(
                    &child.language.program,
                    &child.output.tree,
                    &child.snapshot,
                    child.output.tree.root,
                    NO_FIELD,
                    depth + 2,
                    r.content_start,
                    include_trivia,
                    None,
                    out,
                )?;
                out.push(')');
            }
        }
    }

    out.push(')');
    Ok(())
}

fn render_injected_tree(session: &InjectionSession, include_trivia: bool) -> Result<String> {
    let parent = session.parent();
    let program = parent.program();
    let tree = &parent.output().tree;
    let snap = parent.snapshot();
    let parent_index = LineIndex::build(snap);

    let mut by_parent_range: HashMap<(u64, u64), Vec<usize>> = HashMap::new();
    for (idx, r) in session.regions.iter().enumerate() {
        if r.embedded.is_some() {
            by_parent_range
                .entry((r.parent_start, r.parent_end))
                .or_default()
                .push(idx);
        }
    }

    let mut out = String::new();
    let mut emitted_regions: HashSet<usize> = HashSet::new();
    write_tree_node_with_injections(
        program,
        tree,
        snap,
        snap,
        &parent_index,
        tree.root,
        NO_FIELD,
        0,
        0,
        include_trivia,
        Some((session, &by_parent_range, &mut emitted_regions)),
        &mut out,
    )?;
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn write_tree_node_with_injections(
    program: &GrammarProgram,
    tree: &CstTree,
    text_snap: &Snapshot,
    coord_snap: &Snapshot,
    coord_index: &LineIndex,
    id: u32,
    field: u32,
    depth: usize,
    base_offset: u64,
    include_trivia: bool,
    mut inj_ctx: Option<(
        &InjectionSession,
        &HashMap<(u64, u64), Vec<usize>>,
        &mut HashSet<usize>,
    )>,
    out: &mut String,
) -> Result<()> {
    if !out.is_empty() {
        out.push('\n');
    }
    for _ in 0..depth {
        out.push_str("  ");
    }
    if let Some(fname) = resolve_field(program, field) {
        let _ = write!(out, "{fname}: ");
    }
    let nd = tree.node(id);
    let (s, e) = tree.abs_range(id);
    let abs_s = base_offset + s;
    let abs_e = base_offset + e;
    let (l1, c1) = coord_index.line_col_utf8(coord_snap, abs_s);
    let (l2, c2) = coord_index.line_col_utf8(coord_snap, abs_e);
    let kind = safe_kind_name(program, nd.kind);
    let _ = write!(out, "{kind} [{abs_s}..{abs_e}] ({l1}:{c1}-{l2}:{c2})");

    if nd.flags & FLAG_MISSING != 0 {
        out.push_str(" [MISSING]");
    }
    if nd.flags & FLAG_ERROR != 0 {
        out.push_str(" [ERROR]");
    }
    if nd.flags & FLAG_TRIVIA != 0 {
        out.push_str(" [TRIVIA]");
    }
    if tree.child_count(id) == 0 && e > s {
        let snippet = text_snap.read_str(s, e)?;
        let escaped = escape_preview(&snippet, 48);
        let _ = write!(out, " = \"{escaped}\"");
    }

    let matching_indices: Vec<usize> = if let Some((_, map, emitted)) = inj_ctx.as_mut() {
        map.get(&(abs_s, abs_e))
            .map(|list| {
                list.iter()
                    .copied()
                    .filter(|idx| emitted.insert(*idx))
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let children = filtered_children(tree, id, include_trivia);
    for &(child, cfield) in &children {
        let sub_ctx = inj_ctx
            .as_mut()
            .map(|(sess, map, emitted)| (*sess, *map, &mut **emitted));
        write_tree_node_with_injections(
            program,
            tree,
            text_snap,
            coord_snap,
            coord_index,
            child,
            cfield,
            depth + 1,
            base_offset,
            include_trivia,
            sub_ctx,
            out,
        )?;
    }

    if let Some((sess, _, _)) = inj_ctx {
        for ridx in matching_indices {
            let r = &sess.regions[ridx];
            if let Some(child) = &r.embedded {
                out.push('\n');
                for _ in 0..(depth + 1) {
                    out.push_str("  ");
                }
                let _ = write!(
                    out,
                    "[injection:{} {}..{}]",
                    r.resolved_lang, r.content_start, r.content_end
                );
                write_tree_node_with_injections(
                    &child.language.program,
                    &child.output.tree,
                    &child.snapshot,
                    coord_snap,
                    coord_index,
                    child.output.tree.root,
                    NO_FIELD,
                    depth + 2,
                    r.content_start,
                    include_trivia,
                    None,
                    out,
                )?;
            }
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Joint Viewport Highlight Merger
// ---------------------------------------------------------------------------

/// Computes strictly ascending, non-overlapping parent+child highlight spans mapped to parent coordinates.
pub fn highlight_injected_session(
    session: &InjectionSession,
    lines: Option<LineRange>,
) -> Result<Vec<JointHighlightSpan>> {
    let parent = session.parent();
    let parent_snap = parent.snapshot();
    let parent_text = parent.source_text()?;
    let parent_index = LineIndex::build(parent_snap);
    let parent_lang = parent.program().name.clone();

    let vp_bounds = lines.map(|r| {
        let (s, e) = line_range_byte_bounds(parent_text.as_bytes(), r);
        (s as u64, e as u64, r)
    });

    let mut carved_ranges: Vec<(u64, u64)> = Vec::new();
    let mut child_spans: Vec<JointHighlightSpan> = Vec::new();

    for r in &session.regions {
        if r.content_end <= r.content_start {
            continue;
        }
        let Some(child) = &r.embedded else {
            continue;
        };
        let Some(child_hl) = &child.language.highlights else {
            continue;
        };
        carved_ranges.push((r.content_start, r.content_end));

        if let Some((vp_s, vp_e, _)) = vp_bounds {
            if r.content_end <= vp_s || r.content_start >= vp_e {
                continue;
            }
        }

        let local_spans = highlight_tree_with_program(
            &child.language.program,
            &child.output.tree,
            &child.snapshot,
            child_hl,
            None,
        )?;
        for sp in local_spans {
            let abs_s = r.content_start + sp.start;
            let abs_e = r.content_start + sp.end;
            if let Some(joint) = build_joint_span(
                &parent_text,
                parent_snap,
                &parent_index,
                abs_s,
                abs_e,
                sp.capture,
                &r.resolved_lang,
                vp_bounds,
            ) {
                child_spans.push(joint);
            }
        }
    }

    let mut merged: Vec<JointHighlightSpan> = Vec::new();

    if let Some(parent_hl) = &session.parent_highlights {
        let parent_spans = highlight_tree_with_program(
            parent.program(),
            &parent.output().tree,
            parent_snap,
            parent_hl,
            None,
        )?;
        for sp in parent_spans {
            for (seg_s, seg_e) in carve_interval(sp.start, sp.end, &carved_ranges) {
                if let Some(joint) = build_joint_span(
                    &parent_text,
                    parent_snap,
                    &parent_index,
                    seg_s,
                    seg_e,
                    sp.capture,
                    &parent_lang,
                    vp_bounds,
                ) {
                    merged.push(joint);
                }
            }
        }
    }

    merged.extend(child_spans);
    merged.sort_by_key(|sp| (sp.start, sp.end));

    let mut prev_end = 0u64;
    for sp in &merged {
        if sp.start >= sp.end
            || sp.end > parent_snap.len()
            || !parent_text.is_char_boundary(sp.start as usize)
            || !parent_text.is_char_boundary(sp.end as usize)
            || sp.start < prev_end
        {
            return Err(CoreError::Runtime(format!(
                "joint highlight invariant violated at {}..{} (prev_end={prev_end})",
                sp.start, sp.end
            )));
        }
        prev_end = sp.end;
    }

    Ok(merged)
}

#[allow(clippy::too_many_arguments)]
fn build_joint_span(
    parent_text: &str,
    parent_snap: &Snapshot,
    parent_index: &LineIndex,
    mut s: u64,
    mut e: u64,
    capture: HighlightKind,
    language: &str,
    vp_bounds: Option<(u64, u64, LineRange)>,
) -> Option<JointHighlightSpan> {
    if e <= s || e > parent_snap.len() {
        return None;
    }
    if let Some((vp_s, vp_e, range)) = vp_bounds {
        s = s.max(vp_s);
        e = e.min(vp_e);
        if e <= s {
            return None;
        }
        if !parent_text.is_char_boundary(s as usize) || !parent_text.is_char_boundary(e as usize) {
            return None;
        }
        let (line, col) = parent_index.line_col_utf8(parent_snap, s);
        let end_anchor = e.saturating_sub(1).max(s);
        let (end_line, _) = parent_index.line_col_utf8(parent_snap, end_anchor);
        let (_, end_col) = parent_index.line_col_utf8(parent_snap, e);
        if end_line < range.start_line || line > range.end_line {
            return None;
        }
        return Some(JointHighlightSpan {
            start: s,
            end: e,
            line,
            col,
            end_line,
            end_col,
            capture,
            language: language.to_string(),
        });
    }

    let (line, col) = parent_index.line_col_utf8(parent_snap, s);
    let end_anchor = e.saturating_sub(1).max(s);
    let (end_line, _) = parent_index.line_col_utf8(parent_snap, end_anchor);
    let (_, end_col) = parent_index.line_col_utf8(parent_snap, e);
    Some(JointHighlightSpan {
        start: s,
        end: e,
        line,
        col,
        end_line,
        end_col,
        capture,
        language: language.to_string(),
    })
}

fn carve_interval(start: u64, end: u64, holes: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mut parts = Vec::new();
    let mut cursor = start;
    for &(hs, he) in holes {
        if he <= cursor {
            continue;
        }
        if hs >= end {
            break;
        }
        if hs > cursor {
            parts.push((cursor, hs));
        }
        cursor = cursor.max(he);
        if cursor >= end {
            break;
        }
    }
    if cursor < end {
        parts.push((cursor, end));
    }
    parts
}

/// Renders ANSI colored output for joint parent+child highlight spans.
pub fn render_ansi_joint_highlights(
    source: &str,
    spans: &[JointHighlightSpan],
    lines: Option<LineRange>,
) -> String {
    let flat: Vec<HighlightSpan> = spans
        .iter()
        .map(|j| HighlightSpan {
            start: j.start,
            end: j.end,
            line: j.line,
            col: j.col,
            end_line: j.end_line,
            end_col: j.end_col,
            capture: j.capture,
        })
        .collect();
    render_ansi_highlights(source, &flat, lines)
}

// ---------------------------------------------------------------------------
// Parsing & Binary Helpers
// ---------------------------------------------------------------------------

fn parse_injection_path(
    raw: &str,
    program: &GrammarProgram,
    node_path: &str,
    diags: &mut Vec<Diagnostic>,
) -> Option<InjectionMatcher> {
    let parts: Vec<&str> = raw.split('>').map(str::trim).collect();
    if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
        diags.push(compile_diag(
            node_path,
            format!("invalid injection path `{raw}`"),
        ));
        return None;
    }
    let mut steps = Vec::with_capacity(parts.len());
    for (i, seg) in parts.iter().enumerate() {
        let is_last = i + 1 == parts.len();
        if let Some(fname) = seg.strip_prefix('@') {
            match program.field_id(fname) {
                Some(fid) => steps.push(PathStep::Field(fid)),
                None => {
                    diags.push(compile_diag(
                        node_path,
                        format!("unknown field `@{fname}` in path `{raw}`"),
                    ));
                    return None;
                }
            }
            continue;
        }
        if let Some(rid) = rule_id(program, seg) {
            steps.push(PathStep::Rule(rid));
        } else if let Some(fid) = program.field_id(seg) {
            steps.push(PathStep::Field(fid));
        } else if is_last {
            if let Some(tid) = token_id(program, seg) {
                steps.push(PathStep::Token(tid));
            } else {
                diags.push(compile_diag(
                    node_path,
                    format!("unknown rule, field, or token `{seg}` in path `{raw}`"),
                ));
                return None;
            }
        } else {
            diags.push(compile_diag(
                node_path,
                format!("unknown rule or field `{seg}` in path `{raw}`"),
            ));
            return None;
        }
    }
    Some(InjectionMatcher::Path { steps })
}

fn validate_token_id(program: &GrammarProgram, tid: u32) -> Result<()> {
    if (tid as usize) >= program.tokens.len() {
        return Err(CoreError::InvalidContainer(format!(
            "injection token id {tid} out of bounds ({})",
            program.tokens.len()
        )));
    }
    Ok(())
}

fn validate_rule_id(program: &GrammarProgram, rid: u32) -> Result<()> {
    if (rid as usize) >= program.rules.len() {
        return Err(CoreError::InvalidContainer(format!(
            "injection rule id {rid} out of bounds ({})",
            program.rules.len()
        )));
    }
    Ok(())
}

fn validate_field_id(program: &GrammarProgram, fid: u32) -> Result<()> {
    if (fid as usize) >= program.field_names.len() {
        return Err(CoreError::InvalidContainer(format!(
            "injection field id {fid} out of bounds ({})",
            program.field_names.len()
        )));
    }
    Ok(())
}

fn prop_str(node: &AtomNode, key: &str) -> Option<String> {
    match node.get_prop_of(key) {
        Value::Str(s) => Some(s.to_string()),
        _ => None,
    }
}

fn prop_int(node: &AtomNode, key: &str) -> Option<i64> {
    match node.get_prop_of(key) {
        Value::Int(i) => Some(i as i64),
        Value::Double(d) => Some(d as i64),
        _ => None,
    }
}

fn prop_bool(node: &AtomNode, key: &str) -> Option<bool> {
    match node.get_prop_of(key) {
        Value::Bool(b) => Some(b),
        _ => None,
    }
}

fn compile_diag(path: &str, message: String) -> Diagnostic {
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

fn write_len_str(out: &mut Vec<u8>, s: &str) -> Result<()> {
    let len = u32::try_from(s.len())
        .map_err(|_| CoreError::InvalidContainer("injection string length overflow".into()))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

struct ByteCursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> ByteCursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn is_empty(&self) -> bool {
        self.pos >= self.buf.len()
    }

    fn read_exact(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.buf.len().saturating_sub(self.pos) < n {
            return Err(CoreError::InvalidContainer(
                "truncated injection payload".into(),
            ));
        }
        let slice = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8> {
        Ok(self.read_exact(1)?[0])
    }

    fn read_bool(&mut self) -> Result<bool> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(CoreError::InvalidContainer(format!(
                "invalid bool tag {other} in injection payload"
            ))),
        }
    }

    fn read_u16(&mut self) -> Result<u16> {
        let b = self.read_exact(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Result<u32> {
        let b = self.read_exact(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_len_str(&mut self) -> Result<String> {
        let len = self.read_u32()? as usize;
        let bytes = self.read_exact(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_string)
            .map_err(|e| {
                CoreError::InvalidContainer(format!("invalid UTF-8 in injection payload: {e}"))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYNTHETIC_HOST_GRAMMAR: &str = r#"
grammar(name: "host-tpl", revision: 1, newline: false) {
    tokens {
        ws(trivia: true) { charset: " \t\r\n" }
        kw-block { literal: "block" }
        kw-note { literal: "note" }
        lbrace { literal: "{" }
        rbrace { literal: "}" }
        ident { charset: "a-zA-Z_", cont: "a-zA-Z0-9_" }
        raw-str { quote: "\"", escape: false }
    }
    rules {
        program { list { ref(of: "item") } }
        item {
            alt { ref(of: "code-sec") }
            alt { ref(of: "note-sec") }
        }
        code-sec {
            tok(of: "kw-block")
            tok(of: "ident", field: "lang")
            tok(of: "lbrace")
            tok(of: "raw-str", field: "body")
            tok(of: "rbrace")
        }
        note-sec {
            tok(of: "kw-note")
            tok(of: "raw-str")
        }
    }
}
"#;

    const MINI_CHILD_GRAMMAR: &str = r#"
grammar(name: "mini", revision: 1, newline: false) {
    tokens {
        ws(trivia: true) { charset: " \t\r\n" }
        kw-let { literal: "let" }
        eq { literal: "=" }
        semi { literal: ";" }
        num { charset: "0-9", cont: "0-9" }
        ident { charset: "a-zA-Z_", cont: "a-zA-Z0-9_" }
    }
    rules {
        program { list { ref(of: "stmt") } }
        stmt {
            tok(of: "kw-let")
            tok(of: "ident", field: "name")
            tok(of: "eq")
            tok(of: "num", field: "value")
            tok(of: "semi")
        }
    }
}
"#;

    #[test]
    fn injections_compile_codec_roundtrip_and_negative_controls() {
        let host = compile_grammar(SYNTHETIC_HOST_GRAMMAR, None).unwrap();
        let inj_src = r#"
injections(version: 1) {
    inject(
        rule: "code-sec",
        lang-field: "lang",
        content-field: "body",
        strip-open: "\"",
        strip-close: "\""
    )
    alias(from: "mn", to: "mini")
}
"#;
        let prog = compile_injections(inj_src, &host).unwrap();
        assert_eq!(prog.rules.len(), 1);
        assert_eq!(prog.resolve_alias("MN"), "mini");

        let bytes = prog.encode_canonical().unwrap();
        let decoded = InjectionProgram::decode_canonical(&bytes, &host).unwrap();
        assert_eq!(prog, decoded);

        let art = ApgArtifact::new(host.clone(), None, None, None)
            .with_injection_payload(Some(bytes.clone()));
        let encoded_apg = art.encode().unwrap();
        let decoded_apg = ApgArtifact::decode(&encoded_apg).unwrap();
        assert_eq!(decoded_apg.decode_injections().unwrap(), Some(prog));

        for bad in [
            r#"injections(version: 2) { inject(token: "raw-str", lang: "mini") }"#,
            r#"injections(version: 1) { inject(token: "missing", lang: "mini") }"#,
            r#"injections(version: 1) { inject(rule: "code-sec", lang-field: "nope") }"#,
            r#"injections(version: 1) { inject(token: "raw-str", lang-field: "lang") }"#,
            r#"injections(version: 1) { inject(rule: "code-sec", lang: "mini", lang-from: "first-line") }"#,
            r#"injections(version: 1) { unknown-item(x: 1) }"#,
        ] {
            assert!(
                compile_injections(bad, &host).is_err(),
                "expected failure for invalid injections.at: {bad}"
            );
        }
    }

    #[test]
    fn generic_rule_field_injection_reuses_rc_on_parent_edit_and_carves_highlights() {
        let host = compile_grammar(SYNTHETIC_HOST_GRAMMAR, None).unwrap();
        let host_hl = compile_highlights(
            r#"
highlights(version: 1) {
    token(of: "kw-block", capture: "keyword")
    token(of: "kw-note", capture: "keyword")
    token(of: "raw-str", capture: "string")
}
"#,
            &host,
        )
        .unwrap();
        let child = compile_grammar(MINI_CHILD_GRAMMAR, None).unwrap();
        let child_hl = compile_highlights(
            r#"
highlights(version: 1) {
    token(of: "kw-let", capture: "keyword")
    token(of: "num", capture: "number")
}
"#,
            &child,
        )
        .unwrap();
        let inj = compile_injections(
            r#"
injections(version: 1) {
    inject(
        rule: "code-sec",
        lang-field: "lang",
        content-field: "body",
        strip-open: "\"",
        strip-close: "\""
    )
    alias(from: "mn", to: "mini")
}
"#,
            &host,
        )
        .unwrap();

        let mut reg = LanguageRegistry::new();
        reg.register_program(None, child, Some(child_hl), None)
            .unwrap();

        let doc = "note \"hello\"\nblock mn { \"let a = 1;\" }\nblock mini { \"let b = 2;\" }\n";
        let mut sess = InjectionSession::new(host, Some(host_hl), inj, reg, doc).unwrap();
        sess.verify_lossless().unwrap();
        assert_eq!(sess.regions().len(), 2);

        let rc0 = Rc::clone(sess.regions()[0].embedded.as_ref().unwrap());
        let rc1 = Rc::clone(sess.regions()[1].embedded.as_ref().unwrap());

        let stats = sess
            .apply_edits(&[TextEditSpec {
                start: 6,
                end: 11,
                insert: "updated".into(),
            }])
            .unwrap();
        assert_eq!(stats.reused_children, 2);
        assert_eq!(stats.reparsed_children, 0);
        assert!((stats.child_reuse_ratio - 1.0).abs() < f64::EPSILON);
        assert!(Rc::ptr_eq(&rc0, sess.regions()[0].embedded.as_ref().unwrap()));
        assert!(Rc::ptr_eq(&rc1, sess.regions()[1].embedded.as_ref().unwrap()));

        let spans = highlight_injected_session(&sess, None).unwrap();
        assert!(spans.iter().any(|s| s.language == "host-tpl"));
        assert!(spans
            .iter()
            .any(|s| s.language == "mini" && s.capture == HighlightKind::Keyword));
        assert!(spans
            .iter()
            .any(|s| s.language == "mini" && s.capture == HighlightKind::Number));
        for win in spans.windows(2) {
            assert!(win[0].end <= win[1].start);
        }
        sess.verify_eq_fresh().unwrap();
    }
}
