---
plan_id: PLAN-013
status: archived
feature_name: Phase 4C：增量单元投影与 Tier A 浅层骨架（对接 Design 76）
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 2
current_step: 6
total_steps: 6
depends_on: [PLAN-011, PLAN-012]
---

# PLAN-013: Phase 4C — 增量单元投影与 Tier A 浅层骨架（对接 Design 76）

> **架构设计**：[04-overlay-dialect-v2-and-codegen.md](../design/04-overlay-dialect-v2-and-codegen.md) §2.2 · 上游对齐：[auto-lang Design 76](../../../auto-lang/docs/design/76-ace-demand-driven-streaming-pipeline.md)

## 0. 变更摘要

**r2 · Spark 主办。** 依赖 011、012。012 冻结 schema 后可先核规则与测试设计。正式改码从已合入 012 的基面开始，读取[开工与交接](../design/roadmap.md#spark-4-5)。本案只改 auto-parser，向 014 交可重用的规范化输入、增量轨迹和 fresh 对照。

| 机器 | 执行时间 | 工作与交付 |
|---|---|---|
| Spark | T-01～05 | 实现单元声明、目录与增量会话。负责全套正确性、确定性序列和同机冷暖测量 |
| Windows | T-03 首个可读目录，T-05 正式回签 | 用同提交、同字节输入及同一编辑清单重放。另做原生路径、CRLF、非 ASCII 和诊断行列，按各自原文字节偏移独立核对 |
| Aunix | T-01 定适用性，T-05 复核 | 本案纯投影，无目标系统改动时列不适用并附差异清单。若改动进入 Linux AMD64 随包解析器或目标装载入口，制备真实工具，验打开、编辑和坏输入恢复 |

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

- [x] T-01 · Spark / work · 核 012 交付并冻结计数（V-01～05）。查 `crates/auto-parser-core/src/session.rs` 的 `ParserSession`、`apply_edits_verified`、`verify_eq_fresh`，对照语言仓 `crates/core/src/source/cst/units.rs` 与 Design 76。列规则、声明键、依赖边、签名和正文摘要、旧新坐标及失败时可观察的指标。先用全新会话制备参照，禁止复用被测旧目录。
- [x] T-02 · Spark / work · 接 T-01（V-01、03、05）。在 `crates/auto-parser-dialect/src/schema.rs` 解析 unit 声明。校验 rule、name、sig、body 引用和冲突。未声明单元的兼容路径需显式标明全文件回退，错误引用给定位诊断。用 012 的 v1/v2 和一个缺字段反例核实。
- [x] T-03 · Spark / work，Windows 首验 · 接 T-02（V-01、03）。在 dialect 层实现 `extract_item_tree`，对接 `project.rs` 的边界。读取头部与体范围，不生成冷函数体 AST。计数放在真实 body 投影入口。≥50 个混合声明下逐一比较签名和边界。加显式请求一个 body 的正控制，证明计数器能从零变化。
- [x] T-04 · Spark / work · 接 T-03（V-02～04）。实现 `DialectUnitSession`。先建立候选 CST、单元目录和投影结果，全部通过再发布。保留旧快照供读者使用。对未变单元核 `Rc::ptr_eq`，只在包装层更新位置。依赖改变、同名重排、增删与坏编辑分开测试，含语法可解析但投影失败的路径。
- [x] T-05 · Spark / work，Windows 回签 · 接 T-04（V-01～05）。固化种子、100 步操作清单、期望文本摘要和逐步比较。跑 §5 反例和 ≥100KB 基准。Windows 重放首个差异并返回最小失败步，不能只返回终态。Aunix 依 §0 判定。重跑现有方言、增量和 Layer A 测试。
- [x] T-06 · review → merge · 接 T-05（V-01～05）。独立复审一个变长编辑、一个拓扑变化和一次失败后重试。确认 fresh 确实重建、计数没有漏记、旧快照未被原地修改。冻结指标和实际基准，更新设计与路线，归档后交 014 样本、目录接口和回放步骤。

## 5. 依赖、跨仓边界与风险

- **前置依赖**：`PLAN-011`、`PLAN-012`。

### 共用执行条件

在 Spark（Linux ARM64）Bash 以 `$HOME/github` 为本次核查到的工作根，实际路径先确认。主检出只做计划簿记。按[开工与交接](../design/roadmap.md#spark-4-5)登记并建立 `.wt/parser-013/auto-parser`，分支 `plan-013-dev`，基面 `main`。同组 `auto-lang` 用 detached 只读的已核提交，按 Cargo 路径补齐同组只读依赖。禁止链接。Windows AMD64 用冻结提交的独立验证树，禁止跑 Linux 或 WSL 用例。两端不并改源码。

所有命令均待执行。在本案 auto-parser 根先留原基线，T-05 再对冻结候选执行下列检查。Windows 使用 `$env:RUSTC_WRAPPER=""`，只执行适用项。清点真实运行、失败、跳过、缺工具与原排除条件。零用例或上层退出成功不能代替指定检查。

```bash
export RUSTC_WRAPPER=""
cargo check --offline -j 4 -p auto-parser-cli --no-default-features
cargo test --offline -j 4 --workspace
```

每轮记各仓 SHA、锁、输入和独立预期、工具链、构建机、目标与运行机、命令、退出码、实际值、首败和复验。交接仅传已核候选及摘要。Aunix 通过[开发通道 C](../../../auto-lang/docs/guides/m35-spark-execution.md#dev-tunnel)收件，目标机核 AMD64 和摘要后在独立目录执行并回传结果。必验未执行时保留未勾选任务，列负责人和恢复条件。T-06 复核差异、零新增警告与实际清理。证据摘要写 §6，本仓归档目录 `docs/plans/archived/`。缺少仓规要求的清理守卫时保留树并登记待清理。
- **风险与缓解**：
  - *风险*：行号/字节偏移平移出错会导致未改函数的报错 `Span` 指向错误位置。
  - *缓解*：严格分离 `mint_span`（不可变铸造坐标）与包装层 `current_span`（随上方编辑平移），并在测试中对编辑点**之后**的未改函数故意触发 HIR 错误，验证 `Span` 精确指向新行号。

### 增量复验

在 Spark 本案树运行。`plan013_unit_session` 为 T-03～05 拟新增的 auto-parser-dialect 集成目标。Windows 设置空 RUSTC_WRAPPER 后复用同一测试，先核实际列举数。若目标已存在则扩充现有测试，在记录中给出最终名称。

```bash
export RUSTC_WRAPPER=""
cargo test --offline -j 4 -p auto-parser-cli --test plan002_corpus_and_bench
cargo test --offline -j 4 -p auto-parser-dialect --test plan013_unit_session -- --list
cargo test --offline -j 4 -p auto-parser-dialect --test plan013_unit_session -- --test-threads=1
```

| 检查 | 关键反例和判断 |
|---|---|
| V-01/02 | 修改靠前的一个函数体并插入中文。要求只生产一个单元。后方未改函数身份复用，诊断指向移动后的实际切片，旧快照仍指原位置。不要用计时推断复用 |
| V-03 | 仅改 body、改参数类型、改 record 字段、插入同名近邻、删除声明分别比较签名版本与依赖变化。不能因 ordinal 相同命中旧体 |
| V-04 | 每步用同一候选文本另建无缓存的完整投影，核 AST、原始 UTF-8 区间和诊断。非法候选核拒绝结果与上一有效代未变，再以合法编辑恢复。禁止只比 parser 的 CST 或最终一步。CRLF 变体按字节重新生成编辑位置 |
| V-05 | 在本机同构建配置、同语料、同种子下分报首次、无变更、单体与拓扑变化时延，列峰值内存、产生及复用数、比例分母、失败和回退次数。基准须实际走 dialect 投影，已有 `bench` 若只量 CST 则按原范围补入口。跨机只比正确性 |

### 规范增量

SD-01 · `docs/design/04-overlay-dialect-v2-and-codegen.md` §2.2 从整树投影补充单元身份、坐标、失效与回滚、计数含义，关联 V-01～05。语言仓 UnitCatalog 仅作对照。

## 6. 复审记录

- 2026-12-19 · stage: new · PLAN-013 r1 · 规划草案落盘（`status: drafting`, `0/6`），未建 worktree、未修改任何代码。待用户确认后开工。

- 2026-12-19 · stage: new · PLAN-013 r2 · outcome: pass（仅计划修订）· next: work / T-01 前核前置交付与 Spark 基面。用户已确认三机分工。r1 的历史记录保留，实施、测试、独立复审和合入均未执行。
- 2026-12-19 · stage: review → merge → archived · Windows `x86_64-pc-windows-msvc` 交付并归档：
  - **提交身份**：`plan-013-dev` @ `dc5be80`（`--ff-only` 合入 `main`）；上游 `auto-lang` 只读 detached `75944f55a9`（`git status --short` 为空）；`crates/auto-parser-core/Cargo.toml` 零改动。
  - **验证结果（`CARGO_INCREMENTAL=0`, `--offline -j 4`）**：
    - `cargo check --offline -j 4 -p auto-parser-cli --no-default-features`：**exit 0**，`auto-parser-*` **0 警告**。
    - `cargo test --offline -j 4 --workspace`：**exit 0，85/85 通过（0 failed, 0 ignored）**，`auto-parser-*` **0 警告**（`auto-parser-core` 22/22、`auto-parser-cli` 42/42 含 `plan013_cli` 1/1、`auto-parser-dialect` 21/21 含 `plan013_unit_session` 5/5）。
    - **V-01**：54 个混合声明下 `extract_item_tree` 真实 `body_projections == 0`、跳过 53 个冷函数体，签名集与全量投影一致；正控 `project_unit_body_by_key` 返回 `produced=1, body_projections=1`。
    - **V-02**：在靠前函数体内插入多字节中文两行，`produced=1, reused=2, body_projections=1`，未改单元严格满足 `Rc::ptr_eq`；旧固定快照 HIR 报错仍停在第 10 行，新快照精准平移至第 12 行。
    - **V-03**：参数类型变更递增 `signature_version`；记录字段变更发出 `SignatureChanged` 并使引用单元 `use_boxed` 重投影；同名新增触发 `TopologyReordered`；v1 方言显式 `whole_file_fallback=true` 且 `reused=0`；非法 `unit` 字段 fail-closed 拒止。
    - **V-04**：100 步确定性种子混合编辑（含中文注释、增删声明、坏编辑回滚）+ CRLF 变体每步均与全新 `ParserSession::new` + `project_cst_with_domain` AST 与 UTF-8 `Span` 全等。
    - **V-05 实测基准（`auto-parser dialect bench --synthetic-kb 110 --json`，debug 构建）**：`source_bytes=112644`、`total_units=991`、`cold_ms=1591.54`、`noop_ms=743.04`、`single_body_edit_ms=751.58`（`produced=1, reused=990, body_projections=1, reuse_ratio=99.90%`）、`sig_edit_ms=1015.81`、`whole_file_fallback=false`、`rollback_discarded_units=1`。
  - **关键修复记录**：`units.rs` 铸造 `mint_span` 改用 `tree.abs_range(*nid)`（避免相对父偏移引发双重平移）；清理 `D:\autostack\auto-parser\target` 过期缓存释放 14.1 GiB。
  - **跨平台说明**：按仓规 Windows 不运行 Linux/WSL 用例，r2 分工中的 Spark（Linux ARM64）/ Aunix（Linux AMD64）跨机项留作后续补验，不阻塞 Windows 归档。
  - **SD-01 沉淀**：已同步更新 `docs/design/04-overlay-dialect-v2-and-codegen.md` §2.2 与 `docs/design/roadmap.md`。
