# auto-parser

> AutoStack 的声明式增量解析器生成器（类 Tree-sitter 工具链）：用 Atom Schema 描述任意语言，生成无损容错增量 CST、代码高亮、大纲、折叠与跨端（桌面 AV / 浏览器 WASM）APE 语言包。

## 定位与特点

- **通用多语言工具链**：与 Tree-sitter 一样面向任意编程语言/DSL/配置格式（JSON、TOML、SQL、Auto 等），不是仅服务单一 `.at` 源码的内部模块。
- **零 C 工具链 / 零原生 `.dll/.so` 分发**：使用静态 Atom 语法配置（`grammar-contract v1`）编译为紧凑二进制字节表（`.apg`）或 [APE](https://auto-stack) 语言包（`.apepkg`），天然兼容 Rust 原生运行时与浏览器 `wasm32`。
- **无损容错 + 增量解析**：完整保留源文字节、空白与注释 trivia、错误与缺失节点，并支持编辑后局部重扫/重解析（`incremental_lex` + `incremental_reparse`）。
- **分期演进、边界清晰**：
  - **Phase 1（当前规划）**：独立 CLI 工具（`check` / `compile` / `parse` / `outline` / `highlight` / `fold` / `test` / `bench`）与首批示范语言包；
  - **Phase 2**：`auto-parser pack` 一键导出 `.apepkg` 接入 AutoEdit / AutoDown，并产品化混排语言注入（泛化自 `PLAN-1058`）；
  - **Phase 3**：在 `auto-lang` v0.6 / ACE M2 HIR 稳定后接入声明式 `CST → HIR` 方言映射器。

## 仓库规划布局

```text
auto-parser/
├── docs/
│   ├── design/
│   │   ├── 01-architecture.md     # 总体架构、依赖拓扑、.apg 格式与 CLI/APE 契约
│   │   └── roadmap.md             # Phase 1–3 分期实施路线
│   └── plans/
│       ├── .next-id
│       ├── 001-workspace-core-and-cli-mvp.md
│       ├── 002-corpus-test-runner-and-starter-grammars.md
│       └── 003-highlight-and-fold-queries.md
├── crates/                        # （PLAN-001 起创建）
│   ├── auto-parser-core/          # .apg 编解码、CST 查询、Highlight/Fold、语料回归引擎
│   └── auto-parser-cli/           # `auto-parser` 命令行入口
└── grammars/                      # （PLAN-002 起建立）json / toml / sql 等官方示范语言包
```

## 文档导航

- [架构设计 (01-architecture.md)](docs/design/01-architecture.md)
- [分期路线图 (roadmap.md)](docs/design/roadmap.md)
- [AGENTS 工作流规范](AGENTS.md)
- Phase 1 计划：
  - [PLAN-001: 工作区骨架、`.apg` 容器与 CLI MVP](docs/plans/001-workspace-core-and-cli-mvp.md)
  - [PLAN-002: 语料回归测试运行器、`bench` 与首批三大示范语法](docs/plans/002-corpus-test-runner-and-starter-grammars.md)
  - [PLAN-003: 声明式高亮与折叠查询及编辑器扩展语义封板](docs/plans/003-highlight-and-fold-queries.md)
