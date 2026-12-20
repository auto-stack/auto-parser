use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::codegen::{
    binop_code, classify_domain_decl_kind, codegen_bundle_specs, compile_auto_str_entry,
    emit_auto_ast_structs, encode_cst_wire, make_auto_fn_ident, run_loaded_str_entry_on_av,
    stage_id_of, CodegenIr,
};
use crate::error::{DialectDiagnostic, DialectError, Result};
use crate::load_grammar_any_with_overlays;
use crate::schema::compile_dialect;
use auto_parser_core::ParserSession;

/// Frozen Phase 7 schema / container / IR contract constants (`PLAN-019` T-01).
pub const FROZEN_GRAMMAR_SCHEMA_VERSION: &str = "2";
pub const FROZEN_APG_CONTAINER_VERSION: u16 = 2;
pub const FROZEN_DIALECT_SCHEMA_VERSION: u32 = 2;
pub const FROZEN_CODEGEN_IR_VERSION: u32 = 1;
pub const FROZEN_BOOTSTRAP_WIRE_MAGIC: &str = "APIR1";

/// Pure FIPS 180-4 SHA-256 digest returning 64 lowercase hex characters (zero extra crates).
pub fn sha256_hex(bytes: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(bytes.len() + 72);
    padded.extend_from_slice(bytes);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in padded.chunks_exact(64) {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        let _ = write!(out, "{word:08x}");
    }
    out
}

/// Validated summary of an `APIR1` bootstrap IR wire payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Apir1Summary {
    pub apg_version: u16,
    pub dialect_version: u32,
    pub ir_version: u32,
    pub generator_version: String,
    pub mode_name: String,
    pub grammar_name: String,
    pub grammar_id: String,
    pub source_hash: String,
    pub profile: String,
    pub rule_count: usize,
    pub token_count: usize,
    pub field_count: usize,
    pub diag_rule_count: usize,
}

fn escape_apir_field(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '|' => out.push_str("\\|"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }
    }
    out
}

fn join_u32_csv(items: &[u32]) -> String {
    let mut out = String::new();
    for (idx, v) in items.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(out, "{v}");
    }
    out
}

fn join_pair_csv(items: &[(u32, i32)]) -> String {
    let mut out = String::new();
    for (idx, (k, v)) in items.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(out, "{k}:{v}");
    }
    out
}

/// Collect ordered unwrap rule IDs, ensuring overlay-only `auto-source` dialects
/// also unwrap the universal CST top-level `item` wrapper rule.
pub(crate) fn collect_unwrap_rules(ir: &CodegenIr) -> Vec<u32> {
    let mut out = ir.unwrap_rules.clone();
    for (&kind, name) in &ir.rule_names {
        if name == "item" && !out.contains(&kind) {
            out.push(kind);
        }
    }
    out
}

/// Collect ordered `(kind, cls)` pairs matching `classify_top_item` (`1..=4`, `6`).
pub(crate) fn collect_top_item_pairs(ir: &CodegenIr) -> Vec<(u32, i32)> {
    let mut pairs = Vec::new();
    if let Some(pilot) = &ir.pilot_decls {
        if let Some(fm) = &pilot.file_mode {
            pairs.push((fm.rule_kind, 6));
        }
        for rd in &pilot.retired_decls {
            pairs.push((rd.rule_kind, 6));
        }
        if let Some(et) = &pilot.extern_type {
            pairs.push((et.rule_kind, 6));
        }
        for uf in &pilot.use_foreigns {
            pairs.push((uf.rule_kind, 6));
        }
        if let Some(up) = &pilot.use_py {
            pairs.push((up.rule_kind, 6));
        }
    } else {
        if let Some(fm) = &ir.fn_rule {
            pairs.push((fm.rule_kind, 1));
        }
        if let Some(rm) = &ir.record_rule {
            pairs.push((rm.rule_kind, 2));
        }
        if let Some(em) = &ir.enum_rule {
            pairs.push((em.rule_kind, 3));
        }
        if let Some(cm) = &ir.const_rule {
            pairs.push((cm.rule_kind, 4));
        }
    }
    pairs
}

