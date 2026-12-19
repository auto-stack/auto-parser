---
plan_id: PLAN-011
status: archived
feature_name: Phase 4A：可组合 Grammar Overlay、@slot 命名插槽与局部 contextual 合并
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 1
current_step: 6
total_steps: 6
depends_on: [PLAN-010]
---

# PLAN-011: Phase 4A — 可组合 Grammar Overlay、`@slot` 命名插槽与局部 `contextual` 合并

> **架构设计**：[04-overlay-dialect-v2-and-codegen.md](../design/04-overlay-dialect-v2-and-codegen.md) §2.1

## 1. 目标

解决当前 `auto-source.at` 单体 301 KB 文件依赖 `profiles` 硬裁剪、外部方言无法在不修改基语法源码的前提下叠加挂载的结构性痛点，同时严格守住 **Layer A（`auto-parser-core`）零 HIR/语义依赖** 红线：

1. 在 `auto-lang` 的 `ace-syntax-runtime` 与 `ace-syntax-grammar` 中引入 **Grammar Overlay** 与 **`@slot(...)` 命名插槽** 机制（向下兼容现有 `compile` 与 `compile_profile`）；
2. 支持方言语法包通过 `extends` 将新规则挂载到基语法插槽，并合并局部 `contextual` 上下文关键字表（沿用 `CtxNameSpec`，不污染基语法全局保留字）；
3. 实现确定性静态冲突校验（未知插槽、重复 token/rule、同槽歧义、跨层左递归与可空 repeat 一律 fail-closed 拒止）并计算组合后的确定性 `GrammarId`；
4. 在 `auto-parser-core` 与 `auto-parser-cli` 暴露 `--overlay` 能力及向后兼容的 `.apg`（`APG2`）封装，用 `mini-base` + 两个独立叠加方言（`mini-ui`、`mini-config`）验证零修改基语法的热插拔与双不变量。

非目标：不修改 `auto-lang/grammars/auto-source.at` 生产内容；不引入 HIR/类型检查/脱糖逻辑；不修改 `auto-parser-dialect`。

## 2. 架构与接口合同

### 2.1 语法配置表面（拟议合同，T-01 冻结细节）

- **基语法插槽声明**：在 `rules` 中声明具名开放插槽，例如 `slot(name: "top-item")` / `@slot(top-item)`（具体 Atom 拼写以 `auto-atom` 零修改可解析为准）。无 overlay 挂载时插槽为空集或按声明的默认 fallback 处理。
- **Overlay 语法声明**：
  ```atom
  grammar(name: "mini-ui", revision: 1, extends: "mini-base") {
      contextual(version: 1) {
          entry(name: "kw-node", spelling: "node", token: "ident", role: "node")
          entry(name: "kw-view", spelling: "view", token: "ident", role: "view")
      }
      extend(slot: "top-item") {
          node-decl { name(of: "kw-node") tok(ident, field: "name") "{" ... "}" }
      }
  }
  ```
- **上游 API（`auto-lang/crates/syntax-grammar`）**：
  - 新增 `compile_overlay(base_src: &str, overlays: &[&str]) -> Result<GrammarProgram, Vec<CompileDiag>>`（以及对应已解析文档入口，避免重复 parse）。
  - 既有 `compile`、`compile_profile`、`declared_profiles` 语义与产出字节保持 100% 不变。
- **身份与容器（`auto-parser-core`）**：
  - 组合 `GrammarProgram.identity` / `GrammarId` 基于合并后的 canonical bytes 与有序 `(base_hash, [overlay_hashes...])` 计算，换序或任一 overlay 改动 1 字节必然改变 `GrammarId`；
  - 保持现有 `APG1` 读取兼容；新增 `APG2`（`ContainerVersion = 2`）可选记录 `overlay_manifest`（基语法名/摘要 + 叠加层清单），1 字节篡改拒载。

### 2.2 冲突与校验矩阵

- 未知 `extends` 目标名不匹配 → fail-closed；
- 未知 `@slot` 名称 → fail-closed；
- 两个 overlay 或 overlay 与 base 声明同名 `token` / `rule`（未显式声明覆盖策略）→ fail-closed；
- 合并后引入跨层左递归、可空 repeat 或非前进 scanner → 沿用既有静态检查并定位到 `<overlay>/<rule-path>`；
- `contextual` 同名 `role` 冲突或引用未声明 token → fail-closed；普通变量位置仍将 `node`/`view` 视为普通标识符。

## 3. 验收标准（V-01..V-05）

- **V-01（向后兼容）**：`auto-lang` 既有 `ace-syntax` 全部测试（含 `auto-source.at` 全部 profile `GrammarId`）与 `auto-parser` 既有 9 门语言 `.apg`（`APG1`）字节与测试 100% 不变。
- **V-02（热插拔组合）**：`mini-base` + `mini-ui`、`mini-base` + `mini-config`、`mini-base` + 双 overlay 同时挂载均可编译为独立 `.apg`；`mini-base` 源文件零修改；普通表达式中 `let node = 1` 不受 `mini-ui` 上下文关键字污染。
- **V-03（静态 fail-closed）**：未知 slot、重复 token/rule、`extends` 不匹配、跨层左递归、同槽冲突、`APG2` 1 字节篡改均返回明确错误与诊断路径。
- **V-04（双不变量）**：全部 Overlay 示范语法语料 100% 通过无损逐字节重建（`--verify-lossless`）与多步增量编辑等价（`Incremental == Fresh`）。
- **V-05（边界洁净）**：`cargo test --offline -j 4 --workspace`（`auto-parser`）、`cargo check --offline -j 4 -p auto-parser-cli --no-default-features` 全绿，且 `auto-lang` 受影响固定组（`ace-syntax`）通过，零新增编译警告。

