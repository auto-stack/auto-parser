---
plan_id: PLAN-020
status: archived
feature_name: Phase 8A：面向 AACE 的 AOT 纯 Auto 前端代码生成器（--target aace-frontend）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 6
total_steps: 6
depends_on: [PLAN-019]
---

# PLAN-020: Phase 8A — 面向 AACE 的 AOT 纯 Auto 前端代码生成器（`--target aace-frontend`）

> **架构设计**：[06-aace-generated-auto-frontend.md](../design/06-aace-generated-auto-frontend.md) §3、§5
> **里程碑定位**：`auto-lang` v0.6 **M4 前置**（纯 `auto-parser` 仓实现，只读对接 `auto-lang/grammars/`，**零侵入 `auto-lang` 主线**，可在 M3/M3.5 收尾期立即启动）。

## 1. 目标

在 `auto-parser` 中实现 `--target aace-frontend` AOT 纯 Auto 代码生成器，直接从 `grammar-schema/2`（`PROGRAM_CODEC_VERSION_V2 = 6`，涵盖 Scanner v3 / Parser v4）与组合 Overlays 产出可直接驱动 `aac/semantics/semantic_tree.at` 的 4 个生成式 `.at` 模块与 1 个极薄固定运行底座，彻底消除运行期 390 KB hex 解码、扫描桶排序、`FIRST`/`NULLABLE` 迭代计算及通用字节码解释开销：

- `aace_gen_kinds.at`：编译期静态整型 `KIND_*` / `FIELD_*` / `TOK_*` / `OVERLAY_*` / `DOMAIN_*` 常量、双向名表与分半派发快速查询（兼容 `ast_kind_*` / `field_name_*` / `find_ast_kind` / `n_rules` / `rule_kind` / `rule_name`）；
- `aace_gen_lexer.at`：AOT 首字节分派 + 多模式扫描器（支持 `Literal`、`LiteralIgnoreCase`、`Charset`、`LineComment`、`BlockComment`、`LineText` 碰撞槽、`StringLit`、`DelimitedString`、`INDENT`/`DEDENT` 缩进栈与无损 trivia）；
- `aace_gen_parser.at`：预计算 `FIRST`/`NULLABLE` 位图后的特化规则状态机（显式工作栈，无原生递归，支持 ordered-choice、配置驱动 Pratt、`@reuse` 容器复用、声明级错误恢复与增量嫁接钩子）；
- `aace_gen_ast.at`：无损 CST → 10 列扁平 `source_ast` 投影（`parent/field/kind/flags/start/end/source/origin/expected/decl`）+ `DomainRow`/Overlay 侧表 + `semantic_tree.at` ~20 函数门面适配；
- `aace_frontend_rt.at`：极薄固定运行底座（`paged.at` 分页 arena 辅助、增量重扫/嫁接辅助、`LineIndex` UTF-8/UTF-16 位置、f-string 规格化与可选动态 `.apg` 回落钩子）。

## 2. 边界与约束

- **零侵入 `auto-lang`**：实施期间仅以只读方式读取兄弟检出 `../auto-lang/grammars/auto-source.at` 与 `../auto-lang/grammars/overlays/{auto-file-mode,auto-config,auto-age,auto-ui-component}.at`。
- **不膨胀为 `project.rs`**：严格止步于无损 CST + 10 列扁平 AST + `DomainRow`/Overlay 侧表 + 语法/结构诊断；绝不掺入绑定、类型检查、单态化或脱糖。
- **AACE / AV 硬约束**：分页 arena 严守 `MAX_LIST_ELEMS = 65,536`（支持 512 KiB 源码）、显式工作栈零原生递归、单函数分片确保 `verify_abc` `analysis_bytes <= 16,777,216 B`、纯 LF 行尾、零保留字冲突、零 Rust 运行时依赖。

## 3. 验收标准（V-01..V-06）