/// Collect ordered `(kind, pilot_cls)` pairs for Wave 0 `classify_pilot_decl`.
pub(crate) fn collect_pilot_decl_pairs(ir: &CodegenIr) -> Vec<(u32, i32)> {
    let mut pairs = Vec::new();
    if let Some(pilot) = &ir.pilot_decls {
        if let Some(fm) = &pilot.file_mode {
            pairs.push((fm.rule_kind, 1));
        }
        for rd in &pilot.retired_decls {
            pairs.push((rd.rule_kind, 2));
        }
        if let Some(et) = &pilot.extern_type {
            pairs.push((et.rule_kind, 3));
        }
        for uf in &pilot.use_foreigns {
            pairs.push((uf.rule_kind, 4));
        }
        if let Some(up) = &pilot.use_py {
            pairs.push((up.rule_kind, 5));
        }
    }
    pairs
}

/// Collect ordered `(kind, w1_cls)` pairs for Wave 1 `classify_wave1_decl`.
pub(crate) fn collect_wave1_decl_pairs(ir: &CodegenIr) -> Vec<(u32, i32)> {
    let mut pairs = Vec::new();
    if let Some(w1) = &ir.wave1_decls {
        if let Some(m) = &w1.use_decl {
            pairs.push((m.rule, 1));
        }
        if let Some(m) = &w1.type_alias {
            pairs.push((m.rule, 2));
        }
        if let Some(m) = &w1.spec_decl {
            pairs.push((m.rule, 3));
        }
        if let Some(m) = &w1.ext_decl {
            pairs.push((m.rule, 4));
        }
        if let Some(m) = &w1.decl_attr {
            pairs.push((m.rule, 5));
        }
    }
    pairs
}

/// Collect ordered `(kind, dom_cls)` pairs for Wave 4 `classify_domain_decl`.
pub(crate) fn collect_domain_decl_pairs(ir: &CodegenIr) -> Vec<(u32, i32)> {
    let mut pairs = Vec::new();
    for (&kind, name) in &ir.rule_names {
        let cls = classify_domain_decl_kind(name);
        if cls != 0 {
            pairs.push((kind, cls));
        }
    }
    pairs
}

