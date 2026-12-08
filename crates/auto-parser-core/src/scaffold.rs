use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{CoreError, Result};

/// Report describing files scaffolded by `auto-parser init`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InitReport {
    pub grammar_name: String,
    pub directory: PathBuf,
    pub grammar_file: PathBuf,
    pub sample_file: PathBuf,
    pub corpus_file: PathBuf,
    pub readme_file: PathBuf,
}

/// Returns a valid starter `grammar-contract v1` Atom specification for `name`.
pub fn starter_grammar_source(name: &str) -> String {
    format!(
        r#"grammar(name: "{name}", revision: 1, newline: false, stmt-end: ["semi"], sync: ["semi"]) {{
    tokens {{
        ws(trivia: true) {{ charset: " \t\r\n" }}
        line-comment(trivia: true) {{ line-comment: "//" }}
        block-comment(trivia: true) {{ block-comment: "/*", close: "*/", nested: true }}
        fn {{ literal: "fn" }}
        let {{ literal: "let" }}
        ident {{ charset: "a-zA-Z_", cont: "a-zA-Z0-9_" }}
        number {{ charset: "0-9" }}
        lparen {{ literal: "(" }}
        rparen {{ literal: ")" }}
        lbrace {{ literal: "{{" }}
        rbrace {{ literal: "}}" }}
        comma {{ literal: "," }}
        semi {{ literal: ";" }}
        eq {{ literal: "=" }}
        plus {{ literal: "+" }}
        star {{ literal: "*" }}
    }}

    rules {{
        program {{ list {{ ref(of: "decl") }} }}
        decl(recover: true) {{
            alt {{ ref(of: "fn-decl") }}
            alt {{ ref(of: "let-decl") }}
        }}
        fn-decl {{
            tok(of: "fn", field: "kw")
            tok(of: "ident", field: "name")
            tok(of: "lparen")
            opt {{ ref(of: "param-list", field: "params") }}
            tok(of: "rparen")
            ref(of: "block")
        }}
        param-list {{
            tok(of: "ident")
            many {{ ref(of: "comma-ident") }}
        }}
        comma-ident {{
            tok(of: "comma")
            tok(of: "ident")
        }}
        block {{
            tok(of: "lbrace")
            many {{ ref(of: "decl") }}
            tok(of: "rbrace")
        }}
        let-decl {{
            tok(of: "let", field: "kw")
            tok(of: "ident", field: "name")
            tok(of: "eq")
            pratt(of: "expr")
            tok(of: "semi")
        }}
        atom-expr {{
            alt {{ tok(of: "ident") }}
            alt {{ tok(of: "number") }}
        }}
    }}

    pratt(expr) {{
        primary: "atom-expr"
        op(binding: 2, assoc: "left") {{ of: "+" }}
        op(binding: 3, assoc: "left") {{ of: "*" }}
        group: ["(", ")"]
    }}

    outline {{
        decl-rule: "decl"
        name-field: "name"
        params-field: "params"
    }}
}}
"#
    )
}

/// Returns a clean sample source snippet matching `starter_grammar_source`.
pub fn starter_sample_source() -> String {
    r#"// Starter sample for auto-parser
fn alpha(x, y) {
    let sum = x + y * 2;
}

fn beta() {
    let unit = 1;
}
"#
    .to_string()
}

/// Scaffolds a minimal grammar project (`grammar.at`, `samples/hello.src`, `README.md`).
pub fn init_project(dir: &Path, grammar_name: Option<&str>, force: bool) -> Result<InitReport> {
    let resolved_name = resolve_grammar_name(dir, grammar_name)?;
    fs::create_dir_all(dir).map_err(|e| CoreError::io(dir.display().to_string(), e))?;

    let grammar_file = dir.join("grammar.at");
    let samples_dir = dir.join("samples");
    let sample_file = samples_dir.join("hello.src");
    let corpus_dir = dir.join("corpus");
    let corpus_file = corpus_dir.join("basic.txt");
    let readme_file = dir.join("README.md");

    if !force && grammar_file.exists() {
        return Err(CoreError::InvalidInput(format!(
            "`{}` already exists (pass `--force` to overwrite)",
            grammar_file.display()
        )));
    }

    fs::create_dir_all(&samples_dir)
        .map_err(|e| CoreError::io(samples_dir.display().to_string(), e))?;
    fs::create_dir_all(&corpus_dir)
        .map_err(|e| CoreError::io(corpus_dir.display().to_string(), e))?;
    fs::write(&grammar_file, starter_grammar_source(&resolved_name))
        .map_err(|e| CoreError::io(grammar_file.display().to_string(), e))?;
    fs::write(&sample_file, starter_sample_source())
        .map_err(|e| CoreError::io(sample_file.display().to_string(), e))?;
    let corpus_seed = "=== basic decls ===\nfn id(x) { let out = x + 1; }\n---\n(program\n  (decl\n    (fn-decl\n      kw: (fn)\n      name: (ident)\n      (lparen)\n      params: (param-list\n        (ident))\n      (rparen)\n      (block\n        (lbrace)\n        (decl\n          (let-decl\n            kw: (let)\n            name: (ident)\n            (eq)\n            (plus\n              (atom-expr\n                (ident))\n              (plus)\n              (atom-expr\n                (number)))\n            (semi)))\n        (rbrace)))))\n=== outline\nid(x)\n";
    fs::write(&corpus_file, corpus_seed)
        .map_err(|e| CoreError::io(corpus_file.display().to_string(), e))?;

    let readme = format!(
        "# {resolved_name}\n\n\
        Generated by `auto-parser init`.\n\n\
        ## Quickstart\n\n\
        ```sh\n\
        auto-parser check grammar.at\n\
        auto-parser compile grammar.at -o {resolved_name}.apg\n\
        auto-parser parse --apg {resolved_name}.apg samples/hello.src --verify-lossless\n\
        auto-parser outline --apg {resolved_name}.apg samples/hello.src\n\
        ```\n"
    );
    fs::write(&readme_file, readme)
        .map_err(|e| CoreError::io(readme_file.display().to_string(), e))?;

    Ok(InitReport {
        grammar_name: resolved_name,
        directory: dir.to_path_buf(),
        grammar_file,
        sample_file,
        corpus_file,
        readme_file,
    })
}

fn resolve_grammar_name(dir: &Path, explicit: Option<&str>) -> Result<String> {
    let raw = match explicit {
        Some(name) => name.to_string(),
        None => dir
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty() && *s != ".")
            .unwrap_or("demo")
            .to_string(),
    };
    let clean: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        return Err(CoreError::InvalidInput(
            "grammar name cannot be empty".into(),
        ));
    }
    Ok(clean)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus::discover_and_run_corpus;

    #[test]
    fn scaffold_project_passes_corpus_runner_out_of_the_box() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "auto_parser_scaffold_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_dir);
        init_project(&tmp_dir, Some("demo"), false).expect("init_project");
        let summary = discover_and_run_corpus(&tmp_dir, None, None, None, None, false)
            .expect("run starter corpus");
        assert_eq!(summary.failed, 0);
        assert_eq!(summary.passed, 1);
        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
