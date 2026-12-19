# AutoParser 分期交付路线图

> **日期**：2026-12-19 · **版本**：r3 · **架构基准**：[01-architecture.md](01-architecture.md) · [03-dialect-hir-architecture.md](03-dialect-hir-architecture.md) · [04-overlay-dialect-v2-and-codegen.md](04-overlay-dialect-v2-and-codegen.md)

本路线图将 `auto-parser` 从独立解析器生成器工具（Phase 1）到 APE 多宿主语言插件生态（Phase 2），再到 HIR 方言工具链（Phase 3），以及可组合方言插件、完整 Auto 车道、增量骨架与双模 AOT Codegen 反哺 `auto-lang` M4/M7（Phase 4–5）清晰划分为五个阶段，确保各阶段独立可用、向后兼容且零返工。

---

## 里程碑总览

| 阶段 | 定位 | 关键前置依赖 | 对应计划范围 |
|---|---|---|---|
| **Phase 1 · 独立工具 MVP 与示范语言库（✅ 已完成）** | 定位对标 Tree-sitter CLI：可用 Atom Schema 编写、检查、编译、测试、基准评测任意语言语法，并产出高亮与折叠查询 | `auto-lang` 已有 `ace-syntax-grammar` + `ace-syntax-runtime` + `auto-atom`（**已全部就绪**） | `PLAN-001` ～ `PLAN-003`（全部已归档） |
| **Phase 2 · APE 插件化、AutoEdit/WASM 适配与语言注入（✅ 已完成）** | 一键导出 `.apepkg` 热插拔进 AutoEdit（桌面/浏览器同构）与 AutoDown；产品化混排语言注入并补齐语法 Schema 扩展特性 | Phase 1 完成（**已就绪**）+ APE Wave VI 底座（**已就绪**） | `PLAN-004` ～ `PLAN-006`（全部已归档） |
| **Phase 2.5 · 深度查询、主流语言库与真实宿主闭环（✅ 已完成）** | 层级化树状 `outline.at`（`OUT1`）、`yaml`/`tsmini`/`css`/`html`（混合注入）示范库、`pack-all` 发行流水线，及 AutoDown / AutoEdit 真实宿主 E2E 联调 | Phase 2 完成（**已就绪**） | `PLAN-007` ～ `PLAN-008`（全部已归档） |
| **Phase 3 · HIR 方言降落与生态独立发行（✅ 已完成）** | 在稳定 CST 之上挂接独立 `auto-parser-dialect`（`CST → ACE HIR → AV/Rust/C`）映射工具链、`dialect diff` 差分 Oracle 与 `.dtest` 语料运行器 | `auto-lang` ACE M2（`crates/*` 已就绪） | `PLAN-009` ～ `PLAN-010`（全部已归档） |
| **Phase 4 · 可组合 Overlay、`dialect-schema/2` 与增量骨架（📝 规划中）** | `extends` + `@slot` 语法叠加、`Auto` 完整语言车道与四端差分、领域双产出（`DomainRow` + Level 1/2 脱糖），以及对接 `Design 76` 的 Tier A/B 增量投影 | Phase 3 完成（**已就绪**） | `PLAN-011` ～ `PLAN-013`（均为 `drafting` 草案，尚未施工） |
| **Phase 5 · 双模 AOT Codegen 与 APE 动态方言闭环（📝 规划中）** | 同源生成零开销 Rust/Auto 静态投影代码（反哺 `project.rs` 减法与 M7 AACE 自举），并交付 `compiler.dialect/v1` `.apepkg` 动态方言插件生态 | Phase 4 完成 | `PLAN-014` ～ `PLAN-015`（均为 `drafting` 草案，尚未施工） |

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
   - 对接真实宿主 [jade-garden](../../auto-down/jade-garden/back/server/src/ape.rs)（升级至 `ape.plugin/v2`）与 [auto-ui-runtime CodeEditor](../../auto-ui/crates/auto-ui-runtime/src/ui/code_editor/core/ape.rs)，闭合 `syntax_v2` (`ignore_case`)、`folding`（`IndentBlock` / `DelimitedString`）与多级 `outline.json` 投影并完成 9 门语言 `.apepkg` 端到端验证。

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

