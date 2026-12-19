---
plan_id: PLAN-019
status: executing
feature_name: Phase 7：Stage A 完整 AACE Auto 前端生成与 Stage B auto-parser-auto 0-Byte-Diff 自举不动点
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-20
plan_revision: 1
current_step: 0
total_steps: 6
depends_on: [PLAN-016, PLAN-018]
---

# PLAN-019: Phase 7 — Stage A 完整 AACE Auto 前端生成与 Stage B `auto-parser-auto` 0-Byte-Diff 自举不动点

> **架构设计**：[05-parallel-frontend-cutover-and-auto-bootstrap.md](../design/05-parallel-frontend-cutover-and-auto-bootstrap.md) §4

## 1. 目标

在 `PLAN-018` 完成全生态验证并冻结 `grammar.at + overlays + dialect-schema` 后，分两阶段完成前端彻底 Auto 化与 `auto-parser` 自举收官：

- **Stage A（M7 前置）**：升级 Rust `auto-parser codegen --lang auto`，从与 Rust 版完全同一套规范生成完整 Auto 语言版 ACE 前端（构造真实 Auto `Program`/`Item`/`Stmt`/`Expr`/`Diagnostic`），供 AACE 使用（运行期零 Rust 依赖）；
- **Stage B（M7/M8 收官）**：用 Auto 重写精简 `auto-parser-auto`（`.apg` 装载 + `dialect` 静态校验 + `codegen --lang auto`），经 AACE 编译后完成 **Gen1 == Gen2 == Gen3（0-Byte-Diff）** 自举不动点验证，随后退役 Rust 版 `auto-parser`。

## 2. 验收标准（V-01..V-05）

- **V-01（Stage A 全量 Auto 前端产出）**：`auto-parser codegen-bundle` 为完整 `auto-source` + 全部 Overlay 生成纯 `.at` 前端源码，零保留字冲突、零 Rust 运行时依赖。
- **V-02（Stage A 与 Rust 版全等价）**：AACE 编译运行 Stage A 生成前端，在完整 `auto-lang` 前端语料及 AutoUI/AGE/AutoOS 样例上与 `ace-frontend-autoparser` 的 AST 与首诊断四元组 100% 对齐。
- **V-03（Stage B `auto-parser-auto` 功能闭合）**：`auto-parser-auto` 可独立装载 `.apg`/`.at`+overlays/`dialect.at` 并执行 `codegen --lang auto`。
- **V-04（0-Byte-Diff 自举不动点）**：实测 `SHA256(Gen1) == SHA256(Gen2) == SHA256(Gen3)`，且篡改 1 字节输入后 hash 立即失配（负控通过）。
- **V-05（退役收尾）**：记录冻结基线与不动点收据，完成 Rust `auto-parser` 归档/参考态冻结并更新跨仓规范文档。

## 3. 任务清单（T-01..T-06）

- [ ] T-01 · 冻结 `grammar-schema` / `dialect-schema` / `CodegenIr` 规范版本
- [ ] T-02 · Stage A：扩展 `--lang auto` 发射完整 Auto AST/Diagnostic 枚举结构体与全规则族投影
- [ ] T-03 · Stage A：AACE 编译运行验证，完成与 Rust `ace-frontend-autoparser` 全语料对拍
- [ ] T-04 · Stage B：用 Auto 实现 `auto-parser-auto` 核心（`.apg` 装载 + `dialect` 校验 + `codegen --lang auto`）
- [ ] T-05 · Stage B：执行 Gen1 → Gen2 → Gen3 自举不动点验证（含负控）
- [ ] T-06 · 独立复审、记录自举收据、冻结/退役 Rust `auto-parser` 并归档 `PLAN-019`

## 4. 复审记录

- 2026-12-19 · stage: new · PLAN-019 r1 · 规划草案落盘（`status: drafting`, `0/6`），依赖 `PLAN-016` / `PLAN-018` 与 M7 AACE 基线。
