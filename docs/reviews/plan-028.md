---
plan_id: PLAN-028
plan_revision: 1
review_scope: final
verdict: pass
reviewed_commit: 939d0eb2e340911c487a1c463c841dfaa7801f45
reviewed_at: 2026-12-25
reviewer: Independent Review Subagent (separate read-only review context, no implementation edits)
worktree: /home/zpm/.codex/worktrees/parser-028/auto-parser
branch: plan-028-dev
base_commit: 3f11ce8b121f4b68ebdc2f1665b935db601ebe6f
---

# PLAN-028 · Final Independent Review (`V-05` / `AC-04`)

## 1. Frozen Baseline & Identity Ledger

- **Scope & Verdict**: `review_scope: final` · `verdict: pass` · `reviewed_commit: 939d0eb2e340911c487a1c463c841dfaa7801f45`
- **Reviewer Identity & Limits**: Independent review subagent running in a separate context from implementation; did not modify any `.at`, `.rs`, or Cargo files. Review covers Spark Linux ARM64 (`aarch64-unknown-linux-gnu`) against the frozen `plan-028-dev` worktree; Windows/Aunix verification, cross-repo `PLAN-1461` plugin consumption, and `PLAN-022` full bootstrap remain outside PLAN-028 scope.
- **Repository & Worktree**:
  - `auto-parser` worktree: `/home/zpm/.codex/worktrees/parser-028/auto-parser` (`plan-028-dev`, base `main@3f11ce8b121f4b68ebdc2f1665b935db601ebe6f`)
  - Implementation commit (`reviewed_commit`): `939d0eb2e340911c487a1c463c841dfaa7801f45` (`feat(m5): add pure Auto overlay direct reader and V-01..V-04 verification suite (PLAN-028)`, 2 files added: `bootstrap/auto-parser-auto/overlay_reader.at` +1,010 lines, `crates/auto-parser-dialect/tests/plan028_overlay_reader.rs` +1,263 lines)
  - Read-only sibling `auto-lang` host worktree: `/home/zpm/.codex/worktrees/parser-028/auto-lang` (detached `7f98e9c2a6839ae13bae692f6db83c4b490b60e4`, clean)
  - Artifact input root (`PARSER028_INPUT_ROOT`): `/home/zpm/autostack/plan-artifacts/parser-plan-028/c4`
- **Toolchain & File Digests**:
  - `rustc 1.100.1 (20ddd0171 2026-11-25)` / `cargo 1.100.1 (3acc79c0c 2026-11-05)` (`RUSTC_WRAPPER=""`)
  - `bootstrap/auto-parser-auto/overlay_reader.at`: `sha256: c153552143cd70c2bd28b9f2cf77df22f05f787cc31862d87e7d13bf167c8d34`
  - `crates/auto-parser-dialect/tests/plan028_overlay_reader.rs`: `sha256: ab8d5d97a67045a1109cbc14569517cad90765654ee823f00adffa9bc182c5f2`
  - Committed `Cargo.lock` (`HEAD:Cargo.lock`): `sha256: e33f47a62a0d4be5f1cfaf0cabdb25ee9507015da83c0143189a8848b6eca640`
- **Three-Source C4 Grammar Identity Verification (Disk vs Git Blobs)**:

| Grammar File | PLAN-028 §6 Expected SHA-256 | `$P/c4` Disk | C4 (`a62544e3e8`) | M2 (`67eb8bdc2d`) | Sibling `master@7f98e9c2a6` |
|---|---|---|---|---|---|
| `grammars/auto-source.at` | `f5d5b424d6fb98207410b9eab2d0864fd2b5ab8d7f977f0bfdef66fa1a55a988` | Exact match | Exact match | Exact match | Exact match |
| `grammars/overlays/auto-age.at` | `57851d77d36eda0bd4cd0f58c2263b48dc195c186fe97518ac18c8db906d68a9` | Exact match | Exact match | Exact match | Exact match |
| `grammars/overlays/auto-ui-component.at` | `b953c2489738e3172e73087fe0cda9c7d664af5156b0a32444e08c1a4bc64c24` | Exact match | Exact match | Exact match | Exact match |

## 2. Hygiene, Lock & Implementation Audit

