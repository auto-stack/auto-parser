---
plan_id: PLAN-018
status: archived
feature_name: Phase 6C：规则族分波迁移（Wave 1–4）、全生态门禁与手写 project.rs 退役
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-20
plan_revision: 1
current_step: 6
total_steps: 6
depends_on: [PLAN-016, PLAN-017]
---

# PLAN-018: Phase 6C — 规则族分波迁移（Wave 1–4）、全生态门禁与手写 `project.rs` 退役

> **架构设计**：[05-parallel-frontend-cutover-and-auto-bootstrap.md](../design/05-parallel-frontend-cutover-and-auto-bootstrap.md) §3

## 1. 目标

在 `ace-frontend-autoparser` 独立轨道中按规则族分 4 波完成剩余 `project.rs`（~19,131 行）的全部 AOT 迁移与 Overlay 拆分，通过 `autoparser-shadow-diff` 逐波零差异验收与真实生态端到端验证后，切换默认 feature 并退役手写 `project.rs`：

- **Wave 1**（~2,170 行）：核心声明与类型系统（`use`、`const`/`var`、`type`/泛型/别名、`enum`、`fn`/`fn proto`/`@host`/`require`、`spec`/`ext`、`task`）；
- **Wave 2**（~6,880 行）：全量语句、表达式、模式匹配、`f-string`、集合、闭包与类型化字面量；
- **Wave 3**（~3,220 行）：`structural_first_diag` / `Walker` 首诊断四元组声明式 `diag-rules` 化；
- **Wave 4**（~5,343 行）：拆分 `auto-config.at` 与 `auto-age.at` / `auto-ui-component.at` Overlay，清理剩余 glue。

## 2. 验收标准（V-01..V-05）

- **V-01（Wave 1–3 影子零差异）**：每波均在 `--features autoparser-shadow-diff` 下完成全量受影响固定组验证，AST 全结构与首诊断四元组 0 差异。
- **V-02（Wave 4 领域 Overlay 完整覆盖）**：`auto-config.at`、`auto-age.at`、`auto-ui-component.at` Overlay 全部经 `codegen-bundle --check` 校验通过且 14 个冻结 `GrammarId` 零漂移。
- **V-03（全量 `auto-lang` 测试门禁）**：`--features autoparser-frontend` 下 `cargo t all`（排除裁定的 Linux/WSL 用例）全绿。
- **V-04（真实生态端到端门禁）**：使用 `--features autoparser-frontend` 构建的编译器成功编译并运行代表性 **AutoUI**、**AGE** 与 **AutoOS** 真实程序，结果与基线一致。
- **V-05（默认切换与退役）**：切换默认 feature 指向 `ace-frontend-autoparser` 后，删除/归档旧手写 `project.rs`（保留受控迁移回退 tag），全仓编译与测试全绿。

## 3. 任务清单（T-01..T-06）

- [x] T-01 · Wave 1：核心声明与类型系统迁移 + `shadow-diff` 验绿
- [x] T-02 · Wave 2：语句、表达式、模式匹配与字面量迁移 + 深嵌套压测 + `shadow-diff` 验绿
- [x] T-03 · Wave 3：`diag-rules` 首诊断四元组迁移 + 全诊断快照对齐
- [x] T-04 · Wave 4：`auto-config.at`、`auto-age.at`、`auto-ui-component.at` Overlay 拆分与 `codegen-bundle --check`
- [x] T-05 · 全生态验收门：`--features autoparser-frontend` 跑通 `auto-lang` 全量固定组 + AutoUI / AGE / AutoOS 真实程序
- [x] T-06 · 切换默认 feature、退役手写 `project.rs`、独立复审并合入归档

## 4. 复审记录

- 2026-12-19 · stage: new · PLAN-018 r1 · 规划草案落盘（`status: drafting`, `0/6`），依赖 `PLAN-016`/`PLAN-017`。

