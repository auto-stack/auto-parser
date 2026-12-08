---
plan_id: PLAN-007
status: archived
feature_name: 层级化树状 Outline、主流示范语言库与多语言打包流水线
author: [Antigravity]
created_at: 2026-12-09
updated_at: 2026-12-09
plan_revision: 1
current_step: 5
total_steps: 5
depends_on: [PLAN-003, PLAN-004, PLAN-005, PLAN-006]
---

# PLAN-007: 层级化树状 Outline、主流示范语言库与多语言打包流水线

## 1. 目标

在 Phase 1–2（`PLAN-001` ～ `PLAN-006`）已建成 `grammar-schema/2`、`.apg`、`injections.at` 与 `.apepkg` 能力底座的基础上，聚焦 **编辑器深度查询能力**、**更多主流语言族验证** 与 **批量多语言发行流水线**（全部在 `auto-parser` 仓内闭环，不修改 `auto-lang`）：

1. **声明式层级化 `outline.at` 与 `OUT1` 树状大纲引擎**：
   - 新增 `outline.rs` 与 `.apg` 可选二进制段 `OUT1`（`FLAG_HAS_OUTLINE = 1 << 3`，向后兼容无 `outline.at` 的旧 `.apg`）；
   - 同时支持 **CST 嵌套自动建树**（`symbol`：类→方法→嵌套函数、YAML 嵌套键、HTML 标签树）与 **标题/节按级折叠**（`section`：`level-prefix: "#"`、`level-dots: true`）；
   - CLI `auto-parser outline --tree` 与语料运行器 `=== outline-tree`（含增量编辑前后大纲树等价断言）。
2. **新增主流示范语言包 & 非围栏式 HTML 混合注入**：
   - `grammars/yaml/`（基于 Schema v2 `indent` 缩进栈的 YAML 子集）；
   - `grammars/tsmini/`（TypeScript/JS 子集：`class` / `interface` / `function` / 方法，三级树状大纲）；
   - `grammars/css/` + `grammars/html/`（通过 `injections.at` 演示 `<style>` → CSS、`script` → JS/TS 非围栏式混合注入、联合高亮与大纲树）；
   - 为 `autodown` 与 `toml` 补充 `outline.at`（展示 `#`/`##`/`###` 与 `[a]`/`[a.b]` 节级折树）。
3. **多语言批量打包与发行校验流水线**：
   - 新增 `auto-parser pack-all <grammars_dir> -o <dist_dir>` 与 `auto-parser verify-dist <dist_dir|manifest.json>`，一键产出全部语言 `.apepkg` 与确定性 `manifest.json`（含 SHA-256、包 ID、后缀、签名与完整性校验），供 `PLAN-008` 真实宿主直接消费。

## 2. 验收标准（V-01..V-04）

- **V-01（层级 Outline & `.apg` `OUT1`）**：`outline.at` 编译/校验/编码为 `OUT1` 并随 `.apg` 确定性往返；支持 CST 祖先建树（3 层以上）与 `section` 级折树，`auto-parser outline --tree` 及语料 `=== outline-tree` 与增量编辑等价校验全绿，既有 `plan001`..`plan006` 全兼容。
- **V-02（新增示范语言包全覆盖）**：`yaml`、`tsmini`、`css`、`html` 全部通过 `auto-parser check` 与 `auto-parser test`（无损 CST、`=== outline-tree`、`=== highlights`、`=== folds`、`=== edit` 增量等价）。
- **V-03（HTML + CSS + JS/TS 混合注入）**：`grammars/html` 解析内含 `<style>` 与 `<script>` 的样本并通过 `injections.at` 联合解析/高亮，局部编辑父 HTML 后未变 `<style>`/`<script>` 子树获得 100% `Rc` 复用。
- **V-04（`pack-all` 与 `verify-dist` 流水线）**：`auto-parser pack-all grammars -o <dist>` 一键产出全套 9 门语言 `.apepkg` 及 `manifest.json`（可选 Ed25519 签名），`verify-dist` 与 `auto_ape::inspect_apepkg` 全绿且篡改 1 字节即被拦截。

## 3. 任务清单

- [x] T-01 新增 `outline.rs`（`outline.at` / `OUT1` / CST 嵌套 + `section` 折树）与 `.apg` `FLAG_HAS_OUTLINE`
- [x] T-02 扩展 `corpus.rs`（`=== outline-tree` + 增量等价）、`pack.rs`（`OUT1` 嵌入、`pack-all`、`verify-dist`）与 CLI 入口
- [x] T-03 新增 `grammars/{yaml,tsmini,css,html}` 示范语言包及 `autodown`/`toml` 的 `outline.at`
- [x] T-04 编写 `plan007_outline_grammars_and_dist.rs`，完成全量验证、独立复审与归档

## 4. 复审记录

- 2026-12-09 · stage: executing · PLAN-007 r1 · 承接 Phase 2 收口后的编辑器深度查询、多语言库与批打包需求立项，在独立 worktree (`plan-007-dev`) 启动实施。
- 2026-12-09 · stage: archived · commit: c4af83d · 独立复审与全量验证通过：
  - `cargo check --workspace --all-targets --offline -j 4`：`auto-parser-core` 与 `auto-parser-cli` 零警告（`auto-lang` 未做任何修改）；
  - `cargo test --workspace --offline -j 4`：53/53 全部通过（`auto-parser-core` 21 单元测试 + `plan001`..`plan007` 32 集成测试）；
  - `auto-parser test grammars`：9 套语言包（`autodown` / `css` / `html` / `json` / `pymini` / `sql` / `toml` / `tsmini` / `yaml`）28/28 用例全部通过；
  - `auto-parser pack-all grammars` + `verify-dist`：9 个 `.apepkg` + `manifest.json` (`auto-parser.dist/v1`) 全量签名/BLAKE3/SHA-256 校验通过，1 字节篡改被可靠拦截；`html` `<style>`/`<script>` 混合注入在父 HTML 局部编辑后达成 100% `Rc` 子树复用（`reused_children=2`, `reparsed_children=0`）。