/// Encode `CodegenIr` into the canonical, deterministic, LF-only `APIR1` wire format
/// consumed by both Rust validation and pure Auto `auto-parser-auto`.
pub fn encode_apir1_wire(ir: &CodegenIr) -> Result<String> {
    let mut o = String::with_capacity(8192);
    let _ = writeln!(
        o,
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        FROZEN_BOOTSTRAP_WIRE_MAGIC,
        FROZEN_APG_CONTAINER_VERSION,
        FROZEN_DIALECT_SCHEMA_VERSION,
        FROZEN_CODEGEN_IR_VERSION,
        escape_apir_field(&ir.generator_version),
        escape_apir_field(ir.mode_name()),
        escape_apir_field(&ir.grammar_name),
        escape_apir_field(&ir.grammar_id),
        escape_apir_field(&ir.source_hash),
        escape_apir_field(&ir.profile),
    );

    let mut used = BTreeSet::new();
    for (&k, name) in &ir.rule_names {
        let sym = make_auto_fn_ident("kind_rule_", name, k, &mut used);
        let _ = writeln!(o, "RULE|{k}|{sym}");
    }
    for (&k, name) in &ir.token_names {
        let sym = make_auto_fn_ident("kind_tok_", name, k, &mut used);
        let _ = writeln!(o, "TOK|{k}|{sym}");
    }
    for (&f, name) in &ir.field_names {
        let sym = make_auto_fn_ident("field_id_", name, f, &mut used);
        let _ = writeln!(o, "FIELD|{f}|{sym}");
    }

    let _ = writeln!(o, "UNWRAP|{}", join_u32_csv(&collect_unwrap_rules(ir)));
    let _ = writeln!(o, "TOPSKIP|{}", join_u32_csv(&ir.top_skip_tokens));
    let _ = writeln!(o, "BLKSKIP|{}", join_u32_csv(&ir.block_skip_tokens));
    let _ = writeln!(o, "NOOP|{}", join_u32_csv(&ir.noop_rules));
    let _ = writeln!(o, "STMT|{}", join_u32_csv(&ir.stmt_rule_kinds));
    let _ = writeln!(o, "EXPR|{}", join_u32_csv(&ir.expr_rule_kinds));

    let _ = writeln!(o, "TOP|{}", join_pair_csv(&collect_top_item_pairs(ir)));
    let _ = writeln!(o, "PILOT|{}", join_pair_csv(&collect_pilot_decl_pairs(ir)));
    let _ = writeln!(o, "WAVE1|{}", join_pair_csv(&collect_wave1_decl_pairs(ir)));
    let _ = writeln!(o, "DOMAIN|{}", join_pair_csv(&collect_domain_decl_pairs(ir)));

    let binop_pairs: Vec<(u32, i32)> = ir.binops.iter().map(|(&k, op)| (k, binop_code(*op))).collect();
    let _ = writeln!(o, "BINOP|{}", join_pair_csv(&binop_pairs));

    let unary_pairs: Vec<(u32, i32)> = ir
        .unary_rules
        .iter()
        .map(|(&rk, u)| {
            let code = match u.op {
                ace_core::source::ast::UnaryOp::Neg => 1,
                ace_core::source::ast::UnaryOp::Not => 2,
            };
            (rk, code)
        })
        .collect();
    let _ = writeln!(o, "UNARY|{}", join_pair_csv(&unary_pairs));

    let mut diags: Vec<_> = ir.diag_rules.iter().collect();
    diags.sort_by_key(|d| d.id);
    for dr in diags {
        let _ = writeln!(
            o,
            "DIAG|{}|{}|{}|{}|{}|{}",
            dr.id,
            stage_id_of(&dr.stage),
            dr.on_rule.unwrap_or(0),
            dr.on_token.unwrap_or(0),
            escape_apir_field(&dr.code),
            escape_apir_field(&dr.message),
        );
    }
    let _ = writeln!(o, "END");

    validate_apir1_wire(&o)?;
    Ok(o)
}

fn apir_err(code: &'static str, msg: impl Into<String>) -> DialectError {
    DialectError::Schema(vec![DialectDiagnostic::unspanned(code, "bootstrap", msg.into())])
}

/// Strictly split a line on unescaped `|`.
fn split_apir_unescaped(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                cur.push('\\');
                cur.push(next);
            } else {
                cur.push('\\');
            }
        } else if ch == '|' {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    parts.push(cur);
    parts
}