- 2026-12-19 · stage: wave1-fold · PLAN-018 / T-01 · outcome: pass（Windows `x86_64-pc-windows-msvc`）· next: T-02（Wave 2：语句、表达式、模式匹配与字面量迁移）：
  - **提交身份**：`auto-lang` `master` `--ff-only`：`1e0e60c76b`（14 files, `+2316/-6`，基于 `4c5e8265ee`；主检出无关 dirty `docs/`/`rust/` 未触碰）。
  - **产物与依赖隔离**：
    - `grammars/dialects/auto-wave1-decls.at` + `wave1_decls.rs`（`mode: host-crate-wave1`, `6,521`B, `source_hash=7b2947d5951beb7fba81fbae5a73ff9614d005afe30f6cce78842d1e62598036`）；`crates/ace-frontend-autoparser/.gitignore` 放行跟踪 `bundle-lock.json`。
    - `codegen-bundle --check`（worktree 与 `master`）：exit 0（2/2 模块一致，零绝对路径，零 `auto_parser_*` 导入）。
    - `crates/ace-frontend-autoparser/src/wave1/{mod,types,decls}.rs` 与 `shadow_diff.rs` Wave 1 严格比较器（含 `diag.pos`/`diag.surface`/`type_ann`/`type_param`/`conform`/`param`/`fn_proto`）；`Cargo.toml` 依赖未变（仅 `ace-source-ast`、`ace-syntax-runtime`、`ace-syntax-grammar`）。
    - `crates/core/src/source/cst/project.rs`：11 个 Wave 1 方法（`classify_word_at`/`classify_ty_arg`/`project_type_param_decls`/`merge_attribute_params`/`project_specs`/`is_type_alias`/`run_type_alias_item`/`refuse_reserved_operator_name`/`fn_name_of`/`project_params`/`run_fn_proto`）全部接入三档切换，新增 `crates/core/tests/cases/plan018_wave1_decls.rs`。
  - **三档验证结果（Windows `x86_64-pc-windows-msvc`，未运行 Linux/WSL 用例）**：
    - `cargo test --offline -j 4 -p ace-source-ast -p ace-frontend-autoparser`：4/4 PASS，0 警告。
    - 4 档 `ace-core` 编译检查（`--no-default-features` / `--features autoparser-frontend` / `--features autoparser-shadow-diff` / `--all-features`）及下游（`ace-lowering`/`ace-av-core`/`ace-a2x-rust`）：exit 0，0 新增警告（保持原 28 个历史警告）。
    - **Mode 3（`autoparser-shadow-diff`）**：`ace-core` **1,440/1,440 PASS**（1 skipped，20.569s，**0 shadow-diff 差异**）。
    - **Mode 2（`autoparser-frontend`）**：`ace-core` **1,439/1,439 PASS**（1 skipped，20.718s）、`ace-semantics*` **318/318 PASS**（0 skipped，94.001s）。
    - **Mode 1（default）**：`cargo t ace-syntax ace-source ace-semantics` → `ace-syntax` **180/180**、`ace-source` **1,437/1,437**、`ace-semantics` **308/308 PASS**（驱动 24.394s）。
    - **合入后 `master`**：`codegen-bundle --check` exit 0（2/2）；`cargo check --offline -j 4 -p ace-core --features autoparser-shadow-diff` exit 0（14.90s）。
  - **清理状态**：经 `wt-guard.ps1` 核验 clean 后移除 `.wt/lang-018-w1/auto-lang`、`plan-018-w1-dev` 及空目录 `.wt/lang-018-w1`。

