---
plan_id: PLAN-014
status: drafting
feature_name: Phase 5A：同源双模 AOT Codegen（Rust / Auto）与 project.rs 试点替换
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 1
current_step: 0
total_steps: 6
depends_on: [PLAN-011, PLAN-012, PLAN-013]
---

# PLAN-014: Phase 5A — 同源双模 AOT Codegen（`--lang rust|auto`）与 `project.rs` 试点替换

> **架构设计**：[04-overlay-dialect-v2-and-codegen.md](../design/04-overlay-dialect-v2-and-codegen.md) §2.3 · 上游对齐：[auto-lang M4/M7 Roadmap](../../../auto-lang/docs/roadmap-v0.6.md#joint-m4-m13)

## 1. 目标

解决两个核心工程问题：
1. **消除动态 Schema 性能顾虑**：对 Auto 核心语法与官方主力方言，从同一份 `grammar.at + dialect.at` 在构建期静态生成原生 `enum` + 静态 `match` 跳转表的投影代码，达到与手写代码等价的吞吐与内存；
2. **反哺 `auto-lang` M4（前端统一）与 M7（AACE 自举）**：
   - `--lang rust`：给当前 RACE 使用，在 `auto-lang` 兄弟 worktree 试点替换 `crates/core/src/source/cst/project.rs`（当前 19,436 行）的首批核心规则子集；
   - `--lang auto`：直接生成 Auto 源码投影器，为 M7 AACE 前端自举（`PLAN-1046` 路线）省去人肉翻译近 2 万行 `project.rs` 的巨大工作量。

非目标：不要求本计划一次性替换 `project.rs` 全部 19,436 行（以核心规则族试点验证等价性与收益，后续按族滚动替换）；不改变 Layer A 纯净边界；不改动 `Checked HIR` / `Typed MIR` / 后端代码。

## 2. 架构与接口合同

- **新增子命令**：
  ```bash
  auto-parser codegen --grammar <g.at> [--overlay <o.at>...] --dialect <d.at> --lang rust|auto -o <out-file> [--check]
  ```
  - 确定性输出（相同输入逐字节生成相同源码，含来源哈希与生成器版本注释，禁止内嵌时间戳）；
  - `--check` 模式供 CI 核对生成物与源 `.at` 文件无漂移。
- **双模一致性保证**：
  - 静态生成投影器与运行期表驱动 `project_cst_to_ast`（`PLAN-012`/`013`）必须消费同一份 `GrammarProgram` / `DialectProgram` 规范化 IR，共享同一套结构诊断码与 `Span` 规则；
  - 任何无法在静态生成期表达的规则必须 fail-closed 报错，禁止生成包含 `unimplemented!()` / `todo!()` 的假实现。
- **生成代码结构**：
  - `--lang rust`：生成零运行时字符串查表的静态 `const` kind IDs、强类型 CST 视图（零堆分配借用包装）与基于整数 `match` 的 `project_*` 函数，产出目标与手写 `ace_core::source::ast::Program` 一致（并保持显式迭代帧机以防深嵌套爆栈）；
  - `--lang auto`：生成符合当前 `auto-lang` `SourceProfile::Auto` 规范的纯 `.at` 投影代码，可通过 `ace-core` 编译校验。
- **`auto-lang` 试点策略**：
  - 在 `.wt/parser-014/auto-lang` 中选择一批边界清晰的核心规则族（如 `auto-core` / 标量声明与表达式规则，以及从 `auto-source.at` 拆出的首个独立 Overlay 试点），用生成代码替换对应手写分支，以 `auto-lang` 现有冻结语料做**逐字节 AST + 首诊断四元组（`stage`/`code`/`span`/`message`）等价对拍**。

## 3. 验收标准（V-01..V-05）

- **V-01（双模语义逐字节等价）**：对 `pymini`、`tsmini`（含 `text-record`、`collections`）及 `auto-lang` 试点语料，AOT Rust 生成投影器与运行期表驱动投影器产出的 AST、诊断码与 `Span` 100% 逐字节一致。
- **V-02（`--lang auto` 真实可编可跑）**：生成的 Auto 语言投影器源码能被 `auto-lang` ACE 编译器（至少 AV 后端）真实编译并执行测试样本，输出与 Rust 版等价。
- **V-03（性能基准对比）**：在统一输入集（含小文件与 ≥100KB 文件、冷全量与增量热编辑）下输出三方对照数据：**AOT 生成代码 vs 运行期表驱动 vs 原手写分支**（吞吐、峰值内存、P50/P95 延迟），证实静态生成版与手写版处于同一量级且无 JSON 式动态分配开销。
- **V-04（`auto-lang` 试点零回归）**：试点替换 `project.rs` 首批规则子集后，`auto-lang` 对应固定测试组（`ace-syntax`、`ace-source`、`ace-semantics`）全绿，诊断与 AST 对拍零差异。
- **V-05（确定性与 Layer A 红线）**：`codegen` 两次运行输出逐字节相同，`--check` 对篡改生成物返回非零退出码；`auto-parser-core` 零污染，`--no-default-features` 编译通过。

## 4. 任务清单（T-01..T-06）

- [ ] **T-01**：设计 Codegen IR 抽象与 Rust/Auto 双发射器模板（含迭代帧机映射与确定性排序），确认 `auto-lang` `project.rs` 试点规则切片
- [ ] **T-02**：实现 `codegen` Rust 发射器（`--lang rust`）与 CLI `auto-parser codegen --check`
- [ ] **T-03**：实现 `codegen` Auto 发射器（`--lang auto`）并验证通过 `auto-lang` ACE 编译执行
- [ ] **T-04**：建立双模等价测试与三方性能基准（AOT vs 表驱动 vs 手写），记录真实实测数字
- [ ] **T-05**：在 `.wt/parser-014/auto-lang` 完成 `auto-source.at` 首批拆分与 `project.rs` 规则族试点替换并跑通相关固定组对拍
- [ ] **T-06**：独立复审、按顺序合入双仓、更新路线图并清理 `.wt/parser-014/`

## 5. 依赖、跨仓边界与风险

- **前置依赖**：`PLAN-011`、`PLAN-012`、`PLAN-013`。
- **跨仓布局**：需要兄弟 worktree 组 `D:/autostack/.wt/parser-014/{auto-parser, auto-lang}`（严禁链接）。
- **风险与缓解**：
  - *风险*：手写 `project.rs` 内包含历史兼容怪癖与逐字节诊断消息微调，生成器若忽略这些细节会导致差分红。
  - *缓解*：遵循 `auto-lang` 既有原则，用语料全集差分做硬门禁；仅对已验证可等价覆盖的规则族切源，不强行跳过差异或放宽断言。
  - *风险*：深嵌套源码导致生成的递归投影爆线程栈。
  - *缓解*：生成代码默认沿用显式工作栈迭代帧机（或按规则深度做受控检查）。

## 6. 复审记录

- 2026-12-19 · stage: new · PLAN-014 r1 · 规划草案落盘（`status: drafting`, `0/6`），未建 worktree、未修改任何代码。待用户确认后开工。
