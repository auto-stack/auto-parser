use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicBool;

use auto_ape::{
    sideload_apepkg, Category, ExtensionRegistry, FoldingProvider, FoldingRequest,
    OutlineProvider, PackageStore, ViewportSyntaxProvider, ViewportSyntaxRequest, FOLDING_POINT,
    OUTLINE_POINT, SYNTAX_V2_POINT,
};
use auto_parser_core::inspect_apepkg_file;
use serde_json::Value;
use tempfile::TempDir;

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_auto-parser")
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn run_cli(args: &[&str]) -> std::process::Output {
    Command::new(bin_path())
        .args(args)
        .output()
        .expect("failed to execute auto-parser binary")
}

#[test]
fn p008_v01_autodown_host_v2_pack_verify_and_multilevel_outline() {
    let tmp = TempDir::new().unwrap();
    let root = repo_root();
    let pkg_path = tmp.path().join("autodown.apepkg");
    let store_root = tmp.path().join("store");

    // Pack `grammars/autodown` explicitly targeting host `autodown`.
    let out = run_cli(&[
        "pack",
        root.join("grammars/autodown").to_str().unwrap(),
        "--host",
        "autodown",
        "-o",
        pkg_path.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        out.status.success(),
        "pack autodown failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let report = inspect_apepkg_file(&pkg_path).unwrap();
    assert_eq!(report.host.as_deref(), Some("autodown"));
    assert!(report.contributions.iter().any(|c| c.point == OUTLINE_POINT));
    assert!(report.contributions.iter().any(|c| c.point == SYNTAX_V2_POINT));
    assert!(report.contributions.iter().any(|c| c.point == FOLDING_POINT));

    let store = PackageStore::for_host(&store_root, "autodown").unwrap();
    let reg = ExtensionRegistry::autodown_default();
    let cat = sideload_apepkg(&store, 0, &pkg_path, |pkg, _bytes| {
        reg.verify_package("autodown", pkg)
    })
    .unwrap();

    // Multi-level headings extract at levels 1..=4 with stripped titles.
    let (pkg, outline_c, _) = cat
        .select_contribution(OUTLINE_POINT, ".ad")
        .unwrap()
        .expect("expected editor.outline/v1 contribution");
    let outline_bytes = store.read_contribution_payload(pkg, &outline_c).unwrap();
    let outline_prov = OutlineProvider::prepare(outline_c.payload, &outline_bytes).unwrap();
    let doc = "# Top\n## Mid\n### Sub\n#### Leaf\n";
    let items = outline_prov.outline(doc).unwrap();
    assert_eq!(items.len(), 4);
    assert_eq!(
        items.iter().map(|i| (i.level, i.title.as_str())).collect::<Vec<_>>(),
        vec![(1, "Top"), (2, "Mid"), (3, "Sub"), (4, "Leaf")]
    );

    // Non-trivia `# ` headings must NOT be misclassified as `Category::Comment` in syntax_v2.
    let (pkg_s, syn_c, _) = cat
        .select_contribution(SYNTAX_V2_POINT, ".ad")
        .unwrap()
        .expect("expected editor.syntax/v2 contribution");
    let syn_bytes = store.read_contribution_payload(pkg_s, &syn_c).unwrap();
    let syn_prov = ViewportSyntaxProvider::prepare(syn_c.payload, &syn_bytes).unwrap();
    let resp = syn_prov
        .highlight_viewport_with_cancel(
            &ViewportSyntaxRequest {
                document_revision: 1,
                language: "autodown".into(),
                start_line: 0,
                text: "# Top\n## Sub\n".into(),
                carry_state: None,
            },
            &AtomicBool::new(false),
        )
        .unwrap();
    assert!(
        !resp.tokens.iter().any(|t| t.category == Category::Comment),
        "autodown `# Heading` misclassified as comment: {:?}",
        resp.tokens
    );
}

#[test]
fn p008_v02_autoedit_all_9_packs_syntax_folding_outline_and_sql_ignore_case() {
    let tmp = TempDir::new().unwrap();
    let root = repo_root();
    let dist_dir = tmp.path().join("dist");
    let store_root = tmp.path().join("autoedit-store");

    let pack_out = run_cli(&[
        "pack-all",
        root.join("grammars").to_str().unwrap(),
        "-o",
        dist_dir.to_str().unwrap(),
        "--host",
        "autoedit",
        "--json",
    ]);
    assert!(
        pack_out.status.success(),
        "pack-all failed: {}",
        String::from_utf8_lossy(&pack_out.stderr)
    );
    let manifest: Value = serde_json::from_slice(&pack_out.stdout).unwrap();
    assert_eq!(manifest["package_count"], 20);

    let store = PackageStore::for_host(&store_root, "autoedit").unwrap();
    let reg = ExtensionRegistry::autoedit_default();
    let mut rev = 0u64;
    for pkg_meta in manifest["packages"].as_array().unwrap() {
        let pkg_file = dist_dir.join(pkg_meta["file"].as_str().unwrap());
        let cat = sideload_apepkg(&store, rev, &pkg_file, |pkg, _bytes| {
            reg.verify_package("autoedit", pkg)
        })
        .unwrap();
        rev = cat.revision();
    }
    let catalog = store.catalog().unwrap();

    // 1. SQL viewport highlighting must handle lowercase/mixed-case keywords via `ignore_case`.
    let (sql_pkg, sql_syn, _) = catalog
        .select_contribution(SYNTAX_V2_POINT, ".sql")
        .unwrap()
        .unwrap();
    let sql_bytes = store.read_contribution_payload(sql_pkg, &sql_syn).unwrap();
    let sql_prov = ViewportSyntaxProvider::prepare(sql_syn.payload, &sql_bytes).unwrap();
    let sql_text = "select name From users where id = 1;\nSELECT 2;\n";
    let sql_resp = sql_prov
        .highlight_viewport_with_cancel(
            &ViewportSyntaxRequest {
                document_revision: 1,
                language: "sql".into(),
                start_line: 0,
                text: sql_text.into(),
                carry_state: None,
            },
            &AtomicBool::new(false),
        )
        .unwrap();
    let kw_words: Vec<&str> = sql_resp
        .tokens
        .iter()
        .filter(|t| t.category == Category::Keyword)
        .map(|t| &sql_text[t.start..t.end])
        .collect();
    assert_eq!(kw_words, vec!["select", "From", "where", "SELECT"]);

    // 2. Indent-sensitive grammars (`pymini`, `yaml`) produce non-empty IndentBlock folds.
    for (suffix, sample_rel) in [
        (".py", "grammars/pymini/samples/sample.py"),
        (".yaml", "grammars/yaml/samples/sample.yaml"),
    ] {
        let sample = fs::read_to_string(root.join(sample_rel)).unwrap();
        let (pkg, fld_c, _) = catalog
            .select_contribution(FOLDING_POINT, suffix)
            .unwrap()
            .unwrap();
        let bytes = store.read_contribution_payload(pkg, &fld_c).unwrap();
        let prov = FoldingProvider::prepare(fld_c.payload, &bytes).unwrap();
        let total_lines = sample.lines().count();
        let resp = prov
            .fold_with_cancel(
                &FoldingRequest {
                    document_revision: 1,
                    language: suffix.into(),
                    start_line: 0,
                    total_lines,
                    text: sample,
                },
                &AtomicBool::new(false),
            )
            .unwrap();
        assert!(
            !resp.ranges.is_empty(),
            "expected non-empty IndentBlock folds for {suffix}"
        );
    }

    // 3. HTML folds `<style>...</style>` and `<script>...</script>`.
    let html_sample = fs::read_to_string(root.join("grammars/html/samples/sample.html")).unwrap();
    let (html_pkg, html_fld, _) = catalog
        .select_contribution(FOLDING_POINT, ".html")
        .unwrap()
        .unwrap();
    let html_bytes = store.read_contribution_payload(html_pkg, &html_fld).unwrap();
    let html_prov = FoldingProvider::prepare(html_fld.payload, &html_bytes).unwrap();
    let html_fold = html_prov
        .fold_with_cancel(
            &FoldingRequest {
                document_revision: 1,
                language: "html".into(),
                start_line: 0,
                total_lines: html_sample.lines().count(),
                text: html_sample,
            },
            &AtomicBool::new(false),
        )
        .unwrap();
    assert!(
        html_fold.ranges.len() >= 2,
        "expected <style> and <script> fold ranges in html, got {:?}",
        html_fold.ranges
    );

    // 4. Outlines work across autodown, toml, tsmini, pymini, sql.
    for (suffix, sample_rel) in [
        (".ad", "grammars/autodown/samples/sample.md"),
        (".md", "grammars/markdown/samples/sample.md"),
        (".toml", "grammars/toml/samples/sample.toml"),
        (".ts", "grammars/tsmini/samples/sample.ts"),
        (".py", "grammars/pymini/samples/sample.py"),
        (".sql", "grammars/sql/samples/sample.sql"),
    ] {
        let sample = fs::read_to_string(root.join(sample_rel)).unwrap();
        let (pkg, out_c, _) = catalog
            .select_contribution(OUTLINE_POINT, suffix)
            .unwrap()
            .unwrap();
        let bytes = store.read_contribution_payload(pkg, &out_c).unwrap();
        let prov = OutlineProvider::prepare(out_c.payload, &bytes).unwrap();
        let items = prov.outline(&sample).unwrap();
        assert!(
            !items.is_empty(),
            "expected non-empty outline items for {suffix} ({sample_rel})"
        );
    }
}
