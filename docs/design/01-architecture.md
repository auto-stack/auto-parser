# 01 · AutoParser 系统架构与契约设计

> **状态**：Draft baseline · **适用范围**：`D:\autostack\auto-parser` Phase 1–3
> **定位**：AutoStack 的声明式增量解析器生成器（类 Tree-sitter 工具链）
> **核心基准**：Atom Schema 语法描述（`grammar-contract v1`）+ 确定性紧凑二进制表 + 无损容错增量 CST + APE 跨端语言包导出

---

## 1. 设计目标与定位边界

`auto-parser` 对外是一个类似 **Tree-sitter CLI + 运行时库** 的通用解析器生成工具：用户（或语言插件作者）只需编写一份声明式的 `.grammar.at` 文件及可选的高亮/折叠查询规则，即可获得：

1. **静态校验与诊断**：左递归（经可空前缀的环）、未知规则/Token 引用、可空 repeat、非前进 scanner、Pratt 优先级越界等生成期拒绝与精确路径定位；
2. **紧凑表驱动编译器 & `.apg` 产物**：无需系统安装 LLVM/C 编译器或生成 `.dll/.so`，将语法表编码为版本化、内容寻址、防篡改的 `.apg` 字节表；
3. **无损容错增量解析**：完整保留原文 UTF-8 字节、注释/空白 Trivia、`Error`/`Missing` 恢复节点，支持大纲抽取（`outline`）与局部编辑增量重解析（`incremental_lex` / `incremental_reparse`）；
4. **声明式高亮、折叠与混合语言注入**（Phase 1 收口 & Phase 2）：以统一 Query Schema 驱动语法着色与代码折叠，并支持父子语言注入；
5. **APE 语言包无缝产出**（Phase 2）：一键打包 `.apepkg`，同时供桌面端 AV 与浏览器端 `auto-ape-wasm` 在 AutoEdit / AutoDown / AutoScape 中消费。

### 核心架构红线：两层严格解耦

- **层次 A（语法、CST、Query、APE 语言包 —— 本仓 Phase 1–2）**：只关心词法、无损语法树、字段槽位（`field:`）、恢复边界、大纲、高亮、折叠与注入，**绝不引入 HIR、类型检查、语义模型或代码生成依赖**。
- **层次 B（HIR 方言降落 —— 延后至 Phase 3，`auto-lang` v0.6 / ACE M2 稳定后）**：在稳定 CST 与 `field:` 槽位之上外挂声明式 `CST → HIR` 映射层，使语言作者能够基于 Auto HIR + Schema 快速构造可执行的新 DSL/方言。

---

## 2. 仓库边界与单向依赖拓扑

经对 `auto-lang`（`experimental/ace`）的依赖核查：`ace-syntax-runtime` 与 `ace-syntax-grammar` 已被 `ace-core`、`ace-av`、`syntax-core` 等 8 个 ACE 内部 crate 消费，而 `ace-syntax-grammar` 本身依赖 `auto-lang/crates/auto-atom`。为避免跨仓循环依赖并保持零打断 ACE M2：

```text
../auto-lang
  ├── crates/auto-atom                              (静态 Atom 解析)
  ├── crates/auto-ape                               (Phase 2: .apepkg 打包与校验契约)
  └── experimental/ace/crates/
        ├── syntax-runtime  (ace-syntax-runtime)    (无损 CST / 增量 Lex+Parse / Outline / ProgramCodec)
        └── syntax-grammar  (ace-syntax-grammar)    (grammar-contract v1 → GrammarProgram)
                 ▲
                 │ 单向兄弟仓 path 依赖（工作树组 `.wt/parser-<NNN>/` 统一相邻布局）
                 │
auto-parser
  ├── crates/auto-parser-core   (.apg 容器编解码、CST 格式化/审计、Highlight/Fold、语料回归、APE 打包)
  ├── crates/auto-parser-cli    (`auto-parser` CLI 主程序)
  └── grammars/                 (json / toml / sql 等官方示范语言包 + 语料 + 查询)
```

- **零反向依赖**：`auto-lang` 任何 crate 均不依赖 `auto-parser`。
- **增量演化空间**：待 Auto v0.6 冻结且 `auto-atom` / `syntax-*` 具备独立发版条件时，可平滑将纯语法引擎迁入或同步发版到 crates.io，外部 CLI 与 `.apg` / `.apepkg` 契约保持兼容。

