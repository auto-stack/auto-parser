---
plan_id: PLAN-019
status: archived
feature_name: Phase 7：Stage A 完整 AACE Auto 前端生成与 Stage B auto-parser-auto 0-Byte-Diff 自举不动点
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-20
plan_revision: 1
current_step: 6
total_steps: 6
depends_on: [PLAN-016, PLAN-018]
---

# PLAN-019: Phase 7 — Stage A 完整 AACE Auto 前端生成与 Stage B `auto-parser-auto` 0-Byte-Diff 自举不动点

> **架构设计**：[05-parallel-frontend-cutover-and-auto-bootstrap.md](../design/05-parallel-frontend-cutover-and-auto-bootstrap.md) §4

## 1. 目标

在 `PLAN-018` 完成全生态验证并冻结 `grammar.at + overlays + dialect-schema` 后，分两阶段完成前端彻底 Auto 化与 `auto-parser` 自举收官：

- **Stage A（M7 前置）**：升级 Rust `auto-parser codegen --lang auto`，从与 Rust 版完全同一套规范生成完整 Auto 语言版 ACE 前端（构造真实 Auto `Program`/`Item`/`Stmt`/`Expr`/`Diagnostic`），供 AACE 使用（运行期零 Rust 依赖）；
- **Stage B（M7/M8 收官）**：用 Auto 重写精简 `auto-parser-auto`（`.apg` 装载 + `dialect` 静态校验 + `codegen --lang auto`），经 AACE 编译后完成 **Gen1 == Gen2 == Gen3（0-Byte-Diff）** 自举不动点验证，随后退役 Rust 版 `auto-parser`。

## 2. 验收标准（V-01..V-05）

- **V-01（Stage A 全量 Auto 前端产出）**：`auto-parser codegen-bundle` 为完整 `auto-source` + 全部 Overlay 生成纯 `.at` 前端源码，零保留字冲突、零 Rust 运行时依赖。
- **V-02（Stage A 与 Rust 版全等价）**：AACE 编译运行 Stage A 生成前端，在完整 `auto-lang` 前端语料及 AutoUI/AGE/AutoOS 样例上与 `ace-frontend-autoparser` 的 AST 与首诊断四元组 100% 对齐。
- **V-03（Stage B `auto-parser-auto` 功能闭合）**：`auto-parser-auto` 可独立装载 `.apg`/`.at`+overlays/`dialect.at` 并执行 `codegen --lang auto`。
- **V-04（0-Byte-Diff 自举不动点）**：实测 `SHA256(Gen1) == SHA256(Gen2) == SHA256(Gen3)`，且篡改 1 字节输入后 hash 立即失配（负控通过）。
- **V-05（退役收尾）**：记录冻结基线与不动点收据，完成 Rust `auto-parser` 归档/参考态冻结并更新跨仓规范文档。

## 3. 任务清单（T-01..T-06）

- [x] T-01 · 冻结 `grammar-schema` / `dialect-schema` / `CodegenIr` 规范版本
- [x] T-02 · Stage A：扩展 `--lang auto` 发射完整 Auto AST/Diagnostic 枚举结构体与全规则族投影
- [x] T-03 · Stage A：AACE 编译运行验证，完成与 Rust `ace-frontend-autoparser` 全语料对拍
- [x] T-04 · Stage B：用 Auto 实现 `auto-parser-auto` 核心（`.apg` 装载 + `dialect` 校验 + `codegen --lang auto`）
- [x] T-05 · Stage B：执行 Gen1 → Gen2 → Gen3 自举不动点验证（含负控）
- [x] T-06 · 独立复审、记录自举收据、冻结/退役 Rust `auto-parser` 并归档 `PLAN-019`

## 4. 复审记录

- 2026-12-19 · stage: new · PLAN-019 r1 · 规划草案落盘（`status: drafting`, `0/6`），依赖 `PLAN-016` / `PLAN-018` 与 M7 AACE 基线。