## Phase 4：可组合 Overlay、`dialect-schema/2` 与增量 Tier A 骨架（🚧 进行中 · 基准：[04-overlay-dialect-v2-and-codegen.md](04-overlay-dialect-v2-and-codegen.md)）

- 1. ✅ **[PLAN-011 · 可组合 Grammar Overlay、`@slot` 命名插槽与局部 `contextual` 合并](../plans/archived/011-grammar-overlay-and-slots.md)**（Phase 4A，已交付并归档 2026-12-19，`auto-lang` `e305668a70` / `auto-parser` `f9c0fc6`）
   - 在 `ace-syntax-grammar` 支持 `slot: true` / `extends` / `extend(slot: ...)` / 局部 `contextual` 合并与确定性冲突拒绝（并修复 `ace-syntax-runtime` `ctx_names` 增量重解析透传），在 `auto-parser-core`/`cli` 交付 `APG2`（`OVM1`）兼容封装、`--overlay` 与 `overlays/` 示范套件。
- 2. 📝 **[PLAN-012 · `dialect-schema/2`、完整 `Auto` 语言车道、四端差分与领域双产出](../plans/012-dialect-schema-v2-full-auto-and-domain.md)**（Phase 4B，`drafting 0/6`，依赖 `010`, `011`）
   - 对接 `SourceProfile::Auto`、`verify_auto_language` 与 `lower_checked_auto_language`，扩展 `AV == AC Native == A2R == A2PY` 四端差分，并实现 `DomainRow` 侧表 + Level 1 声明式模板 / Level 2 AV CTE `.abc` 降落插件。
- 3. 📝 **[PLAN-013 · 增量单元投影与 Tier A 浅层骨架](../plans/013-incremental-unit-projection-and-tier-a.md)**（Phase 4C，`drafting 0/6`，依赖 `011`, `012`）
   - 对接 `auto-lang` `Design 76`：`dialect-schema/2` 增加 `unit` 标注，实现 Tier A `DialectItemTree`（零冷体投影）与 Tier B `DialectUnitSession`（单函体编辑未改单元投影计数 `0`）。

---

## Phase 5：同源双模 AOT Codegen 与 APE `compiler.dialect/v1` 插件闭环（📝 规划草案 · 基准：[04-overlay-dialect-v2-and-codegen.md](04-overlay-dialect-v2-and-codegen.md)）

> 以下计划均为 `drafting` 规划草案，尚未建树或施工。

- 1. 📝 **[PLAN-014 · 同源双模 AOT Codegen（`--lang rust|auto`）与 `project.rs` 试点替换](../plans/014-aot-dual-mode-codegen-rust-and-auto.md)**（Phase 5A，`drafting 0/6`，依赖 `011`, `012`, `013`，需 `auto-lang` 兄弟 worktree）
   - 从 `grammar.at + dialect.at` 确定性生成零开销 Rust（反哺 `project.rs` 试点减法）与 Auto 源码（服务 M7 AACE 前端自举），实测三方性能对比。
- 2. 📝 **[PLAN-015 · APE `compiler.dialect/v1` 插件契约与 `.apepkg` 动态方言闭环](../plans/015-ape-compiler-dialect-plugin-and-cutover.md)**（Phase 5B，`drafting 0/6`，依赖 `011`, `012`, `014`，需 `auto-lang` 兄弟 worktree）
   - 在 `auto-ape` 注册 `compiler.dialect/v1` 贡献点与零越权红线，扩展 `auto-parser pack` 封装 `.apg` + `APD1` + 可选 `.abc` 签名包，完成外部方言包热插拔、热更新与失败回滚端到端验证。