/// Fail-closed validator for `APIR1` wire payloads.
pub fn validate_apir1_wire(wire: &str) -> Result<Apir1Summary> {
    let mut lines = wire.split('\n').filter(|l| !l.is_empty());
    let header = lines
        .next()
        .ok_or_else(|| apir_err("apir1.empty", "APIR1 wire is empty"))?;
    let h = split_apir_unescaped(header);
    if h.len() != 10 {
        return Err(apir_err(
            "apir1.header-arity",
            format!("expected 10 header fields, got {}", h.len()),
        ));
    }
    if h[0] != FROZEN_BOOTSTRAP_WIRE_MAGIC {
        return Err(apir_err(
            "apir1.bad-magic",
            format!("expected magic `{FROZEN_BOOTSTRAP_WIRE_MAGIC}`, got `{}`", h[0]),
        ));
    }
    let apg_version: u16 = h[1]
        .parse()
        .map_err(|_| apir_err("apir1.bad-apg-version", format!("bad apg_version `{}`", h[1])))?;
    let dialect_version: u32 = h[2].parse().map_err(|_| {
        apir_err(
            "apir1.bad-dialect-version",
            format!("bad dialect_version `{}`", h[2]),
        )
    })?;
    let ir_version: u32 = h[3]
        .parse()
        .map_err(|_| apir_err("apir1.bad-ir-version", format!("bad ir_version `{}`", h[3])))?;

    if apg_version != FROZEN_APG_CONTAINER_VERSION
        || dialect_version != FROZEN_DIALECT_SCHEMA_VERSION
        || ir_version != FROZEN_CODEGEN_IR_VERSION
    {
        return Err(apir_err(
            "apir1.version-mismatch",
            format!(
                "expected frozen versions ({FROZEN_APG_CONTAINER_VERSION}, {FROZEN_DIALECT_SCHEMA_VERSION}, {FROZEN_CODEGEN_IR_VERSION}), got ({apg_version}, {dialect_version}, {ir_version})"
            ),
        ));
    }

    for (label, val) in [
        ("generator_version", &h[4]),
        ("mode_name", &h[5]),
        ("grammar_name", &h[6]),
        ("grammar_id", &h[7]),
        ("source_hash", &h[8]),
        ("profile", &h[9]),
    ] {
        if val.is_empty() {
            return Err(apir_err(
                "apir1.empty-header-field",
                format!("APIR1 header field `{label}` cannot be empty"),
            ));
        }
    }

    let mut rule_count = 0usize;
    let mut token_count = 0usize;
    let mut field_count = 0usize;
    let mut diag_rule_count = 0usize;
    let mut seen_diag_codes = BTreeSet::new();
    let mut saw_end = false;

    for line in lines {
        if line == "END" {
            saw_end = true;
            break;
        }
        let f = split_apir_unescaped(line);
        match f[0].as_str() {
            "RULE" => {
                if f.len() != 3 || f[1].parse::<u32>().is_err() || f[2].is_empty() {
                    return Err(apir_err("apir1.bad-rule", format!("invalid RULE record: `{line}`")));
                }
                rule_count += 1;
            }
            "TOK" => {
                if f.len() != 3 || f[1].parse::<u32>().is_err() || f[2].is_empty() {
                    return Err(apir_err("apir1.bad-tok", format!("invalid TOK record: `{line}`")));
                }
                token_count += 1;
            }
            "FIELD" => {
                if f.len() != 3 || f[1].parse::<u32>().is_err() || f[2].is_empty() {
                    return Err(apir_err("apir1.bad-field", format!("invalid FIELD record: `{line}`")));
                }
                field_count += 1;
            }
            "UNWRAP" | "TOPSKIP" | "BLKSKIP" | "NOOP" | "STMT" | "EXPR" => {
                if f.len() != 2 {
                    return Err(apir_err("apir1.bad-list", format!("invalid list record: `{line}`")));
                }
                if !f[1].is_empty() {
                    for tok in f[1].split(',') {
                        if tok.parse::<u32>().is_err() {
                            return Err(apir_err(
                                "apir1.bad-list-elem",
                                format!("invalid u32 `{tok}` in `{}`", f[0]),
                            ));
                        }
                    }
                }
            }
            "TOP" | "PILOT" | "WAVE1" | "DOMAIN" | "BINOP" | "UNARY" => {
                if f.len() != 2 {
                    return Err(apir_err("apir1.bad-map", format!("invalid map record: `{line}`")));
                }
                if !f[1].is_empty() {
                    for pair in f[1].split(',') {
                        let Some((k, v)) = pair.split_once(':') else {
                            return Err(apir_err(
                                "apir1.bad-pair",
                                format!("invalid pair `{pair}` in `{}`", f[0]),
                            ));
                        };
                        if k.parse::<u32>().is_err() || v.parse::<i32>().is_err() {
                            return Err(apir_err(
                                "apir1.bad-pair-value",
                                format!("invalid pair numbers `{pair}` in `{}`", f[0]),
                            ));
                        }
                    }
                }
            }
            "DIAG" => {
                if f.len() != 7 {
                    return Err(apir_err("apir1.bad-diag", format!("invalid DIAG record: `{line}`")));
                }
                let id: u32 = f[1]
                    .parse()
                    .map_err(|_| apir_err("apir1.bad-diag-id", format!("bad diag id `{}`", f[1])))?;
                let stage_id: u32 = f[2].parse().map_err(|_| {
                    apir_err("apir1.bad-diag-stage", format!("bad diag stage `{}`", f[2]))
                })?;
                let rule_id: u32 = f[3].parse().map_err(|_| {
                    apir_err("apir1.bad-diag-rule", format!("bad diag rule `{}`", f[3]))
                })?;
                let tok_id: u32 = f[4].parse().map_err(|_| {
                    apir_err("apir1.bad-diag-tok", format!("bad diag tok `{}`", f[4]))
                })?;
                if id == 0 || !(1..=5).contains(&stage_id) || (rule_id == 0 && tok_id == 0) {
                    return Err(apir_err(
                        "apir1.bad-diag-fields",
                        format!("invalid DIAG numeric bounds: `{line}`"),
                    ));
                }
                if f[5].trim().is_empty() || !seen_diag_codes.insert(f[5].clone()) {
                    return Err(apir_err(
                        "apir1.bad-diag-code",
                        format!("empty or duplicate DIAG code `{}`", f[5]),
                    ));
                }
                if f[6].trim().is_empty() {
                    return Err(apir_err(
                        "apir1.bad-diag-msg",
                        format!("empty DIAG message for `{}`", f[5]),
                    ));
                }
                diag_rule_count += 1;
            }
            other => {
                return Err(apir_err(
                    "apir1.unknown-tag",
                    format!("unknown APIR1 record tag `{other}`"),
                ));
            }
        }
    }

    if !saw_end {
        return Err(apir_err("apir1.missing-end", "missing APIR1 `END` trailer"));
    }

    Ok(Apir1Summary {
        apg_version,
        dialect_version,
        ir_version,
        generator_version: h[4].clone(),
        mode_name: h[5].clone(),
        grammar_name: h[6].clone(),
        grammar_id: h[7].clone(),
        source_hash: h[8].clone(),
        profile: h[9].clone(),
        rule_count,
        token_count,
        field_count,
        diag_rule_count,
    })
}