### 2.1 Repository Hygiene & `Cargo.lock` Delta
- **Git & Tree**: `HEAD` confirmed `939d0eb2e340911c487a1c463c841dfaa7801f45`; clean working tree before and after replay (`Cargo.lock` restored via `git checkout -- Cargo.lock`); zero symlinks found under the worktree (`find ... -type l` empty); both added files are LF-only (`ASCII text` / `UTF-8 text`, zero `\r`).
- **Formatting & Warnings**:
  - `rustfmt --edition 2021 --check crates/auto-parser-dialect/tests/plan028_overlay_reader.rs` -> PASS.
  - `cargo check --offline -j 4 -p auto-parser-core -p auto-parser-dialect --tests` -> **0 warnings** in `auto-parser-core` and `auto-parser-dialect` (all warnings in build logs originate solely from read-only sibling `auto-lang` crates and the pre-existing `workspace.package.readme` manifest notice).
- **`--locked` vs `--offline` Verification**:
  - `cargo test --offline --locked -j 4 -p auto-parser-dialect --test plan028_overlay_reader --no-run` exits with `101` (`cannot update the lock file .../Cargo.lock because --locked was passed to prevent this`).
  - Inspecting `git diff -U15 Cargo.lock` after `--offline` build confirms the delta is **solely** the exact 1-line Linux aarch64 `ace-native` dependency addition `+ "rustix",` previously documented in PLAN-027 §9. No other package or version changed, and `Cargo.lock` remains untouched in Git.

### 2.2 Deep Audit of `bootstrap/auto-parser-auto/overlay_reader.at`
- **Zero `std.*` / Zero External Imports**: Verified by full file read and grep; zero `use` statements and zero `std.*` calls. Uses only built-in `SourceProfile::Auto` primitives (`List<Str>`, `List<int>`, `Str`, `str`, `int`, `bool`).
- **Genuine Pure Auto Scanning & Parsing**:
  - Zero hardcoded sample strings (`auto-age`, `auto-ui-component`, `age-overlay-marker`, `ui-overlay-marker`, `age_overlay`, `ui_overlay`, etc. appear only in lines 3–4 doc comments).
  - Zero Rust pre-tokenization, zero APIR1 preprocessing, and zero fallback on failure.
  - Separates Unicode scalar indices (`scan_i`, `cur_lo`, `cur_hi` for `str.char_at` / `str.slice`) from exact UTF-8 byte offsets (`scan_b`, `cur_blo`, `cur_bhi` accumulated via `ov_utf8_len`), accurately handling multi-byte UTF-8 comments (`—`, Chinese, 4-byte emoji) and LF/CRLF line endings.
  - String values report inner half-open UTF-8 byte ranges `[start, end)` excluding surrounding quotes; unexpected string tokens report outer ranges `[start-1, end+1)` including quotes.
- **Error Discipline & Purity**:
  - Single-line error output (`ERR <CATEGORY> <start>..<end> <detail>\n`) with zero partial fact emission (`ov_emit_facts` is invoked only after all structural, trailing-input, and semantic checks pass).
  - Accurate first-error spans: EOF at `[len, len)`, duplicates at the 2nd key occurrence, missing fields at closing `)`/`}`, wrong `extends` at inner string range, dangling `of` at inner `of` string range.
  - Explicit separation of true errors (`ERR_DUPLICATE_FIELD`, `ERR_MISSING_FIELD`, `ERR_WRONG_BASE`, `ERR_INVALID_VALUE`, `ERR_DANGLING_REF`, `ERR_UNCLOSED_STRING`, `ERR_MISSING_RBRACE`, `ERR_EXTRA_BLOCK`, `ERR_TRAILING_INPUT`, `ERR_UNEXPECTED_EOF`, etc.) from valid-but-out-of-subset Atom syntax (`ERR_UNSUPPORTED`: `multi-contextual-name`, `section:extend`, `multi-rule`, `step:alt`, `rule-params`, `token-kind:*`, `field-order:*`, `string-escape`, `block-comment`, `multi-step`, `contextual-params`).
  - Zero global mutable state (`st`, `vals`, `spans` allocated fresh per `read_overlay` call); guaranteed zero cross-call contamination.
  - AV ownership verification budget: `analysis_bytes = 8,576,880 B` <= `16,777,216 B` (`AACE_MAX_VERIFY_ANALYSIS_BYTES`, 51.1% of limit).

