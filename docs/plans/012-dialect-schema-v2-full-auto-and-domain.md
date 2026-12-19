---
plan_id: PLAN-012
status: drafting
feature_name: Phase 4B：dialect-schema/2、完整 Auto 语言车道、四端差分与领域双产出
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 1
current_step: 0
total_steps: 6
depends_on: [PLAN-010, PLAN-011]
---

# PLAN-012: Phase 4B — `dialect-schema/2`、完整 `Auto` 语言车道、四端差分与领域双产出

> **架构设计**：[04-overlay-dialect-v2-and-codegen.md](../design/04-overlay-dialect-v2-and-codegen.md) §2.2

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

- [ ] **T-01**：冻结 `dialect-schema/2` Schema 规范、`DomainRow` 映射协议与 Level 2 `lower_dialect` `.abc` 插件 I/O 契约（含预算/错误码）
- [ ] **T-02**：扩展 `schema.rs` / `project.rs` 支持 `version: 2`、`profile: "auto"` 及宽数值/数组/枚举/闭包/模块等映射（保留 `version: 1` 全路径）
- [ ] **T-03**：扩展 `pipeline.rs` 对接 `compile_language_source_with_metadata` / `verify_auto_language` / `lower_checked_auto_language` 与 `ace-native` / `ace-a2x-python`
- [ ] **T-04**：实现领域双产出（`DomainRow` 侧表提取、Level 1 声明式脱糖引擎、Level 2 受控 `AV CTE` `.abc` 执行器与负控）
- [ ] **T-05**：编写外部示范方言包（精简 `AGE node`、`pac.at`、最小 Level 2 插件）与四端差分 `.dtest` 语料，实跑全套正反例
- [ ] **T-06**：更新 `03`/`04` 文档状态、独立复审、合入 `main` 并清理 `.wt/parser-012/`

## 5. 依赖、跨仓边界与风险

- **前置依赖**：`PLAN-010`（已归档）、`PLAN-011`（Overlay + `@slot`）。
- **跨仓边界**：默认只在 `D:/autostack/.wt/parser-012/auto-parser` 开发，只读消费 `auto-lang/crates/*`；若发现 `ace-core` 缺某个纯只读入口（如 `DomainCandidate` 构造辅助），先评估最小改动方案并在复审中记录。
- **风险与缓解**：
  - *风险*：Level 2 `.abc` 插件可能带来过高的设计复杂度或与 `auto-lang/crates/source-cte` 重复造轮子。
  - *缓解*：严格复用 `ace_av_core` 现有 `verify_abc_bytes` / `execute` / `ExecLimits` / `CancelFlag`，首版插件输入输出使用最小版本化便携值结构（不引入任意宿主指针）。
  - *风险*：`A2PY` / `AC Native` 依赖本机工具链可用性。
  - *缓解*：严格区分实跑 PASS、工具缺席（具名 env 排除）与真实失败，禁止伪造 PASS。

## 6. 复审记录

- 2026-12-19 · stage: new · PLAN-012 r1 · 规划草案落盘（`status: drafting`, `0/6`），未建 worktree、未修改任何代码。待用户确认后开工。
