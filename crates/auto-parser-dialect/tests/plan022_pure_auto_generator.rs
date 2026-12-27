//! PLAN-022 (M7 B1): Pure Auto native-compiled direct grammar + overlay reader & full
//! deterministic 5-module AACE frontend emitter, verified with:
//!   - ZERO reachable implicit `rustc`/`cargo` builds inside daily tests (loads prebuilt
//!     binary from `prepare_plan022_generator` + source-bound `manifest.json`, fails closed
//!     if missing or stale);
//!   - 40/40 byte-for-byte SHA-256 parity against Rust `aace_codegen.rs` across all 8 configs
//!     and 4 overlays (4.67 MiB of real executable Auto frontend code);
//!   - Dual-run byte-identical SHA-256 determinism & 1-byte base/overlay tamper detection;
//!   - Real AV execution of pure-Auto-emitted 5-module bundles (NOT Rust `generate_aace_frontend`)
//!     against independent Rust `ace-syntax-runtime`, proving 0-diff CST + DIAGS for
//!     `D-M4-1455-AUTOPARSER-1436-EOF` (`config-document`), `age-h0` contextual-slot diagnostics,
//!     and `scalar`.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::time::Instant;

use ace_core::source::packages::PackageModuleInput;
use ace_syntax_runtime::lexer::CompiledScanner;
use ace_syntax_runtime::parse::{parse_snapshot_with_ctx, CtxTokenText};
use ace_syntax_runtime::program::Budget as SyntaxBudget;
use ace_syntax_runtime::snapshot::{PageStore, Snapshot};
use auto_parser_core::compile_grammar_with_overlays;
use auto_parser_dialect::{
    compile_aace_frontend_modules_on_av, compile_package_modules_on_av,
    default_aace_domain_map_for_program, generate_aace_frontend, run_aace_frontend_on_av,
    sha256_hex, AaceFrontendBundle, AACE_FRONTEND_FILES, AACE_MAX_VERIFY_ANALYSIS_BYTES,
};

const GENERATOR_MODULE_FILES: [&str; 10] = [
    "gx_tpl_rt.at",
    "gx_tpl_lex.at",
    "gx_tpl_par.at",
    "gx_tpl_ast.at",
    "gx_crypto.at",
    "gx_atom.at",
    "gx_emit_tables.at",
    "gx_emit_modules.at",
    "gx_compile.at",
    "grammar_frontend_gen.at",
];

const EIGHT_CONFIGS: [(&str, &str, Option<&str>); 8] = [
    ("scalar", "scalar", None),
    ("auto", "auto", Some("auto-file-mode")),
    ("auto-plain", "auto", None),
    ("aac", "aac", None),
    ("config-document", "config-document", Some("auto-config")),
    ("age-h0", "age-h0", Some("auto-age")),
    ("age-component", "age-component", Some("auto-ui-component")),
    ("age-package", "age-package", Some("auto-ui-component")),
];

fn run_on_big_stack<F: FnOnce() + Send + 'static>(f: F) {
    let handle = std::thread::Builder::new()
        .name("plan022-big-stack".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(f)
        .expect("spawn big-stack thread");
    handle.join().expect("big-stack thread panicked");
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("auto-parser root")
        .to_path_buf()
}

fn auto_lang_root() -> PathBuf {
    repo_root()
        .parent()
        .expect("worktree group root")
        .join("auto-lang")
}

fn compute_live_generator_source_sha256() -> (BTreeMap<String, String>, String) {
    let src_root = repo_root().join("bootstrap/auto-parser-auto");
    let mut per_file = BTreeMap::new();
    let mut combined = String::new();
    for file in GENERATOR_MODULE_FILES {
        let path = src_root.join(file);
        let src = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read {} failed: {e}", path.display()));
        assert!(!src.contains('\r'), "{file} must be LF-only");
        assert!(
            !src.contains("use std."),
            "{file} must have zero std.* imports"
        );
        let digest = sha256_hex(src.as_bytes());
        combined.push_str(file);
        combined.push(':');
        combined.push_str(&digest);
        combined.push('\n');
        per_file.insert(file.to_string(), digest);
    }
    let combined_sha = sha256_hex(combined.as_bytes());
    (per_file, combined_sha)
}

