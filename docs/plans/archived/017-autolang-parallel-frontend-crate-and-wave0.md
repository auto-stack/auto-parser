---
plan_id: PLAN-017
status: archived
feature_name: Phase 6B：auto-lang 双轨并行前端 crate（ace-source-ast / ace-frontend-autoparser）与 Wave 0 试点迁入
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 1
current_step: 6
total_steps: 6
depends_on: [PLAN-014, PLAN-016]
---

# PLAN-017: Phase 6B — `auto-lang` 双轨并行前端 crate 与 Wave 0 试点迁入

> **架构设计**：[05-parallel-frontend-cutover-and-auto-bootstrap.md](../design/05-parallel-frontend-cutover-and-auto-bootstrap.md) §2–3

## 1. 目标

在 `auto-lang` 建立零破坏、可瞬时回退的双轨并行前端基础设施，并将 `PLAN-014` 试点分支（`parser-014-dev` @ `a566ba7bf9`）平滑迁入独立 crate 作为 Wave 0：

1. 抽离纯数据叶 crate `crates/ace-source-ast`（`ast`、`Span`/`Stage`/`Diagnostic`、`SourceProfile`、`SourcePragmas`/`SourceMetadata`/`SourceAnnotation`），`ace-core` 原位 `pub use ace_source_ast::*;` 保持外部零破坏；
2. 创建独立 crate `crates/ace-frontend-autoparser`（仅依赖 `ace-source-ast` + `ace-syntax-runtime` + `ace-syntax-grammar`，零 `auto-parser-*` 运行时依赖，遵守 `PLAN-929` 唯一 CST 引擎约束）；
3. 在 `crates/core/Cargo.toml` 新增两个默认关闭的 feature：`autoparser-frontend`（切换路径）与 `autoparser-shadow-diff`（双跑对拍，禁止静默 fallback）；
4. 用 `auto-parser codegen-bundle` 生成 Wave 0 `host-crate` 模块（迁移 `auto-file-mode.at` 与 6 类外围声明），确保 14 个冻结 `GrammarId` 零漂移。

## 2. 验收标准（V-01..V-05）

- **V-01**：默认构建下 `ace-core` / `ace-semantics` / 下游 crate 100% 走原手写 `project.rs`，零行为变更、零外部 API 破坏。
- **V-02**：`crates/ace-frontend-autoparser/Cargo.toml` 不含任何 `auto-parser-*` 依赖，且工作区无循环依赖。
- **V-03**：`--features autoparser-frontend` 下 Wave 0 6 类声明与 `auto-file-mode.at` 全部通过；14 个冻结 `GrammarId` 与基线逐字节一致。
- **V-04**：`--features autoparser-shadow-diff` 下全量现有测试零差异，人工篡改负控立即报错（无静默 fallback）。
- **V-05**：`auto-lang` 受影响固定组（`ace-syntax`、`ace-source`、`ace-semantics`、`ace-core`）三档 feature 均全绿，零新增警告。

## 3. 任务清单（T-01..T-06）

- [x] T-01 · 确认 `auto-lang` 主检出空闲并在 `.wt/lang-017/` 建立同组工作树（基面 `master`）
- [x] T-02 · 抽离纯数据叶 crate `crates/ace-source-ast` 并在 `ace-core` 原位 `pub use`
- [x] T-03 · 新建 `crates/ace-frontend-autoparser` 与 `codegen-bundle` 清单
- [x] T-04 · 接入 `autoparser-frontend` / `autoparser-shadow-diff` 两个默认关闭的 feature flag
- [x] T-05 · 迁入 `PLAN-014` 试点（`auto-file-mode.at` + 6 类声明）并验证 14 个冻结 `GrammarId` 与 shadow-diff
- [x] T-06 · 独立复审、合入 `master`、归档 `PLAN-017` 并清理工作树

## 4. 复审记录

- 2026-12-19 · stage: new · PLAN-017 r1 · 规划草案落盘（`status: drafting`, `0/6`），等待 `PLAN-016` 完成与 `auto-lang` 合入窗口。