/// One dialect input for Stage B bootstrap fixed-point verification.
#[derive(Debug, Clone)]
pub struct BootstrapInputSpec {
    pub name: String,
    pub grammar: PathBuf,
    pub overlays: Vec<PathBuf>,
    pub profile: Option<String>,
    pub dialect: PathBuf,
}

/// Receipt for a single dialect verified across Gen1 (Rust), Gen2 (Auto on AV), Gen3 (fresh Auto on AV).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapDialectReceipt {
    pub name: String,
    pub profile: String,
    pub grammar_id: String,
    pub source_hash: String,
    pub bytes: usize,
    pub gen1_sha256: String,
    pub gen2_sha256: String,
    pub gen3_sha256: String,
    pub fixed_point_ok: bool,
    pub gen2_av_exec_ok: bool,
}

/// Complete Stage B 0-Byte-Diff bootstrap fixed-point verification report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapFixedPointReport {
    pub schema_version: u32,
    pub frozen_grammar_schema: String,
    pub frozen_apg_version: u16,
    pub frozen_dialect_schema: u32,
    pub frozen_codegen_ir_version: u32,
    pub bootstrap_wire_magic: String,
    pub generator_version: String,
    pub auto_parser_auto_sha256: String,
    pub all_fixed_points_match: bool,
    pub dialects: Vec<BootstrapDialectReceipt>,
}

/// Load `BootstrapInputSpec` entries directly from an Atom `codegen-bundle` manifest.
pub fn load_bootstrap_specs_from_manifest(manifest_path: &Path) -> Result<Vec<BootstrapInputSpec>> {
    let specs = codegen_bundle_specs(manifest_path)?;
    Ok(specs
        .into_iter()
        .map(|s| BootstrapInputSpec {
            name: s.name,
            grammar: s.grammar,
            overlays: s.overlays,
            profile: s.profile,
            dialect: s.dialect,
        })
        .collect())
}

fn first_diff_context(a: &[u8], b: &[u8]) -> String {
    let min_len = a.len().min(b.len());
    for i in 0..min_len {
        if a[i] != b[i] {
            let s = i.saturating_sub(32);
            let ea = (i + 32).min(a.len());
            let eb = (i + 32).min(b.len());
            return format!(
                "first diff at byte {i} (len_a={}, len_b={}):\n  a: {:?}\n  b: {:?}",
                a.len(),
                b.len(),
                String::from_utf8_lossy(&a[s..ea]),
                String::from_utf8_lossy(&b[s..eb])
            );
        }
    }
    format!("length mismatch only: len_a={}, len_b={}", a.len(), b.len())
}

