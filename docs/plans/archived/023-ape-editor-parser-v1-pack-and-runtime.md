---
plan_id: PLAN-023
status: archived
feature_name: Phase 9A：editor.parser/v1 增量 CST 插件打包契约与 AutoEdit 宿主直连
author: [Antigravity]
created_at: 2026-12-22
updated_at: 2026-12-22
plan_revision: 1
current_step: 5
total_steps: 5
depends_on: [PLAN-008]
paired_with: auto-lang/PLAN-1433
---

# PLAN-023: Phase 9A — `editor.parser/v1` 增量 CST 插件打包契约与 AutoEdit 宿主直连

> **架构设计**：[07-ape-editor-cst-and-lightweight-language-intelligence.md](../design/07-ape-editor-cst-and-lightweight-language-intelligence.md) · **配对计划**：`auto-lang` [PLAN-1433](../../../auto-lang/docs/plans/1433-ape-wave7a-editor-parser-cst.md)

## 1. 目标

打通 **APE Wave VII-A / Phase 9A**：
1. 在 `auto-parser-core` 的 `pack` 流水线中支持双轨发射：默认写入零权限 `editor.parser/v1` 贡献（`parser_manifest.json` + 完整 `grammar.apg` `APG1`/`APG2`，含 SHA-256 与 BLAKE3），并向后兼容保留 `editor.syntax/v2` / `editor.folding/v1` / `editor.outline/v1` 静态 JSON 投影；
2. 扩展 `inspect-pkg` 校验 `editor.parser/v1` 清单与内嵌 `grammar.apg` 完整性、ABI 与篡改拒收；
3. 严守 Layer A 零 HIR 污染边界（零 `ace-core` / `ace-lowering` / `auto-parser-dialect` 依赖）；
4. 协同 `auto-lang/PLAN-1433` 与 `auto-ui-runtime` CodeEditor 完成每缓冲区增量 `ParserSession` 端到端联调（高亮、混合注入、语法折叠、嵌套树状大纲、`ERROR`/`MISSING` 诊断、热更新与撤权回收）。

## 2. 验收标准（V-01..V-04）

- **V-01**：`auto-parser pack` 产出的 `.apepkg` 含合规 `editor.parser/v1`（`parser_manifest.json` + `grammar.apg`）及兼容 JSON 投影；`inspect-pkg` 能检出清单字段缺失、SHA-256/BLAKE3 不匹配与 ABI 错误。
- **V-02**：`auto-parser-core` 与 `auto-parser-cli --no-default-features` 保持零 HIR/dialect 依赖且编译零警告。
- **V-03**：`auto-ui-runtime` 加载真实 `.apepkg` 后通过增量 `ParserSession` 输出真 CST 视口高亮、混合注入、折叠、嵌套树状大纲与 `ERROR`/`MISSING` 诊断。
- **V-04**：热更新/撤销/卸载与无 `editor.parser/v1` 旧包回退全部通过，`cargo test --offline -j 4 --workspace` 全绿。

## 3. 任务清单

- [x] **T-01**：与 `auto-lang/PLAN-1433` 冻结 `parser_manifest.json` 字段与体积上限
- [x] **T-02**：扩展 `crates/auto-parser-core/src/pack.rs` 实现 `editor.parser/v1` 双轨发射与 `inspect-pkg` 校验
- [x] **T-03**：补齐负控与往返单测（篡改 `grammar.apg` / 错 ABI / 旧包兼容）
- [x] **T-04**：与 `auto-ui-runtime` 跑通跨仓增量 `ParserSession` / `INJ1` 端到端联调（`auto-edit` 真窗专项留待后续波次）
- [x] **T-05**：独立复审、合入 `main`、更新路线图并归档清理 worktree 组

## 4. 复审记录

- 2026-12-22 · stage: drafting · PLAN-023 r1 · 分配编号并立项，待确认后启动跨仓 worktree 组实施。
- 2026-12-22 · stage: review & archive · `auto-parser` `main` 已 fast-forward 合入 `1236a83`（配对 `auto-lang@82c84e35b1` / `auto-ui@e7b1f140f`）。验证结果：
  - **V-01**：`plan023_editor_parser_pack` PASS（`tsmini`/`pymini`/`json`/`html`/`autodown` 双轨发射、`inspect-pkg` 校验、篡改 `grammar.apg` 拒收、`autoedit` 准入与 `read_editor_parser_bundle`）。
  - **V-02**：`auto-parser-core` 23/23 PASS、`auto-parser-cli --no-default-features` check PASS（零 `ace-core`/`ace-lowering`/`auto-parser-dialect` 依赖，0 新增警告）。
  - **V-03**：`auto-ui-runtime` `ui::code_editor::core::ape::tests` **16/16 PASS**（0.72s，`ape_parser.rs` 0 警告；实测 `tsmini` 增量 `verify_eq_fresh`、嵌套大纲、折叠、`ERROR`/`MISSING` 诊断与 `autodown`+`json` `INJ1` 子语言高亮）。
  - **V-04**：`plan001..plan013` PASS、`plan014_codegen` 4/4 PASS（`RUST_MIN_STACK=16777216`）、`plan015_dialect_package` 4/4 PASS；`pymini` 旧包回退与卸载回收归零均通过。
