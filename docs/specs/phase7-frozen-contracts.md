# Phase 7 Frozen Contracts (`PLAN-019`)

> **Status**: Frozen (`2026-12-20`) · **Scope**: `grammar-schema/2` · `APG2` · `dialect-schema/2` · `CodegenIr/v1` · `APIR1` · Stage A/B Bootstrap ABI

---

## 1. Frozen Schema & Container Versions

| Layer | Frozen Version | Constant (`auto_parser_dialect::bootstrap`) | Compatibility Rule |
| :--- | :--- | :--- | :--- |
| Grammar Schema | `"2"` (`scanner/3`, `parser/4`) | `FROZEN_GRAMMAR_SCHEMA_VERSION` | Breaking changes require a new major schema version |
| `.apg` Container | `2` (`APG2` + `OVM1` overlay manifest) | `FROZEN_APG_CONTAINER_VERSION` | `APG1` remains readable; bootstrap verifies `APG2` compatibility |
| Dialect Schema | `2` (`dialect(version: 2, ...)`) | `FROZEN_DIALECT_SCHEMA_VERSION` | Covers `wave1-decls`, `pilot-decls`, `diag-rules`, `units` |
| Codegen IR | `1` | `FROZEN_CODEGEN_IR_VERSION` | Canonical deterministic IR shared by Rust & Auto emitters |
| Bootstrap Wire | `"APIR1"` | `FROZEN_BOOTSTRAP_WIRE_MAGIC` | Line-oriented LF-only pipe-delimited IR wire for `auto-parser-auto` |
| Generator Version | `"0.1.0"` | `auto_parser_dialect::GENERATOR_VERSION` | Kept invariant so `auto-lang` `bundle-lock.json` stays 0-drift |

---

## 2. Canonical `APIR1` Wire Format

Every line is UTF-8, LF-terminated (`\n`), pipe-delimited (`|`). No timestamps, random seeds, or absolute host paths may appear in `APIR1`.

1. **Header** (line 1):
   `APIR1|<apg_ver>|<dialect_ver>|<ir_ver>|<generator_version>|<mode_name>|<grammar_name>|<grammar_id>|<source_hash>|<profile>`
2. **Symbol Records** (sorted ascending by `kind`/`id`, identifiers pre-sanitized identically to Rust `make_auto_fn_ident`):
   - `RULE|<kind>|<sym>`
   - `TOK|<kind>|<sym>`
   - `FIELD|<id>|<sym>`
3. **Dispatch Lists** (ascending comma-separated integers, or empty):
   - `UNWRAP|<csv>`
   - `TOPSKIP|<csv>`
   - `BLKSKIP|<csv>`
   - `NOOP|<csv>`
   - `STMT|<csv>`
   - `EXPR|<csv>`
4. **Classifier Tables** (comma-separated `<kind>:<class>` pairs):
   - `TOP|<csv>` — `1=fn`, `2=record`, `3=enum`, `4=const`, `6=pilot-decl`
   - `PILOT|<csv>` — `1=file-mode`, `2=retired-decl`, `3=extern-type`, `4=use-foreign`, `5=use-py`
   - `WAVE1|<csv>` — `1=use-decl`, `2=type-alias`, `3=spec-decl`, `4=ext-decl`, `5=decl-attr`
   - `DOMAIN|<csv>` — `1=cfg-document-item`, `2=cfg-document-slot`, `3=age-node-item`, `4=age-node-c-item`, `5=age-store-item`, `6=age-design-member`
   - `BINOP|<csv>` — `<tok_kind>:<binop_code>` (`1..18`)
   - `UNARY|<csv>` — `<rule_kind>:<1=Neg|2=Not>`
5. **Diagnostic Rules** (sorted ascending by 1-based `id`):
   - `DIAG|<id>|<stage_id>|<rule_or_0>|<tok_or_0>|<code>|<escaped_msg>`
   - Escaping: `\` → `\\`, `|` → `\|`, `\n` → `\n`, `\r` → `\r`, `"` → `\"`
6. **Trailer**:
   - `END`

### Fail-Closed Validation Rules (enforced identically in Rust & Auto)

- Magic must equal `APIR1`; versions must equal `(2, 2, 1)`.
- `generator_version`, `mode_name`, `grammar_name`, `grammar_id`, `source_hash`, `profile` must be non-empty.
- Every `DIAG` must have `id >= 1`, `stage_id in 1..=5`, at least one target (`rule > 0 || tok > 0`), unique non-empty `code`, and non-empty `msg`.
- `END` trailer must be present; unknown record tags are rejected.

---

## 3. Stage A Auto Frontend ABI (`--lang auto --auto-mode ast`)

- Existing `wire-parity` and `ast_*` `(wire str) int` entries remain 100% backward compatible.
- Stage A adds:
  - `AutoDiagQuad { stage_id int; code_id int; start int; end int; rule_id int }`
  - `AutoWaveSummary { wave0_pilot_count int; wave1_decl_count int; wave2_stmt_count int; wave2_expr_count int; wave3_diag_rule_count int; wave4_domain_count int }`
  - `classify_pilot_decl(kind int) int`
  - `classify_wave1_decl(kind int) int`
  - `classify_domain_decl(kind int) int`
  - `diag_rule_code_str(id int) Str`
  - `diag_rule_msg_str(id int) Str`
  - `project_cst_waves(wire str) AutoWaveSummary`
  - `project_cst_canonical(wire str) Str` (`av.text-entry.str/1`):
    - OK: `OK|fn=<n>|rec=<n>|enum=<n>|const=<n>|ext=<n>|stmt=<n>|expr=<n>|w0=<n>|w1=<n>|w4=<n>|chk=<acc>`
    - Diag: `DIAG|stage=<sid>|code=<code_or_id>|span=<start>..<end>|msg=<msg>`
- Zero Rust runtime dependencies, zero `auto_parser_*` imports, zero external stdlib imports.

---

## 4. Stage B Bootstrap Fixed Point (`Gen1 == Gen2 == Gen3`)

- **Entry point**: `fn codegen_auto_frontend(apir str) Str` in `bootstrap/auto-parser-auto/auto_parser_auto.at` (pure `SourceProfile::Auto`).
- **Generations**:
  - **Gen1**: Rust reference `emit_auto_ast_structs(&ir)` bytes.
  - **Gen2**: `auto_parser_auto.at` compiled to verified AV `.abc` and executed on `APIR1` wire via real AV VM.
  - **Gen3**: Fresh independent AV `.abc` build of `auto_parser_auto.at` (parsed via default `ace-frontend-autoparser` path) executed on the same `APIR1` wire.
- **Invariant**: `SHA256(Gen1) == SHA256(Gen2) == SHA256(Gen3)` (0-Byte-Diff), plus `Gen2` itself compiles and executes `project_cst_canonical` on real AV VM, plus 1-byte tamper negative control changes SHA-256 immediately.
- **Reference Freeze**: Once `PLAN-019` archives, Rust `auto-parser` stays frozen as the offline reference/oracle generator while `auto-parser-auto` holds the verified `--lang auto` fixed point.