---

## 3. Grammar Schema 与 `.apg` 二进制容器契约

### 3.1 语法描述（复用并尊重 `grammar-contract v1`）

沿用上游冻结规范 [grammar-contract.md](../../../auto-lang/docs/specs/auto-syntax/grammar-contract.md)：
- **Header**：`grammar(name, revision, newline, stmt-end, sep, sync)`
- **Lexer Rules**：`tokens { ... }`（字面量 `literal`、受限字符集 `charset`/`cont`、引用字符串 `quote`/`escape`、行/嵌套块注释、`trivia: true`、`mode` 切换）
- **Parser Rules**：Ordered-choice 算法（sequence / choice `alt` / `many` / `repeat: "opt"` / `list` / `list-nl` / `field:` / `recover: true` / `same-line`）+ `pratt(...)` 优先级结合性表
- **Outline 段**：`outline { decl-rule, name-field, params-field }`
- **Profile 裁剪**：`profiles` / `compile_profile` 按需裁剪同一份语法源。

### 3.2 `.apg` 产物格式（AutoParser Grammar Bundle v1）

虽然 `ace-syntax-runtime::program_codec::encode_canonical` 已提供 `GrammarProgram` 的确定性编码，但它仅包含词法/文法/Pratt/Outline，不含文件头校验、高亮/折叠规则及完整性摘要。因此 `auto-parser` 定义 `.apg` 外层容器：

```text
+---------------------------------------------------------------+
| Magic: b"APG1" (4B) | ContainerVersion: u16 (1) | Flags: u16  |
+---------------------------------------------------------------+
| GrammarIdLen + UTF-8 GrammarId (name + canonical content hash)|
+---------------------------------------------------------------+
| SchemaVersion / RuntimeVersion / ScannerABI / ParserABI tag   |
+---------------------------------------------------------------+
| ProgramPayloadLen (u32) + Canonical GrammarProgram bytes      |
+---------------------------------------------------------------+
| HighlightLen (u32) + Canonical HighlightProgram bytes (opt)   |
+---------------------------------------------------------------+
| FoldLen (u32)      + Canonical FoldProgram bytes (opt)        |
+---------------------------------------------------------------+
| BLAKE3 Digest (32B) covering bytes[0..digest_offset]          |
+---------------------------------------------------------------+
```

**Fail-Closed 装载校验（`ApgPackage::decode_verified`）**：
1. 拒绝错误 Magic、不支持的 `ContainerVersion`、超限体积或尾随垃圾字节；
2. 逐字节校验 `BLAKE3` 摘要，任意 1 字节篡改直接拒绝装载；
3. 核对运行时 ABI 标签（`GRAMMAR_SCHEMA_VERSION_STR`、`RUNTIME_VERSION`、`SCANNER_ABI_VERSION`、`PARSER_ABI_VERSION`）与 `GrammarProgram` canonical bytes 重新计算出的 `GrammarId` 一致，再经 `decode_program` 带 `LoadBudget` 还原。

---

## 4. 核心运行时、查询层与混排注入

### 4.1 两大不可破坏的验证不变量（Oracle）

1. **无损重建不变量（Lossless Roundtrip）**：任意输入（含非法语法触发错误恢复的源码），按文档序拼接 CST 所有叶子（含 Trivia、`Error`、`Missing`）与原文逐字节严格相等；
2. **增量等价不变量（Incremental == Fresh）**：通过 `incremental_lex` + `incremental_reparse` 处理任意插入/删除/替换编辑（支持 UTF-8 与 `LineIndex` UTF-16 行列坐标）产生的 CST、错误节点与 Outline，必须与用 `parse_snapshot` 从头全量解析编辑后源码的结果结构完全等价，并真实上报复用节点数/区间数与回退原因。

### 4.2 声明式高亮与折叠（PLAN-003 建立）

- **高亮查询（`highlights.at`）**：采用 Atom 节点映射语法规则名/字段槽位/Token 名到 APE `editor.syntax/v2` 的标准语义类别（`keyword` / `string` / `number` / `comment` / `type` / `function` / `operator` / `punctuation` / `variable` / `constant` 等），天然兼容基于行视口切片的增量着色。
- **折叠查询（`folds.at`）**：声明块级/多行结构规则（括号块/表/多行注释）或基于缩进的区间判定，直接对接 APE `editor.folding/v1` 的折叠范围模型。

