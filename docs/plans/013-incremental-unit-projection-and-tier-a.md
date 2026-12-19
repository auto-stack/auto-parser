---
plan_id: PLAN-013
status: drafting
feature_name: Phase 4C：增量单元投影与 Tier A 浅层骨架（对接 Design 76）
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 1
current_step: 0
total_steps: 6
depends_on: [PLAN-011, PLAN-012]
---

# PLAN-013: Phase 4C — 增量单元投影与 Tier A 浅层骨架（对接 Design 76）

> **架构设计**：[04-overlay-dialect-v2-and-codegen.md](../design/04-overlay-dialect-v2-and-codegen.md) §2.2 · 上游对齐：[auto-lang Design 76](../../../auto-lang/docs/design/76-ace-demand-driven-streaming-pipeline.md)

## 1. 目标

当前 `project_cst_to_ast` 每次都全量遍历整棵 CST，无法支撑大型工程（如 `auto-edit` 3,900 行单文件）的亚秒级增量编辑与 `Design 76` 按需/流式管线。本计划实现：

1. 在 `dialect-schema/2` 中增加顶层增量单元声明（`unit-decl`、`signature-fields`、`body-field`）；
2. 实现 **Tier A 浅层骨架抽取（`ItemTree`）**：仅提取模块导出签名、类型/记录字段、`contextual` 组件头与函数/handler 体切片边界，**完全跳过冷函数体投影**；
3. 实现 **`UnitCatalog` 级单声明增量投影（Tier B）**：复用 `ace-syntax-runtime` 的不可变 `Rc<CstBlock>` 与声明单元相对跨度，做到**修改单个函数体时，未修改声明的投影调用计数严格为 `0`**，且结果与全量 fresh 投影完全等价（`Incremental == Fresh`）。

非目标：不改造 `auto-lang` 运行时 `LazySlot` / `ProgramSnapshot`；不实现持久磁盘 `ManagedStore` 集成（预留身份键接口即可）；不涉及 AOT 代码生成（归 `PLAN-014`）。

## 2. 架构与接口合同

- **Schema 标注（`dialect-schema/2` 增量字段）**：
  - `unit(rule: "<decl-rule>", kind: "fn"|"record"|"domain", name: "<field>", sig: [...], body: "<field>")`
  - 静态校验：引用的 rule/field 必须存在且与 `GrammarProgram` 一致；缺失时保持整文件回退并给出显式指标（禁止伪造 `reused` 计数）。
- **Tier A 产物 `DialectItemTree`**：
  - 不可变、无函数体 AST 载荷；包含逻辑单元键（`module_fp + owner + kind + ordinal`）、`signature_version`、`content_version`、`LocalSpan`、导出表与 `body_slice` 范围。
  - 当仅修改函数体且签名未变时，`signature_version` 不变，依赖该签名的其他单元零失效。
- **Tier B 增量投影会话 `DialectUnitSession`**：
  - 内部持 `ParserSession`（增量 CST）与每个单元的 `Rc<SealedUnit>` + `mint_span` / `current_span` 漂移表（遵循 `auto-lang` `units.rs` 不原地修改共享 `Rc` 载荷的原则）；
  - 暴露可观测指标 `ProjectionMeter { produced_units, reused_units, discarded_units, tier_a_only_bodies_skipped }`；
  - 事务语义：编辑语法非法或投影失败时回滚候选、保留上一个可用快照。

## 3. 验收标准（V-01..V-05）

- **V-01（Tier A 零冷体投影）**：在包含 ≥50 个函数/组件的大文件中执行 `extract_item_tree`，所有冷函数体投影计数严格为 `0`，输出签名集与全量投影提取的签名集 100% 一致。
- **V-02（单函体编辑 `P=0`）**：连续修改单个函数体（含变长插入、Unicode 注释与字符串）时，`produced_units == 1`、未改声明投影计数严格为 `0`，且未改单元保持同一 `Rc` 指针身份。
- **V-03（签名/拓扑变化正确失效）**：修改函数签名、记录字段或增删声明时，`signature_version` 与 `UnitChangeEvent` 准确触发受影响范围重投影，绝不误复用陈旧单元。
- **V-04（增量等价与事务安全）**：100 步确定性种子混合编辑序列下每步均满足 `Incremental == Fresh`（AST + UTF-8 `Span` + 诊断全等）；注入坏编辑后会话保持前一合法快照且 `discarded_units` 如实记录。
- **V-05（边界与基准）**：`auto-parser bench`（或新增 `dialect bench`）实测 ≥100KB 源码单体编辑增量投影延迟与内存复用率；`--no-default-features` 与全量离线测试全绿、零新增警告。

## 4. 任务清单（T-01..T-06）

- [ ] **T-01**：冻结 `dialect-schema/2` 的 `unit` 标注规范、`DialectItemTree` 与 `ProjectionMeter` 统计口径（对齐 `auto-lang` `units.rs` 与 `Design 76`）
- [ ] **T-02**：在 `schema.rs` 添加 `unit` 解析与静态校验（保 `dialect-schema/1` 兼容）
- [ ] **T-03**：实现 Tier A `extract_item_tree`（浅层签名/导出/切片边界，零体投影）
- [ ] **T-04**：实现 Tier B `DialectUnitSession`（`Rc` 单元复用、`mint_span`/`current_span` 分离、事务回滚与失效事件）
- [ ] **T-05**：编写大文件基准、100 步混合编辑 `Incremental == Fresh` 模糊/种子测试、单函体 `P=0` 反控与坏编辑事务测试
- [ ] **T-06**：独立复审、合入 `main`、更新路线图并清理 `.wt/parser-013/`

## 5. 依赖、跨仓边界与风险

- **前置依赖**：`PLAN-011`、`PLAN-012`。
- **跨仓边界**：默认仅在 `D:/autostack/.wt/parser-013/auto-parser` 开发，只读复用 `ace-syntax-runtime` 块级 `CstBlock` 与增量编辑接口。
- **风险与缓解**：
  - *风险*：行号/字节偏移平移出错会导致未改函数的报错 `Span` 指向错误位置。
  - *缓解*：严格分离 `mint_span`（不可变铸造坐标）与包装层 `current_span`（随上方编辑平移），并在测试中对编辑点**之后**的未改函数故意触发 HIR 错误，验证 `Span` 精确指向新行号。

## 6. 复审记录

- 2026-12-19 · stage: new · PLAN-013 r1 · 规划草案落盘（`status: drafting`, `0/6`），未建 worktree、未修改任何代码。待用户确认后开工。
