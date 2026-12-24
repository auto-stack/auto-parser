---
plan_id: PLAN-027
status: drafting
feature_name: "Phase 8 · AACE 增量诊断与宿主输出一致性"
author: [Codex]
created_at: 2026-12-23
updated_at: 2026-12-23
plan_revision: 1
current_step: 0
total_steps: 6
depends_on: []
supersedes_spec_components: []
new_spec_components: []
touched_goals: []
---

# PLAN-027 · AACE 增量诊断与宿主输出一致性

## 0. 变更摘要

承接 [Parser-021](archived/021-aace-frontend-integration-and-m4-m5-parity.md#m4-handoff) 的 T-04b 复审遗留 F3、F6 和宿主输出风险。交下一版生成器候选，可在 1430 进行中独立验证。

## 1. 目标

增量编辑的词法诊断与冷解析一致，异常编辑头可预期地拒绝，宿主失败时不泄露半份结果。提交候选与旧版差异，不替语言仓重锁，不改变 021 的验收条件。

## 2. 架构方案

实现只改生成源 `crates/auto-parser-dialect/src/aace_codegen.rs` 与本仓测试及其必要注册。复用现有生成、真实模块编译和 AV 入口，公开签名、错误语义、输出格式和页宽保持兼容。生成的五模块不手改。

## 3. 技术栈

Spark Linux ARM64、Rust 生成器、Auto 模块、AV。确认后从 `main` 分出 `plan-027-dev` 到 `~/.codex/worktrees/parser-027/auto-parser`。同组只读真实检出 `auto-lang@7018b42c7` 及必要依赖，不建链接。登记 `P=~/autostack/plan-artifacts/parser-plan-027`，与 021 分开。

## 4. 需求分析与背景调查

[Design 06](../design/06-aace-generated-auto-frontend.md#candidate) · [Phase 8](../design/roadmap.md#phase8) · [下游排期](../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#spark-third)

以 `main@e7a09b4` 和已交的 021 T-04b 为基面。依赖其实现，不要求 021 最终归档。1428 锁定 `8125b5c`。变基后 `6ca4374` 的模板相同，但 core 有差异，必须实测基面和候选。仅授权起草，不占用 021 的专树、生成目录或 1430 的未提交结果。

- 冷路径 `parse_with_tables` 合并 `ast_merge_lex_diags`。`incremental_lex` 重扫写局部 diags，`aace_incremental_report` 对 `parse_tokens_with_reuse` 的 idmsg 直接渲染。退回冷路径也能报 MATCH 1，需单独识别。
- `inc_parse_header_int` 在乘十累加前未检查范围，后续长度求和也要防越界。应在切片和解析前拒绝，不能依靠 AV trap。
- `parse_semantic_source_host` 依次转换诊断、行、捕获。后段异常可能留下先前写入。当前是否有正常输入可达该分支须实证，不先断言已复现。

## 5. 详细设计

1. 先固定增量确实对齐的多函数与 JSON 输入。沿重扫和重用边界收集本次词法诊断，保留前缀，按实际字节差移动保留后缀，删除已修复项，避免交界重复。保持调用约定与原有回退原因。冷结果只作独立参照。
2. 以实际载荷字节数限制四个非负十进制字段，在累加和组合前检查，使用减法核剩余长度。保留合法零、既有合法前导零与 UTF-8 坐标，语法头与范围错误沿既有分类返回。
3. 校验宿主三组输出和内部布局，先证明各组可交付再发布。严格拒绝仍按契约交原始诊断，行和捕获不可执行。若末步失败只可由内部坏页触发，用定向测试验证真实转换路径，明确限制。
4. 按 1428 锁的语法、配置与 Overlay 生成基面和候选。各做两次，列每配置五文件、身份、实际工具、摘要、变化原因及恢复命令。更新 Phase 8 和 021 交接。语言仓采纳另验，1432 不依赖本案完成。

### 规范增量

| delta_id | add/modify/retire | target | before/after | rationale | acceptance IDs |
|---|---|---|---|---|---|
| SD-01 | modify | `docs/design/06-aace-generated-auto-frontend.md#candidate` | 候选约束 → 经实测的增量诊断、整数拒绝与宿主输出条件及适用版本 | 本仓以 Design 06 维护 Phase 8 契约，保留 Phase 7 冻结规范 | AC-01、AC-02 |

## 6. 测试设计

以下待执行。拟在 `crates/auto-parser-dialect/tests/plan027_aace_incremental.rs` 补例，核 Cargo 目标注册及实际执行数。复用 `plan021_aace_integration.rs` 的真实编译入口。记录确认的输入、基线首败、修复重放、耗时、跳过与未验平台。

```bash
export RUSTC_WRAPPER=""
cargo test --release --offline -j 4 -p auto-parser-dialect --test plan027_aace_incremental
cargo test --release --offline -j 4 -p auto-parser-dialect --test plan020_aace_aot_frontend --test plan021_aace_integration
cargo test --release --offline -j 4 -p auto-parser-cli --features dialect --test plan021_t04b_cli_guards --test plan021_m5_sdk_and_plugins
cargo check --offline -j 4 -p auto-parser-cli --no-default-features
cargo test --workspace --offline -j 4
```

| ID | 入口与反例 | 判据 |
|---|---|---|
| V-01 | 真实生成 AV 的增量路径。编辑前缀、重扫段和后缀分别放可独立确认的词法错，插入多字节文本、删除、修复再撤销 | 核词法错码 12、数量、次序、原始字节范围和 CST。至少一个新增错误、一个后缀平移和一个修复走 FALLBACK 0，保留真实复用。以真实冷解析和手算区间交叉核验。保留 scalar、JSON 各 100 步，明确冷回退次数 |
| V-02 | 通过 `aace_incremental_report` 改四段头，覆盖过长数字、累加越界、长度和错、逆序、缺分隔、合法空插入与精确末端 | 溢出和范围错返回 BAD_BOUNDS，分隔数量错 BAD_HEADER，无换行 BAD_PAYLOAD。无 trap、无越界读，合法编辑结果不变 |
| V-03 | 调 `parse_semantic_source_host`，含 256 与 32768 跨页、坏布局、预填输出、语法拒绝、末段转换失败 | 合法输出和内部入口逐项一致。布局错返回 -9 且原缓冲不变，严格语法错保留对应诊断。末段失败不得留下部分可消费行。若不可由合法外部输入触达，记录原因和内部负控 |
| V-04 | `codegen --target aace-frontend` 双生成、`--check`、单字节和 CRLF 负控、重新编译调用旧版与新版 | 八配置逐项可复建，新旧差异可解释，至少 scalar 和带 Overlay 配置以 CLI 落盘模块实跑。旧组合可恢复，语言仓锁未变 |

## 7. 验收标准

- AC-01 · work · V-01、V-02 证明错误与恢复可区分。不能以回退 MATCH、复制冷诊断或扩大阈值代替。
- AC-02 · work · V-03、V-04 证明发布边界及可重放组合，保留 AV 单函数 16 MiB 与既有预算。
- AC-03 · review · 独立从实际生成物重现关键正反例，复核断言、适用范围、格式与告警及 SD-01。
- AC-04 · merge · 冻结版执行 §6，复核真实终态，交候选与差异，保留 021 未验责任，归档清理。

## 8. 执行步骤

- [ ] T-01 · work · 用新测试目标在原模板固化 F3、F6 与末段发布的反例及合法对照。V-01～03，AC-01、AC-02。
- [ ] T-02 · work · 接 T-01，修复 `incremental_lex` 到 `aace_incremental_report` 的诊断传递及头部运算。V-01、V-02，AC-01。
- [ ] T-03 · work · 接 T-01，核 `paged_to_host_checked` 与宿主输出顺序，补一致性保证和失败测试。V-03，AC-02。
- [ ] T-04 · work · 接 T-02、T-03，复建八配置，执行 §6，报告候选对照和回退路径。V-04，AC-02。
- [ ] T-05 · review · 独立追踪词法错误来源、错件和恢复，复核 SD-01。AC-03。
- [ ] T-06 · merge · 通过后按仓规合回 `main`，回填 Design、路线和交接，归档与守卫清理。AC-04。

## 9. 复审记录

2026-12-23 · stage: new · PLAN-027 r1 · outcome: pass · next: work（确认后）。§4 为提案基面。0/6，尚未实施或验收。

2026-12-23 晚 · 排期核对。维持 r1 `drafting` 0/6，尚未实施。确认后可从 T-01 独立开始，保留 §3 的原始对照。[1438](../../../auto-lang/docs/reports/plan-1438.md) 已在语言仓 `e279d405a` 提供外部五模块装配和重开验证，`aace-dev@c0db8f28f` 已含该交付。交接时区分原始对照、原锁和新候选。基线工具重建还要单列 1438 的 `rustix` 锁差异，不沿用其单次构建例外。本案不等待 1430、1432 或 021 归档。

## 10. 待澄清事项

如修复必须改变外部签名、页格式、错误码或兼容协议，由生成器负责人给出最小反例、影响配置与下游迁移决策后再改。候选导致语言仓锁失配属预期差异，不能绕过锁。
