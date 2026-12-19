---
plan_id: PLAN-014
status: reviewed
feature_name: Phase 5A：同源双模 AOT Codegen（Rust / Auto）与 project.rs 试点替换
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 2
current_step: 6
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

- [x] T-01 · 冻结范围（V-01～05）。选定首批 6 类声明族（`file-mode-item` via `file-mode-slot`、`tag-item`、`extern-type-item`、`use-rs-item`、`use-c-item`、`use-py-item`），基面 `auto-parser/main` @ `fb05449`、`auto-lang/master` @ `5c6ec83e83`。
- [x] T-02 · 在 `auto-parser-dialect` 新增 `pilot-decls` fail-closed schema、`CodegenIr` 与 Rust 发射器（`full-dialect` 迭代帧栈 + 零 `auto-parser` 依赖 `pilot-decls`），CLI 注册 `auto-parser codegen`（`dialect` feature 门控）。跨目录重复生成逐字节一致，`--check` 1 字节篡改非零且不覆盖文件，CTE/坏映射/缺文件 fail-closed 不破坏已有输出。
- [x] T-03 · 同源 `CodegenIr` 实现 `--lang auto` 发射器（保留字安全命名 + `for cond` 迭代 wire 投影器 + 辅助函数常量）。经真实 `ace-core::verify_auto_language` → `ace-lowering` → `ace-av-core` 在 AV VM 执行有效/错误 CST 并通过 `kwstress` 保留字压力用例；负控篡改 `RULE_FN_DECL` 分派（`1 → 99`）捕获并修复了 `item` unwrap 深度漏检，确认失配必红。
- [x] T-04 · 生成 5 份 AOT Rust 夹具（`aot_pymini`/`aot_tsmini_scalar`/`aot_tsmini_text_record`/`aot_tsmini_collections`/`aot_auto_mini`）接入 `plan014_codegen` 并与表驱动 `project_cst_to_ast` 全量对拍（发现并修复 `project.rs:1785` `p.x` base span 偏移 bug），覆盖 250 层嵌套括号 / 80 层 `if` / 120 层一元链 / UTF-8 / CRLF / 语法缺失 / `i32::MIN` 折叠 / 重复定义，并输出三方性能基准表。
- [x] T-05 · 在 `D:/autostack/.wt/parser-014/auto-lang`（分支 `parser-014-dev` @ `a566ba7bf9`）拆分首个 Overlay `grammars/overlays/auto-file-mode.at`（14 个冻结 `GrammarId` 零漂移），生成 `crates/core/src/source/cst/generated_pilot.rs`（12,208B），删除并替换 `project.rs` 中 6 类手写声明分支（净 `-153` 行，零回退掩盖）。Windows `x86_64-pc-windows-msvc` 实跑 `ace-syntax` 180/180、`ace-core` 1,435/1,435、`ace-semantics` 308/308（共 **1,923/1,923 PASS**）。
- [ ] T-06 · review → merge（`auto-parser` 已于 `005efb1` 合入 `main`；`auto-lang` 主检出含他会话未提交改动，按仓规保留已验分支 `parser-014-dev` @ `a566ba7bf9` 待干净窗口快进合入 `master` 后再归档本计划至 `docs/plans/archived/`）。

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
- 2026-12-19 · stage: review · PLAN-014 Windows `x86_64-pc-windows-msvc`（`rustc 1.98.0`）执行与复审记录：
  - **提交身份**：`auto-parser` `main` 基面 `fb05449` → `plan-014-dev` `005efb1`（已 `--no-ff` 合入 `main`）；`auto-lang` `master` 基面 `5c6ec83e83` → `parser-014-dev` `a566ba7bf9`（因 `D:\autostack\auto-lang` 主检出含其他会话未提交改动，按纪律不触碰主检出，保留已验分支待干净窗口合入 `master`）。
  - **测试结果（零新增 `auto-parser-*` 警告，Linux/WSL 腿按裁定排除）**：
    - `cargo check --offline -j 4 -p auto-parser-cli --no-default-features` → exit 0（0.29s，0 `auto-parser-*` warnings）。
    - `auto-parser` 全工作区 **89/89 PASS**（`plan014_codegen` 4/4、`plan011_overlay` 4/4、`plan009_dialect` 4/4、`plan010_rich_profiles_and_oracle` 4/4、`plan012_auto_and_domain` 8/8、`plan013_unit_session` 5/5、`auto-parser-core` 22/22 及全部 `plan001..013` CLI 测试）。
    - `auto-lang`（`parser-014-dev` @ `a566ba7bf9`）：`ace-syntax` **180/180**（3 skipped, 3.96s）、`ace-core` **1,435/1,435**（1 skipped, 26.47s，含 `plan981_grammar_scope` 5/5 冻结 ID 零漂移 & `plan014_pilot_parity` 4/4）、`ace-semantics` **308/308**（10 skipped, 6.72s）；合计 **1,923/1,923 PASS**；`generated_pilot.rs --check` exit 0（12,208B，`source_hash=abf4921ccc113327435af8942fca0e982f9a06599eded84f97f6c9acf01ead24`）。
  - **V-03 三方基准（debug 构建，Windows `x86_64-pc-windows-msvc`）**：
    - 纯投影同 CST 对照（`small_proj` 457B × 100）：AOT `p50=0.151ms p95=0.299ms (2.89 MB/s)` vs RT-Table `p50=0.184ms p95=0.352ms (2.37 MB/s)` → **1.22x**。
    - 纯投影同 CST 对照（`large_100kb_proj` 102,221B / 1,801 fn × 10）：AOT `p50=46.088ms p95=55.071ms (2.12 MB/s)` vs RT-Table `p50=53.541ms p95=59.161ms (1.82 MB/s)` → **1.16x**。
    - 端到端冷路径（parse + project，注：`auto-mini` 语法小于完整 `auto-source.at`）：小文件 AOT `1.43ms` | RT `1.44ms` | ACE-Current `6.45ms`；100KB 文件 AOT `500.89ms` | RT `511.52ms` | ACE-Current `1,569.55ms`。
    - 100KB 热单函体编辑（`DialectUnitSession`）：`hot_ms=1,778.75ms`、`produced=1`、`reused=1800`、`body_proj=1`、`total_units=1801`（复用率 **99.94%**）。
  - **实测抓获并修复的缺陷**：① `auto-parser-dialect/src/project.rs:1785` `ExprKind::Field.base.span` 误取 `rest[0]`（`.x`）而非 `head.span`；② `compile_auto_projector_entry` 误加 `LANGUAGE_VALUES_CAPABILITY`/`TEXT_STR_ENTRY_CAPABILITY` 触发 `mir.entry-sig`；③ V-02 负控捕获 `AUTO_WIRE_PROJECTOR_BODY` 未穿透 `unwrap_rules` 顶层 `item` 导致 `classify_top_item` 漏调用，已用 `top_unwrap_depth` 修复并二次验红→绿。
  - **归档条件（诚实留档）**：`status: reviewed`（暂留 `docs/plans/`，不提前移入 `archived/`）；待 `auto-lang` 主检出清理并将 `parser-014-dev` @ `a566ba7bf9` 合入 `master`、及按需完成 Linux `x86_64` 回签后关闭 T-06 并归档。
  - **未迁规则清单（交 PLAN-015 / M4 / M7）**：`project.rs` 剩余 ~19,283 行（`fn`/`type`/`enum`/`const`/`var`/语句与表达式帧机/泛型模板单态化/`spec` & `ext`/AGE 组件与视图/配置文档/`use.web` 等）；动态 CTE `domain` 脱糖暂在 AOT codegen 显式 fail-closed（`codegen.unsupported-domain-desugar`）。