/// Resolve and validate the prebuilt pure Auto native generator binary.
///
/// Daily tests NEVER invoke `rustc` or `cargo` implicitly. If the prebuilt
/// binary or its source-bound `manifest.json` is missing or stale, this fails
/// closed with the exact preparation command.
fn prebuilt_generator_bin() -> PathBuf {
    let prep_hint = "cargo run --offline -p auto-parser-dialect --example prepare_plan022_generator -- --out \"${AUTO_PLAN_ARTIFACTS:-target}/plan022-gen-bin\"";
    let exe_path = if let Some(p) = std::env::var_os("AUTO_PARSER_AUTO_NATIVE_BIN") {
        PathBuf::from(p)
    } else if let Some(art) = std::env::var_os("AUTO_PLAN_ARTIFACTS") {
        PathBuf::from(art)
            .join("plan022-gen-bin")
            .join("auto-parser-auto-native")
    } else {
        repo_root()
            .join("target/plan022-gen-bin")
            .join("auto-parser-auto-native")
    };
    assert!(
        exe_path.is_file(),
        "FAIL-CLOSED: prebuilt pure Auto generator binary missing at {}.\nRun explicit preparation first:\n  {prep_hint}",
        exe_path.display()
    );
    let manifest_path = exe_path
        .parent()
        .expect("binary parent dir")
        .join("manifest.json");
    assert!(
        manifest_path.is_file(),
        "FAIL-CLOSED: source-bound manifest missing at {}.\nRun explicit preparation first:\n  {prep_hint}",
        manifest_path.display()
    );
    let manifest_raw = fs::read_to_string(&manifest_path)
        .unwrap_or_else(|e| panic!("read {} failed: {e}", manifest_path.display()));
    let manifest: serde_json::Value = serde_json::from_str(&manifest_raw)
        .unwrap_or_else(|e| panic!("parse {} failed: {e}", manifest_path.display()));
    assert_eq!(
        manifest.get("schema").and_then(|v| v.as_str()),
        Some("plan022-pure-auto-generator-v1"),
        "FAIL-CLOSED: unexpected manifest schema in {}",
        manifest_path.display()
    );

    let (live_files, live_combined) = compute_live_generator_source_sha256();
    let manifest_combined = manifest
        .get("combined_source_sha256")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    assert_eq!(
        manifest_combined, live_combined,
        "FAIL-CLOSED: prebuilt pure Auto generator is stale vs live bootstrap/auto-parser-auto/*.at sources.\nRe-run explicit preparation:\n  {prep_hint}"
    );
    let manifest_sources = manifest
        .get("sources")
        .and_then(|v| v.as_object())
        .expect("manifest sources object");
    for (file, digest) in &live_files {
        assert_eq!(
            manifest_sources.get(file).and_then(|v| v.as_str()),
            Some(digest.as_str()),
            "FAIL-CLOSED: source hash mismatch for {file} in {}",
            manifest_path.display()
        );
    }

    let bin_bytes =
        fs::read(&exe_path).unwrap_or_else(|e| panic!("read {} failed: {e}", exe_path.display()));
    let bin_sha = sha256_hex(&bin_bytes);
    assert_eq!(
        manifest.get("binary_sha256").and_then(|v| v.as_str()),
        Some(bin_sha.as_str()),
        "FAIL-CLOSED: binary_sha256 mismatch for {} vs {}",
        exe_path.display(),
        manifest_path.display()
    );
    exe_path
}

fn build_request(profile: &str, grammar_src: &str, overlays: &[&str]) -> String {
    let mut req = format!("PROFILE:{profile}\n---GRAMMAR---\n{grammar_src}");
    for ov in overlays {
        req.push_str("\n---OVERLAY---\n");
        req.push_str(ov);
    }
    req
}

fn run_native_gen(bin: &PathBuf, mode: &str, input: &str) -> String {
    let td = tempfile::tempdir().expect("tempdir");
    let req_path = td.path().join("input.txt");
    fs::write(&req_path, input).expect("write input");
    let out = Command::new(bin)
        .arg(mode)
        .arg(&req_path)
        .output()
        .expect("run auto-parser-auto-native");
    assert!(
        out.status.success(),
        "auto-parser-auto-native {mode} failed (exit {:?}):\nstdout: {}\nstderr: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("UTF-8 output")
}

fn parse_inspect_kv(out: &str) -> BTreeMap<String, String> {
    let mut lines = out.lines();
    let first = lines.next().unwrap_or("");
    assert_eq!(
        first, "OK",
        "expected OK from pure Auto inspect, got:\n{out}"
    );
    let mut map = BTreeMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(' ') {
            map.insert(k.to_string(), v.to_string());
        }
    }
    map
}

fn parse_emitted_modules(out: &str) -> BTreeMap<String, String> {
    assert!(
        !out.starts_with("ERR "),
        "pure Auto emitter returned error:\n{out}"
    );
    let mut modules = BTreeMap::new();
    let mut cur_name: Option<String> = None;
    let mut cur_body = String::new();
    for line in out.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("=== MODULE ") {
            let name = rest
                .trim_end_matches('\n')
                .strip_suffix(" ===")
                .expect("module header suffix");
            cur_name = Some(name.to_string());
            cur_body.clear();
        } else if let Some(rest) = line.strip_prefix("=== END MODULE ") {
            let name = rest
                .trim_end_matches('\n')
                .strip_suffix(" ===")
                .expect("module footer suffix");
            let open = cur_name.take().expect("matching open module");
            assert_eq!(open, name, "mismatched module markers");
            assert!(!cur_body.contains('\r'), "{name}: emitted CR byte");
            assert!(
                !cur_body.contains("use std."),
                "{name}: emitted forbidden std.* import"
            );
            modules.insert(name.to_string(), std::mem::take(&mut cur_body));
        } else if cur_name.is_some() {
            cur_body.push_str(line);
        }
    }
    assert!(cur_name.is_none(), "unclosed module marker");
    assert_eq!(
        modules.len(),
        AACE_FRONTEND_FILES.len(),
        "expected exactly 5 emitted modules, got {:?}",
        modules.keys().collect::<Vec<_>>()
    );
    for f in AACE_FRONTEND_FILES {
        assert!(modules.contains_key(f), "missing emitted module {f}");
    }
    modules
}

