# AutoParser 分期交付路线图

> **日期**：2026-12-25 · **版本**：r10 · **架构基准**：[01-architecture.md](01-architecture.md) · [03-dialect-hir-architecture.md](03-dialect-hir-architecture.md) · [04-overlay-dialect-v2-and-codegen.md](04-overlay-dialect-v2-and-codegen.md) · [05-parallel-frontend-cutover-and-auto-bootstrap.md](05-parallel-frontend-cutover-and-auto-bootstrap.md) · [06-aace-generated-auto-frontend.md](06-aace-generated-auto-frontend.md)

本路线图将 `auto-parser` 从独立解析器生成器工具（Phase 1）到 APE 多宿主语言插件生态（Phase 2），再到 HIR 方言工具链（Phase 3），可组合方言插件、完整 Auto 车道、增量骨架与双模 AOT Codegen（Phase 4–5），双轨并行前端替换与两阶段 Auto 自举（Phase 6–7），以及面向 AACE 的全生成式纯 Auto 前端与终局自举替代（Phase 8，对齐 `auto-lang` v0.6 M4～M8.5）划分为八个阶段。各阶段按实际输入和消费方独立验收。

---

[Spark 实施顺序、三机回签和开工检查](#spark-4-5)

## 里程碑总览

| 阶段 | 定位 | 关键前置依赖 | 对应计划范围 |
|---|---|---|---|
| **Phase 1 · 独立工具 MVP 与示范语言库（✅ 已完成）** | 定位对标 Tree-sitter CLI：可用 Atom Schema 编写、检查、编译、测试、基准评测任意语言语法，并产出高亮与折叠查询 | `auto-lang` 已有 `ace-syntax-grammar` + `ace-syntax-runtime` + `auto-atom`（**已全部就绪**） | `PLAN-001` ～ `PLAN-003`（全部已归档） |
| **Phase 2 · APE 插件化、AutoEdit/WASM 适配与语言注入（✅ 已完成）** | 一键导出 `.apepkg` 热插拔进 AutoEdit（桌面/浏览器同构）与 AutoDown；产品化混排语言注入并补齐语法 Schema 扩展特性 | Phase 1 完成（**已就绪**）+ APE Wave VI 底座（**已就绪**） | `PLAN-004` ～ `PLAN-006`（全部已归档） |
| **Phase 2.5 · 深度查询、主流语言库与真实宿主闭环（✅ 已完成）** | 层级化树状 `outline.at`（`OUT1`）、`yaml`/`tsmini`/`css`/`html`（混合注入）示范库、`pack-all` 发行流水线，及 AutoDown / AutoEdit 真实宿主 E2E 联调 | Phase 2 完成（**已就绪**） | `PLAN-007` ～ `PLAN-008`（全部已归档） |
| **Phase 3 · HIR 方言降落与生态独立发行（✅ 已完成）** | 在稳定 CST 之上挂接独立 `auto-parser-dialect`（`CST → ACE HIR → AV/Rust/C`）映射工具链、`dialect diff` 差分 Oracle 与 `.dtest` 语料运行器 | `auto-lang` ACE M2（`crates/*` 已就绪） | `PLAN-009` ～ `PLAN-010`（全部已归档） |
| **Phase 4 · 可组合 Overlay、`dialect-schema/2` 与增量骨架（✅ 已完成）** | `extends` + `@slot` 语法叠加、`Auto` 完整语言车道与四端差分、领域双产出（`DomainRow` + Level 1/2 脱糖），以及对接 `Design 76` 的 Tier A/B 增量投影 | Phase 3 完成（**已就绪**） | `PLAN-011` ～ `PLAN-013` 全部已归档 |
| **Phase 5 · 双模 AOT Codegen 与 APE 动态方言闭环（✅ 已收口 / 旧轨冻结）** | 同源生成零开销 Rust/Auto 静态投影代码，并交付 `compiler.dialect/v1` `.apepkg` 动态方言插件生态（注：`project.rs` 替换路线已随 [06](06-aace-generated-auto-frontend.md) 冻结） | Phase 4 完成 | `PLAN-014`（`reviewed`：生成器已合入 `main`，Wave 0 试点已并入 `PLAN-017/018` 合入 `master`）；`PLAN-015`（已归档） |
| **Phase 6 · 双轨并行前端替换与生态收口（✅ 已完成 · 随 M8.5-E RACE 退役）** | `auto-parser` 侧补齐 `host-crate`/Wave 1/`diag-rules`/Stage A Auto AST/`codegen-bundle`；`auto-lang` 抽离 `ace-source-ast` + 独立 `ace-frontend-autoparser` + feature flag 双轨分波迁移并通过 AutoUI/AGE/AutoOS 门禁与默认切换（不再继续扩展 `project.rs`） | Phase 5A 完成 | `PLAN-016`（已归档）；`PLAN-017`（已归档）；`PLAN-018`（已归档） |
| **Phase 7 · Stage A AACE 前端与 Stage B 自举不动点（✅ 已完成）** | 同源 `--lang auto` 生成前端原型，Auto 发射器读取 Rust 预处理的 APIR1，核对 Stage A 三份输出字节相同 | Phase 6C 完成 | `PLAN-019`（已归档） |
| **[Phase 8 · 生成式 Auto 前端](#phase8)** | M4～M8 仅 Spark，M7 自举，M8 全能力候选，M8.5 双轨与正式替换 | [028 可独立开工](#m5-third)，022 等 M5 冻结输入及必要 M6 服务 | 020、021 r3、027 已归档，028 r1、022 r3 草案 |

---

## Phase 1：独立工具 MVP（✅ 已全部完成并封板）

目标：不改或尽量零侵入 `auto-lang`，让开发者完全通过 `auto-parser` CLI 完成语言语法的创作、验证与性能测量。

1. ✅ **[PLAN-001 · 工作区骨架、`.apg` 容器与 CLI MVP](../plans/archived/001-workspace-core-and-cli-mvp.md)**
   - 建立 `crates/auto-parser-core` 与 `crates/auto-parser-cli` Workspace；
   - 实现 `.apg`（`APG1` + BLAKE3 校验 + ABI 版本头 + canonical `GrammarProgram`）；
   - 实现 `init` / `check` / `compile` / `parse`（S-expr / JSON / Tree 输出、`--verify-lossless`、`--edit` 增量演示）/ `outline`；
   - 用 `interface-mini` 与最小 `json` 语法完成配置反控与二进制往返验证。

2. ✅ **[PLAN-002 · 语料回归测试运行器、`bench` 与首批三大示范语法](../plans/archived/002-corpus-test-runner-and-starter-grammars.md)**（实测审计见 [02-grammar-contract-v1-audit.md](02-grammar-contract-v1-audit.md)）
   - 实现类似 `tree-sitter test` 的声明式语料运行器（支持正面 CST S-expr、Outline 断言、错误恢复与多步 `--edit` 增量等价 Oracle）；
   - 实现 `auto-parser bench`（冷编译 + 首次全量 + 增量热编辑延迟与子树/扫描复用统计）；
   - 编写并全量验证首批 3 个实用语言 Grammar 包：`grammars/json/`、`grammars/toml/`、`grammars/sql/`；
   - 基于三大真实语法实测产出 `grammar-contract v1` 表达力与性能差距审计报告，指导 Phase 2 语法扩展优先级。

3. ✅ **[PLAN-003 · 声明式高亮与折叠查询及编辑器扩展语义封板](../plans/archived/003-highlight-and-fold-queries.md)**
   - 定义独立、简洁的 `highlights.at`（映射规则/字段/Token 到语义着色类，兼容行视口增量切片）与 `folds.at`（区域折叠规则）；
   - 将可选的高亮/折叠字节段无缝封装进 `.apg` 容器，做到零运行时正则回溯；
   - 实现 CLI `auto-parser highlight`（终端 ANSI 着色 / 视口 JSON）与 `auto-parser fold`；
   - 为 `json` / `toml` / `sql` 补齐高亮与折叠查询及测试，彻底封板 Phase 1 → Phase 2（`.apepkg` 打包）接口。

---

## Phase 2：APE 插件化与高阶语法能力（✅ 已全部完成并封板）

1. ✅ **[PLAN-004 · `auto-parser pack` 与 APE `.apepkg` 语言插件打包及宿主接入](../plans/archived/004-ape-pack-and-host-integration.md)**
   - 增加 `auto-parser pack <dir> -o <lang.apepkg>` 与 `inspect-pkg`：将 `grammar.at` / `highlights.at` / `folds.at` / `outline` 编译投影为遵循 `ape.plugin/v2` 的 `.apepkg` 包（内含 `syntax_v2.json`、`folding.json`、`outline.json` 及完整 `grammar.apg`）；
   - 通过真实 `auto_ape::PackageStore::for_host("autoedit")` 与 `sideload_apepkg` 完成 `json`/`toml`/`sql` 插件热插拔、100KB+ 视口增量高亮、折叠、大纲与免重编升级验证。
2. ✅ **[PLAN-005 · 通用父子语言注入引擎（泛化 `PLAN-1058`）](../plans/archived/005-multi-language-injection-engine.md)**
   - 从 `ace-syntax-runtime::autodown` 抽离/泛化出配置化的 `injections.at`（围栏语言标签、HTML script/style、模板内联表达式匹配）；
   - 支持父子文档局部编辑的跨边界重判定与 `Rc` 未变子语法树复用，并支持 `auto-parser highlight` / `parse` 输出联合父子视图。
3. ✅ **[PLAN-006 · Schema 表达力扩展（缩进敏感 / 多行字符串 / 容器复用）](../plans/archived/006-schema-expressiveness-extensions.md)**
   - 消化 [02-grammar-contract-v1-audit.md](02-grammar-contract-v1-audit.md) 中发现的 `grammar-contract v1` 边界：协同上游落地 `grammar-schema/2`（`scanner/3`, `parser/4`），补齐大小写不敏感关键字、`delim` 多行字符串、容器 `@reuse`（100KB+ JSON `>=80%` 复用）与 `INDENT`/`DEDENT` 缩进栈（`grammars/pymini/` 验证）。

---

## Phase 2.5：深度查询、主流语言库与真实宿主闭环（✅ 已全部完成）

1. ✅ **[PLAN-007 · 层级化树状 Outline、主流示范语言库与多语言打包流水线](../plans/archived/007-hierarchical-outline-grammars-and-pack-all.md)**（已交付并归档）
   - 新增声明式 `outline.at`（`OUT1`）支持 CST 嵌套自动建树与 `section` 按级折树，扩充 `corpus.rs` (`=== outline-tree`) 与 `auto-parser outline --tree`；
   - 新增 `grammars/{yaml,tsmini,css,html}`（`<style>`/`<script>` 非围栏式混合注入）及 `autodown`/`toml` 的 `outline.at`；
   - 新增 `auto-parser pack-all` 与 `verify-dist` 多语言 `.apepkg` + `manifest.json` 批量打包与完整性校验流水线。
2. ✅ **[PLAN-008 · AutoEdit / AutoDown 真实宿主端到端联调与投影闭环](../plans/archived/008-real-host-autoedit-autodown-e2e.md)**（已交付并归档）
   - 对接真实宿主 [jade-garden](../../../auto-down/jade-garden/back/server/src/ape.rs)（升级至 `ape.plugin/v2`）与 [auto-ui-runtime CodeEditor](../../../auto-ui/crates/auto-ui-runtime/src/ui/code_editor/core/ape.rs)，闭合 `syntax_v2` (`ignore_case`)、`folding`（`IndentBlock` / `DelimitedString`）与多级 `outline.json` 投影并完成 9 门语言 `.apepkg` 端到端验证。

---

## Phase 3：HIR 方言工具链与生态成熟（✅ 已完成 · 基准：[03-dialect-hir-architecture.md](03-dialect-hir-architecture.md)）

- 在完全不破坏 Phase 1–2.5 CST / `auto-parser-core` / `.apg` / `.apepkg` 合同的前提下，新增独立 Layer B crate `crates/auto-parser-dialect` 与 `auto-parser dialect` 子管线；
- 1. ✅ **[PLAN-009 · 上游毕业路径迁移、`dialect.at` 声明式映射与 `scalar-i32` 三后端闭环](../plans/archived/009-dialect-hir-scalar-closed-loop.md)**（Phase 3A，已交付并归档）
   - 迁移 `Cargo.toml` 至 `../auto-lang/crates/*`；
   - 实现 `dialect-schema/1` 静态校验、Span 保留 CST → `ace_core::source::ast::Program` 投影、`check`/`hir`/`run`/`emit` 管线与 CLI；
   - 为 `pymini`（缩进敏感）与 `tsmini`（花括号显式类型）配备 `dialect.at`，完成 AV / Rust / C11 三后端同源闭环与原生 `rustc` 运行验证。
- 2. ✅ **[PLAN-010 · 富类型 Profile 扩展、`AV == Rust == C11` 真机差分 Oracle 与生态发布准备](../plans/archived/010-dialect-rich-profiles-diff-oracle-and-release.md)**（Phase 3B，已交付并归档）
   - 扩展 `text` / `record` / `text-record` / `collections` 映射、三后端真机差分 CLI `dialect diff` 与 `.dtest` 语料命令 `dialect test`。

---

## Phase 4：可组合 Overlay、`dialect-schema/2` 与增量 Tier A 骨架（✅ 已完成 · 基准：[04-overlay-dialect-v2-and-codegen.md](04-overlay-dialect-v2-and-codegen.md)）

- 1. ✅ **[PLAN-011 · 可组合 Grammar Overlay、`@slot` 命名插槽与局部 `contextual` 合并](../plans/archived/011-grammar-overlay-and-slots.md)**（Phase 4A，已交付并归档 2026-12-19，`auto-lang` `068e196a72`（归档时 `e305668a70`，rebase 后内容一致） / `auto-parser` `f9c0fc6`）
   - 在 `ace-syntax-grammar` 支持 `slot: true` / `extends` / `extend(slot: ...)` / 局部 `contextual` 合并与确定性冲突拒绝（并修复 `ace-syntax-runtime` `ctx_names` 增量重解析透传），在 `auto-parser-core`/`cli` 交付 `APG2`（`OVM1`）兼容封装、`--overlay` 与 `overlays/` 示范套件。
- 2. ✅ **[PLAN-012 · `dialect-schema/2`、完整 `Auto` 语言车道、四端差分与领域双产出](../plans/archived/012-dialect-schema-v2-full-auto-and-domain.md)**（Phase 4B，已交付并归档 2026-12-19，`auto-parser` `7286509` / `1a26fb1`，`auto-lang` 只读 `e305668a70`）
   - 对接 `SourceProfile::Auto`、`verify_auto_language` 与 `lower_checked_auto_language`，扩展 `AV == AC Native == A2R == A2PY` 四端真机差分（Windows `x86_64-pc-windows-msvc` 实跑 `excluded=None`），并实现 `DomainRow` 侧表 + Level 1 声明式模板 / Level 2 AV CTE `.abc` 降落插件与外部示范包（`auto-mini`/`mini-age`/`mini-pac`/`mini-cte`）。
- 3. ✅ **[PLAN-013 · 增量单元投影与 Tier A 浅层骨架](../plans/archived/013-incremental-unit-projection-and-tier-a.md)**（Phase 4C，已交付并归档 2026-12-19，`auto-parser` `dc5be80`，`auto-lang` 只读 `75944f55a9`）
   - 对接 `auto-lang` `Design 76`：`dialect-schema/2` 增加 `units` 标注，实现 Tier A `DialectItemTree`（零冷体投影）、Tier B `DialectUnitSession`（112KB/991 单元单体编辑 `produced=1`、`reused=990`、复用率 `99.90%`）与 `auto-parser dialect bench`。

---

## Phase 5：同源双模 AOT Codegen 与 APE `compiler.dialect/v1` 插件闭环（✅ 已收口 / 旧轨冻结 · 基准：[04-overlay-dialect-v2-and-codegen.md](04-overlay-dialect-v2-and-codegen.md)）

- 1. 🔍 **[PLAN-014 · 同源双模 AOT Codegen（`--lang rust|auto`）与 `project.rs` 试点替换](../plans/014-aot-dual-mode-codegen-rust-and-auto.md)**（Phase 5A，`reviewed` 5/6，2026-12-19，`auto-parser` `005efb1` 已合入 `main`；Wave 0 试点已在 `PLAN-017/018` 合入 `auto-lang` `master`，Rust `project.rs` 替换路线自 [06-aace-generated-auto-frontend.md](06-aace-generated-auto-frontend.md) 起冻结）
   - 交付 `CodegenIr` + `--lang rust`（`full-dialect` 迭代帧机 + `pilot-decls` 零依赖宿主模块）+ `--lang auto`（真实 AV VM 执行 + 保留字避让 + 负控）与 `auto-parser codegen` CLI；
   - `auto-lang` 试点拆分首个 Overlay `grammars/overlays/auto-file-mode.at`（14 个冻结 `GrammarId` 零漂移）并生成 `generated_pilot.rs` 替换 6 类声明分支（`project.rs` 净减 153 行）。
- 2. ✅ **[PLAN-015 · APE `compiler.dialect/v1` 插件契约与 `.apepkg` 动态方言闭环](../plans/archived/015-ape-compiler-dialect-plugin-and-cutover.md)**（Phase 5B，已交付并归档 2026-12-19，`auto-lang` `a2edf5ab2e` / `auto-parser` `fe9c69e`，Windows `x86_64-pc-windows-msvc` 98/98 PASS + `auto-man` `host-install`/`host-list` 闭环）
   - 在 `auto-ape` 注册 `compiler.dialect/v1` 贡献点与零越权红线，扩展 `auto-parser pack` 封装 `.apg` + `APD1` + 可选 `.abc` 签名包，完成外部方言包热插拔、热更新、失败回滚与 `auto-man` 宿主端到端验证。

---

## Phase 6：双轨并行前端替换与全生态收口（✅ 已完成并归档 · 基准：[05-parallel-frontend-cutover-and-auto-bootstrap.md](05-parallel-frontend-cutover-and-auto-bootstrap.md)）

- 1. ✅ **[PLAN-016 · `auto-parser` `host-crate` 生成器、Wave 1/`diag-rules` Schema、Stage A Auto AST 与 `codegen-bundle` 就绪](../plans/archived/016-autoparser-host-codegen-and-auto-ast-readiness.md)**（Phase 6A，已交付并归档 2026-12-19，`auto-parser` `1d1b659`，93/93 PASS，零侵入 `auto-lang`）
- 2. ✅ **[PLAN-017 · `auto-lang` 双轨并行前端 crate（`ace-source-ast` / `ace-frontend-autoparser`）与 Wave 0 试点迁入](../plans/archived/017-autolang-parallel-frontend-crate-and-wave0.md)**（Phase 6B，已交付并归档 2026-12-19，`auto-lang` `6a85db0f00` / `auto-parser` `6a577ab`，Windows `x86_64-pc-windows-msvc` 三档全绿：`default` 1,922/1,922、`autoparser-frontend` 1,435+318、`autoparser-shadow-diff` 1,436/1,436）
- 3. ✅ **[PLAN-018 · 规则族分波迁移（Wave 1–4）、全生态门禁与手写 `project.rs` 退役](../plans/archived/018-rule-family-cutover-waves-and-ecosystem-gate.md)**（Phase 6C，已交付并归档 2026-12-20，`auto-lang` `32913f2c1b` / 回退 tag `pre-autoparser-default` @ `6de0a9ac6a`；Wave 1–4 + T-05 `6,267/6,267 PASS` + 7/7 真实生态探针一致 + T-06 默认开启 `autoparser-frontend`、4 档 28 警告 0 新增、`shadow-diff` `1,451/1,451` 0 差异）

---

## Phase 7：Stage A 完整 AACE 前端与 Stage B 自举不动点（✅ 已完成并归档 · 基准：[05-parallel-frontend-cutover-and-auto-bootstrap.md](05-parallel-frontend-cutover-and-auto-bootstrap.md)）

- 1. ✅ **[PLAN-019 · Stage A 完整 AACE Auto 前端生成与 Stage B `auto-parser-auto` 0-Byte-Diff 自举不动点](../plans/archived/019-stage-a-aace-auto-frontend-and-stage-b-bootstrap.md)**（Phase 7，已交付并归档 2026-12-20，`auto-parser` `e9860e6`；冻结 `grammar-schema/2` / `APG2` / `dialect-schema/2` / `CodegenIr/v1` / `APIR1`，7/7 方言 242,193B 达成 `Gen1==Gen2==Gen3` 0-Byte-Diff 与 `av_exec=true`，收据见 [plan019-bootstrap-fixed-point.json](../receipts/plan019-bootstrap-fixed-point.json)，Rust `auto-parser` 转入参考/离线 Oracle 冻结态）

---

<a id="phase8"></a>

## Phase 8 · AACE 生成式 Auto 前端

2026-12-25 · [Design 06 r5](06-aace-generated-auto-frontend.md#handoff) · [联合 M4～M8.5](../../../auto-lang/docs/roadmap-v0.6.md#joint-m4-m13)。语言仓 [M4 已归档 25/25](../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#mainline)。[1454 C4](../../../auto-lang/docs/reports/plan-1454.md) 已在 Spark 联合签收，[1455 r2](../../../auto-lang/docs/reports/plan-1455.md) 已在 `master@67eb8bdc2d`（M2）生效。`aace-dev` 只读保留于 `a62544e3e8`。本仓仍由 Spark 主检出取号，从 `main` 建专树，独立复审后回 `main`。

| 主责计划与状态 | 可开始的工作 | 下游接收 |
|---|---|---|
| [Parser-020](../plans/archived/020-aace-aot-auto-frontend-codegen.md) · 已归档 | `eeb5acd` 已交 `--target aace-frontend`，Windows 样本覆盖九种语法或配置、100 步增量、生成核验与 AV。最大单函数 1,755,104 B | 作为 Spark 复建输入。真实独立模块、完整映射及语义消费由 021 复验 |
| [Parser-021 r3](../plans/archived/021-aace-frontend-integration-and-m4-m5-parity.md#m4-handoff) · 已归档 7/7 | `a535518` 终审，`2ecf7a3` 归档。Windows 与 Aunix x64 比对 45/45 文件一致，Windows 前端 62/62、语法 56/56、增量 23/24。Aunix 已验原生捕获和 APG1/APG2，真实 Wayland 交互未验 | 语言仓 [1438](../../../auto-lang/docs/reports/plan-1438.md)、[1439](../../../auto-lang/docs/reports/plan-1439.md) 已交。余项按下方分工承接，不重开 021 |
| [Parser-027](../plans/archived/027-aace-incremental-diagnostics-and-host-output.md) · 已归档 6/6 | `64219b2` 交 [v3-inc-diags-host-output](06-aace-generated-auto-frontend.md#candidate)，修复增量诊断、编辑头范围与宿主输出。八配置各 +8,002 B，`grammar_id` 不变 | [1451](../../../auto-lang/docs/reports/plan-1451.md) 已核 1428 原锁 `8125b5c` 并采用含 027 的 `c72274ca`。021 的平台证据仅限原组合 |
| [Parser-028 r1](../plans/028-m5-auto-overlay-source-reader.md) · M5 第三批 P0 · drafting，0/6 | 可立即从 T-01 开始，与 1461 的独立准备并行。纯 Auto 直读真实 AGE 与 UI Component 两份 Overlay，核事实、位置、反例、重复性和独立 Rust 对照 | 向 1461、022 交子集、版本、测试和未支持项。独立回本仓，C4 锁不变 |
| [Parser-022 r3](../plans/022-aace-handwritten-frontend-retirement-and-true-bootstrap.md) · drafting，0/6 | 021 前置已满足，待语言仓 M5 输入和必要的 M6 服务就绪。T-01～04 纯 Auto 直读、原生三代、AA2R 快照恢复和隔离复建 | M7 签收后 T-05～06 验 M8 独立产品候选及三路恢复，在 Spark 归档。生产退役交 M8.5-E |

**021 的外部交接。** 语言仓 [1430 → 1432](../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#entry) 已交，历史差异包括 1436 引起的三行 EOF trivia 差异和 `#![script]` 参考解析。原 027 复验缺少适配器时，可按 `a535518` 的测试入口显式提供只读 `AUTO_LANG_AACE_DEV_ROOT`，分别记录基础库和适配器提交，不据此标记复验通过。Windows `session_restore.rs:476` 句柄清理错误 32 交 M8.5-C，Aunix x64 实际 Wayland 交互交 M8.5-D。原归档的分端名称只描述当时安排。

<a id="m5-third"></a>

### M5 第三批与合流后的执行顺序

**排期基准。** 核至 `auto-lang/master@38a98df708`，[语言仓 M5](../../../auto-lang/docs/design/strategy/v06-m5-delivery-roadmap.md#third) 已归档 9/13。除 1439 和 1441～1444 外，[1458](../../../auto-lang/docs/reports/plan-1458.md)、[1459](../../../auto-lang/docs/reports/plan-1459.md)、[1463](../../../auto-lang/docs/reports/plan-1463.md)、[1464](../../../auto-lang/docs/reports/plan-1464.md) 均已合回并归档。外仓 028、UI-292 均为 `drafting` 0/6，另计 0/2。M5 尚未签收。

1. **现在并行开工。** Spark 可独立分派 028 T-01，按 [Design 06 §4.2](06-aace-generated-auto-frontend.md#m5-overlay-reader) 冻结 C4 原件和独立宿主版本。语言仓 1457（`executing` 3/6）可在原专树做 T-04 迁移复验。1460、1461、1462 均为 `drafting` 0/6，可从主线启动。UI-292 可独立开始，向 1462 交 LSP 对照。
2. **028 与 1461 分别验收。** 1461 可先按 1459 交件准备独立重建和插件。028 独立复审后合回本仓，交出已验读取器提交、输入、预期、反例和命令。1461 在 V-01、V-02 重放两份 Overlay 的直读与对照，另验插件效果、升级和回退。交件前保留直读待验，021 行式原型不能代签。
3. **交接与后续。** 将 C4、M2 和接收时已验 `master` 分列，按语法、宿主、依赖和锁的差额复验。028 已归档时由接收方补证。若合流回退或差异未闭，暂停采用新组合并保留 C4。022 的 M7 部分仍等 M5 冻结输入与必要 M6 服务。

**后续平台。** M4～M8 只在 Spark Linux ARM64 实施签收。M7、M8 隔离验证不能改变产品默认。按 [M8.5 统一顺序](../../../auto-lang/docs/design/strategy/v06-m4-m13-platforms.md#m85)先验 Spark 双轨，再验 Aunix ARM64 KVM，通过后交 Windows x64，再验 VMware Aunix x64，最后冻结 RACE 并清理日常依赖。后文旧阶段的分端记录保持原范围。

---

## Phase 9：APE + AutoEdit 增量 CST、Tier A 轻量符号引擎与主流语言包生态（已完成 · 对应 APE Wave VII · 基准：[07-ape-editor-cst-and-lightweight-language-intelligence.md](07-ape-editor-cst-and-lightweight-language-intelligence.md)）

与 `auto-lang` [Design 70 §13](../../../auto-lang/docs/design/70-auto-plugin-engine.md#13-wave-vii-parsergen-增量-csttier-a-轻量符号引擎与三层语言智能架构ape--autoedit--可选-lsp) 及 [APE 交付路线 Wave VII](../../../auto-lang/docs/design/strategy/ape-delivery-roadmap.md) 严格对齐。目标是以 **ParserGen `.apg` 增量 CST + 进程内 Tier A 轻量符号索引** 作为默认第一轨，将外部重型 LSP（`rust-analyzer`/`clangd`/`pyright`）降级为按需选配，执行顺序为 **9A → 9B → 9C（先底座、后语言包）**：

- 1. ✅ **[PLAN-023](../plans/archived/023-ape-editor-parser-v1-pack-and-runtime.md) · Phase 9A（APE Wave VII-A）· `editor.parser/v1` 增量 CST 插件契约与 AutoEdit 宿主打通**（`archived` @ `1236a83`，配对 `auto-lang/PLAN-1433` @ `82c84e35b1` / `auto-ui` @ `e7b1f140f`）
  - 已交付零权限 `editor.parser/v1` 双轨发射与校验（`parser_manifest.json` + `grammar.apg` `APG1`/`APG2`，保留旧静态 JSON 兼容投影）；`auto-ui-runtime` CodeEditor 挂载每缓冲区增量 `ParserSession`/`InjectionSession`，实现真 CST 视口高亮、`INJ1` 混合注入、语法折叠、嵌套大纲与 `ERROR`/`MISSING` 诊断。
- 2. ✅ **[PLAN-024](../plans/archived/024-layer-a-symbols-at-and-workspace-index.md) · Phase 9B（APE Wave VII-B）· Layer A `symbols.at`（`SYM1`）与进程内 Tier A 轻量符号导航**（`archived` @ `07ce49c`，配对 `auto-lang/PLAN-1434` @ `1e3d1afe64` / `auto-ui` @ `bf82ca836`）
  - 已交付纯 Layer A `symbols.at`（`SYM1`）、`APG1`/`APG2` `FLAG_HAS_SYMBOLS`、有界进程内 `WorkspaceSymbolIndex` 及 `code_editor_ape_lsp_symbols`/`navigate`（`source: "tier_a"`）默认主轨与外部 LSP 撤权无缝降级。
- 3. ✅ **[PLAN-025](../plans/archived/025-mainstream-language-apepkg-matrix.md) · Phase 9C（APE Wave VII-C）· 主流编程语言 `.apepkg` 矩阵与资源基准门禁**（`archived` @ `20ae6b9`，配对 `auto-lang/PLAN-1435` / `auto-ui` @ `9930148e3`）
  - 已交付 7 套主流语言 `.apepkg`（9.5–13.9 KB，含 `python`/`c`/`shell`/`typescript`/`lua`/`go`/`rust` 轻量版），`pack-all`/`verify-dist` 16/16 全绿且单 `autoedit` `PackageStore` 零冲突；Release 100KB 局部编辑 p50 3.89–10.84 ms / p95 5.46–14.78 ms，`auto-ui` 全 7 包并行驻留 + 3×110KB 缓冲区总 RSS ~40–50 MB，卸载后活动缓存与索引归零。

> **并行边界**：Phase 9 全程位于 Layer A（`auto-parser-core` + `auto-ape` + `auto-ui-runtime` + `auto-edit`），与 Phase 8（AACE 生成式纯 Auto 前端）职责正交、互不阻塞。

---

## Phase 10：Wave VIII 语言包生态扩充与 Markdown 多语言围栏注入矩阵（✅ 已完成）

- 1. ✅ **[PLAN-026](../plans/archived/026-wave8-language-pack-expansion-and-injection-matrix.md) · Phase 10（APE Wave VIII）· `cpp`/`java`/`dockerfile`/`markdown` 语言包与 13 语言围栏注入矩阵**（`archived` @ `a0ebfdc`，配对 `auto-ui` @ `22d5f4143` / 前置 `auto-lang` `PLAN-1436` @ `d51298ef65` & EOF 越界修复 @ `17617e9745`）
  - 新增 4 套生产级 `.apepkg` 语言包（总计 **20/20** 通过 `pack-all`/`verify-dist` 且单 `autoedit` `PackageStore` 零冲突）：`cpp`、`java`、`dockerfile`（含 `line-cont` 多行续行折叠、`flag-name`/`stage-name` 关键词避让及 `auto-ui` `Dockerfile`/`Dockerfile.*` 无后缀匹配）、`markdown`（` ``` ` 与 `~~~` 双围栏 + 13 语言别名注入矩阵，`autodown` 后缀收窄为 `[".ad"]` 并对齐别名）。
  - `auto-parser-core` 23/23、`plan005`/`007`/`008`/`023`/`024`/`025`/`026` 全绿（13/13 围栏注入零错误、单围栏编辑 `reused_children >= 12`）、`--no-default-features` Layer A 纯净零警告；`auto-ui` `ape::tests` 19/19 PASS（卸载 GC 归零）。

<a id="spark-4-5"></a>

## Phase 4B 至 5B 的开工与交接

2026-12-19 · 用户批准 012～015 改为 Spark First。正式实施顺序为 012 → 013 → 014 → 015。UI-167 独立并行。012 冻结 schema/2 后，013 可研究增量标注，015 可只读调查贡献点。未到前置条件时不提前改共享代码。保留各案的 V-01～05 和 T-01～06。

**后续交接**　按[里程碑双端交接](../../../auto-lang/docs/guides/m35-spark-execution.md#w-handoff)办理。下表保留三端职责，普通 Spark 案完成Spark 本机验证并在本案复审记录登记两端影响后可独立归档。已归档 012、013 和已复审 014 保留原证据，采用时只补差额。015 的 Aunix x64 运行及 Windows 签名、路径、装载和恢复归首次采用里程碑，涉及格式与权限的高风险样本优先早验。

| 计划 | Spark · Linux ARM64 唯一实施树 | Windows · AMD64 回签 | Aunix · Linux AMD64 |
|---|---|---|---|
| 012 | schema、投影、受检链、双产出和差分工具。auto-lang 只读 | 必验四端与 A2C 既有对照，复核原生、Python 和错误阶段 | 验选定 Linux AMD64 真实产物与错误路径 |
| 013 | 单元目录、增量会话、基准。auto-lang 只读 | 必验 CRLF、UTF-8、编辑事务与 fresh 一致 | 纯投影无目标运行项。触及 Linux 交付入口再验 |
| 014 | 同组 auto-lang 实施首个规则族试点 | 必验生成确定性、原有固定组和诊断 | 影响 Linux AMD64 产物时跑同源对照 |
| 015 | 同组 auto-lang 实施 APE 和宿主。按需接 auto-man | 必验安装、验签、更新与回滚 | 进入 Linux 交付时验真实宿主、加载与恢复 |

### 开工准备

1. 先核 [011 归档](../plans/archived/011-grammar-overlay-and-slots.md)。2026-12-19 检查时，Spark 的 `$HOME/github` 缺 auto-parser，auto-lang 在 `065ad5160`，未包含 011 的语言改动。同步后按 `068e196a72` 核对此项。Windows 的 auto-parser `main` 在 `2afeb76`，含 `f9c0fc6`，比跟踪分支多 9 笔。先由发布方提供包含前置交付、计划 r2 和配套语言改动的提交。Spark 缺仓时从项目确认的 origin 获取。已有仓先查本地提交、改动与工作树，保留在途进度。不得在旧树重复实现 011。
2. 在 Spark 主检出确认实际分支与来源，依次运行下列检查。哈希因 rebase 改变时按归档记录核等价提交，补记新身份。查本案上游计划的归档、关联语言仓和合入基线。缺依赖先处理同步，不盲目更新 Cargo.lock。

```bash
cd "$HOME/github"
uname -sm
rustc -vV
cargo -V
git -C auto-parser status --short --branch
git -C auto-lang status --short --branch
git -C auto-parser worktree list
git -C auto-lang worktree list
git -C auto-parser merge-base --is-ancestor f9c0fc6 main
git -C auto-lang merge-base --is-ancestor 068e196a72 master
```

3. 新案实施获准后在主检出登记 executing。开工前记主机、工作根、兄弟仓提交、材料绝对路径和责任人。按本仓 [AGENTS.md](../../AGENTS.md) 使用 `parser-plan-<NNN>` 独立范围。Spark 用登记后的 `plan-artifacts` 映射。Windows 用 `D:/autostack/plan-artifacts/parser-plan-<NNN>/`。分仓、平台和轮次，日志与探针副本不入 Git。已有本案树先核归属再续用。012 已在 Windows 执行，按其 §0 交接后续做，不使用下面的新建分支命令。以下以 013 为例，手工改 `N`，确认分支、目录均空闲且基线正确后逐行执行，失败即停。

```bash
N=013
G="$HOME/github/.wt/parser-$N"
git -C auto-parser worktree add -b "plan-$N-dev" "$G/auto-parser" main
# 013 只读语言基面
git -C auto-lang worktree add --detach "$G/auto-lang" master
```

014、015 将最后一行替换为 `git -C auto-lang worktree add -b "parser-$N-dev" "$G/auto-lang" master`。解析器 Cargo 直接引用 `../auto-lang/crates/*`。依实际清单补齐同组 auto-down 等只读依赖。禁止链接。Windows 仅在同提交、同组布局的独立验证树复验，禁止两机同时编辑一个计划。

### 验证与收尾

- 在 Spark 本案 auto-parser 根清空 `RUSTC_WRAPPER`，Cargo 用 `--offline -j 4`。Windows PowerShell 用 `$env:RUSTC_WRAPPER=""`。缺缓存记录缺包与版本，避免以联网升级改变分母。自动生成的非预期锁差异只清理本案造成的部分。Windows 禁跑 Linux／WSL 用例。固定组由对应仓在该机按准入范围执行，受影响组在合并前按冻结候选取并集。
- 回签给出各仓完整 SHA、锁和输入摘要、工具版本、后端、目标及 ABI、命令、预期、实际结果、逐项判定、首败与复验。按 [D 路线](../../../auto-lang/docs/guides/m35-spark-execution.md#d-work)交同一候选。必验缺工具记未执行，交原责任方复验。条件项不适用要写触面依据。候选变更后重测受影响项。 Windows 普通待验限制本期 W4 结论，不能据此等待跨机在线回执。
- Linux AMD64 由首次采用期的 Mx-A 从 Spark 集中制备。按[正式交付](../../../auto-lang/docs/guides/m35-spark-execution.md#transfer)在来宾核目标、来源、摘要并于独立目录实跑，回收退出、输出与诊断。Windows 原生归 Mx-W。下游专属签收保留，普通来源无需逐案开机或 SSH。
- 独立复审核 V-01～05、负控与零新增警告，记录遗漏和未验项。复审通过后按各案顺序合入，auto-parser 使用 `--ff-only` 回 main，归档到 `docs/plans/archived/`。摘要与复审进入计划自身。清理前按各仓规则核无活动进程、无遗留修改、无链接并执行规定的 `wt-guard.ps1`，只在明确 clean 后移除。此次 Spark 在非交互会话未找到 pwsh 或根目录守卫。先核实际安装或由维护者提供合规守卫，无法检查时保留专树并登记待清理，不用直接删除代替。
