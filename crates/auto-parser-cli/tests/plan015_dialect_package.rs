use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use auto_ape::pkg::{read_apepkg, write_apepkg};
use auto_ape::store::{pack_apepkg, sign_apepkg};
use auto_ape::trust::KeyPairFile;
use auto_ape::{
    parse_compiler_dialect_manifest, sha256_hex, CompilerDialectManifest, Error as ApeError,
    COMPILER_DIALECT_POINT, COMPILER_DIALECT_SCHEMA, SYNTAX_V2_POINT,
};
use auto_parser_core::{compile_grammar, inspect_apepkg_file, ApdArtifact, ApgArtifact, ParserSession};
use auto_parser_dialect::{
    codegen_from_files, compile_dialect, compile_dialect_to_apd, project_cst_to_ast, CodegenLang,
    DialectPluginHost,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_auto-parser"))
}

fn file_sha256(path: &Path) -> String {
    let bytes = fs::read(path).expect("read file for sha256");
    sha256_hex(&bytes)
}

fn write_mini_cte_pack(
    dir: &Path,
    version: &str,
    plugin_return_expr: &str,
    with_highlights: bool,
) {
    let root = repo_root();
    fs::create_dir_all(dir).expect("create pack dir");
    fs::copy(root.join("dialects/mini-cte/grammar.at"), dir.join("grammar.at")).expect("grammar");
    fs::copy(root.join("dialects/mini-cte/dialect.at"), dir.join("dialect.at")).expect("dialect");
    let plugin_src = format!(
        "fn lower_dialect(input str) Str {{\n    let out str = \"fn main() int {{ return {plugin_return_expr} }}\"\n    return out.clone()\n}}\n"
    );
    fs::write(dir.join("plugin_src.at"), plugin_src).expect("plugin_src");
    if with_highlights {
        fs::write(
            dir.join("highlights.at"),
            "highlights(version: 1) {\n  token(of: \"kw-calc\", capture: \"keyword\")\n  token(of: \"number\", capture: \"number\")\n  token(of: \"line-comment\", capture: \"comment\")\n}\n",
        )
        .expect("highlights");
    }
    let pack_at = format!(
        "pack(\n  id: \"acme.mini-cte\"\n  version: \"{version}\"\n  language: \"minicte\"\n  suffixes: [\".mcte\"]\n  host: \"automan\"\n  host-api: \"1.0.0\"\n  publisher: \"acme\"\n)\n"
    );
    fs::write(dir.join("pack.at"), pack_at).expect("pack.at");
}