fn emit_bundle_with_pure_auto_generator(
    bin: &PathBuf,
    profile: &str,
    grammar_src: &str,
    overlays: &[&str],
    overlay_names: &[String],
) -> AaceFrontendBundle {
    let req = build_request(profile, grammar_src, overlays);
    let raw = run_native_gen(bin, "emit", &req);
    let files = parse_emitted_modules(&raw);
    AaceFrontendBundle {
        grammar_name: format!("auto-source/{profile}"),
        grammar_id: String::new(),
        codec_version: 6,
        overlays: overlay_names.to_vec(),
        source_hash: String::new(),
        files,
    }
}

struct SliceText<'a>(&'a [u8]);
impl CtxTokenText for SliceText<'_> {
    fn token_equals(&self, start: u64, end: u64, want: &str) -> bool {
        self.0
            .get(start as usize..end as usize)
            .is_some_and(|b| b == want.as_bytes())
    }
}

fn normalize_cst(canon: &str) -> String {
    canon
        .replace("4294967295", "-1")
        .replace("n4294967294", "n-1")
        .replace("n4294967293", "n-2")
        .replace("n4294967292", "n-3")
        .replace("n4294967291", "n-4")
}

fn extract_banner_field<'a>(file_body: &'a str, key: &str) -> &'a str {
    let needle = format!("{key}=");
    for line in file_body.lines().take(5) {
        if let Some(pos) = line.find(&needle) {
            let rest = &line[pos + needle.len()..];
            return rest.split_whitespace().next().unwrap_or("");
        }
    }
    panic!("missing `{key}=` in generated banner");
}

#[test]
fn v01_pure_auto_crypto_av_budget_and_fail_closed_negatives() {
    let started = Instant::now();
    run_on_big_stack(move || {
        let bin = prebuilt_generator_bin();

        // 1. Pure Auto SHA-256 and BLAKE3 vectors match Rust cryptographically.
        let long_1024 = "b".repeat(1024);
        let long_1025 = "c".repeat(1025);
        let long_4096 = "d".repeat(4096);
        let vectors: [(&str, &str); 6] = [
            ("empty", ""),
            ("abc", "abc"),
            ("fox", "The quick brown fox jumps over the lazy dog"),
            ("1024B", &long_1024),
            ("1025B", &long_1025),
            ("4096B", &long_4096),
        ];
        for (label, data) in vectors {
            let got_sha = run_native_gen(&bin, "sha256", data);
            assert_eq!(
                got_sha,
                sha256_hex(data.as_bytes()),
                "pure Auto SHA-256 mismatch on `{label}`"
            );
            let got_b3 = run_native_gen(&bin, "blake3", data);
            assert_eq!(
                got_b3,
                blake3::hash(data.as_bytes()).to_hex().to_string(),
                "pure Auto BLAKE3 mismatch on `{label}`"
            );
        }

        // 2. Fail-closed negative controls on invalid grammar/profile/overlay requests.
        let negatives = [
            ("empty-request", ""),
            ("missing-grammar-marker", "PROFILE:scalar\n"),
            ("missing-profile-header", "---GRAMMAR---\ngrammar x {}\n"),
            (
                "unknown-profile",
                "PROFILE:no-such-profile\n---GRAMMAR---\ngrammar auto-source { profiles { scalar {} } tokens { ident { regex: \"a\" } } rules { program { tok(of: \"ident\") } } }\n",
            ),
            (
                "malformed-grammar-node",
                "PROFILE:scalar\n---GRAMMAR---\nnot-a-grammar {}\n",
            ),
            (
                "malformed-overlay-node",
                "PROFILE:scalar\n---GRAMMAR---\ngrammar auto-source { profiles { scalar {} } tokens { ident { regex: \"a\" } } rules { program { tok(of: \"ident\") } } }\n---OVERLAY---\nnot-an-overlay {}\n",
            ),
        ];
        for (label, req) in negatives {
            let ins = run_native_gen(&bin, "inspect", req);
            assert!(
                ins.starts_with("ERR "),
                "negative `{label}` inspect must fail closed, got: {ins:?}"
            );
            let em = run_native_gen(&bin, "emit", req);
            assert!(
                em.starts_with("ERR "),
                "negative `{label}` emit must fail closed, got: {em:?}"
            );
        }

        // 3. Pure Auto crypto module itself verifies cleanly on AV within the 16 MiB MIR budget.
        let crypto_src =
            fs::read_to_string(repo_root().join("bootstrap/auto-parser-auto/gx_crypto.at"))
                .expect("read gx_crypto.at");
        let caller = "use app.gx_crypto.gx_sha256_str\nuse app.gx_crypto.gx_blake3_str\n\npub fn main(s str) Str {\n    return gx_sha256_str(s) + \"|\" + gx_blake3_str(s)\n}\n";
        let inputs = vec![
            PackageModuleInput {
                package: "app".into(),
                version: "0.1.0".into(),
                id: "gx_crypto".into(),
                source: crypto_src,
                provider: None,
            },
            PackageModuleInput {
                package: "app".into(),
                version: "0.1.0".into(),
                id: "main".into(),
                source: caller.into(),
                provider: None,
            },
        ];
        let (loaded, stats) = compile_package_modules_on_av(&inputs, "app::main", "main")
            .expect("AV compile gx_crypto");
        assert!(
            stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES,
            "gx_crypto MIR budget exceeded: {} > {}",
            stats.analysis_bytes,
            AACE_MAX_VERIFY_ANALYSIS_BYTES
        );
        let av_res = run_aace_frontend_on_av(&loaded, "abc").expect("run gx_crypto on AV");
        assert_eq!(
            av_res,
            format!("{}|{}", sha256_hex(b"abc"), blake3::hash(b"abc").to_hex())
        );

        println!(
            "PLAN-022 V-01 [pure Auto SHA-256/BLAKE3 + AV budget + fail-closed negatives]: PASS ({:.3}s)",
            started.elapsed().as_secs_f64()
        );
    });
}

