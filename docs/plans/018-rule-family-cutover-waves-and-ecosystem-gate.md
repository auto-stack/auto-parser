---
plan_id: PLAN-018
status: drafting
feature_name: Phase 6C：规则族分波迁移（Wave 1–4）、全生态门禁与手写 project.rs 退役
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 1
current_step: 0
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

- [ ] T-01 · Wave 1：核心声明与类型系统迁移 + `shadow-diff` 验绿
- [ ] T-02 · Wave 2：语句、表达式、模式匹配与字面量迁移 + 深嵌套压测 + `shadow-diff` 验绿
- [ ] T-03 · Wave 3：`diag-rules` 首诊断四元组迁移 + 全诊断快照对齐
- [ ] T-04 · Wave 4：`auto-config.at`、`auto-age.at`、`auto-ui-component.at` Overlay 拆分与 `codegen-bundle --check`
- [ ] T-05 · 全生态验收门：`--features autoparser-frontend` 跑通 `auto-lang` 全量固定组 + AutoUI / AGE / AutoOS 真实程序
- [ ] T-06 · 切换默认 feature、退役手写 `project.rs`、独立复审并合入归档

## 4. 复审记录

- 2026-12-19 · stage: new · PLAN-018 r1 · 规划草案落盘（`status: drafting`, `0/6`），依赖 `PLAN-016`/`PLAN-017`。