fn cli_pack_signed(pack_dir: &Path, out_pkg: &Path, key_path: &Path) {
    let out = Command::new(bin_path())
        .args([
            "pack",
            pack_dir.to_str().unwrap(),
            "-o",
            out_pkg.to_str().unwrap(),
            "--sign-key",
            key_path.to_str().unwrap(),
            "--publisher",
            "acme",
            "--json",
        ])
        .output()
        .expect("run auto-parser pack");
    assert!(
        out.status.success(),
        "pack failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn p015_v01_v02_pack_sign_inspect_and_tamper_matrix() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let kp = KeyPairFile::generate("k-test-1").expect("keygen");
    let key_path = tmp.path().join("acme-key.json");
    kp.save(&key_path).expect("save key");

    let pack_dir = tmp.path().join("pack-v1");
    write_mini_cte_pack(&pack_dir, "0.1.0", "42", true);
    let pkg_path = tmp.path().join("mini-cte-0.1.0.apepkg");
    cli_pack_signed(&pack_dir, &pkg_path, &key_path);

    // Inspect composite package via CLI --json
    let insp = Command::new(bin_path())
        .args(["inspect-pkg", pkg_path.to_str().unwrap(), "--json"])
        .output()
        .expect("inspect-pkg");
    assert!(
        insp.status.success(),
        "inspect-pkg failed: {}",
        String::from_utf8_lossy(&insp.stderr)
    );
    let val: serde_json::Value = serde_json::from_slice(&insp.stdout).expect("json");
    assert_eq!(val["signed"], true);
    assert_eq!(val["dialect_info"]["grammar_binding_ok"], true);
    assert_eq!(val["dialect_info"]["has_lower_abc"], true);
    let points: Vec<&str> = val["contributions"]
        .as_array()
        .expect("contribs")
        .iter()
        .filter_map(|c| c["point"].as_str())
        .collect();
    assert!(points.contains(&SYNTAX_V2_POINT));
    assert!(points.contains(&COMPILER_DIALECT_POINT));

    // 1. Flip 1 byte in each embedded asset independently -> all rejected.
    for target_entry in ["grammar.apg", "dialect.apd", "lower.abc"] {
        let tampered = tmp.path().join(format!("tampered-{target_entry}.apepkg"));
        let mut entries = read_apepkg(&pkg_path).expect("read");
        entries.get_mut(target_entry).expect("entry")[0] ^= 0xff;
        write_apepkg(&entries, &tampered).expect("write");
        assert!(
            inspect_apepkg_file(&tampered).is_err(),
            "flipping 1 byte in `{target_entry}` must fail inspect"
        );
    }

    // 2. Validly signed package whose dialect.apd binds to a DIFFERENT grammar_id -> rejected.
    let other_g_src = r#"grammar(name: "other", revision: 1, newline: false) { tokens { ws(trivia: true) { charset: " " } kw { literal: "x" } } rules { program { tok(of: "kw") } } }"#;
    let other_g = compile_grammar(other_g_src, None).expect("other grammar");
    let root = repo_root();
    let base_entries = read_apepkg(&pkg_path).expect("read valid pkg");
    let apg_art = ApgArtifact::decode(base_entries.get("grammar.apg").unwrap()).expect("apg");
    let d_src = fs::read_to_string(root.join("dialects/mini-cte/dialect.at")).expect("dialect");
    let swapped_apd = ApdArtifact::new(
        2,
        other_g.grammar_id().to_string(),
        "mini-cte-1",
        "auto",
        &d_src,
        true,
    )
    .expect("swapped apd")
    .encode()
    .expect("encode swapped");
    let apg_bytes = base_entries.get("grammar.apg").unwrap().clone();
    let abc_bytes = base_entries.get("lower.abc").unwrap().clone();
    let swap_dir = tmp.path().join("swap-stage");
    fs::create_dir_all(&swap_dir).unwrap();
    fs::write(swap_dir.join("grammar.apg"), &apg_bytes).unwrap();
    fs::write(swap_dir.join("dialect.apd"), &swapped_apd).unwrap();
    fs::write(swap_dir.join("lower.abc"), &abc_bytes).unwrap();
    let swap_manifest = CompilerDialectManifest {
        schema: COMPILER_DIALECT_SCHEMA.to_string(),
        dialect_id: "mini-cte-1".to_string(),
        grammar_id: apg_art.program.grammar_id().to_string(),
        grammar_entry: "grammar.apg".to_string(),
        grammar_sha256: sha256_hex(&apg_bytes),
        grammar_blake3: blake3::hash(&apg_bytes).to_hex().to_string(),
        apd_entry: "dialect.apd".to_string(),
        apd_sha256: sha256_hex(&swapped_apd),
        apd_blake3: blake3::hash(&swapped_apd).to_hex().to_string(),
        lower_abc_entry: Some("lower.abc".to_string()),
        lower_abc_sha256: Some(sha256_hex(&abc_bytes)),
        lower_abc_blake3: Some(blake3::hash(&abc_bytes).to_hex().to_string()),
        cte_budget: BTreeMap::new(),
    };
    fs::write(
        swap_dir.join("dialect_manifest.json"),
        serde_json::to_vec_pretty(&swap_manifest).unwrap(),
    )
    .unwrap();
    let swap_pac = swap_dir.join("pac.at");
    fs::write(
        &swap_pac,
        "{ schema: \"ape.plugin/v2\"\n  id: \"acme.swap\"\n  version: \"0.1.0\"\n  host: \"automan\"\n  contributes: [{ id: \"d\", point: \"compiler.dialect/v1\", language: \"swap\", suffixes: [\".swp\"], payload: \"resource\", file: \"dialect_manifest.json\" }]\n}\n",
    )
    .unwrap();
    let swap_pkg = tmp.path().join("swapped.apepkg");
    pack_apepkg(&swap_pac, &swap_dir, &swap_pkg).expect("outer pack succeeds");
    sign_apepkg(&kp, "acme", &swap_pkg).expect("validly signed");
    let swap_err = inspect_apepkg_file(&swap_pkg).expect_err("grammar_id swap must fail");
    assert!(
        swap_err.to_string().contains("grammar_id mismatch"),
        "expected grammar_id mismatch, got {swap_err}"
    );

    // 3. Truncated APD1 rejected cleanly
    assert!(ApdArtifact::decode(&swapped_apd[..12]).is_err());

    // 4. Over-privileged manifest rejected with Error::Permission
    let priv_dir = tmp.path().join("priv-stage");
    fs::create_dir_all(&priv_dir).unwrap();
    fs::write(
        priv_dir.join("pac.at"),
        "{ schema: \"ape.plugin/v2\"\n  id: \"acme.evil\"\n  version: \"0.1.0\"\n  host: \"automan\"\n  permissions: [\"net.http:https://example.com\"]\n  contributes: [{ id: \"d\", point: \"compiler.dialect/v1\", language: \"evil\", suffixes: [\".evil\"], payload: \"resource\", file: \"dialect_manifest.json\" }]\n}\n",
    )
    .unwrap();
    fs::write(priv_dir.join("dialect_manifest.json"), b"{}").unwrap();
    assert!(matches!(
        pack_apepkg(&priv_dir.join("pac.at"), &priv_dir, &tmp.path().join("evil.apepkg")),
        Err(ApeError::Permission(_))
    ));
    assert!(parse_compiler_dialect_manifest(b"{}").is_err());
}

#[test]
fn p015_v03_real_host_sideload_v1_v2_hot_upgrade_and_av_a2r() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let exe_before = file_sha256(&bin_path());

    let kp = KeyPairFile::generate("k-host-1").expect("keygen");
    let key_path = tmp.path().join("acme-key.json");
    kp.save(&key_path).expect("save key");

    let v1_dir = tmp.path().join("pack-v1");
    let v2_dir = tmp.path().join("pack-v2");
    write_mini_cte_pack(&v1_dir, "0.1.0", "42", true);
    write_mini_cte_pack(&v2_dir, "0.2.0", "99", true);
    let v1_pkg = tmp.path().join("mini-cte-0.1.0.apepkg");
    let v2_pkg = tmp.path().join("mini-cte-0.2.0.apepkg");
    cli_pack_signed(&v1_dir, &v1_pkg, &key_path);
    cli_pack_signed(&v2_dir, &v2_pkg, &key_path);

    let store_root = tmp.path().join("host-store");
    let mut host = DialectPluginHost::open(&store_root, "automan").expect("open host");
    host.store()
        .update_trust(|t| {
            t.require_signed = true;
            t.add_publisher_key("acme", "k-host-1", kp.public_key_hex.clone())?;
            Ok(())
        })
        .expect("trust key");

    // Sideload v1: lazy activation means cache stays empty on install.
    host.sideload_apepkg(&v1_pkg).expect("sideload v1");
    assert_eq!(host.cached_generation_count(), 0);

    let sample = "calc ans = 7;\n";
    let h1 = host.acquire_generation(".mcte").expect("acquire v1");
    let r1_cold = host.compile_and_run_av(&h1, sample).expect("run v1 cold");
    assert!(!r1_cold.cache_hit);
    assert_eq!(r1_cold.av_return, 42);
    assert_eq!(r1_cold.key.version, "0.1.0");

    let r1_warm = host.compile_and_run_av(&h1, sample).expect("run v1 warm");
    assert!(r1_warm.cache_hit);
    assert_eq!(r1_warm.av_return, 42);

    // Emit A2R Rust and run natively via rustc -> AV == A2R == 42
    let rust_out_v1 = tmp.path().join("rust-v1");
    let emit_v1 = host
        .compile_and_emit_rust(&h1, sample, &rust_out_v1)
        .expect("emit rust v1");
    assert!(!emit_v1.files.is_empty());
    let main_rs_v1 = PathBuf::from(
        emit_v1
            .files
            .iter()
            .find(|f| f.path.ends_with("main.rs") || f.path.ends_with(".rs"))
            .expect("emitted .rs file")
            .path
            .as_str(),
    );
    let bin_v1 = tmp.path().join("bin_v1.exe");
    let rc1 = Command::new("rustc")
        .args([
            "--edition=2021",
            main_rs_v1.to_str().unwrap(),
            "-o",
            bin_v1.to_str().unwrap(),
        ])
        .status()
        .expect("rustc v1");
    assert!(rc1.success(), "rustc failed on A2R v1");
    let run_v1 = Command::new(&bin_v1).output().expect("exec bin_v1");
    assert!(run_v1.status.success(), "bin_v1 failed: {}", String::from_utf8_lossy(&run_v1.stderr));
    let out_v1 = String::from_utf8_lossy(&run_v1.stdout).trim().to_string();
    assert_eq!(out_v1, "value:42", "A2R v1 stdout must equal value:42 (code={:?})", run_v1.status.code());

    // Hot-upgrade to v2 without rebuilding host binary.
    host.sideload_apepkg(&v2_pkg).expect("sideload v2");
    let h2 = host.acquire_generation(".mcte").expect("acquire v2");
    assert_eq!(h2.key().version, "0.2.0");
    let r2 = host.compile_and_run_av(&h2, sample).expect("run v2");
    assert!(!r2.cache_hit, "cache must invalidate on new generation");
    assert_eq!(r2.av_return, 99);

    let rust_out_v2 = tmp.path().join("rust-v2");
    let emit_v2 = host
        .compile_and_emit_rust(&h2, sample, &rust_out_v2)
        .expect("emit rust v2");
    let main_rs_v2 = PathBuf::from(
        emit_v2
            .files
            .iter()
            .find(|f| f.path.ends_with("main.rs") || f.path.ends_with(".rs"))
            .expect("emitted .rs file")
            .path
            .as_str(),
    );
    let bin_v2 = tmp.path().join("bin_v2.exe");
    let rc2 = Command::new("rustc")
        .args([
            "--edition=2021",
            main_rs_v2.to_str().unwrap(),
            "-o",
            bin_v2.to_str().unwrap(),
        ])
        .status()
        .expect("rustc v2");
    assert!(rc2.success(), "rustc failed on A2R v2");
    let run_v2 = Command::new(&bin_v2).output().expect("exec bin_v2");
    assert!(run_v2.status.success(), "bin_v2 failed: {}", String::from_utf8_lossy(&run_v2.stderr));
    let out_v2 = String::from_utf8_lossy(&run_v2.stdout).trim().to_string();
    assert_eq!(out_v2, "value:99", "A2R v2 stdout must equal value:99 (code={:?})", run_v2.status.code());

    // Frozen host binary SHA-256 must be completely unchanged.
    assert_eq!(file_sha256(&bin_path()), exe_before);
}