- 2026-12-20 · stage: complete-and-archive · PLAN-019 / T-01..T-06 · outcome: pass（`status: archived`，6/6，Windows `x86_64-pc-windows-msvc`，Linux/WSL 腿按裁定排除）· **Rust `auto-parser` 转入参考/离线 Oracle 冻结态**：
  - **提交身份**：`auto-parser` `main` `--ff-only`：**`e9860e6`**（11 files，`+3,058/-71`；兄弟仓 `auto-lang` `@ d540df2d50` 只读零改动；`Cargo.lock` 仅新增 `ace-frontend-autoparser` 传递 path 依赖项，无外部依赖变化）。
  - **核心交付**：
    - `docs/specs/phase7-frozen-contracts.md`：冻结 `grammar-schema/2`、`APG2`、`dialect-schema/2`、`CodegenIr/v1`、`APIR1` 与 Stage A/B ABI。
    - `crates/auto-parser-dialect/src/bootstrap.rs`：零新增依赖纯 FIPS 180-4 `sha256_hex`（过 NIST 向量）、`APIR1` 编解码与 fail-closed 校验器、`collect_unwrap_rules`（为 `overlay: true` `auto-source` 方言补展开顶层 `item`）、`run_bootstrap_fixed_point`。
    - `crates/auto-parser-dialect/src/codegen.rs` + `lib.rs`：升级 Stage A `--lang auto --auto-mode ast`（`AutoDiagQuad`、`AutoWaveSummary`、Wave 0/1/4 分类器、Wave 3 四元组字符串查询、`project_cst_waves`、`project_cst_canonical` 与 `av.text-entry.str/1` `compile_auto_str_entry` / `run_loaded_str_entry_on_av`）。
    - `crates/auto-parser-cli/src/{main,dialect_cmd}.rs`：新增 `auto-parser bootstrap-verify`（32MB 工作线程）。
    - `bootstrap/stage-a-auto-bundle.at`（7 真实方言同源 Auto 清单）与 `bootstrap/auto-parser-auto/auto_parser_auto.at`（纯 `SourceProfile::Auto`，1,072 行 / 44,333B，`SHA256=882d564feedfb44c3a159c93263799205323d20f3008b953bec8f896aafadfae`，零外部依赖）。
    - `docs/receipts/plan019-bootstrap-fixed-point.json`（LF 行尾、零绝对路径、`all_fixed_points_match: true`）。
  - **0-Byte-Diff 自举不动点收据（`Gen1 == Gen2 == Gen3`，总计 242,193B）**：
    - `auto_mini_ast` `[auto]` 24,419B · `f1007306f58387a6ecf5866ebec220cd6de204e74bd5cc91935a9424c5ae905a` · `av_exec=true`
    - `wave0_pilot` `[auto]` 41,338B · `3fcb5696c36be18f05c815ecac515d898f1a5cb14434602a77fdece86f7eceb1` · `av_exec=true`
    - `wave1_decls` `[auto]` 41,374B · `c179fa501d4779810cb9f26aa854584b0c3e381d9a4c1868c1facc116c628cd1` · `av_exec=true`
    - `wave3_diags` `[auto]` 42,206B · `562f4ababe8e8ccfca383467a2a8fd9a15836f673d05355389006d93d9d2b301` · `av_exec=true`
    - `wave4_age` `[age-h0]` 25,764B · `a3df6dae44e95e20397e867350bd8e75a90590a4a8df3db4088a5d89c62053f0` · `av_exec=true`
    - `wave4_config` `[config-document]` 28,669B · `b8feb6f859ed957692068fea6aa6dcec80057ccfc84d9cff2c2d7de43cbc117e` · `av_exec=true`
    - `wave4_ui_component` `[age-component]` 38,423B · `c2f0fd596267fae9b4b2fc90f806f4329bc2e10e8a557c007550596796e6dbe6` · `av_exec=true`
  - **独立复审（V-01..V-05 对账）**：
    - **V-01（Stage A 全量 Auto 前端产出）**：✅ 通过（`v01_stage_a_auto_bundle_generation_and_av_compile`，7 个 `.at` 模块零 Rust/绝对路径/保留字冲突，全部经真实 ACE → AV `.abc` 编译通过，`--check` 与 1 字节篡改负控通过）。
    - **V-02（Stage A 与 Rust 版全等价）**：✅ 通过（`v02_stage_a_parity_with_rust_and_ecosystem_samples`，`auto-mini` 正例/语法错误校验和与四元组一致，真实 `config-document` / `age-h0` / `age-component` / `wave0_pilot` / `wave3_diags` 全部绿通，规则 ID 篡改负控通过）。
    - **V-03（Stage B `auto-parser-auto` 功能闭合）**：✅ 通过（`auto_parser_auto.at` 在真实 AV VM 上独立解析校验 `APIR1` 并发射完整 Stage A `.at`，覆盖 `.at`+overlays 与 `.apg` 容器输入路径）。
    - **V-04（0-Byte-Diff 自举不动点与负控）**：✅ 通过（`v03_v04_stage_b_auto_parser_auto_fixed_point_and_negative_controls`，7/7 `SHA256(Gen1)==SHA256(Gen2)==SHA256(Gen3)`；1 字节 `source_hash` 篡改即刻改变输出哈希；5 类畸形 `APIR1` 输入全部在纯 Auto 侧 fail-closed 返回 `ERROR:`）。
    - **V-05（回归与冻结收尾）**：✅ 通过（工作区 `plan001`–`plan016`、`plan014_codegen` 4/4、`plan016_host_codegen_and_auto_ast` 5/5、`plan019` 3/3 全部通过，`auto-parser-*` 零新增警告；合入后 `main` 重编并复验 `bootstrap-verify` 7/7 与 `auto-lang` `codegen-bundle --check` 6/6 exit 0；Rust `auto-parser` 自本案起冻结为参考/离线 Oracle 维护态）。
  - **清理状态**：`cargo clean`（释放 1.9 GiB），双仓 `wt-guard.ps1` 均输出 `clean`，已移除 `.wt/parser-019/{auto-parser,auto-lang}`、`plan-019-dev` 及空目录 `.wt/parser-019`。