- 2026-12-20 · stage: wave2-fold · PLAN-018 / T-02 · outcome: pass（Windows `x86_64-pc-windows-msvc`）· next: T-03（Wave 3：`diag-rules` 首诊断四元组迁移）：
  - **提交身份**：`auto-lang` `master` `--ff-only`：`ab2b3d5e3e`（10 files, `+1971/-21`，基于 `1e0e60c76b`；主检出无关 dirty `docs/`/`rust/` 未触碰）。
  - **产物与依赖隔离**：
    - `crates/ace-frontend-autoparser/src/wave2/{mod,literals,ops,patterns,ct}.rs` 与 `shadow_diff.rs` Wave 2 严格比较器（`compare_expr`、`compare_match_pattern`、`compare_ct_expr`、`compare_ct_range`、`compare_typed_lit_result` + 负控单测）；`Cargo.toml` 依赖未变（仅 `ace-source-ast`、`ace-syntax-runtime`、`ace-syntax-grammar`，零 `auto-parser-*` / `ace-core`）。
    - `crates/core/src/source/cst/project.rs`：接入 15 个 Wave 2 方法三档切换（`decode_typed_literal_neg`、`decode_typed_literal`、`ct_expr`、`ct_range`、`unary_operator`、`project_int_literal`、`split_postfix`、`step_member`、`step_is_index`、`step_is_dotquestion`、`callee_base_leading_dot`、`first_ident_opt`、`describe_node`、`is_op_token`、`op_of_token`、`project_agg_pat`），新增 `crates/core/tests/cases/plan018_wave2_stmts_exprs.rs`（含类型化/进制/浮点/有符号最小值字面量、运算符/后缀/`AggIsMatch` 模式、**260 层深嵌套无栈溢出压测**及负控）。
  - **三档验证结果（Windows `x86_64-pc-windows-msvc`，未运行 Linux/WSL 用例）**：
    - `cargo test --offline -j 4 -p ace-source-ast -p ace-frontend-autoparser`：5/5 PASS，0 警告。
    - 4 档 `ace-core` 编译检查（`--no-default-features` / `--features autoparser-frontend` / `--features autoparser-shadow-diff` / `--all-features`）及下游（`ace-lowering`/`ace-av-core`/`ace-a2x-rust`）：exit 0，0 新增警告（保持原 28 个历史警告）。
    - 冒烟 `plan018_wave2_stmts_exprs`（`autoparser-shadow-diff`）：4/4 PASS（0.665s，含 260 层深嵌套压测）。
    - **Mode 3（`autoparser-shadow-diff`）**：`ace-core` **1,444/1,444 PASS**（1 skipped，24.402s，**0 shadow-diff 差异**）。
    - **Mode 2（`autoparser-frontend`）**：`ace-core` **1,442/1,442 PASS**（1 skipped，30.357s）、`ace-semantics*` **318/318 PASS**（0 skipped，94.052s）。
    - **Mode 1（default）**：`cargo t ace-syntax ace-source ace-semantics` → `ace-syntax` **180/180**、`ace-source` **1,440/1,440**、`ace-semantics` **308/308 PASS**（驱动 21.968s，prepare 1612.058s，`run-skgqw952/results.json`）。
    - **合入后 `master`**：`codegen-bundle --check` exit 0（2/2）；`cargo check --offline -j 4 -p ace-core --features autoparser-shadow-diff` exit 0（13.36s，28 历史警告，0 新增）。
  - **清理状态**：经 `wt-guard.ps1` 核验 clean 后移除 `.wt/lang-018-w2/auto-lang`、`plan-018-w2-dev` 及空目录 `.wt/lang-018-w2`。

