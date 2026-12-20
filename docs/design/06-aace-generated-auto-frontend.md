# 06 · 面向 AACE 的全生成式 Auto 前端架构与 v0.6 M4～M8 对齐

> **日期**：2026-12-20 · **状态**：设计定稿（待 `auto-lang` M3/M3.5 签收后同步写入其 M4～M8 路线） · **前序基准**：[04-overlay-dialect-v2-and-codegen.md](04-overlay-dialect-v2-and-codegen.md) · [05-parallel-frontend-cutover-and-auto-bootstrap.md](05-parallel-frontend-cutover-and-auto-bootstrap.md) · [phase7-frozen-contracts.md](../specs/phase7-frozen-contracts.md)

本文正式记录 `auto-parser` 自 `PLAN-019` 归档后的战略转向：**停止在手写 Rust `project.rs` 上继续推进前端替换，将全部重心转向由 `auto-parser` 直接生成纯 Auto（`.at`）代码，彻底取代 AACE（`auto-lang/aac/`）的手写语法前端**，并与 `auto-lang` v0.6 的 **M4 → M5 → M7 → M8** 联合里程碑精确对齐。

---

## 1. 战略转向与终局目标

### 1.1 Phase 6 复盘：为何停止继续替换 Rust `project.rs`

在 `PLAN-016`～`PLAN-018` 中，我们完成了 Rust 双轨前端（`ace-frontend-autoparser`）分波迁移、6,267/6,267 全生态门禁验证与默认开启 `autoparser-frontend`。然而对 `ace-core::source::cst::project`（`project.rs`，约 21,000 行）的结构解剖表明：

| 代码切片 | 占比（约） | 实质职责 |
|---|---|---|
| 泛型单态化与 `spec` 遵从 | ~12% | 语义/中端（不属于解析器生成器） |
| AGE / AutoUI / Config 领域准入与校验 | ~23% | ~80% 为领域语义，仅 ~15%–20% 为语法/Overlay |
| 旧手写报错 `Walker` 复刻 | ~15% | 兼容历史报错文案的遗留代码 |
| Profile 门禁、`@host` 属性、`on`/`task` 脱糖、`ct_expr` 折叠 | ~20% | 语法外语义/脱糖逻辑 |
| 标准 CST → AST 投影 | **~25%–30%** | 真正属于 `auto-parser` 职责的部分 |

约 **70%–75%** 的 `project.rs` 是历史包袱，且按照 `auto-lang` v0.6 设计（Design 78），手写 Rust 版 RACE 本就计划在 **M8** 冻结退役。继续投入重构 Rust `project.rs` 既违背 `auto-parser` 初衷，也会制造短期即弃的双份维护。

### 1.2 AACE 前端实测审计：为何它是理想终局目标

对 `auto-lang/aac/` 的只读审计显示，AACE 已经具备干净的分层，完全没有 `project.rs` 的历史包袱：

| 分层 | 文件范围 | 实测规模 | 现状 |
|---|---|---|---|
| 语法机（手写解释器） | `aac/syntax/*.at`（11 文件） | **11,164 行**（含 `syntax_program.at` 1,849 行、`syntax_lexer.at` 901 行、`syntax_parse.at` 2,940 行、`syntax_grammar_data.at` 2,775 行 / 390,508 B） | 纯 Auto 通用语法字节码解释器 + 128 字符分块 hex 裸表；已在 Windows x64 完成 `Gen1 → Gen2 → Gen3` 字节级固定点 |
| 极薄 AST 与源目录 | `aac/source/*.at`（3 文件） | **705 行**（`source_ast.at` **200 行**、`source_catalog.at` 374 行、`source_position.at` 131 行） | `source_ast.at` 跳过 `FLAG_TRIVIA`，直接投影出 10 列前序扁平表（`parent/field/kind/flags/start/end/source/origin/expected/decl`） |
| 语义 / 领域 / 脱糖 | `aac/semantics/` 等 | ~25 文件 | 已将属性校验、领域节点（`age-node-*`）、`#in sys` 裁剪、枚举/生成器/调度器脱糖、泛型与类型检查拆离在前端之后 |

更关键的是，整个 AACE 下游（`aac/semantics/`、`aac/hir/`、`aac/mir/`、`aac/driver/`、`aac/host/`）对 `aac/syntax/` 和 `aac/source/` 的依赖**总共只有 28 行 `use` 语句**，绝大部分收口在唯一门面文件 `aac/semantics/semantic_tree.at`（约 20 个契约函数）：

