# 07 · APE + AutoEdit 增量 CST 运行时、Tier A 轻量符号引擎与主流语言包生态（Phase 9）

> **日期**：2026-12-22 · **状态**：设计定稿（规划中，严格按 **9A → 9B → 9C** 先底座后语言包推进）
> **上游协同**：[auto-lang Design 70 §13](../../../auto-lang/docs/design/70-auto-plugin-engine.md#13-wave-vii-parsergen-增量-csttier-a-轻量符号引擎与三层语言智能架构ape--autoedit--可选-lsp) · [APE 交付路线 Wave VII](../../../auto-lang/docs/design/strategy/ape-delivery-roadmap.md) · [auto-edit Design 003](../../../auto-edit/docs/designs/003-ape-lightweight-ide-extensions.md)
> **前序基准**：[01-architecture.md](01-architecture.md) · [PLAN-008 宿主联调](../plans/archived/008-real-host-autoedit-autodown-e2e.md) · [PLAN-013 Tier A 增量单元](../plans/archived/013-incremental-unit-projection-and-tier-a.md) · [PLAN-015 APE 方言插件](../plans/archived/015-ape-compiler-dialect-plugin-and-cutover.md)

---

## 1. 动机与三层语言智能架构

外部 LSP（`rust-analyzer`、`clangd`、`pyright`）为了维护全工程类型图、泛型单态化与宏展开，常驻内存动辄数百 MB～数 GB 且易占满 CPU——即使以轻快著称的 Zed，在挂接 `rust-analyzer` 后也会迅速退化为资源大户。

`auto-parser` 已在纯 Rust Layer A 侧交付无损容错增量 CST、`APG1`/`APG2` 紧凑字节表（`HLQ1` / `FLD1` / `OUT1` / `INJ1` / `OVM1`），以及 Tier A 浅层骨架复用模型（112 KB / 991 单元编辑复用率 `99.90%`）。本设计将二者正式接到 AutoEdit 的 APE 运行时，形成**零外部重型进程优先**的三层语言智能架构：

| 层级 | 载体与扩展点 | 进程 / 内存预算 | 职责范围 |
|---|---|---|---|
| **Tier 0 · 增量 CST 基座**（默认开启） | `editor.parser/v1`（`parser_manifest.json` + `grammar.apg`） | 进程内 `ParserSession`，零外部进程、零 C ABI | 视口增量高亮、混合语言注入、真语法折叠、CST 嵌套树状大纲、`ERROR`/`MISSING` 语法诊断 |
| **Tier 1 · Tier A 轻量符号与导航**（默认主轨） | 声明式 `symbols.at`（`SYM1`）+ 有界 `WorkspaceSymbolIndex` | 进程内惰性增量索引，目标 MB 级内存 | 树状符号、同/跨文件 `Go to Definition`、`Find References`、工作区符号跳转、轻量签名 Hover |
| **Tier 2 · 外部重型 LSP**（显式按需启用） | 既有 `language.lsp/v1`（`process.lsp` 白名单） | 外部受控子进程（默认不启动） | 深度静态类型检查、宏/trait 求解、外部 `formatting`；冷启/未启/故障/撤权时自动退回 Tier 0/1 |

---

## 2. Phase 9A（APE Wave VII-A）：编辑器直连 `.apg` 增量 CST（`editor.parser/v1`）

### 2.1 `.apepkg` 贡献契约与向后兼容

1. 在 `auto-ape` 新增只读零权限扩展点 **`editor.parser/v1`**：
   - 资源清单固定文件名 `parser_manifest.json`，绑定包内 `grammar.apg`（支持 `APG1` / `APG2`）、`schema_version`、`abi_versions`（scanner/parser/runtime）、`sha256`、`blake3` 与可选 `symbols_entry` 预留位；
   - **安全边界**：零宿主权限（禁止 `fs.*`/`net.*`/`process.*`），安装与装载期复用 `apg.rs` 魔数/ABI/BLAKE3 与 `auto-ape` SHA-256 双重校验；单包载荷上限沿用受界预算（必要时对 `grammar.apg` 单独配置受检上限并记录于 manifest）。
2. **`auto-parser pack` 双轨发射**：
   - 默认在产出 `.apepkg` 时写入 `editor.parser/v1`（`parser_manifest.json` + 完整 `grammar.apg`）；
   - **向后兼容保留** `editor.syntax/v2`（`syntax_v2.json`）、`editor.folding/v1`（`folding.json`）与 `editor.outline/v1`（`outline.json`）静态 JSON 投影，供未接入 `editor.parser/v1` 的轻量宿主（如早期 `autodown` / `auto-ape-wasm` 资源模式）无缝回退。
3. **Layer A 零污染红线**：
   - `auto-parser-core`、`auto-ape`（默认 feature）与 `auto-ui-runtime` **均不得引入 `ace-core` HIR / `ace-lowering` / `auto-parser-dialect` 依赖**。

### 2.2 `auto-ui-runtime` CodeEditor 增量会话生命周期

- 按打开的文档缓冲区 key 维护独立 `ParserSession`（绑定 `(plugin_id, generation, language, doc_revision)`），仅在激活匹配后缀或显式语言时惰性创建；
- 编辑变更通过增量 `TextEdit` 送入 `ParserSession` 局部重扫/重解析（不整篇重建），驱动视口高亮（`HLQ1`）、跨语言注入（`INJ1`）、代码折叠（`FLD1`）、真 CST 嵌套大纲（`OUT1`）与 `ERROR`/`MISSING` 语法错误诊断（直通编辑器诊断通道）；
- 守住大文件模式阈值（超阈值回退纯文本或视口切片）、热更新切代丢弃旧代在途结果、撤销/卸载后显式释放 `ParserSession` 与已缓存 `GrammarProgram`（存活引用归零）。

---

## 3. Phase 9B（APE Wave VII-B）：进程内 Tier A 轻量符号与导航引擎

### 3.1 Layer A 纯 CST 声明式 `symbols.at`（`SYM1`）

- 将 [PLAN-013](../plans/archived/013-incremental-unit-projection-and-tier-a.md) 中已验证有效的 `ItemTreeEntry` / `DialectItemTree` 骨架思想**下沉并泛化为纯 Layer A CST 规则**（新增可选 `symbols.at` → `.apg` 扩展段 `SYM1`），完全脱离 `ace-core` HIR 与 `dialect.at` 依赖；
- 每个符号条目记录：`name`、`kind`（module/class/struct/enum/fn/method/field/const/import）、`span`、`sig_span`/`body_span`、`params`/`ret_hint`（纯文本/切片提取，不做类型求解）、嵌套父子关系（`scope_path`）、`imports` 与本单元 `referenced_names`；
- 仅在符号或签名变更时失效重算，冷函数体修改不扩散至跨文件索引。

### 3.2 有界进程内 `WorkspaceSymbolIndex` 与 AutoEdit 桥接

- 在宿主侧维护按 `(workspace_root, plugin_id, generation)` 隔离的轻量 `WorkspaceSymbolIndex`：
  - 按打开文件优先、工作区文件惰性后台扫描，受文件数、单文件体积与总内存字节上限约束，支持 `CancelFlag` 中止；
  - 增量失效基于 `mtime`/内容哈希（与 `DocumentEventDispatcher` 的 `on_did_change` / `on_did_save` / `on_did_close` 钩子联动）。
- 统一接入 AutoEdit 既有的 Wave VI 底座 D 桥接面（无需推翻 `editor_store.at` UI）：
  - `code_editor_ape_lsp_symbols`：`source` 优先级为 **Tier 2 `"lsp"`（仅用户显式启用且就绪时）→ Tier 1 `"tier_a"` → Tier 0 `"apg_cst"` → `"syntax_fallback"` → `"none"`**；
  - `code_editor_ape_lsp_navigate`（`definition` / `references`）：默认走进程内 `WorkspaceSymbolIndex`（按作用域、当前文件导入与名称匹配），仅在显式启用外部 LSP 时转发 JSON-RPC；
  - Hover / 跳转预览：展示 Tier A 提取的函数签名、注释首行与所属作用域路径。

---

## 4. Phase 9C（APE Wave VII-C）：主流编程语言 `.apepkg` 矩阵与性能门禁

基于 `grammar-schema/2` + `highlights.at` + `folds.at` + `outline.at` + `symbols.at` 分两批补齐生产级语言插件包，全部通过 `auto-parser pack-all` / `verify-dist` 产出确定性 `.apepkg`：

| 优先级 | 语言 | 基底 / 重点语法特性 | Tier 0 / Tier 1 验证重点 |
|---|---|---|---|
| **P0** | **Python 3** | 从 `pymini` 升级：缩进栈、`def`/`async def`/`class`/装饰器、`"""..."""`、f-string、`import`/`from ... import`、类型标注 | 嵌套类-方法树状大纲、缩进折叠、跨文件 `from x import y` 跳转、`ERROR` 容错恢复 |
| **P0** | **C（C99/C11）** | 预处理指令（`#include`/`#define`/`#ifdef`）、`struct`/`enum`/`typedef`/函数原型与定义、多行注释、指针与复合声明 | `#include` 导航、头文件声明/实现双跳转、大 `.c` 文件增量重解析性能 |
| **P0** | **Shell / Bash** | 变量展开、函数定义、管道/重定向、heredoc（定界符）、条件/循环块、`source`/`.` | heredoc 零误高亮、函数大纲与脚本内引用定位 |
| **P1** | **JavaScript / TypeScript** | 从 `tsmini` 升级：`interface`/`type`/`class`/`export`/`import`、箭头函数、模板字符串、JSX 可选叠加 Overlay | ES module 导入跳转、嵌套类/方法/属性符号、模板字符串容错 |
| **P1** | **Lua** | `local function`、`table` 构造、长字符串 `[[...]]`、`require(...)` | 长注释/字符串折叠、`require` 跳转与轻量表字段大纲 |
| **P1** | **Go / Rust（轻量版）** | Go：`package`/`import`/`func`/`type struct`/`interface`；Rust：`mod`/`use`/`pub fn`/`struct`/`enum`/`impl`/`trait` | **明确不替代 `rust-analyzer`/`gopls` 的全量类型/宏求解**，但在零外部进程下秒开浏览、折叠、大纲与声明跳转 |

### 验收与基准门禁

- **语料门禁**：每门语言至少配备真实开源/典型多百行样本，通过无损往返（`--verify-lossless`）、语法错误恢复、增量与全量 CST 一致性、高亮/折叠/大纲/`symbols.at` 回归测试；
- **资源基准**：在 AutoEdit 真窗实测同批打开 Python / C / Rust 工程时的 **冷启时间、100KB+ 局部编辑 p95 延迟、常驻内存增量（RSS，目标较外部 LSP 降 1～2 个数量级）** 与插件卸载/撤权后内存回收情况。

---

## 5. 与 Phase 8（AACE 生成式前端）的并行关系

- **Phase 8（`PLAN-020`～`022`）** 聚焦生成纯 Auto（`.at`）代码取代 AACE（`auto-lang/aac/`）手写前端，对齐 `auto-lang` v0.6 M4～M8；
- **Phase 9（APE Wave VII）** 聚焦 **Layer A `auto-parser-core` + `auto-ape` + `auto-ui-runtime` + `auto-edit`** 编辑器语言引擎生态，两条线职责正交、互不阻塞；
- 中长期 `editor.parser/v1` 包内 `grammar.apg` 与 `symbols.at` 也可直接被 Phase 8/M5 生态工具链复用，保持单一语法事实源。