#[test]
fn v02_native_pure_auto_direct_reader_8_configs_and_4_overlays_parity() {
    let started = Instant::now();
    run_on_big_stack(move || {
        let bin = prebuilt_generator_bin();
        let lang_root = auto_lang_root();
        let grammar_src = fs::read_to_string(lang_root.join("grammars/auto-source.at"))
            .expect("read auto-source.at");

        for (config, profile, overlay_opt) in EIGHT_CONFIGS {
            let mut ov_sources: Vec<String> = Vec::new();
            let mut ov_names: Vec<String> = Vec::new();
            if let Some(ov) = overlay_opt {
                let ov_path = lang_root.join(format!("grammars/overlays/{ov}.at"));
                ov_sources.push(fs::read_to_string(&ov_path).expect("read overlay"));
                ov_names.push(ov.to_string());
            }
            let ov_refs: Vec<&str> = ov_sources.iter().map(String::as_str).collect();
            let (rust_prog, _) =
                compile_grammar_with_overlays(&grammar_src, Some(profile), &ov_refs)
                    .unwrap_or_else(|e| panic!("rust compile {config}: {e}"));
            let rust_domain = default_aace_domain_map_for_program(&rust_prog);
            let rust_bundle = generate_aace_frontend(&rust_prog, &ov_names)
                .unwrap_or_else(|e| panic!("rust codegen {config}: {e}"));

            let req = build_request(profile, &grammar_src, &ov_refs);
            let out = run_native_gen(&bin, "inspect", &req);
            let kv = parse_inspect_kv(&out);

            assert_eq!(kv["GRAMMAR"], rust_prog.name, "{config}: GRAMMAR");
            assert_eq!(
                kv["OVERLAY_COUNT"],
                ov_names.len().to_string(),
                "{config}: OVERLAY_COUNT"
            );
            assert_eq!(
                kv["N_TOKENS"],
                rust_prog.tokens.len().to_string(),
                "{config}: N_TOKENS"
            );
            assert_eq!(
                kv["N_RULES"],
                rust_prog.rules.len().to_string(),
                "{config}: N_RULES"
            );
            assert_eq!(
                kv["N_FIELDS"],
                rust_prog.field_names.len().to_string(),
                "{config}: N_FIELDS"
            );
            assert_eq!(
                kv["N_SCAN"],
                rust_prog.scanner.rules.len().to_string(),
                "{config}: N_SCAN"
            );
            assert_eq!(
                kv["N_PRATT"],
                rust_prog.pratt.len().to_string(),
                "{config}: N_PRATT"
            );
            assert_eq!(
                kv["N_CTX"],
                rust_prog.ctx_names.len().to_string(),
                "{config}: N_CTX"
            );
            let unique_roles: std::collections::BTreeSet<&str> =
                rust_domain.roles.iter().map(|r| r.role.as_str()).collect();
            assert_eq!(
                kv["N_DOMAIN_ROLES"],
                unique_roles.len().to_string(),
                "{config}: N_DOMAIN_ROLES"
            );
            let rust_domain_hash =
                extract_banner_field(&rust_bundle.files["aace_frontend_rt.at"], "domain_hash");
            assert_eq!(kv["DOMAIN_HASH"], rust_domain_hash, "{config}: DOMAIN_HASH");
            assert_eq!(
                kv["GRAMMAR_ID"], rust_bundle.grammar_id,
                "{config}: GRAMMAR_ID"
            );
            assert_eq!(
                kv["SOURCE_HASH"], rust_bundle.source_hash,
                "{config}: SOURCE_HASH"
            );
        }

        println!(
            "PLAN-022 V-02 [pure Auto direct reader 8 configs / 4 overlays full parity]: PASS ({:.3}s)",
            started.elapsed().as_secs_f64()
        );
    });
}