- **解析与投影入口**：`parse_cst_for_semantics`、`project_ast`、`project_format_text`、`assert_lossless`、`has_error_nodes`
- **10 列扁平 AST 访问**：`ast_stride`、`ast_parent`、`ast_field`、`ast_kind`、`ast_flags`、`ast_start`、`ast_end`、`ast_source`、`ast_origin`
- **类型 / 字段查询**：`ast_kind_name`、`ast_kind_name_len`、`ast_kind_is`、`find_ast_kind`、`field_name`、`field_name_len`、`field_name_is`、`n_rules`、`rule_kind`、`rule_name`
- **少量辅助**：`str_to_bytes`、`join_rows`、`flag_generated`、`format_text_flag`、`identifier`

### 1.3 终局声明

> **终局效果**：**AACE 完全替代 ACE，且 AACE 的整个前端（Lexer + Parser + Pratt + 错误恢复 + CST/AST 投影 + 领域 Overlay）由 `auto-parser` 从语法配置直接生成纯 Auto（`.at`）代码，彻底取代手写 `aac/syntax/` 解释器与 390 KB hex 裸表。**

- **冻结范围**：不再继续扩展 Rust `project.rs` 替换路径；Rust 版 `auto-parser` 及 `auto-lang` 中 `PLAN-016..018` 落地的 `ace-frontend-autoparser` 过渡层仅维持维护/离线 Oracle，随 M8 手写 RACE 一并退役。
- **唯一主攻方向**：`auto-parser` 新增 `--target aace-frontend` AOT Auto 前端代码生成器，直接产出供 `aac/semantics/semantic_tree.at` 消费的 `.at` 前端模块组。

---

## 2. AACE 前端现状四大缺口（审计实证）

在将 `auto-parser` 生成版前端接入 AACE 之前，必须正视并闭环以下四个经代码核实的缺口：

### 缺口 1 · Codec / ABI 停留在 v5，缺少 `PROGRAM_CODEC_VERSION_V2 = 6`
- `aac/syntax/syntax_program.at` L1088 硬编码 `if (ver != 5) { err.set(0, e_version()); return false }`。
- 上游 `crates/syntax-runtime/src/program.rs` 与 `auto-parser` 已推进到 `PROGRAM_CODEC_VERSION_V2 = 6`（Schema v2 / Scanner v3 / Parser v4）。
- AACE 语法机当前缺失 4 项核心能力：
  1. `LiteralIgnoreCase`（SQL / HTML 等大小写无关关键字）
  2. `DelimitedString`（多字符开闭定界跨行字符串，如 `"""..."""`）
  3. `@reuse` 容器规则（Parser v4）
  4. `INDENT` / `DEDENT` 缩进栈（直接阻塞 YAML、PyMini 及 AACE 认证矩阵中的 **67 条 `AC-SCOPE-PYTHON`**）

### 缺口 2 · Profile / Overlay 覆盖不全，缺少动态 `.apg` 方言装载
- `aac/syntax/syntax_frontend.at` 与 `tests/aac-syntax/src/bin/generate-grammar.rs` 仅硬编码 8 个 profile（`auto`、`age-package`、`packages-ct`、`packages-modules`、`text-record-instances`、`scalar`、`scheduler`、`aac`），且仅叠加 `overlays/auto-file-mode.at`。
- 缺失三大生态 Overlay：
  - `grammars/overlays/auto-config.at`（AutoOS `pac.at` / 配置文档）
  - `grammars/overlays/auto-age.at`（AGE 领域节点语法）
  - `grammars/overlays/auto-ui-component.at`（AutoUI 组件语法）
- 缺少 `APG1` / `APG2` 容器解包与运行期动态方言/Overlay 插件装载入口。

### 缺口 3 · 前端 / 源层语言语料未清零与尺寸、查询瓶颈
- 依据 `auto-lang` `PLAN-1375` Gen1 实测（`aac-certification.md`，752 required：**553 PASS / 50 FAIL / 149 named_gap**），落在前端/源层交界的未闭项包括：
  - `source.syntax`（7 `named_gap`）
  - `array-type-syntax`（9 `FAIL`）、`array-slice`（9 `FAIL`）、`syntax-bindings`（8 `FAIL`）、`source-change`（3 `FAIL`）
  - `objects-null`（7 `FAIL` + 19 `named_gap`，部分涉及语法与绑定交界）
  - `AC-SCOPE-PYTHON`（67 `named_gap`，依赖缩进栈与 Python 语法面）
- `aac/source/source_catalog.at` L274 仍硬编码 `if (paged_len(src) > 60000)` 拒绝大文件（而分页底座 `paged.at` 已支持 512 KiB / 524,288 B）。
- `aac/source/` 与 `aac/semantics/` 大量依赖运行时 UTF-8 字符串比对（如 `ast_kind_name(pg, k) == "fn-tail"`、`row_role(...) == "body"`），缺乏编译期生成的整型常量与快速分发器。

