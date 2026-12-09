---
plan_id: PLAN-008
status: archived
feature_name: AutoEdit / AutoDown 真实宿主端到端联调与投影闭环
author: [Antigravity]
created_at: 2026-12-09
updated_at: 2026-12-09
plan_revision: 1
current_step: 4
total_steps: 4
depends_on: [PLAN-007]
---

# PLAN-008: AutoEdit / AutoDown 真实宿主端到端联调与投影闭环

## 1. 目标

把 `auto-parser pack-all`（[PLAN-007](007-hierarchical-outline-grammars-and-pack-all.md)）产出的真实 `.apepkg` 插件家族（覆盖 Schema v2 `pymini` / `sql` / `toml` / `json` / `yaml` / `tsmini` / `css` / `html` / `autodown` 与 `injections.at` / `outline.at`）接入真实产品宿主做端到端闭环验证：

1. **AutoDown（`D:/autostack/auto-down/jade-garden`）真实宿主接入**：
   - 升级 `jade-garden/back/server/src/ape.rs`，兼容 `ape.plugin/v2` 多贡献包（通过 `select_contribution` / `read_contribution_payload` 读取 `editor.outline`、`editor.syntax/v2` 与 `auto-parser` `.apg`/`injections` 扩展）；
   - 验证通过 `auto-parser pack grammars/autodown --host autodown` 安装后，真实 `/api/ape/status`、`/api/ape/outline/{path}` 返回完整多级大纲。
2. **AutoEdit（`auto-ui-runtime` CodeEditor）真实宿主联调**：
   - 将全套 9 门语言 `.apepkg` 接入 `auto_ape::PackageStore::for_host("autoedit")` 及 `auto-ui-runtime` CodeEditor 真实宿主路径；
   - 端到端验证 `code_editor_ape_state`、`code_editor_ape_syntax_viewport`、`code_editor_ape_folding` 与 `code_editor_ape_outline` 在真实源码与 `100KB+` 视口滚动、热更新切换下的表现。
3. **投影契约与大小写语义回补**：
   - 针对真实宿主联调中发现的投影边界（如 `outline.json` 多级层级、`syntax_v2.json` 对 SQL `ignore-case` 大小写关键字在视口高亮器的处理）完成上游/打包侧闭环修复。

## 2. 验收标准（V-01..V-03）

- **V-01**：`jade-garden` 真实宿主可通过 `PackageStore::for_host("autodown")` 加载 `auto-parser` 产出的 `ape.plugin/v2` `.apepkg` 并提供多级 `/api/ape/outline` 响应。
- **V-02**：`auto-ui-runtime` CodeEditor 对 `pymini` / `yaml` / `tsmini` / `html` / `sql` / `toml` / `json` 真实文件的 `ape_syntax_viewport`、`ape_folding`、`ape_outline` 全绿且支持热替换。
- **V-03**：真实宿主联调中发现的 `pack` 投影或 `ape.plugin/v2` 契约差距全部固化为自动化回归测试。

## 3. 任务清单

- [x] T-01 升级 `jade-garden/back/server/src/ape.rs` 支持 `ape.plugin/v2` 与 `auto-parser` 插件包加载
- [x] T-02 将 `pack-all` 全套语言包接入 `auto-ui-runtime` CodeEditor 宿主链路并跑通视口高亮/折叠/大纲验证
- [x] T-03 修复联调暴露的投影细节（如 SQL 大小写关键字视口规则与层级大纲映射），补全端到端回归测试并归档

## 4. 复审记录

- 2026-12-09 · stage: draft · PLAN-008 r1 · 规划为 `PLAN-007` 完成后的跨仓真实宿主 E2E 联调计划。
- 2026-12-09 · stage: executing · PLAN-008 r1 · 建立跨仓四 worktree 组（`auto-parser` / `auto-lang` / `auto-down` / `auto-ui`）启动实施。
- 2026-12-09 · stage: archived · 跨仓四端真实宿主 E2E 联调与独立复审全绿通过并合入各仓主分支：
  - `auto-lang` (`aec6ab52bc`)：`auto-ape` 新增 `ViewportSyntaxRulesWire::ignore_case` 与 `ExtensionRegistry::autodown_default` 的 `editor.syntax/v2` / `editor.folding/v1` 注册，`cargo test -p auto-ape --offline -j 4` **37/37** 通过；
  - `auto-parser` (`e39a1f8`)：`pack.rs` 闭合 `syntax_v2.json`（`ignore_case` + 非 trivia 行首不误判注释）、`folding.json`（`DelimitedString` + 缩进文法强制 `IndentBlock`）、`outline.json`（非 trivia `LineComment` 多级标题前缀投影及长度降序）并与 `plan008_real_host_e2e.rs` 在合入 `main` 后实测 `cargo test --workspace --offline -j 4` **55/55** 通过（21 单元测试 + `plan001`..`plan008` 34 集成测试）；
  - `auto-down` (`9bd7dfd`)：`jade-garden/back/server/src/ape.rs` 升级 `status()` 与 `outline()` 支持 `ape.plugin/v2` 多贡献与真实 `autodown.apepkg` 4 级标题响应，`cargo test ape --offline -j 4` **2/2** 通过；
  - `auto-ui` (`dfac6400`)：`auto-ui-runtime` CodeEditor 接入真实 `pack-all` 全套 9 门语言 `.apepkg`（含 SQL `ignore_case`、热升级、`pymini`/`yaml` 缩进折叠、`html` `<style>`/`<script>` 折叠、`100KB` 级别 JSON 视口切片与 `autodown`/`toml`/`tsmini`/`sql` 轮廓投影），`cargo test -p auto-ui-runtime --lib --features code-editor ui::code_editor::core::ape::tests --offline -j 4` **15/15** 通过。
