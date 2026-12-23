---
plan_id: PLAN-026
status: archived
feature_name: Phase 10：Wave VIII 语言包扩充（C++ / Java / Dockerfile / Markdown）与多语言代码围栏注入矩阵
author: [Antigravity]
created_at: 2026-12-23
updated_at: 2026-12-23
plan_revision: 1
current_step: 4
total_steps: 4
depends_on: [PLAN-025]
---

# PLAN-026: Phase 10 — Wave VIII 语言包生态扩充与 Markdown 多语言围栏注入矩阵

## 1. 目标

在 `auto-lang/PLAN-1436` 闭合 `D-1435-01` / `D-1435-02` 底座债务后，扩展 4 套主流语言 `.apepkg` 插件包（总计 20 套），并将 Markdown 代码围栏注入升级为覆盖全部主流语言的 `INJ1` 矩阵：
- `grammars/cpp/`（`.cpp`, `.cc`, `.cxx`, `.hpp`, `.hh`, `.hxx`）
- `grammars/java/`（`.java`）
- `grammars/dockerfile/`（`.dockerfile` 及 `auto-ui` 无后缀 `Dockerfile` / `Dockerfile.*` 匹配）
- `grammars/markdown/`（`.md`, `.markdown`，` ``` ` 与 `~~~` 双围栏 + 12+ 子语言别名矩阵）
- 同步更新 `grammars/autodown/`（别名矩阵对齐，后缀收窄为 `[".ad"]` 避免与 `markdown` `.md` 冲突）

## 2. 验收标准

- **V-01**：4 套新增语言包均包含完整 `grammar.at`/`highlights.at`/`folds.at`/`outline.at`/`symbols.at`/`pack.at`/`samples/*`/`corpus/basic.test`，通过无损解析、错误恢复、增量 `eq_fresh`（含 EOF 编辑）、层级大纲与 Tier A `SYM1` 跨文件导航。
- **V-02**：`markdown` 多语言围栏注入矩阵覆盖 12+ 子语言与全部常用别名，编辑单个围栏时复用未变更兄弟子树（`reused_children > 0`）。
- **V-03**：`pack-all` + `verify-dist` 全部 20/20 语言包通过（`auto-parser-cli --no-default-features` 保持 Layer A 纯净 0 警告）。
- **V-04**：`auto-ui` `ape::tests` 全绿（含 `Dockerfile` 无后缀匹配、`markdown` 多语言 `INJ1` 联调与卸载 GC 归零）。

## 3. 任务清单

- [x] **T-01**：编写 `cpp` / `java` / `dockerfile` / `markdown` 语言包并更新 `autodown`
- [x] **T-02**：更新 `plan007` 20 包目录并新增 `plan026_wave8_ecosystem_and_injection_matrix.rs`
- [x] **T-03**：`auto-ui` 补 `Dockerfile` basename 匹配与 `plan026` E2E 测试（并迁移 2 处 `.md` 旧用例为 `.ad`）
- [x] **T-04**：全量回归验证、独立复审、合入主分支、更新路线图并归档推送

## 4. 验证与复审记录

- 合并提交：`auto-parser` `47ece6e` → `a0ebfdc` (`main`)；`auto-ui` `e76c8b8e6` → `22d5f4143` (`master`)；前置 `auto-lang` `PLAN-1436` (`d51298ef65`) 与 EOF 检查点越界修复 (`17617e9745`)。
- `auto-parser-core`: **23/23 PASS**。
- `auto-parser-cli`: `plan005` 4/4、`plan007` 4/4（20/20 包）、`plan008` 2/2、`plan023` 1/1、`plan024` 3/3、`plan025` 3/3、`plan026` 3/3（13/13 围栏注入 + `reused_children >= 12` + 20/20 `pack-all`/`verify-dist`/单 `PackageStore` 零冲突 + 篡改负控）全绿。
- Layer A 纯净度：`cargo check -p auto-parser-cli --no-default-features --offline -j 4` PASS（`auto-parser-core`/`auto-parser-cli` 零警告）。
- `auto-ui`: `cargo test -p auto-ui-runtime --lib ape::tests --offline -j 4` **19/19 PASS**（含 `Dockerfile`/`Dockerfile.prod` 无后缀匹配、`markdown` 多语言 `INJ1` 联调与卸载 GC 归零）。
- 独立复审：已核 `cpp`/`java` `symbols.at` 不在容器节点上误置 `body`（保证方法/函数进入骨架），`dockerfile` 支持 `flag-name`/`stage-name`/`line-cont` 多行续行折叠，`markdown` 与 `autodown`（`.ad`）零后缀冲突，无残余临时改动。