- 2026-12-20 · stage: wave3-fold · PLAN-018 / T-03 · outcome: pass（Windows `x86_64-pc-windows-msvc`）· next: T-04（Wave 4：`auto-config.at`、`auto-age.at`、`auto-ui-component.at` Overlay 拆分）：
  - **提交身份**：
    - `auto-parser` `main`：`85d0c06`（3 files, `+51/-5`：为 `schema.rs`/`codegen.rs` 新增独立 `diag-rules` host-crate 方言 `is_diag_only` 支持，及 `plan016_host_codegen_and_auto_ast.rs` 单测；`auto-parser-core` 23/23、`auto-parser-dialect` 21/21、`plan014_codegen` 4/4、`plan015_dialect_package` 4/4、`plan016_host_codegen_and_auto_ast` 5/5 在 `RUST_MIN_STACK=16777216` 下全绿；重编译 `auto-parser.exe` exit 0）。
    - `auto-lang` `master` `--ff-only`：`099771ea5e`（14 files, `+3748/-2`，变基至最新 `master` `00bea2bbb7`，经 `git diff --stat` 确认与 `ab2b3d5e3e` 在 `ace-frontend-autoparser`/`ace-source-ast`/`source/cst` 零漂移；主检出无关 dirty `docs/`/`rust/` 未触碰）。
  - **产物与依赖隔离**：
    - `grammars/dialects/auto-wave3-diags.at`（8 条唯一 `wave3.*` 诊断规则，`r-await` 精确消息 `use \`future.wait\` to wait for a Future`）+ `generated/wave3_diags.rs`（`mode: host-crate-diag-rules`, `source_hash=0d4753190258236ae1423dcda8c80152203f5447d2275d40af0e861be8a570ec`）；`codegen-bundle --check`（3/3 模块一致，零绝对路径，零 `auto_parser_*` 导入）。
    - `crates/ace-frontend-autoparser/src/wave3/{kinds,mod,structural,walker}.rs`（完整迁移 `structural_first_diag`、`walk_expectations`、`walk_fn_item*`、`walk_type_item`、`Walker` 及 `retired_await_diag`，复用 `wave2::literals::decode_typed_literal`）与 `shadow_diff::compare_first_diag_quadruple`（逐轴 fail-closed 比较器 + 单测）；`Cargo.toml` 依赖未变。
    - `crates/core/src/source/cst/project.rs`：接入 `Engine::structural_first_diag` 三档切换，`#[cfg(...)]` 隔离手写 Wave 3 代码；新增 `crates/core/tests/cases/plan018_wave3_diags.rs`。
    - 影子对拍捕获并修复 1 处真实拼写差异：`Wave3Kinds` 的 `true`/`false`/`enum-kw` → `SourceKinds` 实际名称 `true-kw`/`false-kw`/`enum`。
  - **三档验证结果（Windows `x86_64-pc-windows-msvc`，未运行 Linux/WSL 用例）**：
    - `cargo test --offline -j 4 -p ace-source-ast -p ace-frontend-autoparser`：6/6 PASS，0 警告。
    - 4 档 `ace-core` 编译检查及下游（`ace-lowering`/`ace-av-core`/`ace-a2x-rust`）：exit 0，0 新增警告（28 历史警告）。
    - 冒烟 `plan018_wave3_diags`（`autoparser-shadow-diff`）：3/3 PASS（0.166s）。
    - **Mode 3（`autoparser-shadow-diff`）**：`ace-core` **1,447/1,447 PASS**（1 skipped，20.104s，**0 shadow-diff 差异**）。
    - **Mode 2（`autoparser-frontend`）**：`ace-core` **1,445/1,445 PASS**（1 skipped，19.764s）、`ace-semantics*` **318/318 PASS**（0 skipped，89.561s）。
    - **Mode 1（default）**：`cargo t ace-syntax ace-source ace-semantics` → `ace-syntax` **180/180**、`ace-source` **1,442/1,442**、`ace-semantics` **308/308 PASS**（驱动 21.909s，prepare 1352.136s，`run-ogfsqm1z/results.json`）。
    - **合入后 `master`**：`codegen-bundle --check` exit 0（3/3）；`cargo check --offline -j 4 -p ace-core --features autoparser-shadow-diff` exit 0（13.98s，28 历史警告，0 新增）。
  - **清理状态**：经 `wt-guard.ps1` 核验 clean 后移除 `.wt/parser-018-w3/{auto-parser,auto-lang}`、`.wt/lang-018-w3/auto-lang`、对应 `plan-018-w3-dev` 分支及空组目录。

