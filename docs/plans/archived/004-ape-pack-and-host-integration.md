---
plan_id: PLAN-004
status: archived
feature_name: auto-parser pack 与 APE .apepkg 语言插件打包及宿主接入
author: [Antigravity]
created_at: 2026-12-08
updated_at: 2026-12-08
plan_revision: 1
current_step: 5
total_steps: 5
depends_on: [PLAN-001, PLAN-002, PLAN-003]
---

# PLAN-004: `auto-parser pack` 与 APE `.apepkg` 语言插件打包及宿主接入

## 1. 目标

打通 `auto-parser` Phase 1 的 `.apg` / `highlights.at` / `folds.at` / `outline` 与 AutoStack 插件引擎（[auto-ape](../../../auto-lang/crates/auto-ape)）`ape.plugin/v2` 及 `.apepkg` 打包契约之间的端到端桥梁，支持语言包作者零手动写 JSON 清单、一条命令生成可被 `autoedit` / APE 宿主直接热插拔消费的签名 `.apepkg` 语言插件包：

1. **单向引入 `auto-ape` 契约依赖**：
   - 在工作区根目录与 `auto-parser-core` 引入兄弟仓单向路径依赖 `auto-ape = { path = "../auto-lang/crates/auto-ape" }`（严格零修改 `auto-lang`）。
2. **`pack.at` 元数据与零配置默认推导**：
   - 支持可选的 `pack.at` Atom 描述文件声明插件 `id`、`version`、`language`、`suffixes`、`host`、`host_api`、`publisher`；缺省时由 `grammar.name` 自动推导符合 `auto-ape` `valid_key`/`valid_suffix` 校验的安全默认值，并支持 CLI 参数覆盖。
3. **声明式语法到 APE `ape.plugin/v2` 原生资源投影**：
   - 自动将 `GrammarProgram` + `HighlightProgram` + `FoldProgram` 编译并投影为受 `auto-ape` 原生解析器严格验证的三项贡献资源：
     - `editor.syntax/v2`（`syntax_v2.json`，通过 `ViewportSyntaxRules::parse`）；
     - `editor.folding/v1`（`folding.json`，通过 `FoldingRules::parse`）；
     - `editor.outline/v1`（`outline.json`，通过 `OutlineRules::parse`）；
   - 默认同时将带全量 `BLAKE3` 与四重 ABI 校验的确定性 `grammar.apg` 嵌入 `.apepkg` 归档，并通过 `auto_ape::store::inspect_apepkg` 闭环复检（可选 Ed25519 `--sign-key` + `--publisher` 签名）。
4. **CLI 与三大示范包接入**：
   - 新增 `auto-parser pack <pack-dir> [-o <out.apepkg>] ... [--json]` 与 `auto-parser inspect-pkg <file.apepkg> [--json]`；
   - 为 `grammars/{json,toml,sql}/` 补齐 `pack.at`。

## 2. 验收标准（V-01..V-05）

- **V-01（示范包零参一键打包与逆向自检）**：`auto-parser pack grammars/{json,toml,sql}` 生成有效 `.apepkg`，可通过 `auto-parser inspect-pkg --json`、`auto_ape::store::inspect_apepkg` 与 `extract_apg_from_apepkg`（确认 `has_highlights` 与 `has_folds`）。
- **V-02（`autoedit` APE 宿主实装与大文件视口执行）**：通过真实 `PackageStore::for_host(&dir, "autoedit")` 与 `sideload_apepkg` 侧载三款 `.apepkg`，读取各自 `syntax_v2.json` / `folding.json` / `outline.json` 并运行 `ViewportSyntaxRules::highlight_viewport`（含 `100KB+` 合成 SQL 视口分页与跨行 `carry_state`）、`FoldingRules::fold` + `validate_folding_response`、`OutlineRules::outline` + `validate_outline`。
- **V-03（篡改拒绝与 Ed25519 `ape.sig/v2` 签名）**：翻转 `.apepkg` 内任意 1 字节必须被 `inspect-pkg` 与 `auto_ape` 拒绝；使用临时 `KeyPairFile` 执行 `--sign-key` + `--publisher` 后可产出已签名且校验通过的 `.apepkg`。
- **V-04（免重编 Rust 热重载升级）**：修改 `.at` 语法与高亮规则（如 SQL 新增关键字 `FETCH`）重打包新版本后覆盖安装进 `PackageStore`，宿主 `ViewportSyntaxRules` 即时识别新关键字。
- **V-05（可选参数与负控）**：验证 `--no-apg` 不打包 `grammar.apg`、非法 `--id` 在入库前非零拒绝；全仓离线 `cargo test` 零警告 100% 通过。

## 3. 任务清单

- [x] T-01 引入 `auto-ape` 单向兄弟仓路径依赖并验证离线编译
- [x] T-02 在 `auto-parser-core` 实现 `pack.rs`（`pack.at` 解析、`syntax_v2`/`folding`/`outline` 投影、`pack_apepkg` + `grammar.apg` 嵌入 + `sign_apepkg` + `inspect_apepkg_file`）
- [x] T-03 在 `auto-parser-cli` 接入 `pack` 与 `inspect-pkg` 子命令，为 `grammars/{json,toml,sql}/` 添加 `pack.at`
- [x] T-04 编写 `plan004_ape_pack.rs` 端到端宿主集成测试覆盖 `V-01..V-05`
- [x] T-05 独立复审、合并归档、推送远端并清理 worktree

## 4. 复审记录

- 2026-12-08 · stage: executing · PLAN-004 r1 · 随 Phase 2 启动正式立项实施。
- 2026-12-08 · stage: archived · PLAN-004 r1 · 独立复审与全量验证通过（合并提交 `360c0dd`）：
  - `cargo build --workspace --offline -j 4`、`cargo check --workspace --all-targets --offline -j 4` 全部退出 `0`，`auto-parser-core` / `auto-parser-cli` 零编译器警告；
  - `cargo test --workspace --offline -j 4` 37 项测试全部通过（`auto-parser-core` 17 项单元测试 + `plan001_cli_mvp` 5 项 + `plan002_corpus_and_bench` 5 项 + `plan003_queries_and_apg` 5 项 + `plan004_ape_pack` 5 项），验证 `PackageStore::for_host` / `sideload_apepkg` / `Command::Update` 热重载升级 / `TrustConfig::add_publisher_key` Ed25519 签名验证 / 1-byte 篡改拒绝 / 100KB+ `ViewportSyntaxRules` 视口切片连续性与 `FoldingRules` / `OutlineRules`；
  - `auto-parser test grammars` 3 个语言包共计 16/16 条语料测试全部通过；
  - `D:\autostack\.wt\parser-004\auto-lang` 工作区确认零改动（clean）。
