---
plan_id: PLAN-010
status: archived
feature_name: Phase 3B：富类型 Profile 扩展、AV == Rust == C11 三后端差分 Oracle 与生态发布就绪
author: [Antigravity]
created_at: 2026-12-18
updated_at: 2026-12-18
plan_revision: 1
current_step: 6
total_steps: 6
depends_on: [PLAN-009]
---

# PLAN-010: Phase 3B — 富类型 Profile 扩展、`AV == Rust == C11` 差分 Oracle 与发布就绪

> **架构设计**：[03-dialect-hir-architecture.md](../design/03-dialect-hir-architecture.md)

## 1. 目标

在严格维持 Layer A（`crates/auto-parser-core` / `.apg` / `.apepkg`）零语义污染、`auto-lang` 零修改以及 `PLAN-009` 向后兼容的前提下，推进 Phase 3B：

1. **富类型 Profile 扩展（`text` / `record` / `text-record` / `collections`）**：
   - 在 `schema.rs` 中引入 `DialectProfile` 枚举与能力门控，支持 `str`/`Str`/`char`、具名 `record`、`str-lit`、成员访问/方法调用（`call-or-var` 可选 `member-rule`/`member-token`）、`list-lit`、`for-in` 与 `ExprStmt`/`AssignTarget` 字段路径写回；
   - 在 `pipeline.rs` 中完成 `verify_{scalar,text,record,text_record,collections}`、MIR 降落（`lower_checked`, `lower_checked_data`, `lower_checked_owned`, `lower_checked_collections`）与 A2X `Family::{Scalar, RecordText, Collections}`（含 `capture_prelude_seed` 与 `source_sha256`）全通道闭合；
2. **三后端真机差分 Oracle（`oracle.rs`）与声明式方言语料运行器（`corpus.rs`）**：
   - 自动化执行 `AV VM == rustc 原生 Rust == zig cc/clang/gcc 原生 C11`，校验正常返回值与规范化 Trap（如 `DivByZero`）三端一致；
   - 支持 `.dtest` 方言测试文件（`expect: value / trap / error`、`code`、`line`、`entry`、`diff`）；
3. **CLI 集成与示范套件**：
   - 新增 `auto-parser dialect diff` 与 `auto-parser dialect test` 子命令（均支持 `--require-c` 与 `--json`）；
   - 新增 [tsmini/dialect-text-record.at](../../grammars/tsmini/dialect-text-record.at)、[pymini/dialect-collections.at](../../grammars/pymini/dialect-collections.at)、[tsmini/dialect-collections.at](../../grammars/tsmini/dialect-collections.at) 与多组 `.dtest` 语料；
4. **发布元数据与文档对齐**：
   - 完善 Workspace `Cargo.toml` 发布元数据与 [README.md](../../README.md) Phase 3 文档，同时守住 `--no-default-features` 纯语法 CLI 裁剪边界。

## 2. 验收标准（V-01..V-05）

- **V-01**：Profile 能力边界 fail-closed（`scalar-i32` 拒绝 `str-lit`/`record`/`list-lit`/`for-in` 等）；`pymini/dialect.at` 与 `tsmini/dialect.at` 零改动全兼容；`auto-parser-core/Cargo.toml` 零污染。
- **V-02**：`tsmini` `text-record` 支持 `interface` 记录构造、字段读写、字符串 `.len()` 与相等比较，且 `AV == Rust == C11` 三端真机执行结果一致；非法字段访问精确回指原行号。
- **V-03**：`pymini` 与 `tsmini` `collections` 支持列表字面量、`for x in xs` / `.push()` / `.len()`，且 `AV == Rust == C11` 三端真机执行结果一致。
- **V-04**：算术除零 `DivByZero` 在 `AV`、`Rust`、`C11` 三端规范化报告一致并由 `dialect diff --require-c` 通过；所有 `.dtest` 套件在 `dialect test --diff --require-c` 下全绿。
- **V-05**：`cargo test --offline -j 4 --workspace` 与 `cargo check --offline -j 4 -p auto-parser-cli --no-default-features` 全绿且零 `auto-parser-*` 编译警告。

## 3. 任务清单

- [x] **T-01**：扩展 `crates/auto-parser-dialect`（`schema.rs` / `project.rs` / `pipeline.rs`）支持 `text` / `record` / `text-record` / `collections`
- [x] **T-02**：实现 `oracle.rs`（`AV == rustc == C11` 差分）与 `corpus.rs`（`.dtest` 声明式语料运行器）
- [x] **T-03**：在 `auto-parser-cli` 接入 `dialect diff` 与 `dialect test` 子命令
- [x] **T-04**：编写 `dialect-text-record.at` / `dialect-collections.at` 与五组 `.dtest` 语料套件
- [x] **T-05**：完善 workspace 发布元数据与 `README.md` 文档
- [x] **T-06**：编写 `plan010_rich_profiles_and_oracle.rs` 与 `plan010_cli.rs` 测试，完成全量验证、独立复审、合入 `main` 并清理 `parser-010` worktree 组

## 4. 复审记录

- 2026-12-18 · stage: executing · PLAN-010 r1 · 完成 `PLAN-010` 立项与架构补充设计，启动 `parser-010` 独立 worktree 组实施。
- 2026-12-18 · stage: reviewed -> archived · commit `3ee21e4` · 独立复审通过（V-01..V-05 全量满足）：
  - Layer A 隔离审计：`crates/auto-parser-core/Cargo.toml` 仅增 4 行包发布元数据、零源码修改、`--no-default-features` 编译零错误零警告；`grammars/{pymini,tsmini}/{grammar,dialect}.at` 零改动；`auto-lang` 上游 worktree 保持纯净。
  - 验证实测：`cargo test --offline -j 4 --workspace` 全套 65/65 测试通过（0 failed / 0 ignored / 0 `auto-parser-*` warnings）；`AV == rustc == zig cc (-std=c11)` 在 `scalar-i32`（含 `DivByZero` 规范化 Trap）、`text-record`（`interface` 记录构造/字段读写 + 字符串 `.len()`/比较 + HIR 行号报错）与 `collections`（`pymini` `for-in` 与 `tsmini` `.push()`/`.len()`）全数一致通过；全部 5 组 `.dtest` 语料经 `auto-parser dialect test --diff --require-c --json` 全绿。
