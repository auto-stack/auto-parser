---
plan_id: PLAN-003
status: archived
feature_name: 声明式高亮与折叠查询及编辑器扩展语义封板
author: [Antigravity]
created_at: 2026-12-08
updated_at: 2026-12-08
plan_revision: 1
current_step: 5
total_steps: 5
depends_on: [PLAN-001, PLAN-002]
---

# PLAN-003: 声明式高亮与折叠查询及编辑器扩展语义封板

## 1. 目标

补齐与 Tree-sitter `highlights.scm` / `folds.scm` 对等、同时直接兼容 [APE](../../../auto-lang/docs/design/70-auto-plugin-engine.md) `editor.syntax/v2` 与 `editor.folding/v1` 的声明式查询层，彻底封板 `auto-parser` Phase 1 的工具与核心库边界，为 Phase 2 一键打包 `.apepkg` 铺平道路：

1. **声明式高亮 Schema（`highlights.at`）与执行器**：
   - 用静态 Atom 规则将 Token 名、CST 规则路径（`rule` / `rule > child`）或字段槽位（`@field`）映射到统一标准着色捕获类（`keyword`、`string`、`number`、`comment`、`type`、`function`、`property`、`operator`、`punctuation`、`constant`、`error`）；
   - 实现无正则回溯的线性高亮发射器，并支持**按行视口切片（`--lines start..end`）**，输出区间严格不越界、无重叠歧义（后声明或更具体路径优先级可控）。
2. **声明式折叠 Schema（`folds.at`）与执行器**：
   - 基于 CST 节点规则名与最小跨行数约束（`min_lines`、起止缩进/括号节点）提取结构化折叠区域（`FoldRange { start_line, end_line, kind }`），直接对齐 APE `editor.folding/v1` 语义。
3. **扩展 `.apg` 容器序列化与复用**：
   - 将编译验证后的高亮/折叠表写入 `.apg`（`APG1`）容器的可选段并纳入 `BLAKE3` 完整性保护，支持零 `.at` 查询源文件离线直接执行。
4. **CLI 命令交付与三大示范语法全覆盖**：
   - `auto-parser highlight <file> [--highlights <h.at> | --apg <p>] [--lines a..b] [--format ansi|json]`
   - `auto-parser fold <file> [--folds <f.at> | --apg <p>] [--json]`
   - 为 `grammars/{json,toml,sql}/` 补全 `highlights.at`、`folds.at` 与语料级查询断言。

## 2. 验收标准（V-01..V-05）

- **V-01（高亮/折叠静态校验负控）**：`highlights.at` / `folds.at` 引用不存在的规则名、Token 名或未知着色分类时，编译/检查期必须在加载前明确拒绝并指出节点路径。
- **V-02（视口增量切片与增量一致）**：对多行大文件执行 `--lines 50..120` 局部高亮与 `incremental_reparse` 局部编辑后的全量高亮比对，区间与分类严格一致且无截断错位。
- **V-03（`.apg` 携带查询端到端往返）**：`compile`（可选附带 `--highlights` / `--folds`）输出的 `.apg` 在脱离原始 `.at` 文件后可独立运行 `highlight` 与 `fold`，且 1 字节篡改被拒绝。
- **V-04（`json`/`toml`/`sql` 查询实测）**：三大语言的高亮（JSON 键 `property` vs 值 `string`/`number`；TOML `[section]` vs 键名 vs 注释；SQL 关键字 vs 标识符 vs 字面量）与代码折叠（多行对象/数组/表、`CREATE TABLE` 块、多行注释）均有测试断言覆盖。
- **V-05（Phase 1 → Phase 2 接口封板）**：输出稳定的 `HighlightSpan` / `FoldRegion` Rust API 供 Phase 2（`PLAN-004` APE `.apepkg` 打包器）直接消费，全仓离线 `cargo test` 全部 PASS。

## 3. 任务清单

- [x] T-01 在 `auto-parser-core` 定义 `HighlightQuery` / `HighlightProgram`（Atom 解析、与 `GrammarProgram` 名称校验、冲突消解与视口行过滤）
- [x] T-02 在 `auto-parser-core` 定义 `FoldQuery` / `FoldProgram` 及增量编辑后的折叠范围计算器，并将两类可选表接回 `.apg`（`APG1`）容器与 BLAKE3 验签
- [x] T-03 在 `auto-parser-cli` 实现 `highlight`（ANSI 终端高亮预览 / JSON）与 `fold` 命令，并将 `--highlights` / `--folds` 参数接入 `compile` / `check` / `test`
- [x] T-04 为 `grammars/json/`、`grammars/toml/`、`grammars/sql/` 编写 `highlights.at` 与 `folds.at` 及端到端回归测试（覆盖 V-01..V-05）
- [x] T-05 独立复审、合并归档并确认 Phase 1 全套文档与 Phase 2（`PLAN-004`）衔接无阻塞

## 4. 复审记录

- 2026-12-08 · stage: draft · PLAN-003 r1 · 随 `auto-parser` 建仓一并创建，待 `PLAN-002` 完成后启动。
- 2026-12-08 · stage: archived · commit `71f117c` · 独立复审、全量验证与 Phase 1 封板通过：
  - **工作区全量构建与静态检查**：`$env:RUSTC_WRAPPER=""` 下 `cargo build --workspace --offline -j 4` 与 `cargo check --workspace --all-targets --offline -j 4` 退出码 `0`，零警告。
  - **全仓测试**：`cargo test --workspace --offline -j 4` 退出码 `0`，**30/30 全部通过**：
    - `auto_parser_core` 单元测试 `15/15 passed`（含 `highlights_compile_roundtrip_and_negative_validation`、`highlights_viewport_and_incremental_match_full_doc`、`folds_compile_roundtrip_and_negative_validation`、`folds_extract_multiline_regions_and_match_after_edit`、`apg_roundtrip_is_deterministic_and_verified`）；
    - `plan001_cli_mvp` `5/5 passed`、`plan002_corpus_and_bench` `5/5 passed`、`plan003_queries_and_apg` `5/5 passed`（覆盖 V-01 负控定位、V-02 `--lines 50..120` 视口一致性与 `--edit` 增量等价、V-03 删源 `.apg` 离线独立 `highlight`/`fold` + BLAKE3 1 字节篡改拒载、V-04 三大语法查询断言、V-05 Phase 1 → Phase 2 Rust API 契约）。
  - **三大示范语法包**：`auto-parser test grammars/` 退出码 `0`，**3 pack(s), 16/16 passed**（`json` 6/6、`sql` 6/6、`toml` 4/4），全面覆盖 `=== highlights` 与 `=== folds`。
  - **隔离与文档**：`git -C auto-lang status -sb` 干净无改动；`README.md` 与 `docs/design/roadmap.md` 已同步封板 Phase 1。
