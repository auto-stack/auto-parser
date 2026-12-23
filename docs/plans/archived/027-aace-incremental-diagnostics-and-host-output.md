---
plan_id: PLAN-027
status: archived
feature_name: "Phase 8 · AACE 增量诊断与宿主输出一致性"
author: [Codex]
created_at: 2026-12-23
updated_at: 2026-12-24
plan_revision: 2
current_step: 6
total_steps: 6
depends_on: []
supersedes_spec_components: []
new_spec_components: []
touched_goals: []
---

# PLAN-027 · AACE 增量诊断与宿主输出一致性

## 0. 变更摘要

承接 [Parser-021](../021-aace-frontend-integration-and-m4-m5-parity.md#m4-handoff) 的 T-04b 复审遗留 F3、F6 和宿主输出风险。交下一版生成器候选，可在 1430 进行中独立验证。

## 1. 目标

增量编辑的词法诊断与冷解析一致，异常编辑头可预期地拒绝，宿主失败时不泄露半份结果。提交候选与旧版差异，不替语言仓重锁，不改变 021 的验收条件。

## 2. 架构方案

实现只改生成源 `crates/auto-parser-dialect/src/aace_codegen.rs` 与本仓测试及其必要注册。复用现有生成、真实模块编译和 AV 入口，公开签名、错误语义、输出格式和页宽保持兼容。生成的五模块不手改。

## 3. 技术栈

Spark Linux ARM64、Rust 生成器、Auto 模块、AV。确认后从 `main` 分出 `plan-027-dev` 到 `~/.codex/worktrees/parser-027/auto-parser`。同组只读真实检出 `auto-lang@7018b42c7` 及必要依赖，不建链接。登记 `P=~/autostack/plan-artifacts/parser-plan-027`，与 021 分开。（r2：`7018b42c7` 不能构建 `main@cbd94fc`，实际改用 `e20293713`，见 §9。）

## 4. 需求分析与背景调查

[Design 06](../../design/06-aace-generated-auto-frontend.md#candidate) · [Phase 8](../../design/roadmap.md#phase8) · [下游排期](../../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#spark-third)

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

在 `crates/auto-parser-dialect/tests/plan027_aace_incremental.rs`（自动发现，12 例）与 `crates/auto-parser-cli/tests/plan027_candidate_rebuild.rs`（显式登记，2 例）补例。复用 `plan021_aace_integration.rs` 的真实编译入口。scalar、JSON 各 100 步由 `plan020` V-05 承担，并报告冷回退次数。记录确认的输入、基线首败、修复重放、耗时、跳过与未验平台。

```bash
export RUSTC_WRAPPER=""
cargo test --release --offline -j 4 -p auto-parser-dialect --test plan027_aace_incremental
cargo test --release --offline -j 4 -p auto-parser-dialect --test plan020_aace_aot_frontend --test plan021_aace_integration
cargo test --release --offline -j 4 -p auto-parser-cli --features dialect --test plan021_t04b_cli_guards --test plan021_m5_sdk_and_plugins --test plan027_candidate_rebuild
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

- [x] T-01 · work · 用新测试目标在原模板固化 F3、F6 与末段发布的反例及合法对照。V-01～03，AC-01、AC-02。
- [x] T-02 · work · 接 T-01，修复 `incremental_lex` 到 `aace_incremental_report` 的诊断传递及头部运算。V-01、V-02，AC-01。
- [x] T-03 · work · 接 T-01，核 `paged_to_host_checked` 与宿主输出顺序，补一致性保证和失败测试。V-03，AC-02。
- [x] T-04 · work · 接 T-02、T-03，复建八配置，执行 §6，报告候选对照和回退路径。V-04，AC-02。
- [x] T-05 · review · 独立追踪词法错误来源、错件和恢复，复核 SD-01。AC-03。
- [x] T-06 · merge · 通过后按仓规合回 `main`，回填 Design、路线和交接，归档与守卫清理。AC-04。

## 9. 复审记录

2026-12-23 · stage: new · PLAN-027 r1 · outcome: pass · next: work（确认后）。§4 为提案基面。0/6，尚未实施或验收。

2026-12-23 晚 · 排期核对。维持 r1 `drafting` 0/6，尚未实施。确认后可从 T-01 独立开始，保留 §3 的原始对照。[1438](../../../../auto-lang/docs/reports/plan-1438.md) 已在语言仓 `e279d405a` 提供外部五模块装配和重开验证，`aace-dev@c0db8f28f` 已含该交付。交接时区分原始对照、原锁和新候选。基线工具重建还要单列 1438 的 `rustix` 锁差异，不沿用其单次构建例外。本案不等待 1430、1432 或 021 归档。

2026-12-24 · stage: work · PLAN-027 r2 · outcome: execution_done（T-01～T-04 完成，待 T-05 独立复审）。

- **工作树与基面**　`~/.codex/worktrees/parser-027/auto-parser`，分支 `plan-027-dev`，基面 `main@cbd94fc`。提交：`2d96747`（生成器 + `plan027_aace_incremental` + V-05 冷回退计数）、`8fc4ed7`（`plan027_candidate_rebuild` + Cargo 目标登记）、`3ea2575`、`3be4806`（仅测试的计时与告警清理，生成物字节不变）。`Cargo.lock` 零改动（构建所需的 `rustix` 一行与 1438 记录相同，未提交）。
- **只读语言仓**（r2 修正）　§3 所写 `auto-lang@7018b42c7` 缺 `auto-ape::parse_editor_parser_manifest`（语言仓 `82c84e35b` 引入），`auto-parser@cbd94fc` 对其无法构建，`aace-dev@434d6f74e` 亦然。实际检出 `auto-lang@e20293713`（master，与 Spark 主检出当时一致）。`auto-source.at` 在 `434d6f74e`、`7018b42c7`、`e20293713` 的 SHA-256 均为 `f5d5b424d6fb9820…`，八配置对照不受影响。
- **T-01 原模板首败**（`P/t01/first-fail.md`，release）　插入 `@` 后 `MATCH 0 … FALLBACK 0`，冷路径有 `LEX 26..27`；头 `2147483648`、`4294967296`、二十位数字均 AV `Trap { IntOverflow }`。
- **生成器改动**（只改 `crates/auto-parser-dialect/src/aace_codegen.rs`）
  - `incremental_lex_diags` 随拼接重建词法诊断字节对：旧前缀原样、重扫段取本次、旧后缀按 `delta` 平移；`incremental_lex` 保留原调用约定。`aace_incremental_report` 把它们并入增量解析后再比较。
  - 复查中发现第二层不一致：词法错位于**被嫁接的旧后缀声明**时，增量侧缺两条恢复诊断（嫁接只复制树节点）。顶层声明含错误节点时改为重新解析，与 `@reuse` 容器的既有规则一致。
  - `inc_parse_header_int` 以载荷字节数为上限，乘十累加前用减法核对。
  - `host_publish_checked`：先证明 `rows` 与 `captures` 都可转换再写任一缓冲，失败返回 `-9` 且两者皆空；严格拒绝仍发布诊断。
  - 新增核验端点 `aace_incremental_diag_report`、`aace_host_semantic_dump`、`aace_host_publish_neg`。修订号 `v3-inc-diags-host-output`，contract 仍 v2。
- **真实五模块装配抓到两处单束路径掩盖的缺陷**　新增跨模块调用起初引用了 rt 模块的私有 `rt_paged_append_slice`，且 lexer 模块缺 `paged_truncate` 引入、ast 模块缺 `incremental_lex_diags` 引入。单束 AV 装配把五模块摊平并丢弃 `use` 行，全部通过；CLI 落盘后多模块绑定报 unknown function。已改为模块内自写拷贝并补齐 `use` 清单。`plan027_candidate_rebuild` 以此为固定门禁。
- **V-01**　重扫段新增错（`REUSED_DECLS 1`，未动声明仍嫁接）、多字节插入后的后缀平移、前缀保留、修复、修复后撤销、删除前移：词法行（`LEX s..e`）与其余诊断逐行等于冷解析。JSON 无错插入 `reuse=10`，带错平移一致（`reuse=0`）。独立冷入口 `aace_parse_report` 逐行交叉核验通过。V-05：scalar 100/100 `MATCH`、`total_reused_decls=100`、冷回退 0；JSON 100/100、`reused_containers=600`、冷回退 0。文件末尾编辑不足 8 个对齐记号，仍报 `FALLBACK 2` 取冷结果（设计如此，已单独断言）；缩进语法保持 `FALLBACK 5`。
- **V-02**　四字段各二十位数字、`2147483648`、`4294967296`、载荷 +1 均返回 `BAD_BOUNDS`，无 trap；分隔数量错 `BAD_HEADER`，无换行 `BAD_PAYLOAD`。空插入、前导零、全零头、文件末尾插入照常接受。
- **V-03**　宿主与内部入口逐元素一致（`same=111`）：1 函数 200 元素、4 函数 770 元素跨 256 页、`auto` 配置 f-string 捕获 6 元素；语法拒绝与词法错均 `-7` 且诊断一致。`bad_caps`/`bad_rows` 经真实发布路径返回 `-1`，行与捕获皆空；预填缓冲拒绝且原样保留。32768 跨页在原生 A2R 通道验证：3277 函数 622,640 元素 20 页、16,400 条诊断 65,600 元素 3 页。末步失败只能由内部坏页触发，合法外部输入不可达。
- **V-04**　`P/t04/`：`rebuild.py <cli> <lang> <out> --tamper` 两次生成、`--check`、单字节与 CRLF 篡改、恢复后 `--check`；`compare.py` 出 `comparison.json`。基面 CLI（`git archive cbd94fc` 导出 + 同一语言仓副本，`P/base/auto-parser-bin`，SHA-256 `088f236a…`）与 1428 锁 **40/40 文件逐字节一致**（锁取自 `aace-dev@68a8f25d8`）。候选 CLI（SHA-256 `020bf0cb…`）八配置一致变化：`grammar_id` 不变、`source_hash` 变；`rt`/`kinds`/`parser` 各仅横幅 `source_hash` 一行，`lexer` +43/−1，`ast` +151/−14，总字节各 +8,002（scalar 290,027→298,029）。逐文件 SHA-256 见 `candidate/summary.json`。
- **恢复路径**　语言仓锁未动。需要旧组合时用基面 CLI 按 `rebuild.py` 复建，或直接使用 `8125b5c` 的锁与夹具；候选只是 `plan-027-dev` 的生成物，未写入任何语言仓文件。
- **§6 实测**（Spark Linux ARM64，`rustc 1.100.1`；启动前两次检查均无 Cargo/rustc 作业（系统负载约 8～10，20 核），等待 15s；日志在 `P/s6/`）

| 命令 / 目标 | 结果 | 提交 | 耗时 |
|---|---|---|---|
| `plan027_aace_incremental`（release） | 12/12 PASS | `3be4806` | 51.4s |
| `plan020_aace_aot_frontend`（release） | 4/5，`v04` 既有失败（见下） | `8fc4ed7`，其后测试源未变 | 303.1s（V-05 100+100 步） |
| `plan021_aace_integration`（release） | 12/13，`t04_real_auto_lang_adapter_dual_path` 既有失败 | `3ea2575`，其后仅告警清理 | 93.6s |
| `plan021_t04b_cli_guards`、`plan021_m5_sdk_and_plugins`（release） | 2/2、3/3 PASS | `3be4806` | 0.77s、0.76s |
| `plan027_candidate_rebuild`（release） | 2/2 PASS | `3be4806` | 3.35s |
| `cargo check -p auto-parser-cli --no-default-features` | PASS | `8fc4ed7`，其后仅测试文件变化 | 3s |
| `cargo test --workspace`（debug，`--no-fail-fast`） | 32 目标，130 过 / 7 败 / 0 忽略 | `3ea2575`；变更的两个目标在 `3be4806` 复验通过 | 1752s |

- **新增用例耗时**（含准备与清理；release 为 §6 指定档，debug 为日常档）

| 用例 | release | debug |
|---|---:|---:|
| `v01_scalar_new_error_and_shifted_suffix_error` | 4.691s | 23.250s |
| `v01_scalar_prefix_error_and_fix` | 4.788s | 23.218s |
| `v01_scalar_undo_and_deletion_shift` | 4.812s | 23.166s |
| `v01_json_reuse_and_shifted_error` | 3.364s | 16.219s |
| `v01_scalar_rows_equal_independent_cold_parse` | 6.936s | 35.106s |
| `v01_public_report_matches_and_keeps_fallback_reasons` | 4.346s | 23.042s |
| `v02_edit_header_malformed_fields_are_refused_before_slicing` | 0.731s | 5.332s |
| `v02_edit_header_legal_inner_and_exact_end` | 6.010s | 28.526s |
| `v02_edit_header_zero_fields_and_longer_payload` | 3.185s | 16.244s |
| `v03_host_outputs_equal_internal_entry_across_pages` | 5.859s | 31.777s |
| `v03_host_refusals_publish_nothing_partial` | 1.246s | 9.387s |
| `v03_host_outputs_cross_32768_native`（`rustc -C opt-level=1`） | 5.336s | 9.101s |
| `v04_eight_configs_rebuild_twice_check_and_reject_tamper` | 0.918s | 4.819s |
| `v04_cli_written_scalar_and_overlay_bundles_run_on_av` | 2.415s | 15.148s |

  release 档全部 ≤10s。debug 档 10 例超 10s：AV 解释器随测试二进制以 debug 编译，单次增量报告约 8s（release 约 2.1s），与 `plan020`、`plan021` 既有 AV 用例同性质（021 记录 debug 全量 193.45s/12 例）。每次报告含三次 AV 解析，新用例已按每例 1～3 份报告拆分。是否按 §6 的 release 档计门禁，交 T-05 判定。修改的既有用例 V-05 样本与规模未变。

- **§6 既有失败（非本计划引入，均在未改动的 `main@cbd94fc` 基面复现）**
  - `plan020` V-04 `auto` 配置 `#![script]` 样本：AV 与 Rust 参考解析 0-Diff 不一致（`P/s6/baseline-plan020-v04.log`，基面 `rc=101`）。较新的 `syntax-runtime` 参考解析与冻结的生成式前端不同。
  - `plan021` `t04_real_auto_lang_adapter_dual_path`：读取 `tests/aac-syntax/aace_generated_frontend.at`，该文件只在 `aace-dev`；含 `auto-ape::parse_editor_parser_manifest` 的提交都在 master。现有语言仓提交无一同时满足构建与该用例（`P/s6/baseline-plan021-t04.log`，基面同样 `NotFound`、`rc=101`）。
  - workspace 另 5 例为 Spark 上既有的 C 后端 `io.h` 失败（`p010_cli_dialect…`、`p010_v02…`、`p010_v03…`、`p010_v04…`、`p012_v01…`），021 的 `t04b/workspace-tests.txt` 已有同样记录。
- **文档**　SD-01 已写入 Design 06 `#candidate`，Phase 8 路线行与 021 交接注记已更新。
- **未验与限制**　Windows、Aunix 未验；语言仓采用、重锁与旧版恢复未做（另案）。AV 单次增量报告约 2.1s，约 4 KB 以上的源在 400M 步预算内无法完成三次解析，属 AV 验证通道的既有规模限制。语言仓检出缺适配器文件与 `#![script]` 参考差异待语言仓处理。

2026-12-24 · stage: review · PLAN-027 r2 · scope: final · outcome: **pass** · reviewed_commit: `0dc08f0`（实现 `2d96747`；其后仅测试与文档）· worktree `plan-027-dev`，基面 `main@cbd94fc`，只读 `auto-lang@e20293713` · reviewer: 独立只读复审子代理（独立上下文，未参与实现）。

- **复审独立复现**　`plan027_aace_incremental` 12/12（51.76s）、`plan027_candidate_rebuild` 2/2（3.28s）、plan020 4/5 与 plan021 12/13（既有失败同型复现）、V-05 冷回退 0、CLI 两目标通过、debug 12/12。候选 CLI 重跑八配置与 `t04/candidate/` 40/40 文件 SHA-256 一致，基面 CLI 与 1428 锁 40/40 一致。自制反例 4 组全部通过：旧后缀词法错加新增重扫段词法错的双错编辑、重扫段内移动与消除错误、不同错误字节与编辑端点自替换、最小载荷的头部边界。本仓 crate 零新增告警。
- **裁决**　§6 自 r1 起即为该 AV 套件指定 release，debug 超时属 AV 解释器随测试二进制编译的既有性质，判可接受；今后向本通道增例须保持 release ≤10s 并披露 debug 值。`v03_host_outputs_cross_32768_native` 的 `rustc` 属原生 A2R 集成通道，32768 跨页在 AV 通道不可达，判可接受，合并报告单列成本。
- **发现（均 note，不阻塞）**　① 核验端点 `aace_incremental_diag_report` 对畸形载荷以 AV 执行失败返回（早退分支不填元数据）；不在 contract 内，已在 SD-01 标注为仅测试用，分类以 `aace_incremental_report` 为准。未改代码，以免改变已复审的生成物字节。② 占用记录措辞已改为“无 Cargo/rustc 作业”。
- **留给 T-06**　以终态提交执行 §6、合回 `main`、回填归档、守卫清理。Windows、Aunix 未验；语言仓采用与重锁另案。

2026-12-24 · stage: merge · PLAN-027 r2 · outcome: **pass**（已交付并归档）。

- **落地**　`main` 自 `cbd94fc` 快进至 `64219b2`（`git merge --ff-only plan-027-dev`），落地提交即复审提交 `0dc08f0` 加仅文档的后继 `64219b2`；实现 `2d96747` 与依赖未变，§6 证据按 `3be4806` 复用（review 至 landing 间只有文档提交）。归档提交另记于下。
- **交付范围**　生成器修订 `v3-inc-diags-host-output`：增量词法诊断、含错声明不重新嫁接、编辑头整数拒绝、宿主输出一并发布；14 个新用例与 V-05 冷回退计数；SD-01、Phase 8 与 021 交接注记。
- **验证终态**　release 档 `plan027_aace_incremental` 12/12、`plan027_candidate_rebuild` 2/2、plan021 CLI 两目标通过；V-05 scalar/JSON 各 100 步全部 `MATCH`，冷回退 0；workspace debug 130 过 / 7 败，7 败均为既有项（见上）。`auto-parser` crate 零新增告警。
- **剩余**　语言仓采用候选、重锁与旧版恢复另案；1428 锁未动。Windows、Aunix 未验。语言仓需提供一个同时含 `auto-ape::parse_editor_parser_manifest` 与 `aace-dev` 适配器文件的检出，并处理 `#![script]` 参考解析差异。候选八配置与交接材料在归档时折入上表，临时目录按仓规清理。

2026-12-24 · stage: cleaned · 专树 `~/.codex/worktrees/parser-027/{auto-parser,auto-lang}` 与分支 `plan-027-dev` 已移除（移除前核：无符号链接，0 个未落地提交，仅 `Cargo.lock` 的 `rustix` 一行未提交）。Spark 无 `wt-guard.ps1`，以等价的手动链接检查代替。材料目录只保留 `t01/`、`s6/`、`t04/`（约 69 MB）：候选与基面八配置、摘要、锁副本、复建脚本和交接说明，以 `P027-H1` 登记保留至语言仓完成重锁；构建缓存与基面源码已删。

## 10. 待澄清事项

如修复必须改变外部签名、页格式、错误码或兼容协议，由生成器负责人给出最小反例、影响配置与下游迁移决策后再改。候选导致语言仓锁失配属预期差异，不能绕过锁。