### 缺口 4 · 解释执行开销大，且仍依赖临时 Rust 工具生成 hex 表
- `syntax_grammar_data.at`（390,508 B）由测试辅助工具 `tests/aac-syntax/src/bin/generate-grammar.rs` 生成，仅输出裸 hex，不生成任何强类型 `KIND_*` / `FIELD_*` / `OVERLAY_*` / `DOMAIN_*` 访问代码。
- 每次编译都要在运行期执行：hex 解码 → 256 个扫描桶排序 → `FIRST` / `NULLABLE` 不动点迭代 → 40 槽帧栈字节码解释执行。

---

## 3. 目标架构：全生成式 AACE Auto 前端（`--target aace-frontend`）

### 3.1 总体数据流

```text
grammar.at + overlays/*.at + dialect.at (Schema v2 / Codec v6)
        │
        ├──[AOT 主路径 · 零解释开销]──────────────────────────────┐
        │   auto-parser codegen --target aace-frontend             │
        │   （M7 起可由纯 Auto auto-parser-auto 同源生成）          │
        │       ├── aace_gen_kinds.at   (KIND/FIELD/TOK/OVERLAY)   │
        │       ├── aace_gen_lexer.at   (Scanner v3 状态机)        │
        │       ├── aace_gen_parser.at  (预计算 FIRST/NULLABLE+Pratt)│
        │       └── aace_gen_ast.at     (10 列 AST + DomainRow)    │
        │                                                          ▼
        │                                        aace_frontend_rt.at (极薄固定底座)
        │                                        (paged arena / 增量嫁接 / LineIndex
        │                                         / f-string / 可选动态 .apg 钩子)
        │                                                          │
        └──[动态插件扩展路径 · 按需]───────────────────────────────┤
            第三方 .apg (APG1/APG2) ───────────────────────────────┘
                                                                   ▼
                                               aac/semantics/semantic_tree.at (~20 fn)
                                                                   ▼
                                           aac/semantics/ → hir/ → mir/ → {aac, aav, aa2r}
```

### 3.2 模块职责划分（4 个生成模块 + 1 个极薄固定底座）

| 模块 | 来源 | 职责与产出 |
|---|---|---|
| `aace_gen_kinds.at` | `auto-parser` 生成 | 编译期静态整型 `KIND_*`、`FIELD_*`、`TOK_*`、`OVERLAY_*`、`DOMAIN_*` 常量、双向名表与零 string-pool 解码的 `ast_kind_is` / `field_name_is` / `find_ast_kind` 分发器（按 `split_name_table` 模式分半避免单函数膨胀） |
| `aace_gen_lexer.at` | `auto-parser` 生成 | AOT 首字节分派 + 多模式扫描器，完整实现 Scanner v3：`Literal`、`LiteralIgnoreCase`、`Charset`、`LineComment`、`BlockComment`（含嵌套）、`LineText`（含碰撞槽）、`StringLit`、`DelimitedString`、`INDENT`/`DEDENT` 缩进栈，保持无损 trivia 区间 |
| `aace_gen_parser.at` | `auto-parser` 生成 | 编译期预计算 `FIRST` / `NULLABLE` 位图后的特化规则解析状态机（显式工作栈，无原生递归），完整实现 Parser v4：ordered-choice、配置驱动 Pratt、`@reuse` 容器复用、声明级错误恢复与增量嫁接候选钩子 |
| `aace_gen_ast.at` | `auto-parser` 生成 | 将无损 CST 投影为完全兼容 `source_ast.at` 的 10 列前序扁平表（`parent/field/kind/flags/start/end/source/origin/expected/decl`），同步输出 `DomainRow` / Overlay 侧表与 `semantic_tree.at` 门面适配函数 |
| `aace_frontend_rt.at` | 手写极薄底座 | 仅保留与语法无关的通用运行原语：`paged.at` arena 辅助、增量重扫/嫁接骨架、`LineIndex`（UTF-8 / UTF-16 / CRLF / emoji 行列）、f-string 规格化辅助与可选动态 `.apg`（`APG1`/`APG2`）回落钩子 |

### 3.3 必须遵守的 AACE / AV 硬约束

