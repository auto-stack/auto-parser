---
plan_id: PLAN-001
status: archived
feature_name: 工作区骨架、.apg 容器与 CLI MVP
author: [Antigravity]
created_at: 2026-12-08
updated_at: 2026-12-08
plan_revision: 1
current_step: 5
total_steps: 5
depends_on: []
---

# PLAN-001: 工作区骨架、`.apg` 容器与 CLI MVP

## 1. 目标

建立 `D:\autostack\auto-parser` 的 Cargo 工作区与核心库/命令行 MVP（参考 [01-architecture.md](../design/01-architecture.md) 与 [roadmap.md](../design/roadmap.md) Phase 1），在不改或零耦合 `auto-lang` 编译管线的前提下，端到端打通「`.grammar.at` 校验 → `.apg` 产物编译与摘要校验 → 无损/增量解析与 Outline 抽取」的完整链路：

1. 创建 Rust Cargo 工作区：`crates/auto-parser-core`（单向路径依赖 `../auto-lang/experimental/ace/crates/syntax-{grammar,runtime}` 与 `../auto-lang/crates/auto-atom`）及 `crates/auto-parser-cli`（二进制名 `auto-parser`）。
2. 定义并实现 **`.apg`（AutoParser Grammar Bundle v1，`APG1`）** 确定性二进制容器格式，携带 `GrammarId`、Schema/Runtime/Scanner/Parser ABI 版本标签、canonical `GrammarProgram` 字节及全量 `BLAKE3` 完整性摘要。
3. 实现首批 5 个核心 CLI 子命令（支持 `--json` 机器可读输出）：
   - `auto-parser init <name> [--dir <path>]`：生成语言包模板脚手架（`grammar.at` + `samples/` + `corpus/`）；
   - `auto-parser check <grammar.at> [--profile <name>]`：调用 `ace-syntax-grammar` 校验语法/Profile 裁剪并格式化带节点路径的诊断错误；
   - `auto-parser compile <grammar.at> [-o <out.apg>] [--profile <name>]`：编译输出带 `APG1` 头与 `BLAKE3` 摘要的 `.apg` 包；
   - `auto-parser parse <file> [--grammar <g> | --apg <p>] [--format sexpr|json|tree] [--verify-lossless] [--edit <start:end=text>]`：支持从源码或 `.apg` 装载并解析输入文件、可选校对无损字节还原、可选模拟增量编辑（`incremental_lex` + `incremental_reparse`）并核对 Incremental == Fresh；
   - `auto-parser outline <file> [--grammar <g> | --apg <p>]`：抽取并输出分级大纲项。

## 2. 验收标准（V-01..V-05）

- **V-01（单向路径依赖 & 离线构建）**：在独立 worktree 组 `D:\autostack\.wt\parser-001\{auto-parser, auto-lang}` 下设置 `$env:RUSTC_WRAPPER=""` 并执行 `cargo build --offline -j 4` 零错误、触面零新增编译警告，且不向 `auto-lang` 写入任何反向依赖或改动。
- **V-02（`init` + `check` 正负控）**：`init` 生成的模板可直接通过 `check`；故意注入左递归环、未知 token/rule 引用与非前进 scanner 规则时，`check` 必须非零退出并输出具体 `path` 定位。
- **V-03（`.apg` 往返 & Fail-Closed 篡改拦截）**：`compile` 生成的 `.apg` 可被 `parse --apg` 在不读取任何 `.grammar.at` 源的情况下正确解析输入并校验无损重建；翻转 `.apg` 载荷任意 1 字节或修改 ABI 版本标签必须被 `BLAKE3`/版本守卫拒绝。
- **V-04（配置反控 & `--edit` 增量等价）**：修改同一 `.grammar.at` 的关键字或 Pratt 优先级并重新 `compile`，`parse` 产出的 CST 必须真实按新配置改变；带 `--edit` 参数的局部编辑与全量重解析结果完全等价，且输出复用统计与实际生效偏移。
- **V-05（`outline` 与错误恢复不崩溃）**：对非法残缺输入（如缺少分号/未闭合括号），`parse --verify-lossless` 仍能逐字节无损拼接还原原文并标记 `Error`/`Missing` 节点，`outline` 仍能返回已解析部分的声明列表。

## 3. 任务清单

- [x] T-01 在独立 worktree 创建根 `Cargo.toml`、`crates/auto-parser-core`、`crates/auto-parser-cli` 骨架并验证与 `../auto-lang` 的离线单向编译
- [x] T-02 在 `auto-parser-core` 实现 `ApgContainer`（`APG1` 编解码、BLAKE3 校验、ABI 与 `GrammarId` 核对）及 `Error`/`Budget` 封装
- [x] T-03 在 `auto-parser-core` 实现无损 CST 遍历/S-expr/JSON 格式化、无损还原校验器与 `--edit` 增量重构校验器及 `outline` 适配
- [x] T-04 在 `auto-parser-cli` 实现 `init` / `check` / `compile` / `parse` / `outline`（支持文本与 `--json`）
- [x] T-05 编写集成测试套件（基于 `interface-mini` 与最小 `json` 语法覆盖 V-01..V-05），独立复审、合并归档并清理 worktree

## 4. 复审记录

- 2026-12-08 · stage: draft · PLAN-001 r1 · 随 `auto-parser` 建仓一并创建，待立项实施。
- 2026-12-08 · stage: archived · commit `7534482` · 独立复审与全量验证通过：
  - **V-01（单向路径依赖 & 离线构建）**：在 `D:\autostack\.wt\parser-001\{auto-parser, auto-lang}` 组内设置 `$env:RUSTC_WRAPPER=""` 执行 `cargo build --workspace --offline -j 4` 与 `cargo check --workspace --all-targets --offline -j 4` 均以 exit 0 通过，零警告；`git -C D:\autostack\.wt\parser-001\auto-lang status -sb` 为干净 `HEAD (no branch)`，对 `auto-lang` 零写入/零反向依赖。
  - **V-02 ~ V-05 & 核心单元测试**：`cargo test --workspace --offline -j 4` 退出码 0，12/12 全部通过：
    - `auto_parser_core` 单元测试 7/7 passed（`APG1` 确定性编解码、1 字节篡改 BLAKE3 拦截、ABI 版本失配拦截、坏 magic/截断拦截、多格式渲染与 `--trivia` 切换、`TextEditSpec` 解析、增量编辑 lossless + Canonical == Fresh）。
    - `plan001_cli_mvp` 端到端 CLI 测试 5/5 passed（`p001_v01` 覆盖 `--help`/`--version`/`init <name> --dir`/左递归+未知引用+空 scanner 负控 `check --json`；`p001_v02` 覆盖确定性 `.apg`、删除 `grammar.at` 后独立 `parse --apg`、BLAKE3 与 ABI 篡改拒绝；`p001_v03` 覆盖 `sexpr`/`tree`/`json`/`--trivia`/stdin/`--verify-lossless` 及最小 `mini-json` 语法；`p001_v04` 覆盖关键字与 Pratt 优先级配置反控、`--edit` 增量 == Fresh + 偏移/复用指标与 `interface-mini` `outline`；`p001_v05` 覆盖不完整输入无损恢复、`ERROR`/`MISSING` 标记与幸存声明 `outline` 抽取及零额外残留文件）。
