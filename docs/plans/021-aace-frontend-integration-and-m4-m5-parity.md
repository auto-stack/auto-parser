---
plan_id: PLAN-021
status: drafting
feature_name: Phase 8B：AACE 生成式前端接入、M4 全生态 0-Diff 对账与 M5 插件边界固化
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 0
total_steps: 6
depends_on: [PLAN-020]
---

# PLAN-021: Phase 8B — AACE 生成式前端接入、M4 全生态 0-Diff 对账与 M5 插件边界固化

> **架构设计**：[06-aace-generated-auto-frontend.md](../design/06-aace-generated-auto-frontend.md) §4、§5
> **前置门（硬约束）**：须等待 `auto-lang` **M3 与 M3.5 正式签收**，并按 Design 06 §4.2 将 `auto-parser` Phase 8 戏份正式同步写入 `auto-lang` M4～M8 路线文档后，方可转入 `executing`。

## 1. 目标

对应 `auto-lang` v0.6 的 **M4（前端与语义统一）** 与 **M5（模块化与工程治理）**，将 `PLAN-020` 生成的纯 Auto AACE 前端正式挂载到 `auto-lang/aac/` 并完成并行对账与边界固化：

- **M4 · 核心接入与并行 0-Diff 对账**：在 `aac/semantics/semantic_tree.at` 之下以双轨开关挂载 `aace_gen_*.at` + `aace_frontend_rt.at`，与手写 `aac/syntax/` 完成全量逐字节 CST/AST/诊断 0-Diff 对账；同步接入 `auto-config` / `auto-age` / `auto-ui-component` 三大缺失 Overlay 与 Codec v6 能力，并将 `aac/source/source_catalog.at` 单文件上限从 60,000 B 放开至分页底座支持的 512 KiB（524,288 B）。
- **M5 · 工程边界与插件协议固化**：将生成式前端模块依赖、`auto-parser` 生成工具版本校验以及动态 `.apg`（`APG1`/`APG2`）方言插件装载边界正式纳入 M5 SDK 与模块依赖图；**退役临时辅助工具 `tests/aac-syntax/src/bin/generate-grammar.rs`**。

## 2. 边界与约束

- **跨仓协同**：采用 sibling-group worktree（`.wt/parser-021/{auto-parser,auto-lang}`）；`auto-lang` 侧如需正式计划号，在 M4 开工时于 Windows `master` 主检出通过 `scripts/new-plan.sh` 取号并双向引用。
- **保留手写 `aac/syntax/` 作对照 Oracle**：本计划期间**不删除**手写 `aac/syntax/`，确保随时可双轨对照与回退；物理删除归 `PLAN-022`（M7）。
- **性能基线对比**：在同一台宿主、同一组输入下分报手写解释前端 vs 生成式 AOT 前端的冷编译、增量编辑与峰值内存，不混淆平台数据。

## 3. 验收标准（V-01..V-05）

- **V-01（M4 `auto-lang` 固定组并行全绿）**：在生成式前端轨上，Windows 固定组 `ace-aac-frontend`、`ace-aac-syntax`、`ace-aac-incremental` 全绿，且与手写 `aac/syntax/` 轨输出逐字节一致（0-Diff）。
- **V-02（三大缺失 Overlay + 8 门多语言语法包全通）**：`auto-config`（AutoOS `pac.at`）、`auto-age`（AGE）、`auto-ui-component`（AutoUI）真实源码及 8 门多语言语法包（含 `sql`/`yaml`/`pymini`/`tsmini`/`css`/`html`/`json`/`toml`）在 AACE 生成式前端上解析/投影/诊断通过。
- **V-03（512 KiB 大文件准入）**：`source_catalog.at` 放开至 512 KiB 后，200–500 KiB 合法 `.at` 文件正常完成解析/投影，超限输入受控返回资源拒绝而非静默截断或越界。
- **V-04（M5 动态 `.apg` 插件边界与工具退役）**：第三方 `.apg`（`APG1`/`APG2`）经可选动态钩子装载、热更新与畸形包拒绝均验证通过；`generate-grammar.rs` 正式退役，依赖图与 SDK 清单可追溯。
- **V-05（双平台回签交接）**：按 `auto-lang` M4/M5 双端规则整理 Spark / Windows / Aunix 各端影响与验证输入，无未说明差异与新增警告。

## 4. 任务清单（T-01..T-06）

- [ ] T-01 · 等待 M3/M3.5 签收后完成 Design 06 §4.2 四份 `auto-lang` 路线文档同步，冻结 M4 基线并取齐跨仓计划号。
- [ ] T-02 · 在 `auto-lang/aac/` 引入 `aace_gen_*.at` + `aace_frontend_rt.at`（收口于 `semantic_tree.at` 之下，保留手写双轨开关）。
- [ ] T-03 · 补齐 `auto-config` / `auto-age` / `auto-ui-component` Overlay 接线与 Codec v6 端到端测试，放开 `source_catalog.at` 60KB 限制至 512 KiB。
- [ ] T-04 · 实跑 `ace-aac-frontend` / `ace-aac-syntax` / `ace-aac-incremental` 与 8 门多语言包并行 0-Diff 对账，记录与手写前端的性能对比。
- [ ] T-05 ·（M5）固化生成式前端与动态 `.apg` 插件服务边界至 M5 SDK/依赖图，退役 `tests/aac-syntax/src/bin/generate-grammar.rs`。
- [ ] T-06 · 独立复审、向 M7 交接 0-Diff 与性能收据、归档 `PLAN-021` 并清理 worktree 与计划材料。

## 5. 复审记录

- 2026-12-20 · stage: new · PLAN-021 r1 · 规划草案落盘（`status: drafting`, `0/6`），等待 M3/M3.5 签收与 `PLAN-020` 完成后启动。