### 2.3 Deep Audit of `crates/auto-parser-dialect/tests/plan028_overlay_reader.rs`
- **Zero Implicit Builds**: Verified no `std::process::Command`, `cargo`, or `rustc` invocations anywhere in the test crate or helpers; `compile_auto_str_entry` executes purely in-process AV compilation/verification (`parse_program_with` -> `compile_program_parts` -> `verify_auto_language` -> `lower_checked_auto_language` -> `verify_mir` -> `encode_abc` -> `decode_abc` -> `verify_abc`).
- **Explicit Input Root & SHA-256 Guard**:
  - `resolve_explicit_input_root` refuses unset/empty `PARSER028_INPUT_ROOT` with no fallback to default repo paths. Independently verified at runtime by unsetting `PARSER028_INPUT_ROOT` (`rc=101`, explicit panic message).
  - `load_verified_c4_inputs` verifies SHA-256 of all three C4 files; V-01 tests missing overlay, missing base grammar, and single-byte tampered overlay rejection.
- **Genuine 3-Way Oracle**:
  - Path (a): Pure Auto `overlay_reader.at` executed via AV `execute_entry_text` on raw UTF-8 source bytes.
  - Path (b): Independent Rust reference `auto_parser_core::compile_grammar_with_overlays` for `(age-h0, auto-age.at)` and `(age-component, auto-ui-component.at)`, checking compiled program name, `OverlayManifest` base name/BLAKE3, overlay name/revision/BLAKE3, and cross-checking Auto reader header facts against manifest.
  - Path (c): Handwritten `EXPECTED_AUTO_AGE` / `EXPECTED_AUTO_UI_COMPONENT` expectations, per-fact UTF-8 byte-slice verification against raw source bytes, quote-boundary verification, `rule.step.resolved` span equality against `contextual.id`, and bidirectional swapped-expectation negative controls.

## 3. Acceptance Criteria Evidence Map (`AC-01`..`AC-04`)

| Criterion | Owner | Verification & Evidence | Status |
|---|---|---|---|
| `AC-01` (`V-01`) | work / verified in review | Verified worktree/branch/commits, C4/M2/`master` blob parity, 1-line `Cargo.lock` delta, `plan021` `t05` prototype (1/1 PASS in dev & release), `v01_input_root_identity_and_missing_or_tampered_rejection` PASS (missing env, empty env, missing overlay, missing base, tampered SHA-256 all rejected), plus live unset-env negative control (`rc=101`). Zero external writes, zero C4 re-lock. | **PASS** |
| `AC-02` (`V-02`, `V-03`) | work / verified in review | `v02_real_c4_overlays_three_way_check_and_swapped_expectation_negative` PASS: both real C4 overlays read directly by pure Auto on AV; all 11 ordered facts, inner UTF-8 byte slices, em-dash `+2` byte shift, local reference resolution, independent Rust manifest cross-check, and bidirectional swapped-expectation rejections verified. `v03_variants_utf8_crlf_replay_and_error_recovery` PASS: spelling mutation, synchronized decl+ref rename + revision 2 (also Rust-verified), Chinese+emoji comments + CRLF offset-only shift, cold vs warm `A -> B -> A` replay parity. | **PASS** |
| `AC-03` (`V-03`, `V-04`) | work / verified in review | `v03` confirms 4 consecutive errors do not pollute subsequent clean reads of A and B. `v04_negative_controls_true_errors_and_unsupported_subset` PASS: 19 true-error assertions (duplicate fields, missing fields, wrong base, invalid/zero/negative/overflow revision, dangling `of` also rejected by Rust reference, unclosed string, missing `}` at EOF `[len,len)` and mid-file, extra inner/top blocks, trailing garbage, empty/comment-only EOF, first-error-only ordering) + 9 explicit `ERR_UNSUPPORTED` assertions (including Rust-accepted valid multi-contextual overlay). Zero partial output, zero hangs. | **PASS** |
| `AC-04` (`V-05`) | review | Independent audit bound to `reviewed_commit: 939d0eb2e340911c487a1c463c841dfaa7801f45`. Confirmed genuine pure Auto reader (zero preprocessing/APIR1/hardcoding/fallback), zero implicit builds, zero warnings on `auto-parser-*`, `rustfmt` PASS, dev & release replays all <=10.000s, SD-01 scope verified. | **PASS** |

## 4. Independent Session Replay & Timing Report

- **Machine Occupancy Check**:
  - Initial dev replay coincided briefly with a competing `lang-1457` build; dev test targets were already prebuilt (`0.128s` no-run check) and all cases still completed well under 2s.
  - Before release replay, observed competing `lang-1460` / `ui-292` builds and waited 55s (30s + 25s bounded checks) until machine occupancy confirmed **IDLE** (zero competing `cargo`/`rustc`/`nextest`/`ld` processes).
