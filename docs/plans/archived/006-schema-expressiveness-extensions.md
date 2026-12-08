---
plan_id: PLAN-006
status: archived
feature_name: Schema 表达力扩展与上游运行时边界消化
author: [Antigravity]
created_at: 2026-12-08
updated_at: 2026-12-09
plan_revision: 1
current_step: 5
total_steps: 5
depends_on: [PLAN-002, PLAN-003]
---

# PLAN-006: Schema 表达力扩展与上游运行时边界消化

## 1. 目标

直接承接 [02-grammar-contract-v1-audit.md](../design/02-grammar-contract-v1-audit.md) 中实测记录的 8 项限制，通过可控的协同计划推进 `grammar-contract v2` 与上游 `ace-syntax-{grammar,runtime}` 扩展，使 `auto-parser` 能干净表达更多真实语言族：

1. **词法模式与字面量扩展（P0）**：
   - 大小写不敏感关键字匹配（如 SQL `select` / `SELECT` 混写）；
   - 多字符定界/多行原始字符串（TOML `"""..."""` / `'''...'''`、SQL `$$...$$`）；
   - 评估并修复 `ace-syntax-runtime::parse` 中 `finish()` 纯 trivia 尾部报错及 `recover`/`list-nl` 下 `self.pending` 排空问题。
2. **大文档容器局部增量复用（P1）**：
   - 在独立 `auto-lang` 协同计划或受控边界层引入容器元素级 `@reuse` / 局部嫁接点，解决单根文档（如 100KB+ JSON 对象）局部改写零子树复用问题。
3. **缩进敏感语言模式（P2）**：
   - 设计确定性的 `INDENT` / `DEDENT` / `NEWLINE` 缩进栈 Scanner 钩子，并用最小 Python/YAML 示范语言包验证无损还原与增量等价。

## 2. 验收标准（V-01..V-04）

- **V-01**：`grammars/sql` 支持大小写混写关键字；`grammars/toml` 支持 `"""` 多行字符串，且既有 `16+` 语料全部保持兼容。
- **V-02**：`100KB+` 单根 JSON 局部编辑获得可观测非零子树复用（且 `--verify-lossless` 与 Incremental == Fresh 通过）。
- **V-03**：新增缩进敏感示范包（`python` 子集或 `yaml` 子集）通过 `auto-parser test` 全量无损与增量编辑校验。
- **V-04**：所有 Phase 1–2 `.apg` 版本兼容检查严格拦截不兼容旧运行时版本。

## 3. 任务清单

- [x] T-01 协同上游制定 `grammar-schema/2` 与 `scanner/3` 版本迁移方案
- [x] T-02 落地大小写折叠字面量、多字符字符串定界与 `self.pending` 无损修复
- [x] T-03 落地容器级局部 `@reuse` 边界并在 `grammars/json/` 实测复用提升
- [x] T-04 落地缩进栈钩子与新增示范语法包，独立复审并归档

## 4. 复审记录

- 2026-12-08 · stage: draft · PLAN-006 r1 · 基于 `PLAN-002` 审计报告随 Phase 2 启动创建，待 `PLAN-005` 完成后评估协同实施。
- 2026-12-09 · stage: executing · PLAN-006 r1 · `PLAN-005` 已完成归档，启动跨仓协同（`auto-lang` `plan-1310-dev` + `auto-parser` `plan-006-dev`）。
- 2026-12-09 · stage: archived · PLAN-006 完成并独立复审通过：
  - 上游 `auto-lang` (`experimental/ace/crates/syntax-{runtime,grammar,artifacts}/`, commit `19cd7fb9e0`)：实现 `grammar-schema/2` (`scanner/3`, `parser/4`) 双版本 codec（v1 保持 codec v5 零回归，v2 使用 codec v6）、`LiteralIgnoreCase`、`DelimitedString`、`IndentSpec` 确定性缩进栈（`INDENT`/`DEDENT`/空白与注释行降级）、容器元素级 `RuleSpec.reuse` + `ReuseUnit` POD 平移拷贝及 `parse/mod.rs::finish()` `self.pending` 排空与 `tail_error` 诊断修复；`cargo test --offline -p ace-syntax-runtime -p ace-syntax-grammar -p ace-syntax-artifacts` 全绿（`60 + 48 + 32 + 7 = 147` passed, `0` failed，新增测试零告警）。
  - 下游 `auto-parser` (commit `a1eb17b`)：`apg.rs`（`AbiVersions::v1/v2/for_program` 与强 ABI 版本门禁）、`pack.rs`、`grammars/sql`（大小写不敏感关键字 + `$$...$$`）、`grammars/toml`（`"""..."""` / `'''...'''`）、`grammars/json`（`pair`/`comma-pair`/`comma-elem` `reuse: true`，100KB+ 单根编辑实现 `>=80%` 子树复用且 Incremental == Fresh）、新增 `grammars/pymini/` 缩进敏感示范包与 `plan006_schema_extensions.rs` (`p006_v01`..`p006_v04`)；`cargo test --workspace --offline`（47 passed, 0 failed）与 `auto-parser.exe test grammars`（5 packs, 22 total, 22 passed, 0 failed）全绿。
