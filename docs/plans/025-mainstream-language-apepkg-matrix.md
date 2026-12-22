---
plan_id: PLAN-025
status: drafting
feature_name: Phase 9C：主流编程语言（Python 3 / C / Shell / JS-TS / Lua / Go / Rust）生产级 .apepkg 矩阵
author: [Antigravity]
created_at: 2026-12-22
updated_at: 2026-12-22
plan_revision: 1
current_step: 0
total_steps: 5
depends_on: [PLAN-024]
paired_with: auto-lang/PLAN-1435
---

# PLAN-025: Phase 9C — 主流编程语言生产级 `.apepkg` 矩阵与资源基准门禁

> **架构设计**：[07-ape-editor-cst-and-lightweight-language-intelligence.md](../design/07-ape-editor-cst-and-lightweight-language-intelligence.md) · **配对计划**：`auto-lang` [PLAN-1435](../../../auto-lang/docs/plans/1435-ape-wave7c-mainstream-language-packs.md)

## 1. 目标

打通 **APE Wave VII-C / Phase 9C**：基于 `grammar-schema/2` + `highlights.at` + `folds.at` + `outline.at` + `symbols.at` 分两批制作生产级语言插件包矩阵并全部经 `pack-all`/`verify-dist` 签发：
- **P0**：**Python 3**（由 `pymini` 升级）、**C（C99/C11）**、**Shell / Bash**；
- **P1**：**JavaScript / TypeScript**（由 `tsmini` 升级）、**Lua**、**Go**、**Rust（轻量 CST + Tier A 符号版，不替代 `rust-analyzer` 深度类型求解）**。

## 2. 验收标准（V-01..V-04）

- **V-01**：P0 三门语言配备真实多百行样本，全部通过 `--verify-lossless`、错误恢复、增量与全量 CST 一致性、高亮/折叠/大纲/`symbols.at` 语料门禁。
- **V-02**：P1 四门语言配备真实样本并通过同等门禁；`pack-all` 与 `verify-dist` 全绿（含防篡改负控）。
- **V-03**：联合 `auto-lang/PLAN-1435` 在 AutoEdit 真窗完成打开/跨文件跳转/引用与热更新验证。
- **V-04**：产出 100KB+ 局部编辑 p95 延迟、RSS 内存增量（对比外部 LSP）及卸载回收实测基准记录。

## 3. 任务清单

- [ ] **T-01**：完成 P0 语言包（`python` / `c` / `shell`）文法、四查询、`symbols.at` 与语料
- [ ] **T-02**：完成 P1 语言包（`typescript` / `lua` / `go` / `rust` 轻量版）文法、四查询、`symbols.at` 与语料
- [ ] **T-03**：统一 `pack-all` / `verify-dist` 发行流水线与全套负控测试
- [ ] **T-04**：联合 `auto-lang/PLAN-1435` 完成 AutoEdit 真窗实测与 RSS/延迟基准报告
- [ ] **T-05**：独立复审、合入 `main` 并归档清理

## 4. 复审记录

- 2026-12-22 · stage: drafting · PLAN-025 r1 · 分配编号并立项，依赖 `PLAN-024` 完成后启动。