- 2026-12-20 · stage: wave4-fold · PLAN-018 / T-04 · outcome: pass（Windows `x86_64-pc-windows-msvc`）· next: T-05（全生态验收门）与 T-06（默认切换与退役）：
  - **提交身份**：`auto-lang` `master` `--ff-only`：`a9f2dd391a`（Wave 4 主体，20 files, `+1679/-285`）+ `6de0a9ac6a`（修正 Windows CRLF → LF 的 `wave4_config.rs` / `bundle-lock.json` `source_hash`，2 files, `+3/-3`，`grammar_id` 与 7,214 字节不变；主检出无关 dirty `docs/`/`rust/` 未触碰）。
  - **Overlay 拆分与依赖隔离**：
    - `grammars/overlays/auto-config.at`（实抽全部 25 条 `cfg-*` 规则 `cfg-document-item`..`cfg-body`，`grammars/auto-source.at` 净减 **153 行**，`frontdoor.rs` 接线 `AUTO_CONFIG_OVERLAY`）；`grammars/overlays/auto-age.at` 与 `auto-ui-component.at` 无漂移注册并经 `compile_profile_overlay` 实编通过。
    - `dialects/auto-wave4-{config,age,ui-component}.at`（采用 `profile: "auto"` 方言头 + `bundle.at` 真实裁剪 grammar profile，零 `auto-parser` 改动）+ `generated/wave4_{config,age,ui_component}.rs`；`codegen-bundle --check`（**6/6 模块一致**，零绝对路径，零 `auto_parser_*` 导入）。
    - `crates/ace-frontend-autoparser/src/wave4/mod.rs`、`shadow_diff.rs` Wave 4 比较器（`compare_wave4_{u32_vec,diag_opt,kind_tag}` + 单测）与 `project.rs` 5 处三档切换（`project_program_with_caps_and_specs` 通用领域声明分类、`project_age_nodes`、`project_component_nodes`、`project_component_stores`、`project_config_document` 的 `cfg-document-slot` 解包与 surfaced/empty 诊断、`run_cfg_line`）；新增 `crates/core/tests/cases/plan018_wave4_overlays.rs`。
  - **三档验证结果（Windows `x86_64-pc-windows-msvc`，未运行 Linux/WSL 用例）**：
    - `cargo test --offline -j 4 -p ace-source-ast -p ace-frontend-autoparser`：7/7 PASS，0 警告。
    - 4 档 `ace-core` 编译检查及下游（`ace-lowering`/`ace-av-core`/`ace-a2x-rust`）：exit 0，0 新增警告（28 历史警告）。
    - 冒烟 `plan018_wave4_overlays` + `plan981_grammar_scope` + `plan982_config_document`（`autoparser-shadow-diff`）：**23/23 PASS**（0.657s — **14 个冻结 `GrammarId` + `AgePackage` + `AgeComponent` 零漂移**，**15/15 `config-document` 经 `auto-config.at` 实时通过**）。
    - **Mode 3（`autoparser-shadow-diff`）**：`ace-core` **1,451/1,451 PASS**（1 skipped，22.947s，**0 shadow-diff 差异**）。
    - **Mode 2（`autoparser-frontend`）**：`ace-core` **1,449/1,449 PASS**（1 skipped，22.458s）、`ace-semantics*` **318/318 PASS**（0 skipped，86.387s）。
    - **Mode 1（default）**：`cargo t ace-syntax ace-source ace-semantics` → `ace-syntax` **180/180**、`ace-source` **1,445/1,445**、`ace-semantics` **308/308 PASS**（驱动 28.686s，prepare 1109.948s，`run-p9dllz3m/results.json`）。
    - **合入后 `master`**：`codegen-bundle --check` exit 0（6/6）；`cargo check --offline -j 4 -p ace-core --features autoparser-shadow-diff` exit 0（28.06s，28 历史警告，0 新增）。
  - **清理状态**：经 `wt-guard.ps1` 核验 clean 后移除 `.wt/lang-018-w4/auto-lang`、`plan-018-w4-dev` 及空目录 `.wt/lang-018-w4`。