- **V-01（确定性生成与契约对齐）**：`auto-parser codegen --target aace-frontend` 对 `auto-source.at` + 4 个 Overlay 连续生成两次字节完全一致（纯 LF、零绝对路径、零保留字冲突），导出签名覆盖 `aac/semantics/semantic_tree.at` 全部 ~20 个依赖函数。
- **V-02（AV 编译与 16 MiB 验证墙门禁）**：4 个生成模块 + `aace_frontend_rt.at` 经真实 ACE → AV 编译并通过 `verify_abc`，记录最大单函数 `analysis_bytes`，确认严格低于 `16,777,216 B` 上限。
- **V-03（Codec v6 全特性在纯 Auto 侧实跑）**：在 `auto-parser/grammars/` 示范语言包（至少覆盖 `sql` 大小写无关关键字、`toml`/`pymini` 多行定界串与 `INDENT`/`DEDENT` 缩进栈、`json` 大文件 `@reuse`）上，生成前端 AV 实跑结果与 Rust `ace-syntax-runtime` 逐字节一致。
- **V-04（`auto-source` + 4 个 Overlay 0-Diff 对账）**：在普通 Auto、`auto-file-mode`、`auto-config`（AutoOS `pac.at`）、`auto-age`（AGE）、`auto-ui-component`（AutoUI）正例与语法错误恢复样例上，生成版 Auto 前端与 Rust 参考的 CST/10 列 AST/诊断跨度及无损重建 100% 0-Diff。
- **V-05（增量编辑等价）**：100 步模拟编辑序列（插入/删除/换行/错配恢复/撤销）中，生成版前端增量路径与全新解析逐字节一致，且未触及声明正确触发复用。
- **V-06（负控与回归）**：篡改生成输入 1 字节即改变产物 SHA-256；非法语法/截断 `.apg` 钩子受控拒绝；`auto-parser` 全工作区现有测试全绿且零新增编译警告。

## 4. 任务清单（T-01..T-06）

- [x] T-01 · 冻结 `aace-frontend` 输出契约（对齐 `aac/semantics/semantic_tree.at` 全部 28 行下游依赖、`aace_frontend_rt.at` 极薄底座接口与单函数分片预算）。
- [x] T-02 · 实现 `aace_gen_kinds.at` 与 `aace_gen_lexer.at` 代码发射（完整支持 Scanner v3：`LiteralIgnoreCase`、`DelimitedString`、`LineText` 碰撞槽、`INDENT`/`DEDENT` 缩进栈）。
- [x] T-03 · 实现 `aace_gen_parser.at` 代码发射（预计算 `FIRST`/`NULLABLE` 位图、显式工作栈、配置驱动 Pratt、`@reuse`、声明级错误恢复与增量嫁接钩子）。
- [x] T-04 · 实现 `aace_gen_ast.at` 发射与极薄底座 `aace_frontend_rt.at`（10 列扁平 AST、`DomainRow`/Overlay 侧表、512 KiB 分页准入、CLI `--target aace-frontend` 接线）。
- [x] T-05 · 完成 V-01..V-06 实跑验证（AV `verify_abc`、Codec v6 多语言、`auto-source` + 4 个 Overlay 0-Diff、100 步增量序列与负控）。
- [x] T-06 · 独立复审、记录验证摘要与最大 `analysis_bytes`、更新文档并归档 `PLAN-020`（清理 worktree 与 `plan-artifacts/parser-plan-020/`）。

## 5. 复审记录

