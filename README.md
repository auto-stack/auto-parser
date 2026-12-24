# auto-parser

> AutoStack 的声明式增量解析器生成器（类 Tree-sitter 工具链）：用 Atom Schema 描述任意语言，生成无损容错增量 CST、代码高亮、大纲、折叠与跨端（桌面 AV / 浏览器 WASM）APE 语言包。

## 定位与特点

- **通用多语言工具链**：与 Tree-sitter 一样面向任意编程语言/DSL/配置格式（JSON、TOML、SQL、Auto 等），不是仅服务单一 `.at` 源码的内部模块。
- **零 C 工具链 / 零原生 `.dll/.so` 分发**：使用静态 Atom 语法配置（`grammar-contract v1`）编译为紧凑二进制字节表（`.apg`）或 [APE](https://auto-stack) 语言包（`.apepkg`），天然兼容 Rust 原生运行时与浏览器 `wasm32`。
- **无损容错 + 增量解析**：完整保留源文字节、空白与注释 trivia、错误与缺失节点，并支持编辑后局部重扫/重解析（`incremental_lex` + `incremental_reparse`）。
- **分期演进、边界清晰**：
  - **Phase 1（已完成）**：独立 CLI 工具（`init` / `check` / `compile` / `parse` / `outline` / `test` / `bench` / `highlight` / `fold`）、`.apg`（`APG1` + `HLQ1` + `FLD1` + `BLAKE3`）二进制容器与 `json` / `toml` / `sql` 三大示范语言包；
  - **Phase 2 & 2.5（已完成）**：`auto-parser pack` + `inspect-pkg`（PLAN-004）、声明式父子语言注入引擎（PLAN-005）、Schema v2 表达力扩展（PLAN-006）、层级 `outline.at` + `yaml`/`tsmini`/`css`/`html` + `pack-all`/`verify-dist`（PLAN-007），以及 **PLAN-008（已归档）** 完成 `jade-garden`（AutoDown）与 `auto-ui-runtime` CodeEditor（AutoEdit）全套 9 门语言真实 `.apepkg` 宿主端到端联调与投影闭环；
  - **Phase 3（PLAN-009 / PLAN-010 已归档）**：独立 Layer B 方言投影器 `crates/auto-parser-dialect`（`CST → ACE HIR`）、`auto-parser dialect {check,hir,run,emit,diff,test}`（支持 `scalar-i32` / `text` / `record` / `text-record` / `collections` 五档 profile、`AV VM == rustc == C11` 三后端差分 Oracle 与 `.dtest` 语料回归）、并通过 `cargo check -p auto-parser-cli --no-default-features` 保持 Layer A 零污染纯语法边界。
  - **Phase 4–7（PLAN-014 已复审，其余已归档）**：完成可组合 Overlay、`dialect-schema/2`、增量单元投影、双模 AOT Codegen、`compiler.dialect/v1` `.apepkg` 插件、`auto-lang` 默认轨切换（`PLAN-018`，`auto-lang` `32913f2c1b`），以及纯 Auto `auto-parser-auto`（`bootstrap/auto-parser-auto/auto_parser_auto.at`）在全部 7/7 方言上的 `Gen1 == Gen2 == Gen3` **0-Byte-Diff** 自举不动点（`PLAN-019`，`auto-parser` `e9860e6`，收据见 `docs/receipts/plan019-bootstrap-fixed-point.json`）。

> **[Phase 8 · 生成式 Auto 前端](docs/design/roadmap.md#phase8)**　Parser-020 已实现 `--target aace-frontend`。Spark 可在 M3 和 M3.5 期间提前开展 M4，向 `auto-lang/aace-dev` 交付生成模块。M5 开始 Auto 直读语法源，M6 验所需服务，M7 自举，M8 生产接管。详见 [Design 06](docs/design/06-aace-generated-auto-frontend.md#handoff)。
>
> **[Phase 9 · APE Wave VII 编辑器增量 CST 与轻量符号引擎](docs/design/07-ape-editor-cst-and-lightweight-language-intelligence.md)**　并行于 Phase 8，纯 Layer A 路线（`PLAN-023`～`025`）：打通 `editor.parser/v1` 增量 CST 运行时与进程内 Tier A 轻量符号索引（默认替代重型外部 LSP），并交付 Python 3 / C / Shell / JS-TS / Lua / Go / Rust 生产级 `.apepkg` 语言包矩阵。

## 通用多语言注入与宿主打包（`parse --inject` / `highlight --inject` / `pack`）

```bash
# 声明式 AutoDown + 多子语言（JSON / TOML / SQL）联合无损解析与高亮
auto-parser parse --grammar grammars/autodown/grammar.at --inject-dir grammars grammars/autodown/samples/sample.md --verify-lossless --json
auto-parser highlight --grammar grammars/autodown/grammar.at --inject-dir grammars grammars/autodown/samples/sample.md --lines 1..25

# 将示范语法目录打包为 APE `.apepkg`（自动推导或读取 pack.at，嵌入 grammar.apg 与可选 injections.at 并投影 syntax_v2/folding/outline）
auto-parser pack grammars/sql -o sql.apepkg
auto-parser pack grammars/autodown -o autodown.apepkg

# 使用 Ed25519 密钥签发可信发行包
auto-parser pack grammars/sql -o sql.signed.apepkg --sign-key publisher.key.json --publisher auto-stack

# 验证 SHA-256 / 签名与内嵌 `.apg` / `injections.at` / `outline.at` 完整性
auto-parser inspect-pkg autodown.apepkg --json

# 提取声明式层级化大纲树（CST 嵌套如 tsmini/html/yaml/css；标题深度折叠如 autodown/toml）
auto-parser outline --grammar grammars/tsmini/grammar.at grammars/tsmini/samples/sample.ts --tree

# 批量打包 grammars/ 下全部 9 套示范语言包并校验 dist 清单与完整性
auto-parser pack-all grammars -o dist --json
auto-parser verify-dist dist --json
```

> 宿主侧（如 `autoedit`）可直接通过 `auto_ape::PackageStore::for_host(..., "autoedit")` 与 `sideload_apepkg` 加载、升级 `.apepkg`，无需编写手写 JSON 清单或重编 Rust 二进制。

## 声明式 CST → HIR 方言映射与三后端执行（`auto-parser dialect`）

Layer B `crates/auto-parser-dialect` 在不修改 `crates/auto-parser-core`、`.apg` 或 `.apepkg` 契约的前提下，将任意语法的 `dialect.at` 投影为经过校验的 `ace-core` HIR，打通 **AV VM / 原生 Rust (`a2x-rust`) / 原生 C11 (`a2x-c`) / `.abc`** 四条后端通路：

- **支持 Profile**：`scalar-i32`（i32/bool 标量、控制流与函数调用）、`text`（静态字符串切片与 `.len()`/比较）、`record`（具名结构构造方法与字段读写）、`text-record`、`collections`（列表字面量、`for-in` 与集合方法）。
- **纯净边界**：通过 `cargo check -p auto-parser-cli --no-default-features` 可将 CLI 裁剪为仅包含 Layer A 解析/高亮/打包功能。

```bash
# 校验 dialect.at 与语法规则 / profile 能力边界
auto-parser dialect check grammars/tsmini/grammar.at --dialect grammars/tsmini/dialect-text-record.at --json

# 查看降落后的 ACE HIR（atom 格式）与运行 AV VM
auto-parser dialect hir  --grammar grammars/pymini/grammar.at --dialect grammars/pymini/dialect.at sample.py
auto-parser dialect run  --grammar grammars/pymini/grammar.at --dialect grammars/pymini/dialect.at sample.py

# 导出经过验证的独立 Rust / C11 / .abc 产物
auto-parser dialect emit --grammar grammars/tsmini/grammar.at --dialect grammars/tsmini/dialect-collections.at sample.ts --target rust -o out-rust

# 运行 AV VM == rustc == C11 三后端差分 Oracle 与 .dtest 语料套件
auto-parser dialect diff --grammar grammars/pymini/grammar.at --dialect grammars/pymini/dialect.at sample.py --require-c --json
auto-parser dialect test grammars/tsmini/dialect-tests/text-record.dtest --grammar grammars/tsmini/grammar.at --dialect grammars/tsmini/dialect-text-record.at --diff --require-c --json
```

## 仓库布局

```text
auto-parser/
├── docs/
│   ├── design/
│   │   ├── 01-architecture.md               # 总体架构、依赖拓扑、.apg/.inj 格式与 CLI/APE 契约
│   │   ├── 02-grammar-contract-v1-audit.md  # 三大示范语法实测基准与 Phase 2 扩展审计
│   │   ├── 03-dialect-hir-architecture.md   # Layer B 声明式 CST -> ACE HIR 方言映射与三后端架构
│   │   ├── 04-overlay-dialect-v2-and-codegen.md # Phase 4-5：Overlay / dialect-schema/2 / Tier A / 双模 Codegen / APE 方言插件
│   │   ├── 05-parallel-frontend-cutover-and-auto-bootstrap.md # Phase 6-7：双轨并行前端与两阶段 Auto 自举
│   │   ├── 06-aace-generated-auto-frontend.md # Phase 8：面向 AACE 的全生成式纯 Auto 前端与 M4~M8 对齐
│   │   ├── 07-ape-editor-cst-and-lightweight-language-intelligence.md # Phase 9（APE Wave VII）：编辑器增量 CST、Tier A 轻量符号引擎与主流语言包
│   │   └── roadmap.md                       # Phase 1–9 分期实施路线
│   └── plans/
│       ├── 014-*.md                         # Phase 5A（reviewed，生成器已合入 main，旧轨已冻结）
│       ├── 021..022-*.md                    # Phase 8B/8C r2 草案，021 可先做 Spark 接入
│       ├── 023..025-*.md                    # Phase 9（APE Wave VII）草案，配对 auto-lang PLAN-1433..1435
│       └── archived/                        # 已归档计划 (PLAN-001 ~ PLAN-013, 015 ~ 020)
├── crates/
│   ├── auto-parser-core/                    # .apg/.hlq/.fld/.inj/.out 编解码、CST 查询、Highlight/Fold/Outline/Injection、APE pack/pack-all/verify-dist、语料回归、Benchmark
│   ├── auto-parser-dialect/                 # Layer B dialect.at 校验、CST -> HIR 投影、AV 执行、A2R/A2C/ABC 发射、三后端差分 Oracle 与 .dtest 运行器
│   └── auto-parser-cli/                     # `auto-parser` 命令行入口（`--no-default-features` 可裁剪 Layer B）
└── grammars/                                # autodown / css / html / json / pymini / sql / toml / tsmini / yaml 9 套示范语言包（含 pymini/tsmini 方言与 .dtest 套件）
```

## 文档导航

- [架构设计 (01-architecture.md)](docs/design/01-architecture.md)
- [`grammar-contract v1` 边界审计 (02-grammar-contract-v1-audit.md)](docs/design/02-grammar-contract-v1-audit.md)
- [Layer B 方言 HIR 架构 (03-dialect-hir-architecture.md)](docs/design/03-dialect-hir-architecture.md)
- [Phase 4–5 架构设计：Overlay、`dialect-schema/2`、双模 Codegen 与 APE 方言插件 (04-overlay-dialect-v2-and-codegen.md)](docs/design/04-overlay-dialect-v2-and-codegen.md)
- [Phase 6–7 架构设计：双轨并行前端切换与两阶段 Auto 自举 (05-parallel-frontend-cutover-and-auto-bootstrap.md)](docs/design/05-parallel-frontend-cutover-and-auto-bootstrap.md)
- [Phase 8 架构设计：面向 AACE 的全生成式 Auto 前端与 v0.6 M4～M8 对齐 (06-aace-generated-auto-frontend.md)](docs/design/06-aace-generated-auto-frontend.md)
- [Phase 9 架构设计：APE + AutoEdit 增量 CST、Tier A 轻量符号引擎与主流语言包生态 (07-ape-editor-cst-and-lightweight-language-intelligence.md)](docs/design/07-ape-editor-cst-and-lightweight-language-intelligence.md)
- [分期路线图 (roadmap.md)](docs/design/roadmap.md)
- [AGENTS 工作流规范](AGENTS.md)
- Phase 1–3 已归档计划：
  - [PLAN-001: 工作区骨架、`.apg` 容器与 CLI MVP](docs/plans/archived/001-workspace-core-and-cli-mvp.md)
  - [PLAN-002: 语料回归测试运行器、`bench` 与首批三大示范语法](docs/plans/archived/002-corpus-test-runner-and-starter-grammars.md)
  - [PLAN-003: 声明式高亮与折叠查询及编辑器扩展语义封板](docs/plans/archived/003-highlight-and-fold-queries.md)
  - [PLAN-004: `auto-parser pack` 与 APE `.apepkg` 语言插件打包及宿主接入（已归档）](docs/plans/archived/004-ape-pack-and-host-integration.md)
  - [PLAN-005: 通用父子语言注入引擎（泛化 `PLAN-1058`，已归档）](docs/plans/archived/005-multi-language-injection-engine.md)
  - [PLAN-006: Schema 表达力扩展与上游运行时边界消化（已归档）](docs/plans/archived/006-schema-expressiveness-extensions.md)
  - [PLAN-007: 层级化 `outline.at`、主流语言包（`yaml`/`tsmini`/`css`/`html` 混合注入）与 `pack-all` 发行流水线（已归档）](docs/plans/archived/007-hierarchical-outline-grammars-and-pack-all.md)
  - [PLAN-008: AutoEdit / AutoDown 真实宿主端到端联调与投影闭环（已归档）](docs/plans/archived/008-real-host-autoedit-autodown-e2e.md)
  - [PLAN-009: Phase 3A — 声明式 CST → HIR 方言架构与 `scalar-i32` 全后端闭环（已归档）](docs/plans/archived/009-dialect-hir-scalar-closed-loop.md)
  - [PLAN-010: Phase 3B — 富类型 Profile 扩展、`AV == Rust == C11` 差分 Oracle 与发布就绪（已归档）](docs/plans/archived/010-dialect-rich-profiles-diff-oracle-and-release.md)
- Phase 4–7 计划：
  - [PLAN-011: Phase 4A — 可组合 Grammar Overlay、`@slot` 命名插槽与局部 `contextual` 合并（已归档）](docs/plans/archived/011-grammar-overlay-and-slots.md)
  - [PLAN-012: Phase 4B — `dialect-schema/2`、完整 `Auto` 语言车道、四端差分与领域双产出（已归档）](docs/plans/archived/012-dialect-schema-v2-full-auto-and-domain.md)
  - [PLAN-013: Phase 4C — 增量单元投影与 Tier A 浅层骨架（已归档）](docs/plans/archived/013-incremental-unit-projection-and-tier-a.md)
  - [PLAN-014: Phase 5A — 同源双模 AOT Codegen（`--lang rust|auto`）与 `project.rs` 试点替换（`reviewed`，旧轨已冻结）](docs/plans/014-aot-dual-mode-codegen-rust-and-auto.md)
  - [PLAN-015: Phase 5B — APE `compiler.dialect/v1` 插件契约与 `.apepkg` 动态方言闭环（已归档）](docs/plans/archived/015-ape-compiler-dialect-plugin-and-cutover.md)
  - [PLAN-016: Phase 6A — `host-crate` 生成器、Wave 1/`diag-rules` Schema 与 Stage A Auto AST 就绪（已归档）](docs/plans/archived/016-autoparser-host-codegen-and-auto-ast-readiness.md)
  - [PLAN-017: Phase 6B — `auto-lang` 双轨并行前端 crate 与 Wave 0 试点迁入（已归档）](docs/plans/archived/017-autolang-parallel-frontend-crate-and-wave0.md)
  - [PLAN-018: Phase 6C — 规则族分波迁移（Wave 1–4）、全生态门禁与默认切换（已归档）](docs/plans/archived/018-rule-family-cutover-waves-and-ecosystem-gate.md)
  - [PLAN-019: Phase 7 — Stage A 完整 AACE Auto 前端生成与 Stage B `auto-parser-auto` 自举不动点（已归档）](docs/plans/archived/019-stage-a-aace-auto-frontend-and-stage-b-bootstrap.md)
- Phase 8 计划（对齐 `auto-lang` v0.6 M4～M8）：
  - [PLAN-020: Phase 8A — 面向 AACE 的 AOT 纯 Auto 前端代码生成器（`--target aace-frontend`，已归档）](docs/plans/archived/020-aace-aot-auto-frontend-codegen.md)
  - [PLAN-021: Phase 8B — M4 生成式前端接入与 M5 工程交付（已归档，`T-01`～`T-06` 闭环，外部遗留移交 `M4-W`/`M4-A` 与 `Parser-027`）](docs/plans/archived/021-aace-frontend-integration-and-m4-m5-parity.md)
  - [PLAN-022: Phase 8C — M7 纯 Auto 自举与 M8 生产接管（`drafting`）](docs/plans/022-aace-handwritten-frontend-retirement-and-true-bootstrap.md)
