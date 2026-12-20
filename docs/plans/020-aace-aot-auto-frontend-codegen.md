---
plan_id: PLAN-020
status: executing
feature_name: Phase 8A：面向 AACE 的 AOT 纯 Auto 前端代码生成器（--target aace-frontend）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 0
total_steps: 6
depends_on: [PLAN-019]
---

# PLAN-020: Phase 8A — 面向 AACE 的 AOT 纯 Auto 前端代码生成器（`--target aace-frontend`）

> **架构设计**：[06-aace-generated-auto-frontend.md](../design/06-aace-generated-auto-frontend.md) §3、§5
> **里程碑定位**：`auto-lang` v0.6 **M4 前置**（纯 `auto-parser` 仓实现，只读对接 `auto-lang/grammars/`，**零侵入 `auto-lang` 主线**，可在 M3/M3.5 收尾期立即启动）。

## 1. 目标

在 `auto-parser` 中实现 `--target aace-frontend` AOT 纯 Auto 代码生成器，直接从 `grammar-schema/2`（`PROGRAM_CODEC_VERSION_V2 = 6`，涵盖 Scanner v3 / Parser v4）与组合 Overlays 产出可直接驱动 `aac/semantics/semantic_tree.at` 的 4 个生成式 `.at` 模块与 1 个极薄固定运行底座，彻底消除运行期 390 KB hex 解码、扫描桶排序、`FIRST`/`NULLABLE` 迭代计算及通用字节码解释开销：

- `aace_gen_kinds.at`：编译期静态整型 `KIND_*` / `FIELD_*` / `TOK_*` / `OVERLAY_*` / `DOMAIN_*` 常量、双向名表与分半派发快速查询（兼容 `ast_kind_*` / `field_name_*` / `find_ast_kind` / `n_rules` / `rule_kind` / `rule_name`）；
- `aace_gen_lexer.at`：AOT 首字节分派 + 多模式扫描器（支持 `Literal`、`LiteralIgnoreCase`、`Charset`、`LineComment`、`BlockComment`、`LineText` 碰撞槽、`StringLit`、`DelimitedString`、`INDENT`/`DEDENT` 缩进栈与无损 trivia）；
- `aace_gen_parser.at`：预计算 `FIRST`/`NULLABLE` 位图后的特化规则状态机（显式工作栈，无原生递归，支持 ordered-choice、配置驱动 Pratt、`@reuse` 容器复用、声明级错误恢复与增量嫁接钩子）；
- `aace_gen_ast.at`：无损 CST → 10 列扁平 `source_ast` 投影（`parent/field/kind/flags/start/end/source/origin/expected/decl`）+ `DomainRow`/Overlay 侧表 + `semantic_tree.at` ~20 函数门面适配；
- `aace_frontend_rt.at`：极薄固定运行底座（`paged.at` 分页 arena 辅助、增量重扫/嫁接辅助、`LineIndex` UTF-8/UTF-16 位置、f-string 规格化与可选动态 `.apg` 回落钩子）。

## 2. 边界与约束

- **零侵入 `auto-lang`**：实施期间仅以只读方式读取兄弟检出 `../auto-lang/grammars/auto-source.at` 与 `../auto-lang/grammars/overlays/{auto-file-mode,auto-config,auto-age,auto-ui-component}.at`。
- **不膨胀为 `project.rs`**：严格止步于无损 CST + 10 列扁平 AST + `DomainRow`/Overlay 侧表 + 语法/结构诊断；绝不掺入绑定、类型检查、单态化或脱糖。
- **AACE / AV 硬约束**：分页 arena 严守 `MAX_LIST_ELEMS = 65,536`（支持 512 KiB 源码）、显式工作栈零原生递归、单函数分片确保 `verify_abc` `analysis_bytes <= 16,777,216 B`、纯 LF 行尾、零保留字冲突、零 Rust 运行时依赖。

## 3. 验收标准（V-01..V-06）

- **V-01（确定性生成与契约对齐）**：`auto-parser codegen --target aace-frontend` 对 `auto-source.at` + 4 个 Overlay 连续生成两次字节完全一致（纯 LF、零绝对路径、零保留字冲突），导出签名覆盖 `aac/semantics/semantic_tree.at` 全部 ~20 个依赖函数。
- **V-02（AV 编译与 16 MiB 验证墙门禁）**：4 个生成模块 + `aace_frontend_rt.at` 经真实 ACE → AV 编译并通过 `verify_abc`，记录最大单函数 `analysis_bytes`，确认严格低于 `16,777,216 B` 上限。
- **V-03（Codec v6 全特性在纯 Auto 侧实跑）**：在 `auto-parser/grammars/` 示范语言包（至少覆盖 `sql` 大小写无关关键字、`toml`/`pymini` 多行定界串与 `INDENT`/`DEDENT` 缩进栈、`json` 大文件 `@reuse`）上，生成前端 AV 实跑结果与 Rust `ace-syntax-runtime` 逐字节一致。
- **V-04（`auto-source` + 4 个 Overlay 0-Diff 对账）**：在普通 Auto、`auto-file-mode`、`auto-config`（AutoOS `pac.at`）、`auto-age`（AGE）、`auto-ui-component`（AutoUI）正例与语法错误恢复样例上，生成版 Auto 前端与 Rust 参考的 CST/10 列 AST/诊断跨度及无损重建 100% 0-Diff。
- **V-05（增量编辑等价）**：100 步模拟编辑序列（插入/删除/换行/错配恢复/撤销）中，生成版前端增量路径与全新解析逐字节一致，且未触及声明正确触发复用。
- **V-06（负控与回归）**：篡改生成输入 1 字节即改变产物 SHA-256；非法语法/截断 `.apg` 钩子受控拒绝；`auto-parser` 全工作区现有测试全绿且零新增编译警告。

## 4. 任务清单（T-01..T-06）

- [ ] T-01 · 冻结 `aace-frontend` 输出契约（对齐 `aac/semantics/semantic_tree.at` 全部 28 行下游依赖、`aace_frontend_rt.at` 极薄底座接口与单函数分片预算）。
- [ ] T-02 · 实现 `aace_gen_kinds.at` 与 `aace_gen_lexer.at` 代码发射（完整支持 Scanner v3：`LiteralIgnoreCase`、`DelimitedString`、`LineText` 碰撞槽、`INDENT`/`DEDENT` 缩进栈）。
- [ ] T-03 · 实现 `aace_gen_parser.at` 代码发射（预计算 `FIRST`/`NULLABLE` 位图、显式工作栈、配置驱动 Pratt、`@reuse`、声明级错误恢复与增量嫁接钩子）。
- [ ] T-04 · 实现 `aace_gen_ast.at` 发射与极薄底座 `aace_frontend_rt.at`（10 列扁平 AST、`DomainRow`/Overlay 侧表、512 KiB 分页准入、CLI `--target aace-frontend` 接线）。
- [ ] T-05 · 完成 V-01..V-06 实跑验证（AV `verify_abc`、Codec v6 多语言、`auto-source` + 4 个 Overlay 0-Diff、100 步增量序列与负控）。
- [ ] T-06 · 独立复审、记录验证摘要与最大 `analysis_bytes`、更新文档并归档 `PLAN-020`（清理 worktree 与 `plan-artifacts/parser-plan-020/`）。

## 5. 复审记录

- 2026-12-20 · stage: new · PLAN-020 r1 · 规划草案落盘（`status: drafting`, `0/6`），基准见 `docs/design/06-aace-generated-auto-frontend.md`。尚未启动实施。