- 2026-12-20 · stage: new · PLAN-020 r1 · 规划草案落盘（`status: drafting`, `0/6`），基准见 `docs/design/06-aace-generated-auto-frontend.md`。尚未启动实施。
- 2026-12-20 · stage: review & archive · PLAN-020 r1 · 独立复审通过（`6/6`, `status: archived`），已以 `--ff-only` 合入 `auto-parser` `main` @ `eeb5acd`（`crates/auto-parser-dialect/src/aace_codegen.rs`, `crates/auto-parser-dialect/src/lib.rs`, `crates/auto-parser-cli/src/dialect_cmd.rs`, `crates/auto-parser-dialect/tests/plan020_aace_aot_frontend.rs`）：
  - **环境与边界**：`Windows x86_64-pc-windows-msvc`；只读对照兄弟检出 `auto-lang` @ `0f7dfb336c`（零修改）；`Cargo.lock` 保持零改动（恢复了上游路径依赖附带的 1 行 `rustix`）；扫描新文件无 `dbg_`/`TODO`/`FIXME`/`HACK`/`placeholder`/`unimplemented!`/`todo!`/`eprintln!`；`git diff --check` 零输出。
  - **V-01（确定性生成与契约对齐）**：PASS。5 档 profile 连续两次生成字节完全一致（纯 LF、零绝对路径、零保留字冲突、零 `use std.*`），导出 32 个门面签名覆盖 `aac/semantics/semantic_tree.at`：`scalar` `244,001 B` / `source_hash=999d289a189dc36a`、`auto` `539,912 B` / `7da84460e09afc02`、`config-document` `301,289 B` / `f1462ada3334138b`、`age-h0` `267,456 B` / `b1207d1c885c4f55`、`age-component` `494,308 B` / `506a358d9d3c7cbb`。CLI `auto-parser codegen --grammar ../auto-lang/grammars/auto-source.at --profile scalar --target aace-frontend -o .../cli-scalar --json` 退出码 `0`（5 文件，`244,001 B`，`codec_version=6`，`checked=false`）；`--check --json` 退出码 `0`（`checked=true`）；翻转 `aace_gen_kinds.at` 1 字节后 `--check --json` 退出码 `1` 并报 `aace.codegen.drift` 拒收。
  - **V-02（AV 编译与 16 MiB 验证墙门禁）**：PASS。全部静态词法/语法表改为纯 AOT 二分查找函数（零运行期表 `List` 分配、位打包元信息、每叶 ≤ 16 分支）并将 `aace_frontend_rt.at` 分页粒度设为 `PAGE_ELEMS = 256`（消除 `deep_size_capped` / `check_container_cycle` AV 计步开销），9 套语法/Overlay 全部通过真实 ACE → MIR → `verify_mir` → `encode_abc` → `decode_abc` → `verify_abc`，最大单函数 `analysis_bytes = 1,755,104 B`（仅占 `16,777,216 B` 上限的 10.4%）。
  - **V-03（Codec v6 多语言实跑 0-Diff）**：PASS。`sql`（`abc=563,531 B`, `blocks=5,493`）、`toml`（`abc=468,187 B`, `blocks=4,066`）、`pymini`（`abc=532,479 B`, `blocks=5,029`）、`json`（`abc=442,122 B`, `blocks=3,667`）全部与 Rust `ace-syntax-runtime` 逐字节一致。
  - **V-04（`auto-source` + 4 个 Overlay 0-Diff）**：PASS。`scalar`（含缺 `}` 恢复，`abc=667,906 B`, `blocks=7,034`）、`auto` + `auto-file-mode`（含 `#[script]` 与 `#![script]` 错误恢复，`abc=1,382,487 B`, `blocks=17,317`）、`config-document` + `auto-config`（`abc=814,948 B`, `blocks=9,174`）、`age-h0` + `auto-age`（`abc=736,164 B`, `blocks=8,060`）、`age-component` + `auto-ui-component`（`abc=1,293,661 B`, `blocks=15,839`）全部与 Rust 参考 100% 0-Diff（CST、诊断、错误恢复、无损重建及 AGE/AutoUI 非空 `DOMAINS`）。
  - **V-05（100 步增量编辑等价）**：PASS（`--release` 同码实跑 `634.47s`，含 `inc_collect_reuse_cands` 中 `let origin = s` 修正）：`scalar` `100/100 MATCH, total_reused_decls=100`；`json @reuse` `100/100 MATCH, total_reused_containers=600`。
  - **V-06（负控、APG1/APG2 与全工作区回归）**：PASS。`v06_negative_controls_and_apg_header_validation` 通过（1 字节篡改、APG1/APG2 合法头与截断/坏 magic/坏版本/坏 flags 全拒收）；`cargo test --workspace --offline -j 4 -- --skip v05_incremental_100_step_edit_sequences_and_reuse` 全绿（`auto-parser-cli` 58 passed、`auto-parser-core` 23 passed、`auto-parser-dialect` 27 passed / 1 filtered `v05` → 合计 108 passed, 0 failed, 0 ignored；叠加 `--release` `v05` 为 109/109）；Layer A 纯净边界检查 `cargo check -p auto-parser-cli --no-default-features --offline -j 4` 退出码 `0`；`auto-parser-core`、`auto-parser-dialect`、`auto-parser-cli` 零新增编译警告（仅上游 `../auto-lang/crates/*` 存量警告）。
  - **收尾清理**：按 `AGENTS.md` 执行 `cargo clean` 与 `wt-guard.ps1`（两仓均输出 `clean`），随后移除 `D:/autostack/.wt/parser-020/{auto-parser,auto-lang}`、删除分支 `plan-020-dev` 及临时目录 `D:/autostack/plan-artifacts/parser-plan-020/`。