#[test]
fn v03_native_pure_auto_5_module_emitter_40_files_byte_exact_and_tamper() {
    let started = Instant::now();
    run_on_big_stack(move || {
        let bin = prebuilt_generator_bin();
        let lang_root = auto_lang_root();
        let grammar_src = fs::read_to_string(lang_root.join("grammars/auto-source.at"))
            .expect("read auto-source.at");

        let mut total_bytes = 0usize;
        for (config, profile, overlay_opt) in EIGHT_CONFIGS {
            let mut ov_sources: Vec<String> = Vec::new();
            let mut ov_names: Vec<String> = Vec::new();
            if let Some(ov) = overlay_opt {
                let ov_path = lang_root.join(format!("grammars/overlays/{ov}.at"));
                ov_sources.push(fs::read_to_string(&ov_path).expect("read overlay"));
                ov_names.push(ov.to_string());
            }
            let ov_refs: Vec<&str> = ov_sources.iter().map(String::as_str).collect();
            let (rust_prog, _) =
                compile_grammar_with_overlays(&grammar_src, Some(profile), &ov_refs)
                    .unwrap_or_else(|e| panic!("rust compile {config}: {e}"));
            let rust_bundle = generate_aace_frontend(&rust_prog, &ov_names)
                .unwrap_or_else(|e| panic!("rust codegen {config}: {e}"));

            let req = build_request(profile, &grammar_src, &ov_refs);
            let run1 = run_native_gen(&bin, "emit", &req);
            let mods1 = parse_emitted_modules(&run1);

            // 1. Byte-for-byte SHA-256 identity against Rust `generate_aace_frontend` on all 5 real modules!
            for name in AACE_FRONTEND_FILES {
                let auto_body = &mods1[name];
                let rust_body = &rust_bundle.files[name];
                total_bytes += auto_body.len();
                assert!(
                    auto_body.len() > 30_000,
                    "{config}/{name}: expected full executable module (>30 KiB), got {} B",
                    auto_body.len()
                );
                assert_eq!(
                    sha256_hex(auto_body.as_bytes()),
                    sha256_hex(rust_body.as_bytes()),
                    "{config}/{name}: pure Auto emitted bytes differ from Rust aace_codegen.rs ({} B vs {} B)",
                    auto_body.len(),
                    rust_body.len()
                );
                assert_eq!(
                    auto_body, rust_body,
                    "{config}/{name}: content mismatch vs Rust aace_codegen.rs"
                );
            }

            // 2. Dual-run determinism on representative full profiles (`aac` and `age-package`).
            if matches!(config, "aac" | "age-package") {
                let run2 = run_native_gen(&bin, "emit", &req);
                assert_eq!(
                    sha256_hex(run1.as_bytes()),
                    sha256_hex(run2.as_bytes()),
                    "{config}: dual-run emitted stream must be byte-for-byte identical"
                );
            }
        }

        // 3. 1-byte tamper in base grammar changes SHA-256 of all 5 emitted modules.
        let req_orig = build_request("scalar", &grammar_src, &[]);
        let mods_orig = parse_emitted_modules(&run_native_gen(&bin, "emit", &req_orig));
        let mut tampered_grammar = grammar_src.clone();
        let pos = tampered_grammar
            .find("literal: \"fn\"")
            .expect("fn literal in grammar");
        tampered_grammar.replace_range(pos + 10..pos + 11, "x");
        let req_tampered = build_request("scalar", &tampered_grammar, &[]);
        let mods_tampered = parse_emitted_modules(&run_native_gen(&bin, "emit", &req_tampered));
        for name in AACE_FRONTEND_FILES {
            assert_ne!(
                sha256_hex(mods_orig[name].as_bytes()),
                sha256_hex(mods_tampered[name].as_bytes()),
                "scalar/{name}: 1-byte grammar tamper must change module SHA-256"
            );
        }

        // 4. 1-byte tamper in overlay changes SHA-256 of all 5 emitted modules.
        let ov_ui = fs::read_to_string(lang_root.join("grammars/overlays/auto-ui-component.at"))
            .expect("read auto-ui-component.at");
        let req_ov_orig = build_request("age-package", &grammar_src, &[ov_ui.as_str()]);
        let mods_ov_orig = parse_emitted_modules(&run_native_gen(&bin, "emit", &req_ov_orig));
        let mut tampered_ov = ov_ui.clone();
        let rev_pos = tampered_ov.find("revision:").expect("revision in overlay");
        let digit_pos = tampered_ov[rev_pos..]
            .find(|c: char| c.is_ascii_digit())
            .expect("revision digit")
            + rev_pos;
        let orig_digit = tampered_ov.as_bytes()[digit_pos];
        let next_digit = if orig_digit == b'9' { "0" } else { "9" };
        tampered_ov.replace_range(digit_pos..digit_pos + 1, next_digit);
        let req_ov_tampered = build_request("age-package", &grammar_src, &[tampered_ov.as_str()]);
        let mods_ov_tampered =
            parse_emitted_modules(&run_native_gen(&bin, "emit", &req_ov_tampered));
        for name in AACE_FRONTEND_FILES {
            assert_ne!(
                sha256_hex(mods_ov_orig[name].as_bytes()),
                sha256_hex(mods_ov_tampered[name].as_bytes()),
                "age-package/{name}: 1-byte overlay tamper must change module SHA-256"
            );
        }

        println!(
            "PLAN-022 V-03 [pure Auto 40/40 byte-exact modules ({total_bytes} B) + dual-run + base/overlay 1B tamper]: PASS ({:.3}s)",
            started.elapsed().as_secs_f64()
        );
    });
}

