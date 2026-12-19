---
plan_id: PLAN-014
status: drafting
feature_name: Phase 5A：同源双模 AOT Codegen（Rust / Auto）与 project.rs 试点替换
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 2
current_step: 0
total_steps: 6
depends_on: [PLAN-011, PLAN-012, PLAN-013]
---

# PLAN-014: Phase 5A — 同源双模 AOT Codegen（`--lang rust|auto`）与 `project.rs` 试点替换

> **架构设计**：[04-overlay-dialect-v2-and-codegen.md](../design/04-overlay-dialect-v2-and-codegen.md) §2.3 · 上游对齐：[auto-lang M4/M7 Roadmap](../../../auto-lang/docs/roadmap-v0.6.md#joint-m4-m13)

## 0. 变更摘要

**r2 · Spark 主办，双仓同组。** 按[开工与交接](../design/roadmap.md#spark-4-5)接 011、012、013 正式交付。013 的样本与投影身份稳定后才进入代码替换。auto-parser 负责生成器与测试，auto-lang 负责试点规则和消费。先同 M4 负责人核写入窗口。只迁第一族，原 V-01～05 与诊断逐字节要求保留。

| 机器 | 接手点 | 交付 |
|---|---|---|
| Spark | T-01～05 | 生成双模源码，验证真实 AV，做三方对照和语言仓试点。生成器与手写基线采用同台机器、同一编译配置，性能测量避开批量回归 |
| Windows | T-02 首个 Rust 输出，T-03 Auto 输出，T-05 正式回签 | 按输入字节摘要复现相同输出，用 Windows 源路径、原生工具和固定组核 AST／诊断。另验含空格和中文目录，核换行及分隔符，记录生成源码差异 |
| Aunix | T-05 | 试点改变 Linux AMD64 工具、生成工程或发行链时，在 Aunix 实跑该目标上同一合法输入及错误输入，核业务与首诊断。仅宿主生成且未变更目标入口时列出依据，不能以 Spark AV 结果代签 Aunix |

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

- [ ] T-01 · Spark / work · 冻结范围（V-01～05）。从 012 的 DialectProgram、013 的单元目录和 `crates/auto-parser-dialect/src/project.rs` 追到 `auto-lang/grammars/auto-source.at`、`crates/core/src/source/cst/project.rs` 实际分派点。列入选规则、旧函数、生成符号、Overlay 顺序、回退点与未迁规则。冻结手写结果、诊断格式、样本、硬件和现有性能判据。无可用的量级判定阈值时在采样前向该项负责人确认。
- [ ] T-02 · Spark / work，Windows 首验 · 接 T-01（V-01、05）。在 dialect 层新增规范化 IR 与 Rust 发射器，CLI `src/main.rs` 按 dialect 特性注册 `codegen`。稳定排序、显式迭代栈、整数分派，输出含内容身份。用独立目录重复生成，`--check` 只比较、不改文件。坏映射、未知规则、缺文件与改一字节应非零，失败不得破坏已有有效输出。
- [ ] T-03 · Spark / work，Windows 对照 · 接 T-01、02（V-01、02）。以同一 IR 生成 .at，核保留字、转义、UTF-8 原文位置与命名冲突。用真实 ACE 受检入口编译后在 AV 调用生成的投影函数，输入有效和错误 CST，取回真实投影结果与 Rust 版比。故意改变生成分派，使对拍失败，防止测试只运行手写后备。
- [ ] T-04 · Spark / work · 接 T-02、03（V-01～03、05）。将实际生成 Rust 接入编译夹具。表驱动、AOT、旧手写共用可比较的试点语料，另对 pymini/tsmini 比运行期与生成器。核深嵌套、缺失节点、重复定义、UTF-8 和坏 Overlay。按 §5 留每个样本的数据与实际调用次数，逐字节差异先归因再替换。
- [ ] T-05 · Spark / work，Windows、Aunix 回签 · 接 T-04（V-01、04、05）。在语言仓专树只拆首个 Overlay 和已验投影分支。插入可复算的生成文件和来源说明，替换前后对同一冻结全集跑 AST 与首诊断四元组对拍。不得在生成路径失败时自动回退掩盖差异。重放固定组及受影响消费者，按 §0 收各机记录。试点失败时保留原手写默认路径并登记差异，V-04 未通过。
- [ ] T-06 · review → merge · 接 T-05（V-01～05）。独立从干净输入重生两份源码，核比对负控、旧基线和目标覆盖。先交 auto-parser 生成器，再由 auto-lang 复核版本及重新生成结果后接试点。分别按仓规复审合入，任一仓未交不得宣布整案归档。将可复算命令、输入摘要、未迁规则和性能表交 015、M4、M7，不据此签发自举认证。

## 5. 依赖、跨仓边界与风险

- **前置依赖**：`PLAN-011`、`PLAN-012`、`PLAN-013`。

### 共用执行条件

在 Spark（Linux ARM64）Bash 以 `$HOME/github` 为本次核查到的工作根，实际路径先确认。主检出只做计划簿记。按[开工与交接](../design/roadmap.md#spark-4-5)登记并建立 `.wt/parser-014/auto-parser`，分支 `plan-014-dev`，基面 `main`。同组 `auto-lang` 从已核 master 建 `parser-014-dev` 实施分支，按 Cargo 路径补齐同组只读依赖。禁止链接。Windows AMD64 用冻结提交的独立验证树，禁止跑 Linux 或 WSL 用例。两端不并改源码。

所有命令均待执行。在本案 auto-parser 根先留原基线，T-05 再对冻结候选执行下列检查。Windows 使用 `$env:RUSTC_WRAPPER=""`，只执行适用项。清点真实运行、失败、跳过、缺工具与原排除条件。零用例或上层退出成功不能代替指定检查。

```bash
export RUSTC_WRAPPER=""
cargo check --offline -j 4 -p auto-parser-cli --no-default-features
cargo test --offline -j 4 --workspace
```

每轮记各仓 SHA、锁、输入和独立预期、工具链、构建机、目标与运行机、命令、退出码、实际值、首败和复验。交接仅传已核候选及摘要。Aunix 通过[开发通道 C](../../../auto-lang/docs/guides/m35-spark-execution.md#dev-tunnel)收件，目标机核 AMD64 和摘要后在独立目录执行并回传结果。必验未执行时保留未勾选任务，列负责人和恢复条件。T-06 复核差异、零新增警告与实际清理。证据摘要写 §6，本仓归档目录 `docs/plans/archived/`。缺少仓规要求的清理守卫时保留树并登记待清理。
- **风险与缓解**：
  - *风险*：手写 `project.rs` 内包含历史兼容怪癖与逐字节诊断消息微调，生成器若忽略这些细节会导致差分红。
  - *缓解*：遵循 `auto-lang` 既有原则，用语料全集差分做硬门禁；仅对已验证可等价覆盖的规则族切源，不强行跳过差异或放宽断言。
  - *风险*：深嵌套源码导致生成的递归投影爆线程栈。
  - *缓解*：生成代码默认沿用显式工作栈迭代帧机（或按规则深度做受控检查）。

### 复验步骤

`plan014_codegen` 是 T-02～04 在 auto-parser-cli 拟新增的集成目标。每次验证先列出用例名与期望条数。在 auto-parser 专树根执行前四行，最后一行在 Bash 子进程转入同组 auto-lang 根执行固定组。Windows 用 PowerShell 环境设置并在对应仓运行。D1 未确认的组先核平台清单，需要时按原机回签。

```bash
export RUSTC_WRAPPER=""
cargo test --offline -j 4 -p auto-parser-cli --test plan011_overlay
cargo test --offline -j 4 -p auto-parser-cli --test plan014_codegen -- --list
cargo test --offline -j 4 -p auto-parser-cli --test plan014_codegen
(cd ../auto-lang && cargo t ace-syntax ace-source ace-semantics)
```

| 检查 | 观察方法和失败条件 |
|---|---|
| V-01/04 | 对试点同输入同时比较生成、表驱动和原手写。成功比完整序列化 AST 及 Span，失败比首条 stage/code/span/message。保留空串、深层、非法 token 和重复声明。首个差异记文件、规则、偏移和两侧原值 |
| V-02 | 保留实际编译器和 AV 身份、生成源摘要、函数名、输入及输出。只解析或只打印生成代码均不算执行 |
| V-03 | 逐项分小样本和 ≥100KB、冷全量和热单编辑。固定命令、样本顺序、重复数和单位，分列吞吐、峰值内存、P50/P95、分配来源。原手写仅对实际支持的试点测，不把不同语料或跨机耗时直接相除 |
| V-05 | 两个不同绝对路径从相同字节与顺序生成，Rust、Auto 各自逐字节相同。另对篡改输出、变更输入、改变 Overlay 顺序核拒绝或预期变化，确认未覆盖文件。Windows 单列换行变体，保留原文跨度。无默认特性时不得引入语义依赖 |

Windows 在同组 auto-lang 根直接执行上面列出的 `cargo t` 命令，不复制 Bash 子进程语法。

### 规范增量

SD-01 · `docs/design/04-overlay-dialect-v2-and-codegen.md` §2.3 记录从表驱动到双模生成的支持集合、重生成命令及拒绝条件，关联 V-01～03、05。SD-02 · 语言仓按 `docs/specs/auto-syntax/source-frontdoor.md` 核原有源码入口与首诊断。试点保持外部语义，交付时仅沉淀实际入口与生成来源，不放宽诊断，关联 V-04。

## 6. 复审记录

- 2026-12-19 · stage: new · PLAN-014 r1 · 规划草案落盘（`status: drafting`, `0/6`），未建 worktree、未修改任何代码。待用户确认后开工。

- 2026-12-19 · stage: new · PLAN-014 r2 · outcome: pass（仅计划修订）· next: work / T-01 前核前置交付与 Spark 基面。用户已确认三机分工。r1 的历史记录保留，实施、测试、独立复审和合入均未执行。