#[test]
fn p015_v04_bad_candidate_rollback_inflight_pin_and_restart() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let kp = KeyPairFile::generate("k-rb-1").expect("keygen");
    let key_path = tmp.path().join("acme-key.json");
    kp.save(&key_path).expect("save key");

    let v1_dir = tmp.path().join("v1");
    let v2_dir = tmp.path().join("v2");
    let bad_hir_dir = tmp.path().join("v2-bad-hir");
    write_mini_cte_pack(&v1_dir, "0.1.0", "42", true);
    write_mini_cte_pack(&v2_dir, "0.2.0", "99", true);
    write_mini_cte_pack(&bad_hir_dir, "0.2.1", "\\\"not-an-int\\\"", true);

    let v1_pkg = tmp.path().join("v1.apepkg");
    let v2_pkg = tmp.path().join("v2.apepkg");
    let bad_hir_pkg = tmp.path().join("v2-bad-hir.apepkg");
    cli_pack_signed(&v1_dir, &v1_pkg, &key_path);
    cli_pack_signed(&v2_dir, &v2_pkg, &key_path);
    cli_pack_signed(&bad_hir_dir, &bad_hir_pkg, &key_path);

    let store_root = tmp.path().join("store");
    let mut host = DialectPluginHost::open(&store_root, "automan").expect("open");
    host.store()
        .update_trust(|t| {
            t.require_signed = true;
            t.add_publisher_key("acme", "k-rb-1", kp.public_key_hex.clone())?;
            Ok(())
        })
        .expect("trust");

    let cat1 = host.install_apepkg(0, &v1_pkg).expect("install v1");
    let rev1 = cat1.revision();
    let pinned_v1 = host.acquire_generation(".mcte").expect("pin v1");
    let sample = "calc ans = 1;\n";
    assert_eq!(host.compile_and_run_av(&pinned_v1, sample).unwrap().av_return, 42);

    // 1. Corrupt lower.abc in v2 candidate -> rejected, v1 stays intact
    let corrupt_v2 = tmp.path().join("v2-corrupt.apepkg");
    let mut entries = read_apepkg(&v2_pkg).unwrap();
    entries.get_mut("lower.abc").unwrap()[0] ^= 0xaa;
    write_apepkg(&entries, &corrupt_v2).unwrap();
    assert!(host.update_apepkg(rev1, &corrupt_v2).is_err());
    assert_eq!(host.store().catalog().unwrap().revision(), rev1);

    // 2. Stale expected revision -> rejected
    assert!(host.update_apepkg(0, &v2_pkg).is_err());
    assert_eq!(host.store().catalog().unwrap().revision(), rev1);

    // 3. Untrusted key -> rejected
    let evil_kp = KeyPairFile::generate("evil-key").unwrap();
    let evil_key_path = tmp.path().join("evil-key.json");
    evil_kp.save(&evil_key_path).unwrap();
    let evil_v2 = tmp.path().join("v2-evil.apepkg");
    cli_pack_signed(&v2_dir, &evil_v2, &evil_key_path);
    assert!(host.update_apepkg(rev1, &evil_v2).is_err());
    assert_eq!(host.store().catalog().unwrap().revision(), rev1);

    // 4. Valid v2 update while pinned_v1 handle is still alive
    let cat2 = host.update_apepkg(rev1, &v2_pkg).expect("update v2");
    assert_eq!(cat2.active_version("acme.mini-cte"), Some("0.2.0"));
    assert_eq!(host.compile_and_run_av(&pinned_v1, sample).unwrap().av_return, 42);
    let h2 = host.acquire_generation(".mcte").expect("acquire v2");
    assert_eq!(host.compile_and_run_av(&h2, sample).unwrap().av_return, 99);

    // 5. Bad HIR candidate rejected by ACE unique verify with source diagnostic
    let cat_bad = host.update_apepkg(cat2.revision(), &bad_hir_pkg).expect("install bad-hir plugin");
    let h_bad = host.acquire_generation(".mcte").expect("acquire bad-hir");
    let verify_err = host
        .compile_and_run_av(&h_bad, sample)
        .expect_err("invalid HIR type must be rejected by ACE verify");
    assert!(
        !verify_err.diagnostics().is_empty(),
        "ACE verify error must carry diagnostic: {verify_err:?}"
    );

    // Roll back to v2 and simulate restart after deleting original .apepkg files
    let cat_rb = host.rollback(cat_bad.revision(), "acme.mini-cte").expect("rollback to v2");
    assert_eq!(cat_rb.active_version("acme.mini-cte"), Some("0.2.0"));
    drop(host);
    fs::remove_file(&v1_pkg).unwrap();
    fs::remove_file(&v2_pkg).unwrap();
    fs::remove_file(&bad_hir_pkg).unwrap();

    let mut restarted = DialectPluginHost::open(&store_root, "automan").expect("reopen");
    let h_after = restarted.acquire_generation(".mcte").expect("acquire after restart");
    assert_eq!(h_after.key().version, "0.2.0");
    assert_eq!(restarted.compile_and_run_av(&h_after, sample).unwrap().av_return, 99);

    // Uninstall cleans blobs
    let cat_un = restarted.uninstall(cat_rb.revision(), "acme.mini-cte").expect("uninstall");
    assert_eq!(cat_un.active_version("acme.mini-cte"), None);
    let left_blobs = fs::read_dir(&store_root)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".blob"))
        .count();
    assert_eq!(left_blobs, 0);
}