/// Execute the complete Stage B bootstrap fixed-point gate:
/// - **Gen1**: Rust `emit_auto_ast_structs(&ir)`
/// - **Gen2**: `auto-parser-auto` compiled to AV `.abc` executing `codegen_auto_frontend(&apir)` on AV VM
/// - **Gen3**: Fresh independent AV `.abc` compilation of `auto-parser-auto` executing the same `apir`
/// Also verifies that `Gen2` itself compiles and runs `project_cst_canonical` on real AV VM.
pub fn run_bootstrap_fixed_point(
    auto_parser_auto_path: &Path,
    specs: &[BootstrapInputSpec],
) -> Result<BootstrapFixedPointReport> {
    if specs.is_empty() {
        return Err(apir_err("bootstrap.empty-specs", "no dialects specified for bootstrap verification"));
    }

    let auto_compiler_bytes = fs::read(auto_parser_auto_path)
        .map_err(|e| DialectError::io(auto_parser_auto_path.display().to_string(), e))?;
    let auto_parser_auto_sha256 = sha256_hex(&auto_compiler_bytes);
    let auto_compiler_src = std::str::from_utf8(&auto_compiler_bytes)
        .map_err(|e| apir_err("bootstrap.non-utf8", format!("auto_parser_auto.at is not UTF-8: {e}")))?;

    // Compile two independent AV `.abc` compiler generations (`gen2_compiler`, `gen3_compiler`).
    let gen2_compiler = compile_auto_str_entry(auto_compiler_src, "codegen_auto_frontend")?;
    let gen3_compiler = compile_auto_str_entry(auto_compiler_src, "codegen_auto_frontend")?;

    let mut receipts = Vec::with_capacity(specs.len());
    let mut all_ok = true;

    for spec in specs {
        let grammar = load_grammar_any_with_overlays(
            &spec.grammar,
            spec.profile.as_deref(),
            &spec.overlays,
        )?;
        let dialect_src = fs::read_to_string(&spec.dialect)
            .map_err(|e| DialectError::io(spec.dialect.display().to_string(), e))?;
        let dialect = compile_dialect(&dialect_src, &grammar)?;
        let mut ov_srcs = Vec::with_capacity(spec.overlays.len());
        for op in &spec.overlays {
            ov_srcs.push(
                fs::read_to_string(op)
                    .map_err(|e| DialectError::io(op.display().to_string(), e))?,
            );
        }
        let ov_bytes: Vec<&[u8]> = ov_srcs.iter().map(|s| s.as_bytes()).collect();
        let source_hash = crate::codegen::compute_codegen_source_hash_with_options(
            &grammar.grammar_id().to_string(),
            dialect_src.as_bytes(),
            &ov_bytes,
            crate::codegen::CodegenLang::Auto,
            &crate::codegen::CodegenOptions {
                auto_mode: crate::codegen::AutoCodegenMode::AstStructs,
                ..crate::codegen::CodegenOptions::default()
            },
        );
        let ir = CodegenIr::build(&grammar, &dialect, source_hash.clone())?;

        // Gen1: Rust reference emitter
        let gen1 = emit_auto_ast_structs(&ir)?;
        let gen1_sha = sha256_hex(gen1.as_bytes());

        // Canonical APIR1 wire
        let apir = encode_apir1_wire(&ir)?;

        // Gen2: pure Auto `auto-parser-auto` executed on AV VM
        let gen2 = run_loaded_str_entry_on_av(&gen2_compiler, &apir)?;
        let gen2_sha = sha256_hex(gen2.as_bytes());

        // Gen3: fresh independent AV `.abc` generation executed on AV VM
        let gen3 = run_loaded_str_entry_on_av(&gen3_compiler, &apir)?;
        let gen3_sha = sha256_hex(gen3.as_bytes());

        if gen1.as_bytes() != gen2.as_bytes() {
            return Err(apir_err(
                "bootstrap.gen1-gen2-mismatch",
                format!(
                    "Gen1 vs Gen2 byte mismatch for `{}`: {}",
                    spec.name,
                    first_diff_context(gen1.as_bytes(), gen2.as_bytes())
                ),
            ));
        }
        if gen2.as_bytes() != gen3.as_bytes() {
            return Err(apir_err(
                "bootstrap.gen2-gen3-mismatch",
                format!(
                    "Gen2 vs Gen3 byte mismatch for `{}`: {}",
                    spec.name,
                    first_diff_context(gen2.as_bytes(), gen3.as_bytes())
                ),
            ));
        }

        // Verify Gen2 output itself compiles and runs `project_cst_canonical` on real AV VM.
        let gen2_frontend = compile_auto_str_entry(&gen2, "project_cst_canonical")?;
        let empty_sess = ParserSession::new(grammar.clone(), "")?;
        let empty_wire = encode_cst_wire(&empty_sess);
        let canonical = run_loaded_str_entry_on_av(&gen2_frontend, &empty_wire)?;
        let gen2_av_exec_ok = canonical.starts_with("OK|") || canonical.starts_with("DIAG|");
        if !gen2_av_exec_ok {
            return Err(apir_err(
                "bootstrap.gen2-exec-failed",
                format!("Gen2 frontend `{}` produced unexpected output: `{canonical}`", spec.name),
            ));
        }

        let fixed_point_ok = gen1_sha == gen2_sha && gen2_sha == gen3_sha;
        all_ok &= fixed_point_ok && gen2_av_exec_ok;

        receipts.push(BootstrapDialectReceipt {
            name: spec.name.clone(),
            profile: spec.profile.clone().unwrap_or_else(|| ir.profile.clone()),
            grammar_id: ir.grammar_id,
            source_hash,
            bytes: gen1.len(),
            gen1_sha256: gen1_sha,
            gen2_sha256: gen2_sha,
            gen3_sha256: gen3_sha,
            fixed_point_ok,
            gen2_av_exec_ok,
        });
    }

    Ok(BootstrapFixedPointReport {
        schema_version: 1,
        frozen_grammar_schema: FROZEN_GRAMMAR_SCHEMA_VERSION.to_string(),
        frozen_apg_version: FROZEN_APG_CONTAINER_VERSION,
        frozen_dialect_schema: FROZEN_DIALECT_SCHEMA_VERSION,
        frozen_codegen_ir_version: FROZEN_CODEGEN_IR_VERSION,
        bootstrap_wire_magic: FROZEN_BOOTSTRAP_WIRE_MAGIC.to_string(),
        generator_version: crate::codegen::GENERATOR_VERSION.to_string(),
        auto_parser_auto_sha256,
        all_fixed_points_match: all_ok,
        dialects: receipts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn apir1_validator_fails_closed() {
        let valid = "APIR1|2|2|1|0.1.0|full-dialect|demo|abc123|deadbeef|auto\nRULE|10000|kind_rule_program\nTOK|0|kind_tok_ws\nFIELD|0|field_id_name\nUNWRAP|\nTOPSKIP|\nBLKSKIP|\nNOOP|\nSTMT|\nEXPR|\nTOP|\nPILOT|\nWAVE1|\nDOMAIN|\nBINOP|\nUNARY|\nDIAG|1|1|10000|0|demo.err|bad input\nEND\n";
        let sum = validate_apir1_wire(valid).expect("valid apir1");
        assert_eq!(sum.rule_count, 1);
        assert_eq!(sum.diag_rule_count, 1);

        assert!(validate_apir1_wire(&valid.replace("APIR1|", "APIR0|")).is_err());
        assert!(validate_apir1_wire(&valid.replace("|2|2|1|", "|9|2|1|")).is_err());
        assert!(validate_apir1_wire(&valid.replace("END\n", "")).is_err());
        assert!(validate_apir1_wire(&valid.replace("bad input", "   ")).is_err());
        let dup = valid.replace(
            "END\n",
            "DIAG|2|1|10000|0|demo.err|duplicate code\nEND\n",
        );
        assert!(validate_apir1_wire(&dup).is_err());
    }
}
