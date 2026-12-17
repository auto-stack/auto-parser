---
plan_id: PLAN-009
status: archived
feature_name: 上游毕业路径迁移、dialect.at 声明式映射与 scalar-i32 三后端闭环
author: [Antigravity]
created_at: 2026-12-17
updated_at: 2026-12-17
plan_revision: 1
current_step: 6
total_steps: 6
depends_on: [PLAN-008]
---

# PLAN-009: Phase 3A — `dialect.at` 声明式映射与 `scalar-i32` CST→HIR→AV/A2R/A2C 闭环

> **架构设计**：[03-dialect-hir-architecture.md](../design/03-dialect-hir-architecture.md)

## 1. 目标

在严格维持 Layer A（`crates/auto-parser-core` / `.apg` / `.apepkg`）零语义污染与 `auto-lang` 零修改的前提下，完成 Phase 3A 端到端闭环：

1. **上游路径毕业迁移**：将 `Cargo.toml` 中已毕业的 `../auto-lang/experimental/ace/crates/*` 迁移至 `../auto-lang/crates/*`，确认 Phase 1–2.5 全量测试无回归；
2. **独立 Layer B Crate `crates/auto-parser-dialect`**：实现 `dialect-schema/1`（Atom 解析 + 对照 `GrammarProgram` 的 fail-closed 静态校验）、Span 保留的通用 CST → `ace_core::source::ast::Program` 投影、`ace-core` HIR 降落与校验、`ace-lowering` + `ace-av-core` AV VM 执行，以及 `ace-a2x-rust` / `ace-a2x-c` / `.abc` 文件集发射；
3. **CLI 集成**：在 `auto-parser-cli` 增加受 `dialect` feature（默认开启）控制的 `auto-parser dialect {check, hir, run, emit}` 子命令（均支持 `.at` 与 `.apg` 输入及 `--json` 输出）；
4. **双示范方言跨语法同源闭环**：不修改原有 [pymini/grammar.at](../../grammars/pymini/grammar.at) 与 [tsmini/grammar.at](../../grammars/tsmini/grammar.at)，各新增一份 `dialect.at`，证明两种截然不同的表层语法通过纯配置映射降落至受检 ACE HIR，并在 AV VM 与 `rustc` 原生执行下产出一致结果。

## 2. 验收标准（V-01..V-05）

- **V-01**：`crates/auto-parser-core/Cargo.toml` 零引入任何 HIR/MIR/AV/A2X/dialect 依赖；`cargo check --offline -j 4 -p auto-parser-cli --no-default-features` 编译通过。
- **V-02**：`dialect.at` 静态校验严格 fail-closed：未知 rule/token/field、版本错误、grammar 失配、缺失必需子句或未支持节点均报错并携带精准行/列信息；类型/语义错误通过 `ace-core` 回指原始方言源码坐标。
- **V-03**：`pymini`（缩进敏感、`implicit-var-on-assign`、`while`、`elif`、`and`/`or`/`not`、`int` 隐式默认类型）与 `tsmini`（花括号、`: number`/`: boolean`、`const`/`let`、`===`/`!==`）均可执行递归、`if/else`、算术与错误隔离，且同一算法在两方言下的 AV 执行结果严格一致。
- **V-04**：`auto-parser dialect emit` 可稳定生成完整 Rust（`main.rs`, `a2x_runtime.rs`, `generated.rs`, `manifest.json`）、C11（`main.c`, `a2x_c_runtime.h`, `generated.c`, `manifest.json`）与经 `verify_abc_bytes` 校验通过的 `.abc` 文件集，且生成的 Rust 产物可直接被 `rustc --edition 2021` 编译运行并匹配 AV VM 结果。
- **V-05**：`cargo test --offline -j 4 --workspace` 全绿且零 compiler warnings。

## 3. 任务清单

- [x] **T-01**：迁移 `Cargo.toml` 路径至 `../auto-lang/crates/*`，注册 `crates/auto-parser-dialect` 并回归既有 `auto-parser-core`/`cli` 测试
- [x] **T-02**：实现 `crates/auto-parser-dialect`（`error.rs`、`schema.rs`、`project.rs`、`pipeline.rs`、`lib.rs`）
- [x] **T-03**：在 `crates/auto-parser-cli` 接入 `dialect` feature 与 `dialect {check, hir, run, emit}` 子命令
- [x] **T-04**：编写 `grammars/pymini/dialect.at` 与 `grammars/tsmini/dialect.at`
- [x] **T-05**：编写 `plan009_dialect.rs` 与 `plan009_cli.rs` 集成测试（覆盖正例、负例、Span 保真、跨方言同源一致性、Layer A 隔离及 `rustc` 真机编译运行验证）
- [x] **T-06**：全量运行验证门禁、独立复审、合入 `main` 并清理 `parser-009` worktree 组

## 4. 复审记录

- 2026-12-17 · stage: executing · PLAN-009 r1 · 完成 `03-dialect-hir-architecture.md` 架构设计与 `PLAN-009` 立项，启动 `parser-009` 独立 worktree 组实施。
- 2026-12-17 · stage: archived · PLAN-009 r1 · 独立复审与全量验证通过后合入 `main`（实现提交 `7f428e7`）：
  - Layer A 隔离核查：`crates/auto-parser-core/Cargo.toml`、`grammars/pymini/grammar.at`、`grammars/tsmini/grammar.at` 与上游 `auto-lang` 零改动；`cargo check --offline -j 4 -p auto-parser-cli --no-default-features` 编译通过；
  - 工作区全量测试：`cargo test --offline -j 4 --workspace` **60/60** 通过（`auto-parser-core` 21 单元测试 + `auto-parser-cli` 35 集成测试含 `plan001`..`plan009_cli` + `auto-parser-dialect` 4 集成测试 `plan009_dialect`），零 `auto-parser-*` 编译警告；
  - 跨方言与原生真机 Oracle：`pymini` 与 `tsmini` 递归 `fib(10)` 在 AV VM（`value_i32 = 55`）与生成 Rust 源码经 `rustc --edition 2021` 原生编译运行（`value:55`）严格一致，同步输出并核验 `Rust` / `C11` / verified `.abc` 产物集。
