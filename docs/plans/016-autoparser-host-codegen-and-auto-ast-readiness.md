---
plan_id: PLAN-016
status: drafting
feature_name: Phase 6A：auto-parser host-crate 生成器、Wave 1/diag-rules Schema、Stage A Auto AST 与 codegen-bundle 就绪
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 1
current_step: 0
total_steps: 6
depends_on: [PLAN-014]
---

# PLAN-016: Phase 6A — `auto-parser` `host-crate` 生成器、Wave 1/`diag-rules` Schema、Stage A Auto AST 与 `codegen-bundle` 就绪

> **架构设计**：[05-parallel-frontend-cutover-and-auto-bootstrap.md](../design/05-parallel-frontend-cutover-and-auto-bootstrap.md) §5

## 1. 目标

在**零侵入 `auto-lang` 主仓**的前提下，于 `auto-parser` 仓一次性补齐面向双轨并行替换（`PLAN-017`/`018`）与 Stage A AACE 前端生成（`PLAN-019`）的 4 项工具链能力：

1. 向后兼容地扩展 `dialect-schema`，增加 Wave 1 核心声明（`use-decl` / `type-alias` / `spec-decl` / `ext-decl` / `decl-attr`）与 `diag-rules` 声明式诊断表；
2. 扩展 `--lang rust` 新增 `--target host-crate --ast-crate <path> --emit-shadow-diff`，产出零 `auto-parser-*` 依赖的自包含宿主模块与严格 AST/四元组诊断对拍助手；
3. 扩展 `--lang auto` 新增 `--auto-mode ast`（保留 `wire-parity` 默认不变），产出构造真实 Auto `type` 结构体并在真实 `ace-av-core` AV VM 可直接执行的 `.at` 前端源码；
4. 新增 `auto-parser codegen-bundle --manifest <bundle.at> -o <out-dir> [--check] [--json]` 多模块原子生成与防篡改校验。

## 2. 验收标准（V-01..V-05）

- **V-01（`host-crate` 零依赖与 Shadow-Diff）**：生成的 `host_auto_mini.rs` 不含任何 `auto_parser_dialect` / `auto_parser_core` 引用；编译执行 `project_cst` 后与运行期 `project_cst_to_ast` 经 `compare_shadow_programs` 零差异通过；负控篡改 AST 字段与诊断四元组均被 `Err(ShadowDiffMismatch)` 精准检出。
- **V-02（Wave 1 声明与 `diag-rules` fail-closed 校验）**：真实 grammar+dialect 夹具下 `use-decl`/`type-alias`/`spec-decl`/`ext-decl`/`decl-attr`/`diag-rules` 编译通过并可由 `host-crate` 分类与产出精确四元组 `HostDiag`；未知规则、未知字段、重复诊断码、空消息负控全部在 `compile_dialect` 阶段拒绝。
- **V-03（Stage A `--lang auto --auto-mode ast` 真机 AV VM 验证）**：生成的 `.at` 定义真实 `type AutoSpan` / `type AutoDiag` / `type AutoProgramSummary`，经 `compile_auto_projector_entry` 在真实 `ace-av-core` AV VM 执行有效多函数输入与语法错误输入，与 Rust `compute_rust_wire_parity` 及四元组诊断 100% 对齐，负控变异检出差异。
- **V-04（`codegen-bundle` 确定性与 `--check` 防篡改）**：多模块清单（含 Rust `host-crate` 与 Auto `ast`）在两个含空格及中文字符路径的临时目录（含 `"测试 目录/plan 016"`）生成结果 0 字节差异；`--check` 通过，篡改任一字节后 `--check` 失败且不改动磁盘。
- **V-05（全量门禁与 Layer A 纯净度）**：`cargo check --offline -j 4 -p auto-parser-cli --no-default-features` 退出码 0 且 0 `auto-parser-*` 警告；`cargo test --offline -j 4 --workspace` 全绿且 0 `auto-parser-*` 警告；`Cargo.lock` 无非预期修改。

## 3. 任务清单（T-01..T-06）

- [ ] T-01 · 扩展 `crates/auto-parser-dialect/src/schema.rs`：Wave 1 声明与 `diag-rules` 及 fail-closed 校验（V-02）
- [ ] T-02 · 扩展 `crates/auto-parser-dialect/src/codegen.rs`：`CodegenOptions`、`--target host-crate`、`--ast-crate`、`--emit-shadow-diff` 与 hash 绑定（V-01, V-02）
- [ ] T-03 · 扩展 `crates/auto-parser-dialect/src/codegen.rs`：`--lang auto --auto-mode ast` 真实 Auto AST 结构体发射器与 AV VM 验证入口（V-03）
- [ ] T-04 · 实现 `codegen_bundle_from_manifest` 及 CLI `codegen` 新标志 / `codegen-bundle` 子命令（V-04）
- [ ] T-05 · 生成 `tests/generated/host_auto_mini.rs`，编写 `tests/plan016_host_codegen_and_auto_ast.rs`，跑通全工作区与 `--no-default-features` 验证（V-01..V-05）
- [ ] T-06 · 独立复审、`--ff-only` 合入 `main`、归档 `PLAN-016`、更新 `roadmap.md` 并经 `wt-guard.ps1` 清理 worktree（V-01..V-05）

## 4. 边界与风险

- `auto-lang` 主检出当前有其他会话在途改动，本计划仅在 `D:/autostack/.wt/parser-016/auto-lang` 创建只读 detached worktree 供 Cargo 路径解析，**零写入 `auto-lang`**。
- 若 `SourceProfile::Auto` 对嵌套结构体或跨函数返回结构体存在语法/lowering 限制，先查 `auto-mini` 与现有测试确认精确语法；必要时扁平化 `AutoDiag` 字段或上报规划模型。
- 严格保留 `PLAN-014` `WireParity` 模式与全部 89 个既有测试 100% 兼容。

## 5. 验证命令

```powershell
$env:RUSTC_WRAPPER=""
$env:CARGO_INCREMENTAL="0"
cargo check --offline -j 4 -p auto-parser-cli --no-default-features
cargo test --offline -j 4 --workspace
```

## 6. 复审记录

- 2026-12-19 · stage: new · PLAN-016 r1 · 规划落盘（`status: drafting`, `0/6`），未建 worktree、未改代码。
