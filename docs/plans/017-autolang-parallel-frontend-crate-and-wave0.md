---
plan_id: PLAN-017
status: drafting
feature_name: Phase 6B：auto-lang 双轨并行前端 crate（ace-source-ast / ace-frontend-autoparser）与 Wave 0 试点迁入
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 1
current_step: 0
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

- [ ] T-01 · 确认 `auto-lang` 主检出空闲并在 `.wt/lang-017/` 建立同组工作树（基面 `master`）
- [ ] T-02 · 抽离纯数据叶 crate `crates/ace-source-ast` 并在 `ace-core` 原位 `pub use`
- [ ] T-03 · 新建 `crates/ace-frontend-autoparser` 与 `codegen-bundle` 清单
- [ ] T-04 · 接入 `autoparser-frontend` / `autoparser-shadow-diff` 两个默认关闭的 feature flag
- [ ] T-05 · 迁入 `PLAN-014` 试点（`auto-file-mode.at` + 6 类声明）并验证 14 个冻结 `GrammarId` 与 shadow-diff
- [ ] T-06 · 独立复审、合入 `master`、归档 `PLAN-017` 并清理工作树

## 4. 复审记录

- 2026-12-19 · stage: new · PLAN-017 r1 · 规划草案落盘（`status: drafting`, `0/6`），等待 `PLAN-016` 完成与 `auto-lang` 合入窗口。
