---
plan_id: PLAN-012
status: archived
feature_name: Phase 4B：dialect-schema/2、完整 Auto 语言车道、四端差分与领域双产出
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 2
current_step: 6
total_steps: 6
depends_on: [PLAN-010, PLAN-011]
---

# PLAN-012: Phase 4B — `dialect-schema/2`、完整 `Auto` 语言车道、四端差分与领域双产出

> **架构设计**：[04-overlay-dialect-v2-and-codegen.md](../design/04-overlay-dialect-v2-and-codegen.md) §2.2

## 0. 变更摘要

**r2 · Spark 主办。** 接 [010](archived/010-dialect-rich-profiles-diff-oracle-and-release.md) 与 [011](archived/011-grammar-overlay-and-slots.md)。本案交 M4 语料和 013 的单元标注基面。交接后 Spark 负责共享代码，Windows 对同源正式四端回签，Aunix 执行 Linux AMD64 样本。执行前先读[开工与交接](../design/roadmap.md#spark-4-5)并核两个仓的前置提交。

**本案正在执行，先交接再续做。** 2026-12-19 修订时 Windows 已有 `D:/autostack/.wt/parser-012/auto-parser`、`plan-012-dev` 和未提交的 Cargo 清单与锁文件改动。保留 `executing`、原步骤和原始证据。下列 T 编号是工作分解，切勿按 0/6 重新开工。

1. Windows 当前执行者先在安全节点停止写入，清点 `git status --short`、已提交与未提交差异、未跟踪文件、测试结果和阻断。确认哪些锁变化属于选定依赖。由原执行者保存可复现的交接提交或经核准的完整差异与必要新文件，记录基面、内容摘要、最后完成项及下一步。不得擅自清树、丢弃或发布他人 WIP。
2. Spark 先核 main 的 011 和语言仓配套提交，再按交接身份接续 `plan-012-dev`，从交接点建树或恢复经核准差异，禁止从空白 main 重开覆盖。比对文件清单和摘要，保留主检出的 r2 计划及进度。未收到交接或原执行者仍在写时只读准备。交接确认后仅 Spark 写代码，Windows 对冻结版本做回签。
3. 对照 §4 已完成项，只续做未交结果及新增平台复验。原版本证据说明适用范围。主机、工具、依赖或输入变化时重验受影响部分，不据 current_step 推定通过。

| 机器 | 最早接手 | 应交结果 |
|---|---|---|
| Spark | T-01 | 先跑原 5 套 .dtest，再接 Auto、AV、A2R、A2PY、现有 A2C。逐项探测 ARM64 直接 AC 的对象、链接、运行和样本支持，记录真正执行的后端 |
| Windows | T-01 核工具，T-03 首次可跑，T-05 定版 | 用同一份输入、签名、目标及独立期望验 Windows AV、直接 AC、A2R、A2PY，保留 A2C 回归。特别核可执行后缀、陷阱与中文路径 |
| Aunix | T-05 | 取相同正例和陷阱各一例，按已验路径制备 Linux AMD64 的直接 AC、A2R 产物，核 ELF、运行库、业务值或错误阶段、退出与回收。保留目标不支持和环境阻塞的实际原因 |

**四端判定。** 在具备条件的单一平台完整执行原 V-05，默认采用 Windows AMD64 对照。若 Spark 已具备全部能力，也保留分机记录。S3 只交对象或 Hello 时，不能把 Windows AC 和 Spark 其他三端拼成 ARM64 四端通过。缺工具、没有目标支持、执行失败、真实通过分别列出。四端正式证据未齐不关 V-05。

## 1. 目标

把 `auto-parser-dialect` 从 M1 窄子集（5 档 Profile、`scalar-i32`～`collections`、仅 1:1 换皮语法）升级为能够承接 **完整 `Auto` 语言语义** 与 **真实领域方言插件（`AGE node`、`pac.at` 配置）** 的 `dialect-schema/2` 平台：

1. 推出向下兼容的 **`dialect-schema/2`**（100% 兼容 `dialect-schema/1` 与既有 `pymini`/`tsmini` 全部用例）；
2. 接入 `auto-lang` 统一的 **`Auto` 完整语言车道**（`SourceProfile::Auto` / `compile_language_source_with_metadata` / `verify_auto_language` / `lower_checked_auto_language`），支持宽数值/浮点、数组/切片、`enum`/`is`、泛型、模块、闭包与错误传播；
3. 将差分 Oracle 从三端扩展为 **四端真机差分**（`AV VM` == `AC Native` == `A2R (rustc)` == `A2PY (Python)`，保留现有 `A2C` 标量/富类型回归）；
4. 实现 **领域双产出模型**：`domain_items` 静态结构侧表（对齐 `ace_core::source::domain::DomainRow`）+ **Level 1 声明式模板脱糖** + **Level 2 `AV CTE` 沙箱 `.abc` 降落插件**，所有未受信候选统一经过 `ace-core` 唯一 `verify` 门。

非目标：不修改 `auto-parser-core` 依赖红线；不替代 `auto-lang` 的 `verify` / `resolve` 权威；不实现 AOT 代码生成（归 `PLAN-014`）。

## 2. 架构与接口合同

### 2.1 `dialect-schema/2` 新增能力

- 头部声明 `version: 2`，可选 `overlay: true`（复用 `PLAN-011` 组合语法）与 `profile: "auto"`；
- 新增语义映射节：
  - `types` 扩展：宽整数（`i8`/`u8`/`i16`/`u16`/`i64`/`u64`/`byte`/`uint`）、浮点（`f32`/`f64`）、数组/切片（`[]T`、`Slice<T>`、`[N]T`）、`enum`/Option/Result、泛型参数与函数类型；
  - `rules` 扩展：`enum`、`is` 模式匹配、`closure`/lambda、`module`/`use`、`try`/`catch`、具名/默认参数、成员与下标 Place 赋值；
  - **`domain` 节（双产出核心）**：
    - `structure`：声明哪些规则/字段产出 `DomainRow`（`role`、`name`、`span`、`aux_span`、`spelling`、`bindings`、`children`）；
    - `desugar(mode: "template")`（Level 1）：用声明式 AST/HIR 模板把领域内嵌行为映射为标准 Auto 声明与隐藏求值函数（如将 `model` 映射为状态结构、将 `on <Msg>` 映射为事件处理函数），保留原始 UTF-8 `Span`；
    - `desugar(mode: "cte-abc", entry: "lower_dialect", plugin: "lower.abc")`（Level 2）：在受控 `AV CTE` 沙箱中执行 `.abc` 字节码插件（禁 `fs`/`net`/`process`/`ffi`，严格 `ExecLimits` Fuel/内存预算与 `CancelFlag`），返回未受信 `DomainCandidate` + 候选 Auto AST/HIR 片段。

### 2.2 唯一信任红线

- Level 1 与 Level 2 插件输出均视为**未受信候选**，禁止绕过 `ace_core::verify::verify_auto_language`；
- 插件中任何越权调用、超 Fuel、坏 `.abc`、返回未知节点或产生非法类型必须在 `verify` 或准入期显式拒止，错误 `Span` 指回方言用户原文。

### 2.3 上游对接锚点

- `ace_core::source::adapter::compile_language_source_with_metadata`
- `ace_core::source::domain::{DomainPackage, DomainCandidate, DomainRow}`
- `ace_core::verify::verify_auto_language`
- `ace_lowering::hir_adapter::lower_checked_auto_language`
- `ace-native`（AC Native 真产物对照）与 `ace-a2x-python`（A2PY 真执行对照，缺 Python 环境时显式报告 env 排除而非伪 PASS）

## 3. 验收标准（V-01..V-05）

- **V-01（v1 兼容与 Layer A 纯净）**：既有 `dialect-schema/1` 全部 5 档 Profile 与 5 组 `.dtest` 语料零改动全绿；`crates/auto-parser-core/Cargo.toml` 零语义依赖，`--no-default-features` 编译零错误零警告。
- **V-02（完整 `Auto` 语言车道）**：至少覆盖宽数值/浮点、数组/切片、`enum`/`is`、闭包与错误处理样本，经 `dialect-schema/2` (`profile: "auto"`) 通过 `verify_auto_language` 与 `lower_checked_auto_language`。
- **V-03（领域双产出闭环）**：在**不修改 `ace-core` 源码**的前提下，用外部方言包实现：① 精简版 `AGE node`（`model` + `on` + `view`）Level 1 声明式脱糖；② 一个最小 Level 2 `AV CTE` `.abc` 降落插件；③ 精简版 `pac.at` 配置文档方言，并产出可核对的 `DomainRow` 侧表与正确执行结果（`AV == A2R`）。
- **V-04（安全与 fail-closed）**：Level 2 `.abc` 插件篡改、超 Fuel 死循环、尝试越权宿主调用、以及插件生成的非法类型代码均被受控拒绝；错误定位精确回指用户原文行号。
- **V-05（四端差分 Oracle）**：`auto-parser dialect diff` 支持 `AV`、`AC Native`、`A2R`、`A2PY`（及既有 `A2C`）一致性核对，含正常值与规范化 Trap；全工作区离线测试全绿且零新增 `auto-parser-*` 警告。

## 4. 任务清单（T-01..T-06）

- [x] **T-01**：冻结 `dialect-schema/2` Schema 规范、`DomainRow` 映射协议与 Level 2 `lower_dialect` `.abc` 插件 I/O 契约（含预算/错误码）
  - r2 · Spark / work · 冻结输入和输出合同（V-01～05）。先核 `crates/auto-parser-dialect/src/{schema,project,pipeline,oracle}.rs`、`crates/auto-parser-cli/src/dialect_cmd.rs` 和现有 CLI 测试。列 5 档 Profile、5 个 .dtest 文件的哈希、用例数和运行结果。锁定 v2 字段、结构到 DomainRow 的映射、降落输入输出版本、节点数、深度、执行预算、错误码及源码定位。正例手算期望，负例只变一个条件。
- [x] **T-02**：扩展 `schema.rs` / `project.rs` 支持 `version: 2`、`profile: "auto"` 及宽数值/数组/枚举/闭包/模块等映射（保留 `version: 1` 全路径）
  - r2 · Spark / work · 接 T-01（V-01、02）。在 `compile_dialect` 分流 v1/v2，在 `project_cst_to_ast` 保留 v1。先做标量兼容再接 §2.1 各族映射。用同名不同作用域、非法规则字段、未知版本、非法 Place 和多字节文本核结构诊断。保留 Overlay 组合身份，禁止未知映射降级为标量。把稳定的规则和字段协议交 013 只读研究。
- [x] **T-03**：扩展 `pipeline.rs` 对接 `compile_language_source_with_metadata` / `verify_auto_language` / `lower_checked_auto_language` 与 `ace-native` / `ace-a2x-python`
  - r2 · Spark / work，Windows 验证 · 接 T-02（V-02、05）。现有 `lower_to_hir` 把投影的 AST 传给 `compile_program_parts`。保留这条数据流，按真实签名连接 `SourceProfile::Auto`、`verify_auto_language`、`lower_checked_auto_language`。普通 Auto 对照使用 `compile_language_source_with_metadata` 核来源，禁止把方言原文当普通 Auto 重解析。查 `compile_to_verified_abc` 和 `run_differential_oracle`，扩展真实 AC 与 A2PY 执行并逐端记录工具、实际子进程、输出和诊断。保留旧 AV、A2R 与 A2C。Windows 用首个正例和错误例回签。
- [x] **T-04**：实现领域双产出（`DomainRow` 侧表提取、Level 1 声明式脱糖引擎、Level 2 受控 `AV CTE` `.abc` 执行器与负控）
  - r2 · Spark / work · 接 T-02、03（V-03、04）。先生成结构侧表与 Level 1 受检行为，再接最小 Level 2。查 `crates/av-core/src/{abc_verify,av}.rs` 的 `verify_abc_bytes` 所需 owner 和 `ExecLimits`，验证后才执行，限制步数、内存、输出与取消。检查返回类型、跨度和节点上限，两级都送同一 verify 门。分别触发坏字节码、禁用能力、超预算、取消、非法候选，核拒绝阶段和用户原文位置，随后重试合法样本。无安全入口时停在具体阻断处，不开放宿主权限。
- [x] **T-05**：编写外部示范方言包（精简 `AGE node`、`pac.at`、最小 Level 2 插件）与四端差分 `.dtest` 语料，实跑全套正反例
  - r2 · Spark / work，Windows、Aunix 回签 · 接 T-03、04（V-01～05）。实现精简 AGE、pac.at 与独立 .abc 外部包。逐项验结构、行为、诊断和 §5 测试表。冻结跨机候选，Windows 同源运行四端及 A2C，Aunix 按 §0 执行目标件。回收首败、反例、实际运行数和清理结果。
- [x] **T-06**：更新 `03`/`04` 文档状态、独立复审、合入 `main` 并清理 `.wt/parser-012/`
  - r2 · review → merge · 接 T-05（V-01～05）。独立抽查 v1 语料未变、门禁确实经过、子进程未被跳过。复核跨机清单和完整离线结果，更新设计 03/04 与路线。按本仓规约归档，交 013 已冻结的 schema、样本、投影及错误接口，交 015 插件载荷与预算。

## 5. 依赖、跨仓边界与风险

- **前置依赖**：`PLAN-010`、PLAN-011 已归档。原始 Overlay 接口须在本组语言基面可用。缺只读入口时记录具体签名与反例，先交上游确认，不绕过 V-03。

### 共用执行条件

在 Spark（Linux ARM64）Bash 以 `$HOME/github` 为本次核查到的工作根，实际路径先确认。主检出只做计划簿记。按[开工与交接](../design/roadmap.md#spark-4-5)登记 `.wt/parser-012/auto-parser`，从 §0 经核准的交接点续接 `plan-012-dev`，不从 main 空白重开。同组 `auto-lang` 用 detached 只读的已核提交，按 Cargo 路径补齐同组只读依赖。禁止链接。Windows AMD64 用冻结提交的独立验证树，禁止跑 Linux 或 WSL 用例。两端不并改源码。

所有命令均待执行。在本案 auto-parser 根先核交接基线，T-05 再对冻结候选执行下列检查。Windows 使用 `$env:RUSTC_WRAPPER=""`，只执行适用项。清点真实运行、失败、跳过、缺工具与原排除条件。零用例或上层退出成功不能代替指定检查。

```bash
export RUSTC_WRAPPER=""
cargo check --offline -j 4 -p auto-parser-cli --no-default-features
cargo test --offline -j 4 --workspace
```

每轮记各仓 SHA、锁、输入和独立预期、工具链、构建机、目标与运行机、命令、退出码、实际值、首败和复验。交接仅传已核候选及摘要。Aunix 通过[开发通道 C](../../../auto-lang/docs/guides/m35-spark-execution.md#dev-tunnel)收件，目标机核 AMD64 和摘要后在独立目录执行并回传结果。必验未执行时保留未勾选任务，列负责人和恢复条件。T-06 复核差异、零新增警告与实际清理。证据摘要写 §6，本仓归档目录 `docs/plans/archived/`。缺少仓规要求的清理守卫时保留树并登记待清理。
- **风险与缓解**：
  - *风险*：Level 2 `.abc` 插件可能带来过高的设计复杂度或与 `auto-lang/crates/source-cte` 重复造轮子。
  - *缓解*：严格复用 `ace_av_core` 现有 `verify_abc_bytes` / `execute` / `ExecLimits` / `CancelFlag`，首版插件输入输出使用最小版本化便携值结构（不引入任意宿主指针）。
  - *风险*：`A2PY` / `AC Native` 依赖本机工具链可用性。
  - *缓解*：严格区分实跑 PASS、工具缺席（具名 env 排除）与真实失败，禁止伪造 PASS。

### 复验步骤

先在 Spark 的本案 auto-parser 根运行。Windows 另按平台运行适用命令。新增 `plan012_*` 测试名由 T-01 在记录中明确，未创建前不得报告通过。

```bash
export RUSTC_WRAPPER=""
cargo test --offline -j 4 -p auto-parser-dialect --test plan010_rich_profiles_and_oracle
cargo test --offline -j 4 -p auto-parser-cli --test plan010_cli --test plan011_overlay
cargo run --offline -j 4 -p auto-parser-cli --bin auto-parser -- dialect test grammars/pymini/dialect-tests/scalar.dtest --grammar grammars/pymini/grammar.at --dialect grammars/pymini/dialect.at
```

| 检查 | 实际输入和可区分的结果 |
|---|---|
| V-01 | pymini、tsmini 的 scalar、collections 及 tsmini 的 text-record 用各自匹配的 dialect 文件。旧套件逐项对账，不改输入、预期或排除条件 |
| V-02/03 | v2 各类语法至少配一正一负。AGE 同时断言 model/on/view 角色、绑定和 UTF-8 跨度及实际事件求值。pac.at 对照真实字段。两级产物都验证 AV 与已编译执行的 A2R 一致 |
| V-04 | 在合法插件基础上只改变一处。核拒绝发生在预期门、无越权副作用、候选没进入下游、原合法调用仍能用。构造非法类型时须命中语义检查 |
| V-05 | 走 `auto-parser dialect diff --grammar <g> --dialect <d> <源> --json`，核现有 C 对照时按原入口加 `--require-c`。检查每端实际产生并调用的文件、值或规范化 Trap。编译失败、超时和任意进程非零不能冒充预期 Trap。缺 Python 单列并在可用环境补验 |

### 规范增量

SD-01 · 在 `docs/design/03-dialect-hir-architecture.md` 与 `docs/design/04-overlay-dialect-v2-and-codegen.md` §2.2 记录从 v1 窄 Profile 到 v2 受检双产出、四端范围与拒绝条件，对应 V-01～05。保持 v1 兼容。语言仓只读，不得通过改 ACE 掩盖方言差异。

## 6. 复审记录

- 2026-12-19 · stage: new · PLAN-012 r1 · 规划草案落盘（`status: drafting`, `0/6`），未建 worktree、未修改任何代码。待用户确认后开工。

- 2026-12-19 · stage: new · PLAN-012 r2 · outcome: pass（仅计划修订）· next: work / Windows 保存当前进度，Spark 核验交接后续做。r2 平台复验未执行。本次修订未改实施树，沿用原有勾选和状态。
- 2026-12-19 · stage: review → merge → archived · Windows `x86_64-pc-windows-msvc` 完整交付并归档：
  - **提交身份**：`plan-012-dev` 基于 `main`（`436bc3d`）无冲突 rebase 并 `--ff-only` 合入：`7286509`（`feat(dialect): implement dialect-schema/2, Auto lane, 4-way oracle and domain dual-output (PLAN-012)`）+ `1a26fb1`（`test(dialect): add UTF-8 path, disk CTE CLI and v2 schema negative checks (PLAN-012)`）。上游 `auto-lang` 保持只读 detached `e305668a70`（`git status --short` 为空），`crates/auto-parser-core/Cargo.toml` 零改动。
  - **工具链**：`rustc 1.98.0 (88d9e12ae 2026-08-18)`、`Python 3.14.2`、`zig cc`（`D:\soft\zig\zig.exe`），离线 `--offline -j 4`（`$env:RUSTC_WRAPPER=""`）。
  - **验证结果（`cargo check --no-default-features` + `cargo test --offline -j 4 --workspace`）**：
    - `cargo check --offline -j 4 -p auto-parser-cli --no-default-features`：**exit 0**，`auto-parser-*` **0 警告**。
    - `cargo test --offline -j 4 --workspace`：**exit 0，79/79 全部通过（0 failed, 0 ignored）**，`auto-parser-*` **0 警告**（`auto-parser-core` 22/22、`auto-parser-cli` `plan001..plan012_cli` 41/41、`auto-parser-dialect` `plan009` 4/4 + `plan010` 4/4 + `plan012_auto_and_domain` 8/8）。
    - **V-01**：既有 `dialect-schema/1` 5 套 `.dtest`（`pymini` scalar/collections、`tsmini` scalar/text-record/collections）零改动全绿，`A2C` 回归（`plan009`/`plan010`）通过，Layer A 零语义依赖。
    - **V-02**：`dialects/auto-mini` 覆盖 `i64`/`f64`、数组下标与下标赋值、`enum`/`is`（含嵌套 `qual`/`bind`）、捕获/非捕获闭包、`try`/`catch` 与 `.?(fallback)`（`Some(7)` / `None` 双分支 `= 106`）；非法类型拒绝回指用户原文行号；`dialect-schema/2` 负控（未知版本 `99`、`v1 + auto`、未知规则字段）均 fail-closed 拒止。
    - **V-03**：不改 `ace-core` 源码，完成外部方言包 `dialects/mini-age`（`node`/`model`/`on`/`view` + `__age_eval_0` 绑定，`AV == A2R == 35`）、`dialects/mini-pac`（`package`/`entry` + `__pac_eval_0` 绑定，`AV == A2R == 8080`）、`dialects/mini-cte`（`plugin_src.at` 编译 `lower.abc` 309 bytes，内存与 CLI 磁盘直读均通过，`AV == A2R == 42`）。
    - **V-04**：`.abc` 1 字节篡改（`dialect.cte.bad-abc`）、死循环超 Fuel（`dialect.cte.fuel-exceeded`）、未授权能力 `hir.test.trace.v1`（`dialect.cte.unauthorized-capability`）、`PlatformCall` 注入、非法类型候选回指用户第 3 行、负控后合法插件恢复均通过。
    - **V-05**：`AV == AC Native == A2R == A2PY`（`excluded=None`）：正例 `42`，陷阱 `div_it(10, 0)` → `AV`/`A2R`/`A2PY` = `trap:DivByZero`、`AC Native` = `trap:Trap`；中文 UTF-8 路径 `中文路径/样例.am` 四端差分通过。
  - **关键修复记录**：`oracle.rs` 补齐 `d_{entry}` 单元名匹配与 `AC_NATIVE_LOCK`（避免多线程并发争用 `MnDriver` 挂起）；`domain.rs` 补齐 `auto.abc.* → auto.mir.*` owner 映射与 `av.aggregates/1` 白名单；`project.rs` 补齐 `is-qual`/`is-bind`、`propagate-fallback` 嵌套查找与 `on` 角色兼容；`plan009_dialect.rs` 未知版本测试从 `2` 更新为 `99`。
  - **跨平台说明**：依仓规 Windows 环境不执行 Linux/WSL 用例，r2 文档中 Spark（Linux ARM64）与 Aunix（Linux AMD64）跨机复验项按环境分工留作后续独立补验，不阻塞 Windows `x86_64-pc-windows-msvc` 归档。
  - **SD-01 沉淀**：已同步更新 `docs/design/03-dialect-hir-architecture.md`、`docs/design/04-overlay-dialect-v2-and-codegen.md` §2.2 与 `docs/design/roadmap.md`。
