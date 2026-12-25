# 06 · 面向 AACE 的全生成式 Auto 前端架构与 v0.6 M4～M8.5 对齐

> **2026-12-25 · r5 · 设计已确认**　[前序设计 04](04-overlay-dialect-v2-and-codegen.md) · [设计 05](05-parallel-frontend-cutover-and-auto-bootstrap.md) · [Phase 7 合同](../specs/phase7-frozen-contracts.md) · [Phase 8 进度](roadmap.md#phase8)

**M4 已在 Spark 联合签收。** [1454 C4](../../../auto-lang/docs/reports/plan-1454.md) 固定了语言仓、生成器和宿主组合。[1455 r2](../../../auto-lang/docs/reports/plan-1455.md) 已合入 `master@67eb8bdc2d` 并生效。M5 第三批 [Parser-028](#m5-overlay-reader) 已独立复审并归档（`939d0eb`），交 1461 与 022。M3、M3.5 的产品线继续使用 RACE。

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

约 **70%–75%** 的 `project.rs` 是历史包袱，且按照 `auto-lang` v0.6 设计（Design 78），手写 Rust 版 RACE 本就计划在 **M8.5-E** 冻结退役。继续投入重构 Rust `project.rs` 既违背 `auto-parser` 初衷，也会制造短期即弃的双份维护。

### 1.2 AACE 前端实测审计：为何它是理想终局目标

以下为 2026-12-20 的架构调查，文件规模只作当时的参考。

| 分层 | 文件范围 | 实测规模 | 现状 |
|---|---|---|---|
| 语法机（手写解释器） | `aac/syntax/*.at`（11 文件） | **11,164 行**（含 `syntax_program.at` 1,849 行、`syntax_lexer.at` 901 行、`syntax_parse.at` 2,940 行、`syntax_grammar_data.at` 2,775 行 / 390,508 B） | 纯 Auto 通用语法字节码解释器 + 128 字符分块 hex 裸表；已在 Windows x64 完成 `Gen1 → Gen2 → Gen3` 字节级固定点 |
| 极薄 AST 与源目录 | `aac/source/*.at`（3 文件） | **705 行**（`source_ast.at` **200 行**、`source_catalog.at` 374 行、`source_position.at` 131 行） | `source_ast.at` 跳过 `FLAG_TRIVIA`，直接投影出 10 列前序扁平表（`parent/field/kind/flags/start/end/source/origin/expected/decl`） |
| 语义 / 领域 / 脱糖 | `aac/semantics/` 等 | ~25 文件 | 已将属性校验、领域节点（`age-node-*`）、`#in sys` 裁剪、枚举/生成器/调度器脱糖、泛型与类型检查拆离在前端之后 |

[semantic_tree.at](../../../auto-lang/aac/semantics/semantic_tree.at) 是主要适配入口。领域模块、源码目录、HIR 与宿主也直接引用旧函数。实施时按冻结提交核所有导入、签名和实际使用点。

- **解析与投影入口**：`parse_cst_for_semantics`、`project_ast`、`project_format_text`、`assert_lossless`、`has_error_nodes`
- **10 列扁平 AST 访问**：`ast_stride`、`ast_parent`、`ast_field`、`ast_kind`、`ast_flags`、`ast_start`、`ast_end`、`ast_source`、`ast_origin`
- **类型 / 字段查询**：`ast_kind_name`、`ast_kind_name_len`、`ast_kind_is`、`find_ast_kind`、`field_name`、`field_name_len`、`field_name_is`、`n_rules`、`rule_kind`、`rule_name`
- **少量辅助**：`str_to_bytes`、`join_rows`、`flag_generated`、`format_text_flag`、`identifier`

### 1.3 终局声明

> **终局效果**：**AACE 完全替代 ACE，且 AACE 的整个前端（Lexer + Parser + Pratt + 错误恢复 + CST/AST 投影 + 领域 Overlay）由 `auto-parser` 从语法配置直接生成纯 Auto（`.at`）代码，彻底取代手写 `aac/syntax/` 解释器与 390 KB hex 裸表。**

- **生产与工具分开管理**　Rust `project.rs` 的替换工作已停止扩面。M4～M6 保留 Rust 生成器作离线制备和参考，保留现有 RACE 产品入口。M7 从 AACE 日常生成和自举链中隔离 Rust 生成器，M8 在 Spark 独立候选中验证无 Rust 前端或过渡桥依赖。产品保留 RACE 至 M8.5-E。
- **当前实现**　[Parser-020](../plans/archived/020-aace-aot-auto-frontend-codegen.md) 已实现 `--target aace-frontend` 的五文件输出，完成指定 Windows AV 样本。M4 的真实模块接入和 M7 纯 Auto 生成闭环仍待验证。

---

## 2. 手写 AACE 前端与迁移目标的差距

下列数据来自手写版与历史语料。先在当前输入重放，按首次出错的层次交给相应负责人。生成器交付范围见 §5。

### 缺口 1 · Codec / ABI 停留在 v5，缺少 `PROGRAM_CODEC_VERSION_V2 = 6`
- `aac/syntax/syntax_program.at` L1088 硬编码 `if (ver != 5) { err.set(0, e_version()); return false }`。
- 上游 `crates/syntax-runtime/src/program.rs` 与 `auto-parser` 已推进到 `PROGRAM_CODEC_VERSION_V2 = 6`（Schema v2 / Scanner v3 / Parser v4）。
- AACE 语法机当前缺失 4 项核心能力：
  1. `LiteralIgnoreCase`（SQL / HTML 等大小写无关关键字）
  2. `DelimitedString`（多字符开闭定界跨行字符串，如 `"""..."""`）
  3. `@reuse` 容器规则（Parser v4）
  4. `INDENT` / `DEDENT` 缩进栈（用于 YAML、PyMini 等缩进语法）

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
  - 另有 67 条 `AC-SCOPE-PYTHON`。依据 [Gen1 判定](../../../auto-lang/crates/auto-test-cases/src/ac_gen1.rs)，它们涉及 `use.py` 外部服务和直接 AC 的支持范围，按 PLAN-1164 的责任与裁定单列。缩进栈测试不抵扣这些行。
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
        ├──[AOT 主路径 · 内置方言]──────────────────────────────┐
        │   auto-parser codegen --target aace-frontend             │
        │   （M5 验直读，M7 由 auto-parser-auto 逐代生成）          │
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

1. **分页 Arena 契约**：跨模块统一分页访问或显式转换，遵循冻结上限 `MAX_LIST_ELEMS = 65,536`（≤32K 行分页），支持 512 KiB（524,288 B）及以上源码输入，消除 `source_catalog.at` 的 60,000 B 旧硬拒。
2. **显式工作栈**：所有规则递归与树遍历使用显式分页/平面栈，严禁原生递归导致栈溢出。
3. **AV Ownership 验证墙预算**：生成代码必须按规则族/分半派发切分函数，确保编译后单函数 `analysis_bytes` 远低于 `MAX_VERIFY_ANALYSIS_BYTES = 16,777,216 B`，并把真实 `verify_abc` 作为 `PLAN-020` 的硬门禁。
4. **纯确定性纯 Auto 输出**：UTF-8、纯 LF 行尾、零绝对路径、零保留字冲突、零 Rust 运行时依赖；同一输入重复生成必须逐字节相同。
5. **双模并存**：内置官方语言与方言（Auto、AGE、AutoUI、AutoOS Config）走 AOT 生成式纯 Auto 前端；第三方插件通过 `APG1`/`APG2` 契约经可选动态钩子接入，不破坏静态主路径性能。

---

<a id="handoff"></a>

**2026-12-24 裁定。** 只在 Spark Linux ARM64 开发、验证并签收 M4～M8。021 r3 的既有归档与平台实测保留。022 按本仓负责的 Spark 范围验收。Windows 继续使用 RACE，两种 Aunix 都不参与本阶段签收。[M8.5](../../../auto-lang/docs/design/strategy/v06-m4-m13-platforms.md#m85) 使用冻结组合，分开记录前端版本与 ACE 实现。M4 的手写/生成前端差分不能代替整套 RACE/AACE 双轨。M5 对接独立的实现选择、缓存和插件身份，显式选择失败须报告，不能互相兜底。

## 4. 接入顺序与双仓职责

| 里程碑 | 解析器仓交付 | 语言仓验收 |
|---|---|---|
| M4 可配置生成式前端与共享语言语义统一 | Parser-021 先交冻结接口、五文件产物、配置和引入差异的正反例 | [首批 1422～1426](../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#spark-first) 按同版输入装配并双路验证。[第二批 1427～1432](../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#spark-second)验多配置、真实目录、领域与受检执行，向 AGE、AutoUI、LSP 交同源结果 |
| M5 模块与 SDK | 021 已交清单、离线重建、插件与直读原型，027 修复生成器，[028](../plans/archived/028-m5-auto-overlay-source-reader.md) 已归档 6/6（`939d0eb`）并验证两份真实 Overlay 的纯 Auto 直读子集 | [1459](../../../auto-lang/docs/reports/plan-1459.md) 已交同一生成器跨配置的 SDK 升级与回退。1461 可接收 028 已验版本补直读对照并验插件升级与回退。手写前端保留，平台复验归 M8.5-B～D |
| M6 Rust 服务 | 列实际调用的加载、诊断、缓存、宿主与插件接口、版本及生命周期 | 按相应 ABI 验批量调用、双向错误、取消和恰好一次释放，按服务交付给 M7 |
| M7 完整自举 | Parser-022 以 Auto 直读语法源和 Overlay，逐代重生成前端，核对独立预期 | 在 AACE 内默认使用生成版，隔离旧语法机和 Rust 生成器，验证原生三代与 AA2R 恢复。从隔离输入移除旧实现后复建，保留独立对照 |
| M8 Spark 全能力候选 | Parser-022 交独立重建、三路恢复及差异清单 | 在 Spark 验 CLI、SDK、IDE、真应用和宿主均可脱离 Rust `project.rs`、`ace-frontend-autoparser` 和旧生成器运行。产品默认不动 |
| M8.5 双轨与替换 | 使用 M8 同一源码、锁、配置及样本逐站复验 | Spark 双轨 → Aunix ARM64 KVM → Windows x64 → Aunix x64 VMware → 联合批准切换。仅末站退役日常 RACE 和过渡桥，保留冻结恢复材料和必要原生服务 |

### 4.1 实施分支与版本交接

各仓只在 Spark 主检出取号。本仓始终从 `auto-parser/main` 建独立专树，复审后回 `main`。按 [1455 生效记录](../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#mainline)，语言仓已转至 `master`，`aace-dev` 在 C4 只读保留。[M5 在途迁移](../../../auto-lang/docs/design/strategy/v06-m5-delivery-roadmap.md#migrate) 仅余 1457 在原树接收已验主线并复验。新语言案从 `master` 建树并只回主线。解析器仓只读指定提交。

每批交换两仓提交、工具与依赖锁、配置、生成模块摘要、测试输入和实际执行者。Parser-021 先交可消费的中间版本，语言仓再交真实集成结果。双方无需互等对方整案归档。共用文件只设一名写入方。未通过时保留上一组已验组合。

<a id="candidate"></a>

#### 2026-12-23 · 生成器候选与已锁版本并行验证提案（历史）

Parser-021 已交的生成器 `8125b5c` 是语言仓 1428 的八配置锁来源。1430、1432 的原记录保留，1451 采用的新锁见 [M5 第三批](#m5-overlay-reader)。[Parser-027](../plans/archived/027-aace-incremental-diagnostics-and-host-output.md) 已交增量诊断、编辑头整数和宿主输出候选。查验 Parser-021 既有证据要区分原提交与变基后提交，保留原记录。

- 增量路径必须从自身的词法过程保留诊断，重用区间需换算原字节位置。以独立冷解析核对内容、次数和次序。真正增量、明确退回冷解析、输入拒绝分开报告。
- 宿主严格语法拒绝仍应返回可用的原文诊断。格式、布局或转换失败不得把未完成的行或捕获交给调用方。
- 进入解析器仓 `main` 与语言仓采用是两步。候选不能覆盖 1428 的锁、夹具或 021 的证据。语言仓另验同源双路、重新装配和旧版恢复，实际采用时才更新固定身份。若原版问题影响当前验收，按失败记录并阻塞相应结论。
- [1438](../../../auto-lang/docs/reports/plan-1438.md) 已交 `8125b5c` 的仓外五模块装配与重开结果。1439 将手写表的生成工具换为 `aac-grammar-table`。二者仅在 Spark 研发线验收，见 [Design 78](../../../auto-lang/docs/design/78-v06-aace-and-product-architecture.md#m4-parallel)。Parser-021 r3 已终审归档。既有平台证据仅适用于当时的组合，后续差异见 [Phase 8](roadmap.md#phase8)。

**2026-12-24 · SD-01（[Parser-027](../plans/archived/027-aace-incremental-diagnostics-and-host-output.md)）· 候选的实测条件。** 适用版本是生成器修订 `v3-inc-diags-host-output`（Parser-027 合入 `auto-parser/main` 的提交；contract 仍为 `aace-frontend/v2`、codec v6、页宽 256/32768、`max_source_bytes` 524288）。语言仓 1428 的锁仍是 `8125b5c`（`v2-fstr-capture-t04b`）。本节只约束候选，采用前不改锁、夹具和 021 的证据。

- **增量词法诊断**（`aace_incremental_report`）。拼接记号时同时重建词法诊断：保留的旧前缀按原字节，重扫段按本次扫描，保留的旧后缀按实际字节差平移；重扫范围内的旧诊断丢弃，只留重扫结果。增量解析合并这些诊断后再与冷解析比较。实测新增、平移、修复、撤销和删除五类编辑在真实拼接（`FALLBACK 0`）下词法行（`LEX s..e`）与其余诊断逐行等于冷解析，含多字节文本。v05 的 scalar、JSON 各 100 步仍全部 `MATCH 1`，冷回退 0。
- **含错误节点的顶层声明不复用**。嫁接只复制树节点，丢该声明当初的恢复诊断。此类声明重新解析，与 `@reuse` 容器的既有规则一致。旧前缀或后缀带词法错的编辑由此与冷解析一致。
- **报告格式与回退原因不变**。`MATCH 1`/`MATCH 0` 行、`FALLBACK 0/1/2/4/5` 含义照旧。编辑点之后不足 8 个可对齐记号（如文件末尾）时仍报 `FALLBACK 2` 并取冷结果，调用方须按原因区分真实增量与冷回退。
- **编辑头整数**。四个非负十进制字段以载荷字节数为上限，累加前用减法核对，溢出和越界返回 `BAD_BOUNDS`，不再触发 AV 整数溢出 trap。分隔数量错仍 `BAD_HEADER`，无换行仍 `BAD_PAYLOAD`。合法零、前导零、空插入和文件末尾插入照常接受。
- **宿主输出**。`parse_semantic_source_host` 先证明 `rows` 与 `captures` 都可转换，再写任一宿主缓冲；转换失败返回 `-9` 且两者皆空。严格语法拒绝仍只发布原始诊断。该失败只能由内部坏页触发，合法外部输入不可达（已用定向端点验证真实转换路径）。256 与 32768 跨页时宿主输出与内部入口逐元素一致。
- **八配置差异**。基面 `main@cbd94fc` 与 1428 锁 40/40 文件逐字节一致。候选八配置一致变化：`grammar_id` 不变，`source_hash` 变；`aace_frontend_rt.at`、`aace_gen_kinds.at`、`aace_gen_parser.at` 各只改横幅的 `source_hash` 一行，`aace_gen_lexer.at` +43/−1 行，`aace_gen_ast.at` +151/−14 行，总字节各 +8,002。两次生成逐字节一致，`--check` 通过，单字节和 CRLF 篡改均拒收。候选与现锁失配属预期，语言仓采用时另行重锁并验旧版恢复。
- **核验端点仅用于测试**。新增的 `aace_incremental_diag_report`、`aace_host_semantic_dump`、`aace_host_publish_neg` 不在 v2 contract 内。其中 `aace_incremental_diag_report` 遇畸形载荷（无分隔、超长字段）在早退分支不填元数据，会以 AV 执行失败返回，而不给出 `BAD_HEADER`/`BAD_BOUNDS`；分类行为以契约端点 `aace_incremental_report` 为准。
- **单束 AV 路径不覆盖模块可见性**。新增跨模块调用须在生成模块的 `use` 清单中显式引入。以 CLI 落盘五模块做真实多模块装配是必要验证，单束路径会掩盖私有函数和缺失引入。
- **实测限制**。以上为 Spark Linux ARM64 的 AV release 结果；Windows 与 Aunix 未验。027 当时的只读语言仓检出下，plan020 V-04 的 `auto` `#![script]` 样本与 Rust 参考解析不一致，plan021 的适配器用例缺 `aace-dev` 文件，二者在未改动的基面同样失败，不计入本候选的结论。

<a id="m5-overlay-reader"></a>

### 4.2 M5 第三批 · 纯 Auto 直读真实 Overlay

**交付边界。** [1451](../../../auto-lang/docs/reports/plan-1451.md) 已将上文 1428 的历史锁 `8125b5c` 升至含 027 的 `c72274ca`。`M4-1454-C4` 使用 `auto-lang@a62544e3e8`、`auto-parser@c72274ca`、`auto-ui@5edaca1e`。独立记录三种身份，即 C4 源文件与锁、运行测试所用的语言仓宿主依赖、[028](../plans/archived/028-m5-auto-overlay-source-reader.md) 的读取器提交（实现 `939d0eb2`，复审 [plan-028](../reviews/plan-028.md) `adc59e35`）。028 合回本仓不改变已采用的生成器，也不能补作 1459 同配置升级所需的第二个获准生成器。

**2026-12-25 · SD-01（[Parser-028](../plans/archived/028-m5-auto-overlay-source-reader.md)）· 已交付纯 Auto 直读子集与实测边界。**
- **入口与约束**：`bootstrap/auto-parser-auto/overlay_reader.at`（`sha256: c1535521…8d34`，LF-only，0 `use std.*`，AV MIR `analysis_bytes = 8,576,880 B ≤ 16 MiB`）导出 `read_overlay(source str) Str`，零 Rust 分词、零 APIR1、零预生成表、零失败回退，跨调用零共享状态。
- **支持子集**：UTF-8（含多字节中文/emoji/`—`）、LF/CRLF、空白与 `//` 行注释；规范字段顺序的单个 `grammar(name, revision: <pos-i32>, extends: "auto-source")`、单个 `contextual { name(<id>) { spelling, token: "ident", role } }` 与单个 `rules { <rule-id> { name(of: "<id>", field) } }`（校验 `of` 指向本地声明）；ASCII 连字符标识符与单行无转义字符串。输出 `OK\n` + 11 条固定序 `<key> <start>..<end> <value>\n`（字符串范围取引号内原文 UTF-8 半开字节区间），或单行 `ERR <CATEGORY> <start>..<end> <detail>\n` 且零部分输出。
- **显式 `ERR_UNSUPPORTED`（范围外合法语法）**：多 `contextual.name`、多规则、多步骤、非 `name` 步骤（`alt`/`opt`/`many`/`seq`/`sep`/`delim`/`not`/`peek`）、规则/上下文参数（如 `profiles: [...]`）、`extend` 等额外块、非 `ident` token、乱序字段/段、字符串转义与 `/* ... */` 块注释。
- **三路实测（`plan028_overlay_reader.rs`，Spark Linux ARM64）**：对照 C4 `a62544e3e8`（且经核与 M2 `67eb8bdc2d`、`master@7f98e9c2a6` 三份 `.at` Git blob 逐字节相同），与独立 Rust `compile_grammar_with_overlays` 及手写预期三路一致；覆盖缺件/篡改拒绝、双向错换预期负控、内存改拼写/同步重命名/中文注释+CRLF、冷启与同实例 A→B→A 复放、4 连续错误后无污染恢复、19 项真错与 9 项 `ERR_UNSUPPORTED`。复审重放 `plan021` 原型 1/1 + `plan028` 4/4（dev 4.072s、单测 ≤1.790s；release 0.620s、单测 ≤0.218s）。Spark ARM64 运行需 `RUSTC_WRAPPER=""`、`PARSER028_INPUT_ROOT="$P/c4"`、`--offline -j 4`（并恢复 `Cargo.lock` 既有的 1 行 `ace-native -> rustix` 差额）。
- **交接**：交 [1461](../../../auto-lang/docs/plans/1461-m5-aace-dialect-plugin-rebuild.md) 在 V-01/V-02 按已验提交重放两份真实 Overlay 直读与对照；交 [022](../plans/022-aace-handwritten-frontend-retirement-and-true-bootstrap.md) 承接 M7 完整读源与五文件发射。未验：Windows、Aunix、完整 `auto-source.at`/`auto-config.at`/`auto-file-mode.at` 与插件升级/回退。

对照 C4、M2 与接收时已验 `master` 的语法、依赖、锁与工具，028 在途时复验受影响项，归档后由 1461 补证。差异未闭或合流回退时保留原组合，暂停主线采用。1455 记录的 `D-M4-1455-AUTOPARSER-1436-EOF` 仍开放，`config-document` 的三行差异守卫和生成器重锁不属 028。022 仍须等 M5 冻结输入及必要 M6 服务，自行证明完整自举与恢复。

### 4.3 已同步的语言仓入口

[联合路线](../../../auto-lang/docs/roadmap-v0.6.md#joint-m4-m13) 管里程碑出口，[Design 78](../../../auto-lang/docs/design/78-v06-aace-and-product-architecture.md#generated-frontend) 管共享语义，[平台分工](../../../auto-lang/docs/design/strategy/v06-m4-m13-platforms.md#m4) 管 Spark 签收和 M8.5 迁移，[AAC 路线](../../../auto-lang/docs/design/strategy/aac-delivery-roadmap.md#frontend) 管自举交接。M4 签收复核 Spark 最终矩阵和真实宿主，平台差额只登记。

**2026-12-22 · 生成结果与使用证据。** [Parser-021 交接记录](../plans/archived/021-aace-frontend-integration-and-m4-m5-parity.md#m4-handoff)区分三类证据。生成器能输出模块后，还须由原始源码在生成路径产生捕获及角色行，再核语言仓消费者的实际结果。角色行按同版 AST 的行号、种类、角色、起点和终点解释，不能将字段名当作领域角色。宿主沿用原实现时只记参考结果。

<a id="m4-integration"></a>

## 5. 从 Parser-020 到真实 AACE

静态核查基线为 `auto-parser@bd54c6a` 与 `auto-lang@35630cceb`。下表区分现有证据和接入要求。

| 现有观察 | Parser-021 的交付条件 |
|---|---|
| [V-01](../../crates/auto-parser-dialect/tests/plan020_aace_aot_frontend.rs) 查 32 个函数名，12 个同名函数参数数量与手写版不同。AV 测试将模块展平 | 在真实模块装配下核签名与行为。AOT 可省去运行期表参数，明确适配 `parse_cst_for_semantics` 等调用。移除必要导入必须失败 |
| [生成底座](../../crates/auto-parser-dialect/src/aace_codegen.rs) 每页 256 项，[语言仓底座](../../../auto-lang/aac/support/paged.at) 为 32768 项。生成的 `project_format_text` 直接返回 0，格式文本与生成节点标志均为 8 | 跨页读写不混布局，按原捕获回填插值范围。核语言仓的 generated 位 8、format-text 位 16 及手写同名调用 |
| [生成命令](../../crates/auto-parser-cli/src/dialect_cmd.rs) 传 grammar、profile 和 Overlay。领域识别按名称判定，未列 `cfg-`。原样本没有逐列核对全部 AST 和领域表 | 接入并验证声明式角色映射。更改合法映射须改变对应结果，未知角色、冲突及无效引用要诊断。核真实 Config 与任意规则名，禁止仅扩大前缀表 |
| [Parser-019](../specs/phase7-frozen-contracts.md) 的 Auto 发射器读取 Rust 准备的 APIR1 | M5 证明 Auto 直接读源可行，M7 由 Parser-022 重建本设计的五模块，独立核前端源码、编译器代际和恢复路径 |

## 6. 验收约束

1. 生成层负责无损 CST、10 列 AST、领域结构侧表、源码位置和语法诊断。领域映射保留作用域与展开来源。绑定、类型、所有权、单态化、`#in sys` 裁剪、脱糖及 Checked HIR 归共享语义。
2. 保留真实 `verify_abc`、单函数 16 MiB 上限、无损重建、增量和篡改负控。共同能力逐字节对照，有争议的旧输出用独立预期裁定。新增能力须有真实样本和参考依据，缺执行者单列。
3. M4、M5 保留显式手写对照。M7～M8 在 AACE 闭包中移除旧实现并验证同源结果、三代和恢复。生产切换与物理清理须等 M8.5-E，禁止静默回退。