### 4.3 混合语言注入（Phase 2 · PLAN-005）

将 `ace-syntax-runtime::autodown`（`PLAN-1058` 原型）提炼为通用 **Parent-Child 语言注入器**：
- 父语法标识宿主注入区间（例如 Markdown 代码围栏 Info Tag、HTML `<script>`/`<style>`、模板内联代码块）；
- 按语言标签按需路由到子 `.apg` 的 `GrammarProgram` 与 `CompiledScanner`；
- 维护 `(parent_region_hash, child_tree Rc)`：父层普通段落编辑零重编子语言子树，跨父边界编辑按既有收敛边界精确失效重算。

---

## 5. CLI 契约

`auto-parser` 单一二进制提供面向人机双读（人类可读文本 + `--json`）的稳定命令集：

| 命令 | 阶段 | 核心职责 |
|---|---|---|
| `auto-parser init <name> [--dir <path>]` | Phase 1 (001) | 生成新语言包脚手架（`grammar.at` + 示例源码 + 语料模板） |
| `auto-parser check <grammar.at>` | Phase 1 (001) | 校验语法/Profile/左递归/歧义与非前进错误并定位路径 |
| `auto-parser compile <grammar.at> -o <out.apg>` | Phase 1 (001) | 编译输出经摘要与身份绑定的 `.apg` 紧凑二进制文件 |
| `auto-parser parse <target> [--grammar <g> \| --apg <p>] [--format sexpr\|json\|tree] [--verify-lossless] [--edit <range=text>]` | Phase 1 (001) | 解析源码打印 CST，校验无损重建并可实演 `--edit` 增量重解析与复用统计 |
| `auto-parser outline <target> ...` | Phase 1 (001) | 提取并输出多级 Outline 树（对齐 `syntax-runtime::outline`） |
| `auto-parser test <pack-dir \| corpus-file>` | Phase 1 (002) | 批量运行树形 S-expr / 错误恢复 / 增量编辑等价语料回归测试 |
| `auto-parser bench <target> [--edits N]` | Phase 1 (002) | 测量首次全量与增量热编辑延迟（均值 / P95 / 吞吐与复用率） |
| `auto-parser highlight <target> [--highlights <h.at>] [--format ansi\|json] [--lines a..b]` | Phase 1 (003) | 执行声明式高亮查询（支持终端 ANSI 上色与视口行切片 JSON） |
| `auto-parser fold <target> [--folds <f.at>]` | Phase 1 (003) | 执行声明式代码折叠范围抽取（对齐 `editor.folding/v1`） |
| `auto-parser pack <pack-dir> -o <lang.apepkg>` | Phase 2 (004) | 一键打包符合 `ape.plugin/v2` 的桌面 AV + 浏览器 WASM `.apepkg` 语言插件 |

---

## 6. 与 APE 生态的协同关系

- **`auto-edit`**：通过 `auto-parser pack` 生成通用语言包，直接贡献 `editor.syntax/v2`（视口增量着色）、`editor.outline/v1`、`editor.folding/v1`，逐步取代静态编译的原生 Tree-sitter 语言包，并在桌面原生端与浏览器 Web Worker（`auto-ape-wasm`）跑同一份规则数据。
- **`auto-down` / `auto-scape`**：复用通用父子注入与轻量块语法解析能力，支持 Markdown/AutoDown 文档内多种代码围栏和内联领域块的准确高亮与大纲索引。

---

## 7. 质量与验证基准

每个 Phase 的核心验证门禁包括：
1. **配置反控真改解析结果**：更改语法 `.grammar.at` 中的关键字或 Pratt 优先级，在不重新编译 Rust 的前提下观测 `.apg` 输出的 CST 真正发生变化（排除“伪打包”）；
2. **双不变量门禁**：所有官方示范语法语料 100% 通过无损逐字节重建，所有增量编辑用例 100% 通过 Incremental == Fresh 对账；
3. **负控 fail-closed 覆盖**：左递归拒绝、非前进词法拒绝、`.apg` 1 字节翻转拒载、`LoadBudget` 越界拒绝。