## 4. 任务清单（T-01..T-06）

- [x] **T-01**：在兄弟 worktree 组冻结 `extends` / `@slot` / `contextual` Atom 拼写、`compile_overlay` 签名、冲突规则与 `APG2` 头布局
- [x] **T-02**：在 `auto-lang/crates/syntax-runtime`（如需要）与 `crates/syntax-grammar` 实现 Overlay 合并、插槽展开、确定性 `GrammarId` 与全量静态校验
- [x] **T-03**：在 `auto-parser-core` 实现 `APG2` 编解码（保 `APG1` 兼容）与 `compile_grammar_with_overlays` 入口
- [x] **T-04**：在 `auto-parser-cli` 为 `check` / `compile` / `parse` 增加 `--overlay <path>`（可重复）支持，保持 `--no-default-features` 纯净
- [x] **T-05**：新增示范语料 `grammars/mini-base/`、`mini-ui/`、`mini-config/`（或等效测试夹具）与负控测试套件，跑通双不变量与冲突拒绝矩阵
- [x] **T-06**：执行双仓验证门禁、独立复审、按顺序合入 `auto-lang` 与 `auto-parser` 主干，归档并 `wt-guard` 清理 `.wt/parser-011/`

## 5. 依赖、跨仓边界与风险

- **前置依赖**：`PLAN-010`（已归档）。
- **跨仓布局**：需要兄弟 worktree 组 `D:/autostack/.wt/parser-011/{auto-parser, auto-lang}`（分支 `plan-011-dev`，严禁 junction/symlink）。
- **风险与缓解**：
  - *风险*：修改 `syntax-runtime::program` 可能变动 `PROGRAM_CODEC_VERSION` 从而影响 `auto-lang` 缓存键。
  - *缓解*：Overlay 尽量在 `syntax-grammar` 编译期完成展开并输出标准 `GrammarProgram`，避免不必要的 wire format 升版；若确需新字段，显式兼容旧版本解码并重跑 `ace-syntax` 与受影响消费者。

## 6. 复审记录

- 2026-12-19 · stage: new · PLAN-011 r1 · 规划草案落盘（`status: drafting`, `0/6`），未建 worktree、未修改任何代码。待用户确认后开工。
- 2026-12-19 · stage: review & archive · `status: archived`（`6/6`）：
  - **提交**：`auto-lang` `e305668a70`（rebase 至 `master` `4998286250` 并 `--ff-only` 合入；原分支提交 `f3e951ed5b`）；`auto-parser` `f9c0fc6`（`--ff-only` 合入 `main`）。
  - **关键交付**：
    - `ace-syntax-grammar`（`crates/syntax-grammar/src/lib.rs`, `tests/overlay.rs`）：冻结标准 Atom 语法 `slot: true` / `extends` / `extend(slot: ...)` 与 PLAN-979 `contextual` 合并（零 `auto-atom` / `PROGRAM_CODEC_VERSION` 修改）；支持空未挂载插槽裁剪、同槽前导符冲突检测、跨层左递归/可空重复路径归因（`<overlay>/rules.<name>`）。
    - `ace-syntax-runtime`（`crates/syntax-runtime/src/{edit,parse}/mod.rs`）：修复 `incremental_reparse` 在 `!p.ctx_names.is_empty()` 且无 line-text fallback 时未传入 `SnapshotTokenText` 的真实缺陷（11 行最小改动，零 wire-format 变更）。
    - `auto-parser-core`（`apg.rs`, `lib.rs`, `session.rs`）：新增向后兼容 `APG2`（`APG_CONTAINER_VERSION_V2=2`, `FLAG_HAS_OVERLAY`, `OVM1` `OverlayManifest`），无 overlay 时保持 `APG1` 字节不变；`ParserSession` 接入 `CtxTokenText`；保持 Layer A 零 HIR/语义依赖。
    - `auto-parser-cli`（`main.rs`, `tests/plan011_overlay.rs`）及 `overlays/{mini-base,mini-ui,mini-config,samples}`：暴露可重复 `--overlay <path>`；保留 `grammars/` 9 个生产包不变。
  - **验证门禁**：
    - `auto-lang`：`cargo t ace-syntax` **180/180 PASS**（含 `conformance` 60/60、`overlay` 5/5，触面零警告、零 `Cargo.lock` 漂移）。
    - `auto-parser`：`cargo check --offline -j 4 -p auto-parser-cli --no-default-features` **PASS**（`auto-parser-*` 零警告，1 条既有 `auto-ape` deprecated 警告）；`cargo test --offline -j 4 --workspace` **70/70 PASS**（CLI 40/40 含 `plan011_overlay` 4/4、`auto-parser-core` 22/22、`auto-parser-dialect` 8/8，零 `Cargo.lock` 漂移）。
  - **V-01..V-05 审计**：全部通过（无延后、无 workaround、无新增编译警告）。