- **Prior Evidence vs This Session**: Prior T-04 logs under `/home/zpm/autostack/plan-artifacts/parser-plan-028/t04/` were inspected for comparison only; all tables below report **fresh independent executions in this review session** on `reviewed_commit: 939d0eb2e340911c487a1c463c841dfaa7801f45`.

### 4.1 Test Module / Scope Summary (This Session)

| Test module / actual scope | Result and executed/excluded counts | Preparation/build | Discovery | Tests | Cleanup | Total wall time |
|---|---|---|---|---|---|---|
| `dev` (`--offline -j 4`) pre-build (`plan021_aace_integration`, `plan028_overlay_reader`, `--no-run`) | PASS (`rc=0`, warm cache) | 0.128s | N/A | N/A | N/A | 0.128s |
| `dev` `plan021_aace_integration` (`t05_m5_pure_auto_direct_reader_prototype_and_apg_checks -- --exact`) | PASS: 1 passed, 0 failed, 0 ignored, 12 filtered out | 0.08s (cargo check) | unobserved | 0.28s | unobserved | 0.389s |
| `dev` `plan028_overlay_reader` (`--test-threads=1`) | PASS: 4 passed, 0 failed, 0 ignored, 0 filtered out | 0.10s (cargo check) | unobserved | 3.95s | unobserved | 4.072s |
| `dev` negative control (`unset PARSER028_INPUT_ROOT`, `v01 -- --exact`) | EXPECTED FAIL (`rc=101`, explicit env guard panic) | 0.10s (cargo check) | unobserved | 0.54s | unobserved | unobserved |
| `release` (`--release --offline -j 4`) pre-build (`plan021_aace_integration`, `plan028_overlay_reader`, `--no-run`) | PASS (`rc=0`, warm cache, machine idle) | 0.102s | N/A | N/A | N/A | 0.102s |
| `release` `plan021_aace_integration` (`t05_m5_pure_auto_direct_reader_prototype_and_apg_checks -- --exact`) | PASS: 1 passed, 0 failed, 0 ignored, 12 filtered out | 0.10s (cargo check) | unobserved | 0.04s | unobserved | 0.160s |
| `release` `plan028_overlay_reader` (`--test-threads=1`, machine idle) | PASS: 4 passed, 0 failed, 0 ignored, 0 filtered out | 0.09s (cargo check) | unobserved | 0.50s | unobserved | 0.620s |
| `release` `plan028_overlay_reader` (default parallel, machine idle) | PASS: 4 passed, 0 failed, 0 ignored, 0 filtered out | 0.10s (cargo check) | unobserved | 0.22s | unobserved | 0.350s |
| Resource wait (waiting for `lang-1460` / `ui-292` builds before release replay) | Wait only (separate from test time) | — | — | — | — | 55.0s |

### 4.2 New Test Case Per-Case Timing & `<= 10.000s` Gate

| New case ID | What behavior and oracle it tests | Profile | Actual elapsed seconds | Result / <=10s gate |
|---|---|---|---|---|
| `plan028_overlay_reader::v01_input_root_identity_and_missing_or_tampered_rejection` | Compiles `overlay_reader.at` on AV (`analysis_bytes=8,576,880`), validates explicit `PARSER028_INPUT_ROOT` + 3x C4 SHA-256, and verifies rejection of missing/empty env, missing overlay, missing base, and tampered SHA-256 | `dev` (seq) / `release` (seq) / `release` (par) | `0.587s` / `0.080s` / `0.089s` | **PASS** (<= 10.000s) |
| `plan028_overlay_reader::v02_real_c4_overlays_three_way_check_and_swapped_expectation_negative` | 3-way check on real C4 `auto-age.at` (`age-h0`) and `auto-ui-component.at` (`age-component`): pure Auto AV facts + UTF-8 slices + em-dash `+2` shift vs handwritten expectations vs independent Rust `compile_grammar_with_overlays` manifest + bidirectional swapped-expectation negative controls | `dev` (seq) / `release` (seq) / `release` (par) | `0.641s` / `0.070s` / `0.092s` | **PASS** (<= 10.000s) |
| `plan028_overlay_reader::v03_variants_utf8_crlf_replay_and_error_recovery` | In-memory spelling mutation, synchronized decl+ref rename + revision 2 (Rust-verified), Chinese+emoji comments + CRLF offset-only shift, cold vs warm `A -> B -> A` replay parity, and clean recovery after 4 consecutive errors | `dev` (seq) / `release` (seq) / `release` (par) | `1.790s` / `0.218s` / `0.220s` | **PASS** (<= 10.000s) |
| `plan028_overlay_reader::v04_negative_controls_true_errors_and_unsupported_subset` | 19 true-error category+span checks (duplicates, missing fields, wrong base, invalid/overflow revision, Rust-verified dangling `of`, unclosed string, EOF/mid-file missing `}`, extra blocks, trailing garbage, empty EOF, first-error ordering) + 9 explicit `ERR_UNSUPPORTED` subset checks (including Rust-accepted valid multi-contextual overlay) | `dev` (seq) / `release` (seq) / `release` (par) | `0.923s` / `0.124s` / `0.147s` | **PASS** (<= 10.000s) |

