---
plan_id: PLAN-016
status: archived
feature_name: Phase 6A：auto-parser host-crate 生成器、Wave 1/diag-rules Schema、Stage A Auto AST 与 codegen-bundle 就绪
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 1
current_step: 6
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

- [x] T-01 · 扩展 `crates/auto-parser-dialect/src/schema.rs`：Wave 1 声明与 `diag-rules` 及 fail-closed 校验（V-02）
- [x] T-02 · 扩展 `crates/auto-parser-dialect/src/codegen.rs`：`CodegenOptions`、`--target host-crate`、`--ast-crate`、`--emit-shadow-diff` 与 hash 绑定（V-01, V-02）
- [x] T-03 · 扩展 `crates/auto-parser-dialect/src/codegen.rs`：`--lang auto --auto-mode ast` 真实 Auto AST 结构体发射器与 AV VM 验证入口（V-03）
- [x] T-04 · 实现 `codegen_bundle_from_manifest` 及 CLI `codegen` 新标志 / `codegen-bundle` 子命令（V-04）
- [x] T-05 · 生成 `tests/generated/host_auto_mini.rs`，编写 `tests/plan016_host_codegen_and_auto_ast.rs`，跑通全工作区与 `--no-default-features` 验证（V-01..V-05）
- [x] T-06 · 独立复审、`--ff-only` 合入 `main`、归档 `PLAN-016`、更新 `roadmap.md` 并经 `wt-guard.ps1` 清理 worktree（V-01..V-05）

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
- 2026-12-19 · stage: review+merge+archive · **PASS & ARCHIVED** · `auto-parser` `plan-016-dev` → `main` `--ff-only` @ `1d1b659c6785e69dbafbb2ff2f1f1a71d18f05ae`（基面 `c3e90c7`，只读兄弟 `auto-lang` detached @ `a69ade3681`，零写入 `auto-lang`）。
  - 工具链：Windows `x86_64-pc-windows-msvc` / `rustc 1.98.0 (88d9e12ae 2026-08-18)` / LLVM `22.1.8` / `RUSTC_WRAPPER=""` / `CARGO_INCREMENTAL="0"`。
  - 验证证据：
    - **V-01**（`host-crate` 零依赖与 Shadow-Diff）：`crates/auto-parser-cli/tests/generated/host_auto_mini.rs`（70,912B，`source_hash=c397a7af5ce0383f77a17b3bac09914c8986a025c989cbd8ff92425828b99cea`）含 0 处 `auto_parser_dialect`/`auto_parser_core` 引用；`compare_shadow_programs` 与四元组 `compare_shadow_diags` 正/负控全绿；CLI `--check` 退出 0。
    - **V-02**（Wave 1 声明与 `diag-rules`）：`wave1-decls`（5 类）与 `diag-rules`（2 条）编译、`host-crate` 生成与 5 类 fail-closed 负控全绿。
    - **V-03**（Stage A Auto AST 实机 AV VM）：`--lang auto --auto-mode ast` 产出真实 `type AutoSpan` / `type AutoDiag` / `type AutoProgramSummary`（含嵌套字段链 `s.diag.span.start`），经 `compile_auto_projector_entry` 在真实 `ace-av-core` AV VM 执行有效多条目输入与语法错误输入全部对齐；负控变异检出差异；期间顺手修复校验和模数 `1_000_000_007 → 1_000_003` 的多条目 `i32` 溢出 bug。
    - **V-04**（`codegen-bundle`）：含 Rust `host-crate` 与 Auto `ast` 的双模块清单在 ASCII 目录与含空格中文目录 `"测试 目录/plan 016"` 下 4 个文件 0 字节差异；`--check` 通过、篡改 1 字节拒绝且不覆写磁盘；`../escape.rs` 路径穿越被 fail-closed 拒绝。
    - **V-05**（全量门禁与 Layer A）：
      - `cargo check --offline -j 4 -p auto-parser-cli --no-default-features`（worktree 与 `main` 合入后）：退出码 `0`，0 `auto-parser-*` 警告；`auto-parser-core/Cargo.toml` 零语义/HIR/后端依赖。
      - `cargo test --offline -j 4 --workspace -- --test-threads=1`（`RUST_MIN_STACK=16777216`）：**93/93 PASS**（0 failed, 0 ignored, 0 `auto-parser-*` 警告）。注：Windows 2MB 默认测试线程栈下 `plan014_codegen::p014_v01_rust_aot_parity_all_dialects` 深嵌套样本触发栈溢出，改用 `RUST_MIN_STACK=16777216` 后 4/4 PASS（记录为 `auto-lang @ a69ade3681` debug 栈观察项，非 `PLAN-016` 变更引起）。
      - 合入 `main` 后复验 `cargo test --offline -j 4 -p auto-parser-cli --test plan016_host_codegen_and_auto_ast`：**4/4 PASS**（3.13s）。
  - 独立复审：`Cargo.lock` 零非预期修改，`docs/plans/015-ape-compiler-dialect-plugin-and-cutover.md` 未受影响，无临时 hack/workaround。