1. **分页 Arena 契约**：严格复用 `paged.at`，遵循冻结上限 `MAX_LIST_ELEMS = 65,536`（≤32K 行分页），支持 512 KiB（524,288 B）及以上源码输入，消除 `source_catalog.at` 的 60,000 B 旧硬拒。
2. **显式工作栈**：所有规则递归与树遍历使用显式分页/平面栈，严禁原生递归导致栈溢出。
3. **AV Ownership 验证墙预算**：生成代码必须按规则族/分半派发切分函数，确保编译后单函数 `analysis_bytes` 远低于 `MAX_VERIFY_ANALYSIS_BYTES = 16,777,216 B`，并把真实 `verify_abc` 作为 `PLAN-020` 的硬门禁。
4. **纯确定性纯 Auto 输出**：UTF-8、纯 LF 行尾、零绝对路径、零保留字冲突、零 Rust 运行时依赖；同一输入重复生成必须逐字节相同。
5. **双模并存**：内置官方语言与方言（Auto、AGE、AutoUI、AutoOS Config）走 AOT 生成式纯 Auto 前端；第三方插件通过 `APG1`/`APG2` 契约经可选动态钩子接入，不破坏静态主路径性能。

---

## 4. 与 `auto-lang` v0.6 M4～M8 联合里程碑的精确对齐

### 4.1 里程碑映射

`auto-lang` v0.6 并非等到 M13 才用 AACE 替代 ACE，而是规划在 **M7 完成自举、M8 主力接管**（M9～M13 均基于接管后的 AACE 演进）。因此 `auto-parser` 的 Phase 8 工作精准落位如下：

| `auto-lang` 里程碑 | `auto-parser` 对应阶段 / 计划 | 核心交付与退出标志 |
|---|---|---|
| **M3 / M3.5 收尾（当前）** | Design 06 定稿 + `PLAN-020` 独立开发（仅 `auto-parser` 仓，**零侵入 `auto-lang`**） | `auto-parser` 实现 `--target aace-frontend`，以只读方式对接 `auto-lang/grammars/auto-source.at` + 4 个 Overlay 与本仓多语言语法包，在 AV 上通过验证 |
| **M4 · 前端与语义统一** | **`PLAN-021` 前半（核心落位）** | M3/M3.5 签收后先把本设计写入 `auto-lang` M4～M8 路线；在 `auto-lang/aac/` `semantic_tree.at` 之下挂载生成式前端，与手写 `aac/syntax/` 完成逐字节 CST/AST/诊断 0-Diff 对账，覆盖 Auto / AGE / AutoUI / AutoOS Config 与 8 门多语言语法包，并启用 Codec v6 全特性 |
| **M5 · 模块化与工程治理** | **`PLAN-021` 后半** | 将生成式前端模块依赖图、`auto-parser` 代码生成工具链与动态 `.apg` 插件边界固化进 M5 SDK/依赖清单；退役临时工具 `tests/aac-syntax/src/bin/generate-grammar.rs` |
| **M7 · AACE 完整自举** | **`PLAN-022` 主体（正式替代 + 真自举）** | AACE 默认切换为生成式 Auto 前端并**物理删除手写 `syntax_program.at` / `syntax_lexer.at` / `syntax_parse.at` / `syntax_grammar_data.at`**；协同 M7 共享层清零剩余前端/源层语料缺口（含借 `INDENT`/`DEDENT` 解决的 67 条 Python）；复用 `aac/support/atom_data.at` 升级纯 Auto `auto-parser-auto` 直接读 `.at` 语法源码生成 AACE 前端 `.at`，一并纳入 `Gen1 == Gen2 == Gen3` 固定点与 AA2R Rust 快照恢复 |
| **M8 · AACE 主力替换** | **`PLAN-022` 收官** | 随手写 RACE 冻结退役旧 Rust `project.rs` 及 `PLAN-016..018` 的 `ace-frontend-autoparser` 过渡桥；生产 ACE = **100% Auto AACE + 100% `auto-parser` 生成式前端** |

### 4.2 M3/M3.5 完成后同步合入 `auto-lang` 路线文档的修订清单（Handoff Checklist）

等待 `auto-lang` M3（`1418`/`1419`）与 M3.5（W1～W4/`1420`）冻结签收完成后、**M4 开工之前**，按以下清单把 `auto-parser` 戏份正式合入 `auto-lang` 主线文档：

1. **`auto-lang/docs/roadmap-v0.6.md`**：
   - 在 `M4` 行补充“接收 `auto-parser` 生成式 AACE 前端并在 `semantic_tree.at` 下完成并行 0-Diff 对账（补齐 Codec v6 与 4 大 Overlay）”。
   - 在 `M5` 行补充“固化生成式前端与 `.apg` 动态方言插件依赖边界，退役 `generate-grammar.rs`”。
   - 在 `M7` 行补充“默认切换生成式 Auto 前端、删除手写 `aac/syntax/` 解释器，`auto-parser-auto` 纳入三代固定点与 AA2R 快照恢复”。
   - 在 `M8` 行补充“随 RACE 冻结退役 `project.rs` 与 `ace-frontend-autoparser` 过渡层”。