## 5. Frozen Document Delta (`SD-01`) Check

- **Target**: `docs/design/06-aace-generated-auto-frontend.md#m5-overlay-reader` (lines 178–190) exists and accurately describes the delivered boundary (C4 `auto-age.at` and `auto-ui-component.at` direct reading, single `grammar` header + `contextual.name` + single rule `name(of, field)`, ordered facts and UTF-8 half-open byte ranges, first-error full rejection, explicit `ERR_UNSUPPORTED` separation, independent 3-way verification, and non-alteration of Phase 7 containers/generator lock).
- **Publication Ownership**: Publication of measured scope updates in `docs/design/06-aace-generated-auto-frontend.md#m5-overlay-reader` and `docs/design/roadmap.md#phase8` / `#m5-third` belongs to merge (`T-06`). No legacy `specs.json` writes exist; `supersedes_spec_components`, `new_spec_components`, and `touched_goals` remain `[]`.

## 6. Remaining Limits, Notes & Pending Closeout Gates (`T-06` / `1461` / `022`)

- **Non-blocking Bookkeeping Note for T-06**:
  1. `docs/plans/028-m5-auto-overlay-source-reader.md` on `plan-028-dev@939d0eb` still carries `status: drafting`, `current_step: 0`, unchecked `T-01`..`T-04`, and only the initial `stage: new` entry in §9. Before or during `T-06` archive, update frontmatter, check off `T-01`..`T-06`, fold the `T-04` work summary + this `stage: review` receipt + `stage: merge` receipt into §9, update `docs/design/06-aace-generated-auto-frontend.md#m5-overlay-reader` and `docs/design/roadmap.md`, and archive to `docs/plans/archived/028-m5-auto-overlay-source-reader.md`.
  2. Spark Linux ARM64 replays use `--offline -j 4` (with `Cargo.lock` restored after runs) because `auto-parser`'s committed `Cargo.lock` omits the Linux-only `ace-native -> rustix` edge (1-line delta, identical to PLAN-027 §9). Record this explicitly in the `T-06` / `1461` handoff command note.
- **Explicit First-Edition Subset Limits (Handoff to `PLAN-1461` & `PLAN-022`)**:
  - Supported subset covers only the single `grammar(name, revision, extends: "auto-source")` header, single `contextual { name(<id>) { spelling, token: "ident", role } }`, single `rules { <rule-id> { name(of, field) } }`, canonical field/section order, simple non-escaped strings, hyphenated ASCII identifiers, and `//` line comments.
  - Valid Atom overlay constructs outside this subset (`extend(slot: ...)`, multiple contextual declarations/rules/steps, rule/contextual params, `alt`/`opt`/`many`/`seq`/`sep`/`delim`/`not`/`peek`, non-`ident` tokens, reordered fields/sections, string escapes, `/* ... */` block comments) deterministically emit `ERR_UNSUPPORTED` rather than misparsing or falling back.
  - `PLAN-028` does **not** alter `M4-1454-C4` (`auto-parser@c72274ca`), does not serve as a second approved generator for `1459`, and does not claim full grammar reading, 5-file emission, plugin loading (`PLAN-1461`), or true bootstrap (`PLAN-022`).
- **Pending Merge Gates (`T-06`)**:
  - Verify zero drift between `reviewed_commit` (`939d0eb2e340911c487a1c463c841dfaa7801f45`), this review commit, `main@3f11ce8`, and `auto-lang` C4/M2/`master`.
  - `--ff-only` merge `plan-028-dev` into `auto-parser/main`.
  - Publish SD-01 actuals in `docs/design/06-aace-generated-auto-frontend.md#m5-overlay-reader` and update `docs/design/roadmap.md`.
  - Fold §9 evidence, mark `status: archived`, `git mv` to `docs/plans/archived/028-m5-auto-overlay-source-reader.md`, fix links, run worktree hygiene guard (zero symlinks / clean / zero unlanded commits), and clean worktree + temporary artifacts per `AGENTS.md`.
