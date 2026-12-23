//! PLAN-021 T-05 / V-04: M5 clean-consumer rebuild, mismatch detection,
//! and real APG1 -> APG2 (with `OVM1` overlay manifest) plugin load, update,
//! bad-pack rejection (preserving the old active generation), and rollback.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use auto_ape::pkg::{read_apepkg, write_apepkg};
use auto_ape::store::{pack_apepkg, sign_apepkg};
use auto_ape::trust::KeyPairFile;
use auto_ape::{sha256_hex, CompilerDialectManifest, COMPILER_DIALECT_SCHEMA};
use auto_parser_core::{
    ApdArtifact, ApgArtifact, APG_CONTAINER_VERSION, APG_CONTAINER_VERSION_V2,
};
use auto_parser_dialect::{
    compile_aace_frontend_modules_on_av, generate_aace_frontend, run_aace_frontend_on_av,
    AaceFrontendBundle, DialectPluginHost, AACE_DOMAIN_MAP_SCHEMA, AACE_FILE_AST,
    AACE_FILE_PARSER, AACE_FILE_RT, AACE_FRONTEND_CONTRACT_VERSION, AACE_FRONTEND_FILES,
};
use serde_json::Value;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn auto_lang_root() -> PathBuf {
    repo_root()
        .parent()
        .expect("group dir")
        .join("auto-lang")
}

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_auto-parser"))
}