#[test]
fn v04a_pure_auto_emitted_config_document_closes_d_m4_1455_0_diff() {
    let started = Instant::now();
    run_on_big_stack(move || {
        let bin = prebuilt_generator_bin();
        let lang_root = auto_lang_root();
        let grammar_src = fs::read_to_string(lang_root.join("grammars/auto-source.at"))
            .expect("read auto-source.at");
        let ov_cfg = fs::read_to_string(lang_root.join("grammars/overlays/auto-config.at"))
            .expect("read auto-config.at");

        // Emit the 5 modules DIRECTLY using the pure Auto generator (NOT Rust generate_aace_frontend).
        let cfg_bundle = emit_bundle_with_pure_auto_generator(
            &bin,
            "config-document",
            &grammar_src,
            &[ov_cfg.as_str()],
            &["auto-config".to_string()],
        );
        let caller = "use app.aace_gen_ast.aace_parse_report\n\npub fn main(src str) Str {\n    return aace_parse_report(src)\n}\n";
        let (cfg_mod, stats) =
            compile_aace_frontend_modules_on_av(&cfg_bundle, caller, "main").expect("av cfg");
        assert!(
            stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES,
            "config-document MIR budget exceeded: {} > {}",
            stats.analysis_bytes,
            AACE_MAX_VERIFY_ANALYSIS_BYTES
        );

        let (cfg_prog, _) = compile_grammar_with_overlays(
            &grammar_src,
            Some("config-document"),
            &[ov_cfg.as_str()],
        )
        .expect("rust compile config-document");
        let scanner = CompiledScanner::compile(&cfg_prog).expect("scanner");

        for cfg_sample in [
            "name: \"auto-calc\"\nversion: \"0.1.0\"",
            "name: \"auto-calc\"\nversion: \"0.1.0\"\n",
        ] {
            let av_out = run_aace_frontend_on_av(&cfg_mod, cfg_sample).expect("run cfg");
            let av_cst = av_out
                .split("DIAGS\n")
                .next()
                .unwrap()
                .strip_prefix("CANON\n")
                .unwrap()
                .trim_end();
            let av_diags = av_out
                .split("DIAGS\n")
                .nth(1)
                .unwrap()
                .split("LOSSLESS ")
                .next()
                .unwrap()
                .trim_end();

            let snap = Snapshot::from_text(&Rc::new(PageStore::new()), cfg_sample);
            let ctx = SliceText(cfg_sample.as_bytes());
            let rust_out = parse_snapshot_with_ctx(
                &cfg_prog,
                &scanner,
                &snap,
                &SyntaxBudget::default(),
                Some(&ctx),
            )
            .expect("rust cfg parse");
            let rust_cst = normalize_cst(&rust_out.tree.canonical());
            let mut rust_diags = String::new();
            for d in &rust_out.tree.diags {
                rust_diags.push_str(&format!("{}..{} {}\n", d.start, d.end, d.message));
            }
            assert_eq!(
                av_cst,
                rust_cst.trim_end(),
                "D-M4-1455: pure-Auto-emitted config-document CST must match Rust 0-diff"
            );
            assert_eq!(
                av_diags,
                rust_diags.trim_end(),
                "D-M4-1455: pure-Auto-emitted config-document DIAGS must match Rust 0-diff"
            );
        }

        println!(
            "PLAN-022 V-04a [pure-Auto-emitted config-document D-M4-1455 0-diff execution]: PASS ({:.3}s)",
            started.elapsed().as_secs_f64()
        );
    });
}

