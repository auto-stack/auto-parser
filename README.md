# auto-parser

> AutoStack 的声明式增量解析器生成器（类 Tree-sitter 工具链）：用 Atom Schema 描述任意语言，生成无损容错增量 CST、代码高亮、大纲、折叠与跨端（桌面 AV / 浏览器 WASM）APE 语言包。

## 定位与特点

- **通用多语言工具链**：与 Tree-sitter 一样面向任意编程语言/DSL/配置格式（JSON、TOML、SQL、Auto 等），不是仅服务单一 `.at` 源码的内部模块。
- **零 C 工具链 / 零原生 `.dll/.so` 分发**：使用静态 Atom 语法配置（`grammar-contract v1`）编译为紧凑二进制字节表（`.apg`）或 [APE](https://auto-stack) 语言包（`.apepkg`），天然兼容 Rust 原生运行时与浏览器 `wasm32`。
- **无损容错 + 增量解析**：完整保留源文字节、空白与注释 trivia、错误与缺失节点，并支持编辑后局部重扫/重解析（`incremental_lex` + `incremental_reparse`）。
- **分期演进、边界清晰**：
  - **Phase 1（已完成）**：独立 CLI 工具（`init` / `check` / `compile` / `parse` / `outline` / `test` / `bench` / `highlight` / `fold`）、`.apg`（`APG1` + `HLQ1` + `FLD1` + `BLAKE3`）二进制容器与 `json` / `toml` / `sql` 三大示范语言包；
  - **Phase 2（已完成）**：`auto-parser pack` + `inspect-pkg`（PLAN-004 已交付）、声明式通用父子语言注入引擎与 AutoDown 示范包（PLAN-005 已交付：`injections.at` / `INJ1` / `InjectionSession` `Rc` 子树复用 / `--inject` & `--inject-dir` 联合 parse & highlight）、Schema v2 表达力扩展（PLAN-006 已交付：`ignore-case` / `delim` 多字符字符串 / 容器 `@reuse` / 确定性缩进栈与 `pymini` 示范语言包）、以及**Phase 2.5（PLAN-007 已交付）**：声明式层级 `outline.at`（`OUT1` / `--tree` / CST 与章节分级折叠）、`yaml` / `tsmini` / `css` / `html`（`<style>`/`<script>` 混合注入）示范语言包，与 `pack-all` / `verify-dist` 批量发行流水线；
  - **Phase 3**：在 `auto-lang` v0.6 / ACE M2 HIR 稳定后接入声明式 `CST → HIR` 方言映射器。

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

## 仓库布局

```text
auto-parser/
├── docs/
│   ├── design/
│   │   ├── 01-architecture.md               # 总体架构、依赖拓扑、.apg/.inj 格式与 CLI/APE 契约
│   │   ├── 02-grammar-contract-v1-audit.md  # 三大示范语法实测基准与 Phase 2 扩展审计
│   │   └── roadmap.md                       # Phase 1–3 分期实施路线
│   └── plans/archived/                      # 已归档计划 (PLAN-001 ~ PLAN-007)
├── crates/
│   ├── auto-parser-core/                    # .apg/.hlq/.fld/.inj/.out 编解码、CST 查询、Highlight/Fold/Outline/Injection、APE pack/pack-all/verify-dist、语料回归、Benchmark
│   └── auto-parser-cli/                     # `auto-parser` 命令行入口
└── grammars/                                # autodown / css / html / json / pymini / sql / toml / tsmini / yaml 9 套示范语言包
```

## 文档导航

- [架构设计 (01-architecture.md)](docs/design/01-architecture.md)
- [`grammar-contract v1` 边界审计 (02-grammar-contract-v1-audit.md)](docs/design/02-grammar-contract-v1-audit.md)
- [分期路线图 (roadmap.md)](docs/design/roadmap.md)
- [AGENTS 工作流规范](AGENTS.md)
- Phase 1 已归档计划：
  - [PLAN-001: 工作区骨架、`.apg` 容器与 CLI MVP](docs/plans/archived/001-workspace-core-and-cli-mvp.md)
  - [PLAN-002: 语料回归测试运行器、`bench` 与首批三大示范语法](docs/plans/archived/002-corpus-test-runner-and-starter-grammars.md)
  - [PLAN-003: 声明式高亮与折叠查询及编辑器扩展语义封板](docs/plans/archived/003-highlight-and-fold-queries.md)
- Phase 2 计划：
  - [PLAN-004: `auto-parser pack` 与 APE `.apepkg` 语言插件打包及宿主接入（已归档）](docs/plans/archived/004-ape-pack-and-host-integration.md)
  - [PLAN-005: 通用父子语言注入引擎（泛化 `PLAN-1058`，已归档）](docs/plans/archived/005-multi-language-injection-engine.md)
  - [PLAN-006: Schema 表达力扩展与上游运行时边界消化（已归档）](docs/plans/archived/006-schema-expressiveness-extensions.md)
  - [PLAN-007: 层级化 `outline.at`、主流语言包（`yaml`/`tsmini`/`css`/`html` 混合注入）与 `pack-all` 发行流水线（已归档）](docs/plans/archived/007-hierarchical-outline-grammars-and-pack-all.md)