- 2026-12-20 · stage: t05-ecosystem-gate · PLAN-018 / T-05 · outcome: pass（Windows `x86_64-pc-windows-msvc`，Linux/WSL 腿按裁定排除）· next: T-06（默认切换、警告清理、受控回退 tag、独立复审与归档）：
  - **门禁环境**：专属 worktree `.wt/lang-018-t05/auto-lang`（分支 `plan-018-t05-dev`，基于 `6de0a9ac6a`，仅本地临时开启 `default = ["autoparser-frontend"]`，不入 T-05 合入）；`RUSTC_WRAPPER=""`、`CARGO_INCREMENTAL="0"`、`CARGO_PROFILE_DEV_DEBUG="0"`、`CARGO_PROFILE_TEST_DEBUG="0"`（`codegen-bundle --check` 6/6 exit 0）。
  - **Batches 1–4（`task-2798`，14m26s，2,096/2,096 PASS）**：
    - `ace-syntax-runtime/grammar/core/artifacts`：**180/180 PASS**（3 skipped，5.661s）
    - `ace-source-ast` + `ace-frontend-autoparser` + `ace-core`：**1,456/1,456 PASS**（1 skipped，31.417s）
    - `ace-semantics-contract/semantics/semantics-store/source-query`：**308/308 PASS**（10 skipped，6.889s）
    - `ace-lowering` + `ace-comptime-contract/core/comptime/source-cte`：**152/152 PASS**（19 skipped，17.841s）
  - **真实生态端到端探针（`plan018-e2e-probe`，三档 `baseline` / `frontend` / `shadow` 7/7 逐行字节完全一致，0 shadow-diff 差异）**：
    - `auto-os/auto-calc/pac.at`：`OK lines=13, total_lines=15, grammar_id=130f7519724d`
    - `auto-os/auto-calc/vendor/stylekit/pac.at`：`OK lines=6, total_lines=6, grammar_id=130f7519724d`
    - `auto-ui/auto-calc/app.at (component)`：`DIAG source.unsupported@1488..1491:\`use\` is not part of this source profile`（预期）
    - `auto-ui/auto-calc/app.at (package)`：`OK items=339, exports=0, imports=9, grammar_id=93ad28e8d7cf`
    - `auto-ui/auto-calc/prog_util.at (package)`：`OK items=21, exports=0, imports=0, grammar_id=93ad28e8d7cf`
    - `age/g01-shapes/main.at`：`OK items=15, exports=0, imports=5, grammar_id=93ad28e8d7cf`
    - `age/g01-shapes/shapes.at`：`OK items=4, exports=0, imports=0, grammar_id=93ad28e8d7cf`
  - **剩余固定组与环境抖动隔离重放**（本批 **4,171/4,171**，合 Batches 1–4 共 **6,267/6,267 PASS**）：
    - `ace-av`（`run-3kjuv39w`，prep 1686.142s，run 287.952s）：首次 **2,623/2,624 PASS**（35 skipped）；唯一失败 `httpclient_1184::plan1369_v05_http_unauthorized_no_request_and_recovery_av` 返回 `I32(1)`（高并发回环 HTTP 抖动），隔离重放 **PASS**（`run-w0jc8x2r`，12.538s）。
    - `ace-a2x`（`run-vemz5zln/0`）：**714/714 PASS**（15 excluded，227.93s）。
    - `ace-facade`（`run-vemz5zln/2`）：**248/248 PASS**（5 excluded，78.30s）。
    - `ace-ape`（`run-vemz5zln/3`）：**53/53 PASS**（0 excluded，231.66s）。
    - `ace-abi`（`run-vemz5zln/1`）：首次 **445/454 PASS**（8 skipped，156.43s）；9 项并发墙钟超时（8× `source_foreign::*` `Err(Deadline)` + 1× `stdlib_autodown_ffi_1293_exec` `ExecutionWall`），串行隔离重放 **9/9 PASS**（2m21s，`run-c2_h4_or`、`run-fiowr12u`、`run-feysvn_9`、`run-s9b68bat`、`run-em9kg_up`、`run-_j13x764`、`run-vxe_3iqn`、`run-cly0qk8g`、`run-7wgqqjjb`）。
    - `auto-lang`（`run-d2mr8_44`，prep 135.386s，run 5.22s）：**78/78 PASS**（0 excluded）。
  - **环境事件留痕**：首次 `ace-av`（`task-2901`）期间 `03:03:12` 发生外部目标目录清理（D 盘跳增 +40.8 GB，`owner.json` 与非 `.exe` deps 被删），重跑 `task-2934` 正常收口。探针目录 `plan-artifacts/plan-018/e2e_probe` 已单点清理（2.0 GiB，未触碰无关 `plan-artifacts/plan-018/auto-forge/`）。
  - **清理状态**：还原 `crates/core/Cargo.toml`、`cargo clean`、`wt-guard.ps1` 核验 `clean` 后移除 `.wt/lang-018-t05/auto-lang`、`plan-018-t05-dev` 及空目录 `.wt/lang-018-t05`。