fn run_bin(bin: &Path, cwd: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(bin)
        .current_dir(cwd)
        .args(args)
        .output()
        .expect("spawn standalone auto-parser");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn run_pack_signed(bin: &Path, pack_dir: &Path, overlay: Option<&Path>, out_pkg: &Path, key: &Path) {
    let mut args = vec![
        "pack".to_string(),
        pack_dir.to_str().unwrap().to_string(),
        "-o".to_string(),
        out_pkg.to_str().unwrap().to_string(),
        "--sign-key".to_string(),
        key.to_str().unwrap().to_string(),
        "--publisher".to_string(),
        "acme".to_string(),
        "--json".to_string(),
    ];
    if let Some(ov) = overlay {
        args.push("--overlay".to_string());
        args.push(ov.to_str().unwrap().to_string());
    }
    let out = Command::new(bin)
        .args(&args)
        .output()
        .expect("run auto-parser pack");
    assert!(
        out.status.success(),
        "pack failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write_mini_base_pack(
    dir: &Path,
    version: &str,
    grammar_name: &str,
    rule: &str,
    return_value: &str,
    unwrap_slot: bool,
) {
    let root = repo_root();
    fs::create_dir_all(dir).expect("create pack dir");
    fs::copy(
        root.join("overlays/mini-base/grammar.at"),
        dir.join("grammar.at"),
    )
    .expect("copy mini-base grammar");
    let slot_unwrap = if unwrap_slot {
        "\n        rule(of: \"top-item\")"
    } else {
        ""
    };
    let dialect_src = format!(
        r#"dialect(
    version: 2,
    grammar: "{grammar_name}",
    profile: "auto",
    entry: "main",
    default-type: "int",
    implicit-var-on-assign: false
) {{
    unwrap {{
        rule(of: "decl"){slot_unwrap}
    }}

    types {{
        map(from: "int", to: "int")
        map(from: "str", to: "str")
    }}

    rules {{
        int-lit(token: "int")
    }}

    domain(id: "mini.base/1", hidden-prefix: "__mb_") {{
        structure {{
            row(rule: "{rule}", role: "decl", name: "name", spelling: "name")
        }}
        desugar(mode: "cte-abc", rule: "{rule}", plugin: "lower.abc", entry: "lower_dialect", max-steps: 100000)
    }}
}}
"#
    );
    fs::write(dir.join("dialect.at"), dialect_src).expect("write dialect.at");
    let plugin_src = format!(
        "fn lower_dialect(input str) Str {{\n    let out str = \"fn main() int {{ return {return_value} }}\"\n    return out.clone()\n}}\n"
    );
    fs::write(dir.join("plugin_src.at"), plugin_src).expect("write plugin_src.at");
    let pack_at = format!(
        "pack(\n  id: \"acme.mini-base\"\n  version: \"{version}\"\n  language: \"minibase\"\n  suffixes: [\".mbase\"]\n  host: \"automan\"\n  host-api: \"1.0.0\"\n  publisher: \"acme\"\n)\n"
    );
    fs::write(dir.join("pack.at"), pack_at).expect("write pack.at");
}

#[test]
fn t05_clean_consumer_rebuild_and_mismatch_rejection() {
    let root = repo_root();
    let lang = auto_lang_root();
    let tmp = tempfile::tempdir().expect("tempdir");

    // 1. Stage a completely isolated consumer workspace + standalone CLI copy outside the repo.
    let bin_dir = tmp.path().join("consumer-bin");
    let consumer_dir = tmp.path().join("consumer-project");
    let inputs_dir = consumer_dir.join("inputs");
    let out_dir = consumer_dir.join("generated");
    fs::create_dir_all(&bin_dir).unwrap();
    fs::create_dir_all(&inputs_dir).unwrap();

    let standalone_name = if cfg!(windows) {
        "auto-parser.exe"
    } else {
        "auto-parser"
    };
    let standalone = bin_dir.join(standalone_name);
    fs::copy(bin_path(), &standalone).expect("copy standalone CLI binary");

    // Confirm standalone tool version prints cleanly.
    let (vrc, vso, vse) = run_bin(&standalone, &consumer_dir, &["--version"]);
    assert_eq!(vrc, 0, "--version failed: {vse}");
    assert!(
        vso.contains(env!("CARGO_PKG_VERSION")),
        "expected version {} in `{vso}`",
        env!("CARGO_PKG_VERSION")
    );

    // Copy real auto-source grammar + auto-config overlay into the clean consumer project.
    let g_path = inputs_dir.join("auto-source.at");
    let ov_cfg = inputs_dir.join("auto-config.at");
    fs::copy(lang.join("grammars/auto-source.at"), &g_path).expect("copy auto-source.at");
    fs::copy(lang.join("grammars/overlays/auto-config.at"), &ov_cfg).expect("copy auto-config.at");

    let roles_path = inputs_dir.join("domain-roles.json");
    let roles_json = format!(
        r#"{{
  "schema": "{AACE_DOMAIN_MAP_SCHEMA}",
  "allowed_roles": ["cfg-pair", "cfg-node"],
  "roles": [
    {{ "rule": "cfg-pair", "role": "cfg-pair" }},
    {{ "rule": "cfg-node", "role": "cfg-node" }}
  ]
}}"#
    );
    fs::write(&roles_path, &roles_json).unwrap();

    // Build cleanly from isolated consumer directory.
    let g_s = g_path.to_str().unwrap();
    let ov_s = ov_cfg.to_str().unwrap();
    let r_s = roles_path.to_str().unwrap();
    let o_s = out_dir.to_str().unwrap();
    let (rc, so, se) = run_bin(
        &standalone,
        &consumer_dir,
        &[
            "codegen",
            "--grammar",
            g_s,
            "--overlay",
            ov_s,
            "--profile",
            "config-document",
            "--domain-map",
            r_s,
            "--target",
            "aace-frontend",
            "-o",
            o_s,
            "--json",
        ],
    );
    assert_eq!(rc, 0, "clean-consumer codegen failed:\nstdout={so}\nstderr={se}");
    let gen: Value = serde_json::from_str(&so).expect("valid JSON envelope");
    assert_eq!(gen["ok"], true);
    assert_eq!(gen["checked"], false);
    assert_eq!(gen["codec_version"], 6);
    assert_eq!(
        gen["overlays"],
        serde_json::json!(["auto-config"]),
        "overlay name must be recorded in report"
    );
    let source_hash = gen["source_hash"].as_str().expect("source_hash").to_string();
    assert_eq!(source_hash.len(), 64);

    // Verify every emitted module exists, is LF-only, and matches its reported SHA-256 & byte count.
    let files = gen["files"].as_array().expect("files array");
    assert_eq!(files.len(), AACE_FRONTEND_FILES.len());
    let mut sum_bytes = 0usize;
    for entry in files {
        let fname = entry["name"].as_str().expect("name");
        let expected_bytes = entry["bytes"].as_u64().expect("bytes") as usize;
        let expected_sha = entry["sha256"].as_str().expect("sha256");
        let raw = fs::read(out_dir.join(fname)).expect("read emitted module");
        assert!(!raw.contains(&b'\r'), "{fname} must be LF-only");
        assert_eq!(raw.len(), expected_bytes, "{fname} byte length mismatch");
        assert_eq!(sha256_hex(&raw), expected_sha, "{fname} sha256 mismatch");
        sum_bytes += raw.len();
    }
    assert_eq!(gen["total_bytes"].as_u64().unwrap() as usize, sum_bytes);

    // Confirm frozen contract & identity fields appear in the generated runtime banner.
    let rt_text = fs::read_to_string(out_dir.join(AACE_FILE_RT)).unwrap();
    assert!(
        rt_text.contains(&format!("contract=aace-frontend/v{AACE_FRONTEND_CONTRACT_VERSION}")),
        "runtime banner missing contract version"
    );
    assert!(
        rt_text.contains("codec=v6"),
        "runtime banner missing codec version"
    );
    assert!(
        rt_text.contains("overlays=[auto-config]"),
        "runtime banner missing overlay list"
    );
    assert!(
        rt_text.contains(&format!("source_hash={source_hash}")),
        "runtime banner missing source_hash"
    );

    // --check --json from clean consumer directory must pass with identical source_hash.
    let (crc, cso, cse) = run_bin(
        &standalone,
        &consumer_dir,
        &[
            "codegen",
            "--grammar",
            g_s,
            "--overlay",
            ov_s,
            "--profile",
            "config-document",
            "--domain-map",
            r_s,
            "--target",
            "aace-frontend",
            "-o",
            o_s,
            "--check",
            "--json",
        ],
    );
    assert_eq!(crc, 0, "clean --check failed:\nstdout={cso}\nstderr={cse}");
    let chk: Value = serde_json::from_str(&cso).expect("valid check JSON");
    assert_eq!(chk["ok"], true);
    assert_eq!(chk["checked"], true);
    assert_eq!(chk["source_hash"].as_str().unwrap(), source_hash);

    // 2. Mismatch detection matrix:
    // (a) Wrong domain-map schema version rejected.
    let bad_schema = inputs_dir.join("bad-schema.json");
    fs::write(
        &bad_schema,
        r#"{ "schema": "aace-domain-roles/99", "roles": [] }"#,
    )
    .unwrap();
    let (rc, _so, se) = run_bin(
        &standalone,
        &consumer_dir,
        &[
            "codegen",
            "--grammar",
            g_s,
            "--overlay",
            ov_s,
            "--profile",
            "config-document",
            "--domain-map",
            bad_schema.to_str().unwrap(),
            "--target",
            "aace-frontend",
            "-o",
            o_s,
            "--check",
        ],
    );
    assert_ne!(rc, 0, "wrong domain-map schema must fail");
    assert!(
        se.contains("aace-domain-roles/99") || se.contains("schema"),
        "unexpected schema error: {se}"
    );

    // (b) Missing overlay fails --check with drift without modifying files.
    let (rc, _so, se) = run_bin(
        &standalone,
        &consumer_dir,
        &[
            "codegen",
            "--grammar",
            g_s,
            "--profile",
            "config-document",
            "--target",
            "aace-frontend",
            "-o",
            o_s,
            "--check",
        ],
    );
    assert_ne!(rc, 0, "omitted overlay must fail --check");
    assert!(
        se.contains("aace.codegen.drift"),
        "expected drift on omitted overlay, got: {se}"
    );

    // (c) Changed domain-map entry fails --check with drift.
    let alt_roles = inputs_dir.join("alt-roles.json");
    fs::write(
        &alt_roles,
        format!(
            r#"{{
  "schema": "{AACE_DOMAIN_MAP_SCHEMA}",
  "allowed_roles": ["cfg-pair"],
  "roles": [
    {{ "rule": "cfg-pair", "role": "cfg-pair" }}
  ]
}}"#
        ),
    )
    .unwrap();
    let (rc, _so, se) = run_bin(
        &standalone,
        &consumer_dir,
        &[
            "codegen",
            "--grammar",
            g_s,
            "--overlay",
            ov_s,
            "--profile",
            "config-document",
            "--domain-map",
            alt_roles.to_str().unwrap(),
            "--target",
            "aace-frontend",
            "-o",
            o_s,
            "--check",
        ],
    );
    assert_ne!(rc, 0, "changed domain map must fail --check");
    assert!(
        se.contains("aace.codegen.drift"),
        "expected drift on changed domain map, got: {se}"
    );

    // (d) 1-byte tamper in generated parser fails --check without rewriting disk.
    let parser_path = out_dir.join(AACE_FILE_PARSER);
    let parser_orig = fs::read(&parser_path).unwrap();
    let mut parser_tampered = parser_orig.clone();
    parser_tampered.push(b'\n');
    fs::write(&parser_path, &parser_tampered).unwrap();
    let (rc, _so, se) = run_bin(
        &standalone,
        &consumer_dir,
        &[
            "codegen",
            "--grammar",
            g_s,
            "--overlay",
            ov_s,
            "--profile",
            "config-document",
            "--domain-map",
            r_s,
            "--target",
            "aace-frontend",
            "-o",
            o_s,
            "--check",
        ],
    );
    assert_ne!(rc, 0, "1-byte tamper must fail --check");
    assert!(se.contains("aace.codegen.drift"), "expected drift: {se}");
    assert_eq!(fs::read(&parser_path).unwrap(), parser_tampered);
    fs::write(&parser_path, &parser_orig).unwrap();

    // (e) CRLF tamper in generated AST fails --check without rewriting disk.
    let ast_path = out_dir.join(AACE_FILE_AST);
    let ast_orig = fs::read_to_string(&ast_path).unwrap();
    let ast_crlf = ast_orig.replace('\n', "\r\n");
    fs::write(&ast_path, &ast_crlf).unwrap();
    let (rc, _so, se) = run_bin(
        &standalone,
        &consumer_dir,
        &[
            "codegen",
            "--grammar",
            g_s,
            "--overlay",
            ov_s,
            "--profile",
            "config-document",
            "--domain-map",
            r_s,
            "--target",
            "aace-frontend",
            "-o",
            o_s,
            "--check",
        ],
    );
    assert_ne!(rc, 0, "CRLF tamper must fail --check");
    assert!(se.contains("aace.codegen.drift"), "expected drift: {se}");
    assert_eq!(fs::read_to_string(&ast_path).unwrap(), ast_crlf);

    // 3. Overlay order sensitivity using mini-base + (mini-config, mini-ui) vs (mini-ui, mini-config).
    let mb = root.join("overlays/mini-base/grammar.at");
    let ov_mc = root.join("overlays/mini-config/overlay.at");
    let ov_mu = root.join("overlays/mini-ui/overlay.at");
    let out_ab = consumer_dir.join("ov-ab");
    let out_ba = consumer_dir.join("ov-ba");
    let (rc_ab, so_ab, se_ab) = run_bin(
        &standalone,
        &consumer_dir,
        &[
            "codegen",
            "--grammar",
            mb.to_str().unwrap(),
            "--overlay",
            ov_mc.to_str().unwrap(),
            "--overlay",
            ov_mu.to_str().unwrap(),
            "--target",
            "aace-frontend",
            "-o",
            out_ab.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(rc_ab, 0, "ov-ab failed: {se_ab}");
    let (rc_ba, so_ba, se_ba) = run_bin(
        &standalone,
        &consumer_dir,
        &[
            "codegen",
            "--grammar",
            mb.to_str().unwrap(),
            "--overlay",
            ov_mu.to_str().unwrap(),
            "--overlay",
            ov_mc.to_str().unwrap(),
            "--target",
            "aace-frontend",
            "-o",
            out_ba.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(rc_ba, 0, "ov-ba failed: {se_ba}");
    let j_ab: Value = serde_json::from_str(&so_ab).unwrap();
    let j_ba: Value = serde_json::from_str(&so_ba).unwrap();
    assert_ne!(
        j_ab["source_hash"], j_ba["source_hash"],
        "reordered overlays must change source_hash"
    );
    let (rc_cross, _so, se_cross) = run_bin(
        &standalone,
        &consumer_dir,
        &[
            "codegen",
            "--grammar",
            mb.to_str().unwrap(),
            "--overlay",
            ov_mu.to_str().unwrap(),
            "--overlay",
            ov_mc.to_str().unwrap(),
            "--target",
            "aace-frontend",
            "-o",
            out_ab.to_str().unwrap(),
            "--check",
        ],
    );
    assert_ne!(rc_cross, 0, "reordered overlay --check must fail");
    assert!(se_cross.contains("aace.codegen.drift"), "expected drift: {se_cross}");
}

#[test]
fn t05_apg1_to_apg2_plugin_lifecycle_bad_pack_reject_and_rollback() {
    let root = repo_root();
    let tmp = tempfile::tempdir().expect("tempdir");
    let kp = KeyPairFile::generate("k-m5-1").expect("keygen");
    let key_path = tmp.path().join("acme-key.json");
    kp.save(&key_path).expect("save key");

    // Pack APG1 (v0.1.0, no overlay, container_version == 1).
    let v1_dir = tmp.path().join("pack-apg1");
    write_mini_base_pack(&v1_dir, "0.1.0", "mini-base", "let-stmt", "42", false);
    let v1_pkg = tmp.path().join("mini-base-0.1.0-apg1.apepkg");
    run_pack_signed(&bin_path(), &v1_dir, None, &v1_pkg, &key_path);

    let v1_entries = read_apepkg(&v1_pkg).expect("read v1 pkg");
    let v1_apg_bytes = v1_entries.get("grammar.apg").expect("v1 grammar.apg").clone();
    let v1_apg = ApgArtifact::decode(&v1_apg_bytes).expect("decode APG1");
    assert_eq!(v1_apg.header.container_version, APG_CONTAINER_VERSION);
    assert!(v1_apg.overlay_manifest.is_none());

    // Pack APG2 (v0.2.0, with mini-config overlay, container_version == 2 + OVM1 manifest).
    let ov_cfg = root.join("overlays/mini-config/overlay.at");
    let v2_dir = tmp.path().join("pack-apg2");
    write_mini_base_pack(
        &v2_dir,
        "0.2.0",
        "mini-base+mini-config",
        "config-decl",
        "99",
        true,
    );
    let v2_pkg = tmp.path().join("mini-base-0.2.0-apg2.apepkg");
    run_pack_signed(&bin_path(), &v2_dir, Some(&ov_cfg), &v2_pkg, &key_path);

    let v2_entries = read_apepkg(&v2_pkg).expect("read v2 pkg");
    let v2_apg_bytes = v2_entries.get("grammar.apg").expect("v2 grammar.apg").clone();
    let v2_apg = ApgArtifact::decode(&v2_apg_bytes).expect("decode APG2");
    assert_eq!(v2_apg.header.container_version, APG_CONTAINER_VERSION_V2);
    let ovm = v2_apg
        .overlay_manifest
        .as_ref()
        .expect("APG2 must embed OVM1 overlay manifest");
    assert_eq!(ovm.overlays.len(), 1);
    assert_eq!(ovm.overlays[0].name, "mini-config");

    // 1. Open host with strict signed trust and install APG1 v0.1.0.
    let store_root = tmp.path().join("plugin-store");
    let mut host = DialectPluginHost::open(&store_root, "automan").expect("open host");
    host.store()
        .update_trust(|t| {
            t.require_signed = true;
            t.add_publisher_key("acme", "k-m5-1", kp.public_key_hex.clone())?;
            Ok(())
        })
        .expect("trust key");

    let cat1 = host.install_apepkg(0, &v1_pkg).expect("install APG1 v0.1.0");
    let rev1 = cat1.revision();
    assert_eq!(cat1.active_version("acme.mini-base"), Some("0.1.0"));

    let h1 = host.acquire_generation(".mbase").expect("acquire APG1");
    let sample_v1 = "let x = 1;\n";
    let r1 = host.compile_and_run_av(&h1, sample_v1).expect("run APG1");
    assert_eq!(r1.av_return, 42);

    // 2. Bad APG2 candidates must all be rejected while preserving rev1 & active APG1 generation.
    // (a) 1-byte tamper in APG2 grammar.apg payload.
    let corrupt_apg2 = tmp.path().join("bad-corrupt-apg2.apepkg");
    let mut bad_entries = v2_entries.clone();
    bad_entries.get_mut("grammar.apg").unwrap()[24] ^= 0x55;
    write_apepkg(&bad_entries, &corrupt_apg2).unwrap();
    assert!(host.update_apepkg(rev1, &corrupt_apg2).is_err());
    assert_eq!(host.store().catalog().unwrap().revision(), rev1);
    assert_eq!(
        host.store().catalog().unwrap().active_version("acme.mini-base"),
        Some("0.1.0")
    );

    // (b) Truncated APG2 container.
    let trunc_apg2 = tmp.path().join("bad-trunc-apg2.apepkg");
    let mut trunc_entries = v2_entries.clone();
    trunc_entries.get_mut("grammar.apg").unwrap().truncate(16);
    write_apepkg(&trunc_entries, &trunc_apg2).unwrap();
    assert!(host.update_apepkg(rev1, &trunc_apg2).is_err());
    assert_eq!(host.store().catalog().unwrap().revision(), rev1);

    // (c) Validly signed APG2 whose dialect.apd binds to APG1's grammar_id (mismatch!).
    let bad_bind_dir = tmp.path().join("bad-bind-stage");
    fs::create_dir_all(&bad_bind_dir).unwrap();
    let v2_dialect_src = fs::read_to_string(v2_dir.join("dialect.at")).unwrap();
    let swapped_apd = ApdArtifact::new(
        2,
        v1_apg.program.grammar_id().to_string(),
        "mini-base-mismatch",
        "auto",
        &v2_dialect_src,
        true,
    )
    .expect("swapped apd")
    .encode()
    .expect("encode swapped apd");
    let v2_abc_bytes = v2_entries.get("lower.abc").unwrap().clone();
    fs::write(bad_bind_dir.join("grammar.apg"), &v2_apg_bytes).unwrap();
    fs::write(bad_bind_dir.join("dialect.apd"), &swapped_apd).unwrap();
    fs::write(bad_bind_dir.join("lower.abc"), &v2_abc_bytes).unwrap();
    let bad_manifest = CompilerDialectManifest {
        schema: COMPILER_DIALECT_SCHEMA.to_string(),
        dialect_id: "mini-base-mismatch".to_string(),
        grammar_id: v2_apg.program.grammar_id().to_string(),
        grammar_entry: "grammar.apg".to_string(),
        grammar_sha256: sha256_hex(&v2_apg_bytes),
        grammar_blake3: blake3::hash(&v2_apg_bytes).to_hex().to_string(),
        apd_entry: "dialect.apd".to_string(),
        apd_sha256: sha256_hex(&swapped_apd),
        apd_blake3: blake3::hash(&swapped_apd).to_hex().to_string(),
        lower_abc_entry: Some("lower.abc".to_string()),
        lower_abc_sha256: Some(sha256_hex(&v2_abc_bytes)),
        lower_abc_blake3: Some(blake3::hash(&v2_abc_bytes).to_hex().to_string()),
        cte_budget: BTreeMap::new(),
    };
    fs::write(
        bad_bind_dir.join("dialect_manifest.json"),
        serde_json::to_vec_pretty(&bad_manifest).unwrap(),
    )
    .unwrap();
    let bad_pac = bad_bind_dir.join("pac.at");
    fs::write(
        &bad_pac,
        "{ schema: \"ape.plugin/v2\"\n  id: \"acme.mini-base\"\n  version: \"0.2.1\"\n  host: \"automan\"\n  contributes: [{ id: \"d\", point: \"compiler.dialect/v1\", language: \"minibase\", suffixes: [\".mbase\"], payload: \"resource\", file: \"dialect_manifest.json\" }]\n}\n",
    )
    .unwrap();
    let bad_bind_pkg = tmp.path().join("bad-bind-apg2.apepkg");
    pack_apepkg(&bad_pac, &bad_bind_dir, &bad_bind_pkg).unwrap();
    sign_apepkg(&kp, "acme", &bad_bind_pkg).unwrap();
    let bind_err = host
        .update_apepkg(rev1, &bad_bind_pkg)
        .expect_err("APG2/APD1 grammar_id mismatch must fail");
    assert!(
        bind_err.to_string().contains("grammar_id mismatch"),
        "unexpected error: {bind_err}"
    );
    assert_eq!(host.store().catalog().unwrap().revision(), rev1);

    // (d) Untrusted publisher key on APG2 rejected.
    let evil_kp = KeyPairFile::generate("evil-m5-key").unwrap();
    let evil_key_path = tmp.path().join("evil-key.json");
    evil_kp.save(&evil_key_path).unwrap();
    let evil_v2 = tmp.path().join("evil-apg2.apepkg");
    run_pack_signed(&bin_path(), &v2_dir, Some(&ov_cfg), &evil_v2, &evil_key_path);
    assert!(host.update_apepkg(rev1, &evil_v2).is_err());
    assert_eq!(host.store().catalog().unwrap().revision(), rev1);

    // Active generation must still be APG1 v0.1.0 after all rejected updates.
    let h1_still = host.acquire_generation(".mbase").expect("re-acquire APG1");
    assert_eq!(h1_still.key().version, "0.1.0");
    assert_eq!(host.compile_and_run_av(&h1_still, sample_v1).unwrap().av_return, 42);

    // 3. Valid APG1 -> APG2 hot update while h1 remains pinned.
    let cat2 = host.update_apepkg(rev1, &v2_pkg).expect("update to APG2 v0.2.0");
    assert_eq!(cat2.active_version("acme.mini-base"), Some("0.2.0"));
    assert_eq!(host.compile_and_run_av(&h1, sample_v1).unwrap().av_return, 42);

    let h2 = host.acquire_generation(".mbase").expect("acquire APG2");
    assert_eq!(h2.key().version, "0.2.0");
    let sample_v2 = "config App {\n    port = 8080;\n}\n";
    let r2 = host.compile_and_run_av(&h2, sample_v2).expect("run APG2 with overlay syntax");
    assert_eq!(r2.av_return, 99);

    // 4. Rollback APG2 -> APG1 cleanly.
    let cat_rb = host
        .rollback(cat2.revision(), "acme.mini-base")
        .expect("rollback APG2 -> APG1");
    assert_eq!(cat_rb.active_version("acme.mini-base"), Some("0.1.0"));
    let h_rb = host.acquire_generation(".mbase").expect("acquire rolled-back APG1");
    assert_eq!(h_rb.key().version, "0.1.0");
    assert_eq!(host.compile_and_run_av(&h_rb, sample_v1).unwrap().av_return, 42);

    // 5. Verify generated `rt_validate_apg_header` hook on real APG1/APG2 bytes & negatives on AV.
    let g_src = fs::read_to_string(root.join("overlays/mini-base/grammar.at")).unwrap();
    let g_prog = auto_parser_core::compile_grammar(&g_src, None).unwrap();
    let bundle: AaceFrontendBundle = generate_aace_frontend(&g_prog, &[]).unwrap();

    let fmt_list = |name: &str, bytes: &[u8]| -> String {
        let mut s = format!("var {name} = List<int>.new()\n");
        for byte in bytes.iter().take(48) {
            s.push_str(&format!("{name}.push({byte})\n"));
        }
        s
    };
    let mut bad_magic = v1_apg_bytes[..48].to_vec();
    bad_magic[0] = b'X';
    let mut bad_ver = v1_apg_bytes[..48].to_vec();
    bad_ver[4] = 9;
    let mut bad_flags = v1_apg_bytes[..48].to_vec();
    bad_flags[6] = 0xff;
    let caller = format!(
        r#"use app.aace_frontend_rt.rt_validate_apg_header

fn check_one(bytes List<int>) int {{
    return rt_validate_apg_header(bytes)
}}

pub fn main(_src str) Str {{
    {apg1}
    let r1 = check_one(b1)
    {apg2}
    let r2 = check_one(b2)
    var trunc = List<int>.new()
    trunc.push(65)
    let r_trunc = check_one(trunc)
    {bad_magic}
    let r_magic = check_one(bm)
    {bad_ver}
    let r_ver = check_one(bv)
    {bad_flags}
    let r_flags = check_one(bf)
    return "APG1=" + r1.to_str() + " APG2=" + r2.to_str() + " TRUNC=" + r_trunc.to_str() + " MAGIC=" + r_magic.to_str() + " VER=" + r_ver.to_str() + " FLAGS=" + r_flags.to_str()
}}
"#,
        apg1 = fmt_list("b1", &v1_apg_bytes),
        apg2 = fmt_list("b2", &v2_apg_bytes),
        bad_magic = fmt_list("bm", &bad_magic),
        bad_ver = fmt_list("bv", &bad_ver),
        bad_flags = fmt_list("bf", &bad_flags),
    );
    let (loaded, _stats) =
        compile_aace_frontend_modules_on_av(&bundle, &caller, "main").expect("compile apg hook");
    let out = run_aace_frontend_on_av(&loaded, "").expect("run apg hook");
    assert_eq!(out, "APG1=1 APG2=2 TRUNC=-1 MAGIC=-2 VER=-3 FLAGS=-4");
}