2. **`auto-lang/docs/design/78-v06-aace-and-product-architecture.md`**：
   - 在 §2（哪些模块必须接管）明确 AACE 共享语法层前端产物由 `auto-parser` 从语法配置生成 Auto 代码，而非长期维护手写 `aac/syntax/` 解释器。
   - 在 §4（M7 两条构建路径）把 `auto-parser-auto` 源码与生成前端产物纳入代际种子和 Rust 快照绑定清单。
3. **`auto-lang/docs/design/strategy/v06-m4-m13-platforms.md`**：
   - 在 `M4` / `M5` / `M7` / `M8` 行将早期 `Parser-012~015` 引用更新为指向 `auto-parser` Design 06 与 `PLAN-020..022`，列明 Spark / Windows / Aunix 各端验证重点。
4. **`auto-lang/docs/design/strategy/aac-delivery-roadmap.md`**：
   - 在 `联合 M7` 表格的“共享层”与“合流”行登记前端由手写解释器切换为 `auto-parser` 生成式 Auto 前端的退出判据（0-Diff + 删手写代码 + 纯 Auto 源码编译闭环）。

---

## 5. Phase 8 分期计划总览（`PLAN-020` ～ `PLAN-022`）

| 计划 | 归属仓 | 对应 v0.6 里程碑 | 核心目标 | 前置依赖 |
|---|---|---|---|---|
| **[PLAN-020](../plans/020-aace-aot-auto-frontend-codegen.md)** | 纯 `auto-parser`（`auto-lang` 只读） | M4 前置（M3/M3.5 收尾期可立即启动） | 实现 `--target aace-frontend` AOT Auto 前端生成器，产出 4 个生成模块 + 极薄底座，通过 Codec v6 全特性、`auto-source` + 4 Overlays 0-Diff 与 AV `verify_abc` 验证 | `PLAN-019` |
| **[PLAN-021](../plans/021-aace-frontend-integration-and-m4-m5-parity.md)** | 跨仓 `auto-parser` + `auto-lang` | **M4 + M5** | 接入 `auto-lang/aac/` 并行对账（`semantic_tree.at` 零破坏）、放开 `source_catalog.at` 60KB 限制至 512 KiB、固化 M5 模块依赖与 `.apg` 插件边界、退役 `generate-grammar.rs` | `PLAN-020` + M3/M3.5 签收并完成 §4.2 文档同步 |
| **[PLAN-022](../plans/022-aace-handwritten-frontend-retirement-and-true-bootstrap.md)** | 跨仓 `auto-parser` + `auto-lang` | **M7 + M8** | 默认切换生成式前端并物理删除手写 `aac/syntax/` 解释器与 390 KB hex 表、清零前端语料缺口、纯 Auto `auto-parser-auto` 直读 `.at` 语法进入三代固定点与 AA2R 恢复、M8 退役 Rust 过渡桥 | `PLAN-021` + M6 服务就绪 |

---

## 6. 风险与防走偏护栏

1. **护栏 1 · 绝不重演 `project.rs` 膨胀**：生成式 AACE 前端严格止步于「无损 CST + 10 列扁平 `source_ast` + `DomainRow`/Overlay 侧表 + 语法/结构诊断」。所有名称绑定、类型检查、单态化、`#in sys` 裁剪与脱糖永久留在 `aac/semantics/`。
2. **护栏 2 · AV 所有权验证墙护栏**：生成器内置单函数规模切分策略（状态机按规则族分段、名表分半派发），每次变更均以真实 `verify_abc`（≤16 MiB）和 AV 执行作为硬门禁，防止生成巨型函数击穿验证墙。
3. **护栏 3 · 同源 0-Diff 门禁**：在 `PLAN-022` 物理删除手写 `aac/syntax/` 前，所有 `ace-aac-frontend`、`ace-aac-syntax`、`ace-aac-incremental` 与 4 大 Overlay + 多语言语料必须在生成版前端上通过逐字节 CST/AST/诊断对账；任何差异均视为阻断。
4. **护栏 4 · 不干扰在途 M3 / M3.5 冻结候选**：在 M3 / M3.5 正式签收前，所有 `auto-parser` Phase 8 开发严格限制在 `auto-parser` 仓内（以只读方式引用 `auto-lang/grammars/`），绝不向 `auto-lang` 主线写入代码。