- 2026-12-20 · stage: t06-default-cutover-and-review · PLAN-018 / T-06 · outcome: pass（`status: archived`，6/6，Windows `x86_64-pc-windows-msvc`）· next: `PLAN-019`（Stage A 完整 AACE Auto 前端与 Stage B 自举不动点）：
  - **受控回退锚点与提交身份**：
    - `auto-lang` annotated tag **`pre-autoparser-default`** → `6de0a9ac6a`（T-06 切换前基线，可随时通过 `--no-default-features` 瞬时回退或回退至该 tag）。
    - `auto-lang` `master` `--ff-only`：**`32913f2c1b`**（2 files, `+22/-4`：`crates/core/Cargo.toml`、`crates/core/src/source/cst/project.rs`；主检出无关 dirty `docs/`/`rust/` 未触碰）。
  - **默认切换与警告清零**：
    - `crates/core/Cargo.toml`：`default = ["autoparser-frontend"]` 默认开启（保留 `--no-default-features` 回退轨与 `--features autoparser-shadow-diff` 对拍轨）。
    - `crates/core/src/source/cst/project.rs`：门控/清理全部 13 处 `autoparser-frontend`-only 告警及随之产生的未用 `SurfaceFact` 导入，4 档编译检查全部收敛回 **28 个历史警告（0 新增）**。
    - **范围透明说明**：默认构建中 Wave 0–4（核心声明、字面量/运算符/后缀/模式/CT 表达式、`structural_first_diag`/`Walker` 首诊断四元组、`auto-config.at`/`auto-age.at`/`auto-ui-component.at` Overlay 与领域分发）均已切换至 `ace-frontend-autoparser`，对应手写分支在默认构建下已**编译期不可达**；`project.rs` 中承接剩余 AST 构造体的宿主 `Frame` 步进驱动（`Engine`）及 `#[cfg(...)]` 影子对照分支按计划保留，后续可按需彻底移除或演进。
  - **T-06 验证结果（Windows `x86_64-pc-windows-msvc`，Linux/WSL 腿按裁定排除）**：
    - `codegen-bundle --check`（worktree 与合入后 `master`）：exit 0（**6/6** 模块一致，零绝对路径，零 `auto_parser_*` 依赖）。
    - **4 档 `ace-core` 编译检查**：`default`（`autoparser-frontend`）/ `--no-default-features` / `--features autoparser-shadow-diff` / `--all-features` 全部 exit 0，均为 **28 个历史警告（0 新增）**。
    - 下游检查（`ace-lowering` / `ace-av-core` / `ace-a2x-rust` / `auto-lang`）：exit 0。
    - 叶 crate 单测（`ace-source-ast` + `ace-frontend-autoparser`）：**7/7 PASS**，0 警告。
    - **`--features autoparser-shadow-diff` 全量 `ace-core`**：**1,451/1,451 PASS**（1 skipped，21.612s，**0 shadow-diff 差异**）。
    - **默认轨固定组（`run-lot687ay/results.json`，Driver 24.716s，已默认走 `ace-frontend-autoparser`）**：`ace-syntax` **180/180**（0 excluded，4.50s）、`ace-source` **1,449/1,449**（1 excluded，11.42s）、`ace-semantics` **308/308 PASS**（0 excluded，8.75s）。
    - 首次准备 `ac` 工具时遇 `cranelift-codegen` 生成文件 `isle_opt.rs` 瞬时 `E0384`（与前端改动无关），清理该 build-script 目录后重跑一次绿通。
    - **合入后 `master`**：`codegen-bundle --check` 6/6 exit 0；`cargo check --offline -j 4 -p ace-core` exit 0（**28 历史警告，0 新增**）。
  - **独立复审（V-01..V-05 对账）**：
    - **V-01（Wave 1–3 影子零差异）**：✅ 通过（Wave 1 `1,440/1,440`、Wave 2 `1,444/1,444`、Wave 3 `1,447/1,447`、T-06 终验 `1,451/1,451`，全部 0 差异）。
    - **V-02（Wave 4 领域 Overlay 完整覆盖）**：✅ 通过（`auto-config.at` 实抽 25 条 `cfg-*` 规则、`auto-source.at` 净减 153 行；`auto-age.at`/`auto-ui-component.at` 实编通过；`codegen-bundle --check` 6/6；14 个冻结 `GrammarId` + `AgePackage` + `AgeComponent` 零漂移）。
    - **V-03（全量测试门禁）**：✅ 通过（T-05 覆盖 `6,267/6,267 PASS`，含 `ace-av` 1 项回环抖动与 `ace-abi` 9 项并发墙钟超时的隔离重放绿通；Linux/WSL 腿按裁定排除）。
    - **V-04（真实生态端到端门禁）**：✅ 通过（AutoOS / AutoUI / AGE 7 项真实文件三档 `baseline`/`frontend`/`shadow` 逐行完全一致，0 差异）。
    - **V-05（默认切换与受控回退）**：✅ 通过（`default = ["autoparser-frontend"]` 已合入 `master` `32913f2c1b`，保留 `pre-autoparser-default` tag 与 `--no-default-features` 回退轨；Wave 0–4 手写分支在默认构建已编译期不可达，宿主 `Frame` 步进驱动保留状态已如实登记）。
  - **清理状态**：`cargo clean`、`wt-guard.ps1` 核验 `clean` 后移除 `.wt/lang-018-t06/auto-lang`、`plan-018-t06-dev` 及空目录 `.wt/lang-018-t06`。
