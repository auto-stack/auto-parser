---
plan_id: PLAN-021
status: drafting
feature_name: "Phase 8B · M4 生成式前端接入与 M5 工程交付"
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-21
plan_revision: 2
current_step: 0
total_steps: 6
depends_on: [PLAN-020]
---

# PLAN-021 · M4 生成式前端接入与 M5 工程交付

[Design 06 §4～6](../design/06-aace-generated-auto-frontend.md#handoff) · [Phase 8](../design/roadmap.md#phase8) · [语言仓首批实施顺序](../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#spark-first)

## 1. 目标

**r2 允许在 M3、M3.5 期间提前开展。** 承接已归档的 [Parser-020](archived/020-aace-aot-auto-frontend-codegen.md)。M4 证明生成的 Auto 模块可配置、能被真实 AACE 装配，并产生可追溯的语义结果。M5 固化工具链、SDK 与动态插件边界，验证 Auto 直接读取语法源的最小路径。M7 的整链自举与删码交 [Parser-022](022-aace-handwritten-frontend-retirement-and-true-bootstrap.md)。

## 2. 实施边界与依赖

- **Spark 单机首批**　从 `auto-parser/main` 建 `plan-021-dev`，专树 `~/.codex/worktrees/parser-021/auto-parser`，登记 `~/autostack/plan-artifacts/parser-plan-021/`。同组真实检出只读的 auto-lang 和必要兄弟仓。T-01 先用已交语言版本，后续按交接更新。同一计划延用专树。分批复审后回 `main`。
- **语言仓写入**　按 [Design 78](../../../auto-lang/docs/design/78-v06-aace-and-product-architecture.md#aace-dev) 执行。Spark 已在 `auto-lang/master` 取号，1422～1426 在各自专树写入，合回 `aace-dev`。本案不另建可写语言树，不调整产品默认、M3/M3.5 候选、依赖锁或语言仓取号簿。新增计划仍由 Spark 在各仓主检出分配。
- **分段交接**　T-02 先交可消费的固定提交给 1423。T-03 交领域配置与位置样本。T-04 消费语言仓实际结果，复审 M4 交付后可在同案继续 M5。独立方案无需互等归档。未交部分按责任与阶段单列，保留手写语法机作显式参考。
- **基线**　`auto-parser@bd54c6a`、语言仓 [首批分配提交](../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md) `14624ba70`。开工锁定实际输入，复核 [020 测试](../../crates/auto-parser-dialect/tests/plan020_aace_aot_frontend.rs) 的展平 AV 样本和签名检查范围。Windows 记录只覆盖当时样本。

## 3. 验收标准（均未执行）

| ID | 实际路径和输入 | 验收判据 |
|---|---|---|
| V-01 | 在 Spark 用 `codegen --target aace-frontend` 重生成五文件，再运行 `--check`。用真实模块导入装配，接 [1423](../../../auto-lang/docs/plans/1423-m4-aace-frontend.md) 的 `parse_semantic_source` | 两次产物相同，改一字节或去掉必需导入须失败。核 32 个函数的实际参数与行为，逐一处置 12 个参数数量差异。核 256/32768 两种页边界、预算、标志与错误码。AV 验证单函数不超过 16 MiB，真实语义入口有执行证据 |
| V-02 | 普通 Auto、`auto-file-mode`、`auto-config`、`auto-age`、`auto-ui-component` 及 sql、yaml、pymini、tsmini、css、html、json、toml。核 Codec v6、大小写匹配、定界串、缩进与 `@reuse` | 共同能力按固定编码逐字节核无损 CST、10 列 AST、诊断和来源。新能力对独立预期和适用 Rust 参考。Config 的 `cfg-`、无前缀自定义角色及 AGE、UI 逐行核领域侧表。修改 Schema 映射只影响指定结果，缺失和冲突受控拒绝 |
| V-03 | [1422](../../../auto-lang/docs/plans/1422-m4-aace-corpus.md) 夹具、[1424](../../../auto-lang/docs/plans/1424-m4-aace-source-map.md) 源码、[1425](../../../auto-lang/docs/plans/1425-m4-aace-domain-semantics.md) 事件、[1426](../../../auto-lang/docs/plans/1426-m4-aace-incremental-parity.md) 合流 | 真实格式捕获、中文与 CRLF、60,000 B 两侧、200～500 KiB、512 KiB 上限及超限、错误恢复和普通调用到 Checked HIR。scalar 与 JSON 各重放 100 步编辑，对照干净构建与复用，按同宿主报冷编译、增量及峰值内存 |
| V-04 | M5 在干净消费工程重建，核工具版本、Schema、Overlay、映射与模块摘要。用 APG1/APG2 真实插件加载、更新、错误包拒绝和回滚 | 版本失配可检测，更新失败保留旧代。语言仓对应计划证明旧表可替代重建且手写对照仍可用后，退役 `tests/aac-syntax/src/bin/generate-grammar.rs`。纯 Auto 直接读最小语法与 Overlay，产出的模块可执行，修改输入可观察变化。记录 M7 尚缺能力 |
| V-05 | M4、M5 分别冻结两仓版本和依赖，按 [双端分工](../../../auto-lang/docs/design/strategy/v06-m4-m13-platforms.md#m4) 交接 | Spark 分列发现、实际执行、跳过与首败。Windows 复验 `ace-aac-frontend`、`ace-aac-syntax`、`ace-aac-incremental` 和真实路径。Aunix x64 核 Linux 目标、真实 UI 与适用插件。各端独立交件，来源案登记责任后可复审，各期签收核齐必验结果 |

**验证入口**　在本案专树设 `RUSTC_WRAPPER=""`，运行 `cargo test --offline -j 4 -p auto-parser-dialect --test plan020_aace_aot_frontend`，新增 `plan021_aace_integration` 目标覆盖 V-01、V-02。冻结后运行 `cargo test --workspace --offline -j 4` 与 `cargo check -p auto-parser-cli --no-default-features --offline -j 4`。保留完整编辑序列和真实 `verify_abc`。语言仓由各计划按固定组及受影响消费者验证。缺模块或未执行不能记作通过。

## 4. 任务清单

- [ ] T-01 · work · 与 1422 并行。在 Spark 核版本、锁与 `crates/auto-parser-dialect/src/aace_codegen.rs`，复建 020，交入口差异及对照清单。V-01。
- [ ] T-02 · work · 接 T-01。补全五模块导入、签名、跨页与捕获约定。在本仓真实装配并交 1423 固定提交、样本和摘要。跨仓验证在 T-04 收齐。V-01。
- [ ] T-03 · work · 接 T-02。在 `crates/auto-parser-cli/src/dialect_cmd.rs` 与生成器接入声明式领域映射，补齐格式串及 Codec v6 反例，交 1424、1425。V-02、V-03。
- [ ] T-04 · work · 接 T-03 与 1422～1426 首批组合。双路核真实调用、增量及性能，独立复核本期差异后交 M4-W、M4-A。V-01、V-02、V-03、V-05。
- [ ] T-05 · work · M5 接 T-04 的接口。锁定 SDK、缓存和插件协议，复核旧工具退役条件。在 `bootstrap/auto-parser-auto/` 验直读原型，给 M6 服务清单及 022 复建输入。V-04、V-05。
- [ ] T-06 · review / merge · 独立逐项复核 V-01 至 V-05、未验项和回退。记录两仓版本、采用范围和警告，更新路线，归档后按守卫清理。

## 5. 复审记录

### r1 历史记录（开工条件由 r2 取代）

- 2026-12-20 · stage: new · PLAN-021 r1 · 规划草案落盘（`status: drafting`, `0/6`）。当时依赖 M3、M3.5 联签及 PLAN-020 交付，r2 已调整前置条件。

2026-12-21 · stage: new · PLAN-021 r2 · outcome: pass · next: work / T-01（按草案确认流程）。取消整期等待，按可用输入提前接入。r1 无已执行证据，仍为 drafting，0/6。