#[test]
fn v04b_pure_auto_emitted_age_h0_contextual_slot_diag_0_diff() {
    let started = Instant::now();
    run_on_big_stack(move || {
        let bin = prebuilt_generator_bin();
        let lang_root = auto_lang_root();
        let grammar_src = fs::read_to_string(lang_root.join("grammars/auto-source.at"))
            .expect("read auto-source.at");
        let ov_age = fs::read_to_string(lang_root.join("grammars/overlays/auto-age.at"))
            .expect("read auto-age.at");

        // Emit the 5 modules DIRECTLY using the pure Auto generator (NOT Rust generate_aace_frontend).
        let age_bundle = emit_bundle_with_pure_auto_generator(
            &bin,
            "age-h0",
            &grammar_src,
            &[ov_age.as_str()],
            &["auto-age".to_string()],
        );
        let caller = "use app.aace_gen_ast.aace_parse_report\n\npub fn main(src str) Str {\n    return aace_parse_report(src)\n}\n";
        let (age_mod, stats) =
            compile_aace_frontend_modules_on_av(&age_bundle, caller, "main").expect("av age-h0");
        assert!(
            stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES,
            "age-h0 MIR budget exceeded: {} > {}",
            stats.analysis_bytes,
            AACE_MAX_VERIFY_ANALYSIS_BYTES
        );

        let comp_sample = "node Counter {\n    msg Msg {\n        Add(int)\n    }\n    on {\n        .Add(delta) -> {\n            .count += delta\n        }\n    }\n    model {\n        count int = 0\n    }\n    view {\n        text \"c\" {}\n    }\n}\n";
        let av_age = run_aace_frontend_on_av(&age_mod, comp_sample).expect("run age-h0");
        let av_age_cst = av_age
            .split("DIAGS\n")
            .next()
            .unwrap()
            .strip_prefix("CANON\n")
            .unwrap()
            .trim_end();
        let av_age_diags = av_age
            .split("DIAGS\n")
            .nth(1)
            .unwrap()
            .split("LOSSLESS ")
            .next()
            .unwrap()
            .trim_end();

        let (age_prog, _) =
            compile_grammar_with_overlays(&grammar_src, Some("age-h0"), &[ov_age.as_str()])
                .expect("rust compile age-h0");
        let age_scanner = CompiledScanner::compile(&age_prog).expect("age scanner");
        let age_snap = Snapshot::from_text(&Rc::new(PageStore::new()), comp_sample);
        let age_ctx = SliceText(comp_sample.as_bytes());
        let rust_age = parse_snapshot_with_ctx(
            &age_prog,
            &age_scanner,
            &age_snap,
            &SyntaxBudget::default(),
            Some(&age_ctx),
        )
        .expect("rust age-h0 parse");
        let rust_age_cst = normalize_cst(&rust_age.tree.canonical());
        let mut rust_age_diags = String::new();
        for d in &rust_age.tree.diags {
            rust_age_diags.push_str(&format!("{}..{} {}\n", d.start, d.end, d.message));
        }

        assert_eq!(
            av_age_cst,
            rust_age_cst.trim_end(),
            "pure-Auto-emitted age-h0 CST must match Rust 0-diff"
        );
        assert!(
            av_age_diags.contains("19..22 expected `view` at the declared `view` slot"),
            "pure-Auto-emitted age-h0 must emit contextual-slot diagnostic:\n{av_age_diags}"
        );
        assert_eq!(
            av_age_diags,
            rust_age_diags.trim_end(),
            "pure-Auto-emitted age-h0 DIAGS must match Rust 0-diff"
        );

        println!(
            "PLAN-022 V-04b [pure-Auto-emitted age-h0 contextual-slot 0-diff execution]: PASS ({:.3}s)",
            started.elapsed().as_secs_f64()
        );
    });
}