#[test]
fn p015_v05_static_promotion_parity_and_editor_compat() {
    let root = repo_root();
    let tmp = tempfile::tempdir().expect("tempdir");

    // 1. Static promotion via PLAN-014 codegen matches runtime projector on the same grammar+dialect.
    let g_path = root.join("dialects/auto-mini/grammar.at");
    let d_path = root.join("dialects/auto-mini/dialect.at");
    let g_src = fs::read_to_string(&g_path).unwrap();
    let d_src = fs::read_to_string(&d_path).unwrap();
    let g = compile_grammar(&g_src, None).unwrap();
    let d = compile_dialect(&d_src, &g).unwrap();
    let apd = compile_dialect_to_apd(&g, &d_src, "auto-mini", false).unwrap();
    let apd_decoded = ApdArtifact::decode(&apd.encode().unwrap()).unwrap();
    let d_from_apd = compile_dialect(&apd_decoded.dialect_source, &g).unwrap();

    let sample = "fn main() -> int { return 7 + 3; }\n";
    let sess = ParserSession::new(g, sample).unwrap();
    let ast_rt = project_cst_to_ast(&sess, sample, &d).unwrap();
    let ast_apd = project_cst_to_ast(&sess, sample, &d_from_apd).unwrap();
    assert_eq!(format!("{ast_rt:?}"), format!("{ast_apd:?}"));

    let out_rs = tmp.path().join("promoted_auto_mini.rs");
    let rep = codegen_from_files(&g_path, &[], None, &d_path, CodegenLang::Rust, &out_rs, false)
        .expect("static promotion codegen");
    assert!(rep.bytes > 0);

    // 2. Standard editor-only grammar pack (without dialect.at) remains unchanged.
    let json_pkg = tmp.path().join("json.apepkg");
    let out = Command::new(bin_path())
        .args([
            "pack",
            root.join("grammars/json").to_str().unwrap(),
            "-o",
            json_pkg.to_str().unwrap(),
        ])
        .output()
        .expect("pack json");
    assert!(out.status.success(), "editor-only pack failed: {}", String::from_utf8_lossy(&out.stderr));
    let info = inspect_apepkg_file(&json_pkg).expect("inspect json");
    assert!(info.dialect_info.is_none());
}