- 2026-12-19 · stage: review+merge+archive · PLAN-017 · outcome: pass（Windows `x86_64-pc-windows-msvc`）· next: 归档至 `docs/plans/archived/`，进入 `PLAN-018`（Wave 1–4 规则族分波迁移与全生态门禁）：
  - **提交身份**：
    - `auto-parser` `main`（`pilot-decls` `--target host-crate --ast-crate` 前置）：`6a577ab`（2 files, `+92/-7`）。
    - `auto-lang` `master`（`--ff-only`，已 rebase 至 Plan 1397 `f1d970662b` 之上，零重叠）：`6a85db0f00`（27 files, `+3594/-2355`，未触碰主检出无关 dirty `docs/`/`rust/`）。
    - 历史分支说明：`parser-014-dev`（`a566ba7bf9`）保留未删，其 `auto-file-mode.at` 与 `auto-pilot-decls.at` 已完整迁入本计划 Wave 0。
  - **依赖隔离核验（V-01 / V-02）**：
    - `crates/ace-source-ast/Cargo.toml`：零外部依赖（std-only），容纳 `ast`/`diag`/`metadata`/`profile`（含纯数据辅助 `ObjectKey` 与 `word_text`）；`ace-core` 原位 `pub use ace_source_ast::...` 保持下游零破坏。
    - `crates/ace-frontend-autoparser/Cargo.toml`：仅依赖 `ace-source-ast`、`ace-syntax-runtime`、`ace-syntax-grammar`（零 `auto-parser-*`、零 `ace-core`），符合 `PLAN-929` 唯一 CST 引擎约束。
    - `codegen-bundle --check`：`wave0_pilot.rs`（`mode: pilot-decls-host-crate`, `12,191`B, `source_hash=3c1ac4c39bfeca44477b5488314ab9e06a2aad1edf4dcfb45cb87d15d722b335`）零漂移、零绝对路径。
  - **三档验证结果（V-03 / V-04 / V-05，Windows `x86_64-pc-windows-msvc`）**：
    - 新 crate 单测：`cargo test --offline -j 4 -p ace-source-ast -p ace-frontend-autoparser` → 3/3 PASS，0 警告。
    - 4 档 feature 编译检查：`ace-core` `--no-default-features`、`--features autoparser-frontend`、`--features autoparser-shadow-diff`、`--all-features` 及下游 `ace-lowering`/`ace-av-core`/`ace-a2x-rust` 全部 exit 0，0 新增警告（`ace-core` 保持原有 28 个历史警告）。
    - **Mode 1（default）**：`cargo t ace-syntax ace-source ace-semantics` → `ace-syntax` 180/180 PASS、`ace-source` 1,434/1,434 PASS（含 `plan981_grammar_scope` 14 个冻结 `GrammarId`、`retirement_gate_929`、`plan017_parallel_frontend`）、`ace-semantics` 308/308 PASS（驱动 20.185s）。
    - **Mode 2（`autoparser-frontend`）**：`ace-core` 1,435/1,435 PASS（1 skipped，19.715s）、`ace-semantics*` 318/318 PASS（0 skipped，82.794s）。
    - **Mode 3（`autoparser-shadow-diff`）**：`ace-core` 1,436/1,436 PASS（1 skipped，19.899s，0 差异；负控测试确认篡改 `Item` 或诊断四元组任一字段立即报错，无静默 fallback）。
    - **跨仓与合入后回归**：`auto-parser` 对新 `auto-lang/master` `cargo check --offline -j 4 -p auto-parser-cli` exit 0（50.91s，0 `auto-parser-*` 警告）；`auto-lang/master` 合入后 `cargo t ace-syntax ace-source` → `ace-syntax` 180/180 PASS、`ace-source` 1,434/1,434 PASS（驱动 13.821s）。
  - **平台范围声明**：本次验证在 Windows `x86_64-pc-windows-msvc` 执行，未运行 Linux/WSL 用例。
  - **清理状态**：按 `wt-guard.ps1` 检查并清理 `D:/autostack/.wt/lang-017/auto-lang`、`plan-017-dev` 分支及空组目录 `D:/autostack/.wt/lang-017`（以及此前已清理的 `parser-017` 临时工作树）。