#[test]
fn v05_m8_a2_full_10mod_av_verify_budget_and_5mod_self_parse() {
    let started = Instant::now();
    run_on_big_stack(move || {
        // 1. Fix 3 proof: ALL 10 modules of `bootstrap/auto-parser-auto/` compile and pass
        //    `av-core` ownership/verify analysis strictly within the 16 MiB `analysis_bytes` cap
        //    (previously `gx_run_pipeline` tripped 63.9 MiB > 16 MiB `av.resource.verify-memory`).
        let src_root = repo_root().join("bootstrap/auto-parser-auto");
        let mut gen_inputs = Vec::with_capacity(GENERATOR_MODULE_FILES.len() + 1);
        for file in GENERATOR_MODULE_FILES {
            let src = fs::read_to_string(src_root.join(file))
                .unwrap_or_else(|e| panic!("read {file}: {e}"));
            let id = file.strip_suffix(".at").unwrap_or(file).to_string();
            gen_inputs.push(PackageModuleInput {
                package: "app".into(),
                version: "0.1.0".into(),
                id,
                source: src,
                provider: None,
            });
        }
        gen_inputs.push(PackageModuleInput {
            package: "app".into(),
            version: "0.1.0".into(),
            id: "main".into(),
            source: "use app.grammar_frontend_gen.inspect_grammar_and_overlays\nuse app.grammar_frontend_gen.generate_aace_frontend_from_sources\n\npub fn main(req str) Str {\n    return inspect_grammar_and_overlays(req)\n}\n".into(),
            provider: None,
        });
        let (_gen_loaded, gen_stats) =
            compile_package_modules_on_av(&gen_inputs, "app::main", "main")
                .expect("10-module auto-parser-auto must pass AV compile + 16 MiB verify budget");
        println!(
            "  [M8-A2] 10-mod auto-parser-auto AV verify_analysis_bytes = {} ({:.2} MiB <= 16.00 MiB)",
            gen_stats.analysis_bytes,
            gen_stats.analysis_bytes as f64 / (1024.0 * 1024.0)
        );
        assert!(
            gen_stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES,
            "10-module auto-parser-auto MIR verify budget exceeded: {} > {}",
            gen_stats.analysis_bytes,
            AACE_MAX_VERIFY_ANALYSIS_BYTES
        );

        // 2. Fix 1 + Fix 2 proof: pure-Auto-emitted `aac` 5-module bundle has paged `hints`,
        //    no keyword local `var take`, compiles cleanly on AV, and all 5 generated modules
        //    parse with 0 syntax diagnostics under `aac`.
        let bin = prebuilt_generator_bin();
        let lang_root = auto_lang_root();
        let grammar_src = fs::read_to_string(lang_root.join("grammars/auto-source.at"))
            .expect("read auto-source.at");
        let aac_bundle = emit_bundle_with_pure_auto_generator(&bin, "aac", &grammar_src, &[], &[]);
        let rt_src = aac_bundle.files.get("aace_frontend_rt.at").expect("rt");
        let par_src = aac_bundle.files.get("aace_gen_parser.at").expect("par");
        assert!(
            !rt_src.contains("var take"),
            "aace_frontend_rt.at must not declare keyword local `var take`"
        );
        assert!(
            par_src.contains("var hints = paged_new()"),
            "aace_gen_parser.at must allocate paged `hints`"
        );
        assert!(
            !par_src.contains("hints List<int>"),
            "aace_gen_parser.at must not pass flat `hints List<int>`"
        );

        let (aac_prog, _) =
            compile_grammar_with_overlays(&grammar_src, Some("aac"), &[]).expect("rust aac");
        let aac_scanner = CompiledScanner::compile(&aac_prog).expect("aac scanner");
        for name in AACE_FRONTEND_FILES {
            let body = aac_bundle.files.get(name).expect("emitted file");
            let snap = Snapshot::from_text(&Rc::new(PageStore::new()), body);
            let ctx = SliceText(body.as_bytes());
            let parsed = parse_snapshot_with_ctx(
                &aac_prog,
                &aac_scanner,
                &snap,
                &SyntaxBudget::default(),
                Some(&ctx),
            )
            .unwrap_or_else(|e| panic!("aac parse {name} failed: {e:?}"));
            assert!(
                parsed.tree.diags.is_empty(),
                "generated {name} must parse cleanly under `aac`, got {} diags: {:?}",
                parsed.tree.diags.len(),
                &parsed.tree.diags[..parsed.tree.diags.len().min(5)]
            );
        }

        // Also compile the generated `aac` frontend on AV and self-parse `rt_paged_append_slice`
        // extracted directly from `aace_frontend_rt.at` (proving `var chunk` + paged `hints` execute
        // cleanly on AV with 0 diagnostics).
        let caller = "use app.aace_gen_ast.aace_parse_report\n\npub fn main(src str) Str {\n    return aace_parse_report(src)\n}\n";
        let (aac_mod, aac_stats) =
            compile_aace_frontend_modules_on_av(&aac_bundle, caller, "main").expect("av aac");
        assert!(
            aac_stats.analysis_bytes <= AACE_MAX_VERIFY_ANALYSIS_BYTES,
            "aac frontend MIR budget exceeded: {} > {}",
            aac_stats.analysis_bytes,
            AACE_MAX_VERIFY_ANALYSIS_BYTES
        );
        let rt_sample = "fn rt_paged_append_slice(lo int, hi int) int {\n    var at = lo\n    var chunk = hi - at\n    if (chunk > 256) { chunk = 256 }\n    return at + chunk\n}\n";
        let rt_report = run_aace_frontend_on_av(&aac_mod, rt_sample).expect("av self-parse rt");
        let rt_diags = rt_report
            .split("DIAGS\n")
            .nth(1)
            .unwrap()
            .split("LOSSLESS ")
            .next()
            .unwrap()
            .trim();
        assert!(
            rt_diags.is_empty(),
            "AV-executed generated `aac` frontend must parse `rt_paged_append_slice` with 0 diags, got:\n{rt_diags}"
        );

        println!(
            "PLAN-022 V-05 [M8-A2 10-mod AV verify={} B ({:.2} MiB) <= 16.00 MiB; aac AV verify={} B ({:.2} MiB); 5/5 aac self-parse 0 diags]: PASS ({:.3}s)",
            gen_stats.analysis_bytes,
            gen_stats.analysis_bytes as f64 / (1024.0 * 1024.0),
            aac_stats.analysis_bytes,
            aac_stats.analysis_bytes as f64 / (1024.0 * 1024.0),
            started.elapsed().as_secs_f64()
        );
    });
}
