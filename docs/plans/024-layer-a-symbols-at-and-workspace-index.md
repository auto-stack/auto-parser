---
plan_id: PLAN-024
status: drafting
feature_name: Phase 9B：Layer A 声明式 symbols.at（SYM1）与进程内 WorkspaceSymbolIndex
author: [Antigravity]
created_at: 2026-12-22
updated_at: 2026-12-22
plan_revision: 1
current_step: 0
total_steps: 5
depends_on: [PLAN-023]
paired_with: auto-lang/PLAN-1434
---

# PLAN-024: Phase 9B — Layer A 声明式 `symbols.at`（`SYM1`）与进程内 `WorkspaceSymbolIndex`

> **架构设计**：[07-ape-editor-cst-and-lightweight-language-intelligence.md](../design/07-ape-editor-cst-and-lightweight-language-intelligence.md) · **配对计划**：`auto-lang` [PLAN-1434](../../../auto-lang/docs/plans/1434-ape-wave7b-tier-a-symbols-and-nav.md)

## 1. 目标

打通 **APE Wave VII-B / Phase 9B**：
1. 在纯 Layer A `auto-parser-core` 新增声明式 **`symbols.at` 编译器与 `.apg` 扩展段 `SYM1`**（完全脱离 `ace-core` HIR 与 `dialect.at` 依赖）；
2. 实现基于纯 CST 的浅层符号骨架抽取 API（`name`、`kind`、`span`、`sig_span`/`body_span`、`params`/`ret_hint`、`scope_path`、`imports`、`referenced_names`），复用 `PLAN-013` 的冷函数体跳过与单元复用设计；
3. 落地有界进程内 `WorkspaceSymbolIndex`（按 `(workspace_root, plugin_id, generation)` 隔离、增量失效、预算上限、`CancelFlag`），并对接 `auto-lang/PLAN-1434` / `auto-ui-runtime` / `auto-edit` 作为默认符号与跳转主轨（替代重型外部 LSP）。

## 2. 验收标准（V-01..V-04）

- **V-01**：`symbols.at` 编译、`SYM1` 编解码往返、未知 rule/field 负控与 1 字节篡改拒收全过；旧 `APG1`/`APG2` 无 `SYM1` 段保持 100% 兼容。
- **V-02**：仅修改冷函数体不触发跨文件符号索引失效；修改声明/签名/导入精准增量更新。
- **V-03**：`auto-parser-core` 保持零 `ace-core` HIR 依赖；在无外部 LSP 情况下，支撑跨文件 `definition`、`references`、嵌套符号与轻量签名 Hover。
- **V-04**：工作区索引文件数/体积/内存上限与取消中止生效，`cargo test --offline -j 4 --workspace` 全绿。

## 3. 任务清单

- [ ] **T-01**：设计并冻结 `symbols.at` Schema 与 `SYM1` 二进制段格式
- [ ] **T-02**：实现 `crates/auto-parser-core/src/symbols.rs` 与 `apg.rs` `FLAG_HAS_SYMBOLS` 扩展
- [ ] **T-03**：实现有界进程内 `WorkspaceSymbolIndex` 与增量失效逻辑
- [ ] **T-04**：接入 `pack`（`parser_manifest.json` `symbols_entry`）并与 `auto-lang/PLAN-1434` / `auto-ui-runtime` 完成端到端联调
- [ ] **T-05**：独立复审、合入 `main` 并归档清理

## 4. 复审记录

- 2026-12-22 · stage: drafting · PLAN-024 r1 · 分配编号并立项，依赖 `PLAN-023` 完成后启动。
