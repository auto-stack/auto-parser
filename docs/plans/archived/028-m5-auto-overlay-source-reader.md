---
plan_id: PLAN-028
status: archived
feature_name: "Phase 8 · M5 第三批 · 纯 Auto 直读真实 Grammar Overlay 子集"
author: [Codex]
created_at: 2026-12-25
updated_at: 2026-12-25
plan_revision: 1
priority: P0
current_step: 6
total_steps: 6
depends_on: [PLAN-021, PLAN-027, auto-lang/PLAN-1454]
supersedes_spec_components: []
new_spec_components: []
touched_goals: []
---

# PLAN-028 · M5 第三批 · 纯 Auto 直读真实 Grammar Overlay 子集

## 0. 变更摘要

**P0 · 已归档 6/6（实现 `939d0eb2`，复审 `adc59e35` PASS）。** 已在 Spark Linux ARM64 完成纯 Auto 零 `std.*` 依赖的 `bootstrap/auto-parser-auto/overlay_reader.at` 与 `crates/auto-parser-dialect/tests/plan028_overlay_reader.rs`，三路实测 C4（及 M2/`master@7f98e9c2a6` 同 blob）的 `auto-age.at` 与 `auto-ui-component.at`，完成独立复审、SD-01 沉淀并快进合回 `auto-parser/main`，交语言仓 1461 与本仓 022。C4 冻结组合、1451 锁及产品默认保持不变。

## 1. 目标

将 021 T-05 已验证的行式原型推进到两份真实 Overlay。接收方能从固定提交取得未预处理的源码，在 AV 中重放纯 Auto 读取，以可辨别的事实变化、错误位置和独立预期确认输入确实被读取。

## 2. 架构方案

原始 UTF-8 → Auto 扫描与结构检查 → 声明、引用与原文位置或单个错误。Rust 测试只负责装载、传递原文、核对结果和独立运行现有参考编译器。手写预期单独维护。三路只在断言处汇合，Auto 路径禁止 Rust 分词、APIR1、路径识别、预生成表或失败后兜底。

## 3. 技术栈

Spark Linux ARM64，Auto、AV、Rust 集成测试。确认实施后从本仓 `main` 建 `plan-028-dev`，专树 `~/.codex/worktrees/parser-028/auto-parser`。登记 `P=~/autostack/plan-artifacts/parser-plan-028`，同组只读 `../auto-lang`。按 [开发规约](../../AGENTS.md) 核已有专树和路径依赖，禁用链接。命令均在专树执行。

## 4. 需求分析与背景调查

[Design 06 §4.2](../design/06-aace-generated-auto-frontend.md#m5-overlay-reader) · [Phase 8 顺序](../design/roadmap.md#m5-third) · [Phase 7 冻结合同](../specs/phase7-frozen-contracts.md) · [M5 第三批](../../../auto-lang/docs/design/strategy/v06-m5-delivery-roadmap.md#third)

- [021 r3](archived/021-aace-frontend-integration-and-m4-m5-parity.md#m4-handoff) 的 `bootstrap/auto-parser-auto/direct_reader.at` 支持简化的 `grammar/rule/overlay/extend/add`。保留原接口、APG 验证与归档。沿用 `crates/auto-parser-dialect/tests/plan021_aace_integration.rs` 的 `compile_auto_str_entry`、`run_auto_str_entry` 装载方式。
- [027](archived/027-aace-incremental-diagnostics-and-host-output.md) 已交增量诊断与宿主输出修复。[1451](../../../auto-lang/docs/reports/plan-1451.md) 已锁含该修复的 `auto-parser@c72274ca`。只读 [1454 的 M4-1454-C4](../../../auto-lang/docs/reports/plan-1454.md) 的语言仓 `a62544e3e83b3881a8a265ec37bd3101fc8ea1fb` 与 UI `5edaca1e` 身份。源文件与 Cargo 宿主依赖分别记账，后者先核 027 已用的 `auto-lang@e20293713` 和锁兼容性，禁止拿宿主检出替换 C4 样本。
- [1455 r2](../../../auto-lang/docs/reports/plan-1455.md) 已于 `master@67eb8bdc2d`（M2）生效，`aace-dev` 只读保留。028 可独立实施、复审和合回本仓，只读同组指定语言仓提交，不借用其他计划的专树、在途产物或锁，不写 SDK、缓存、会话和生成器。[1459](../../../auto-lang/docs/reports/plan-1459.md) 已合回，验证同一生成器 `c72274ca` 上的 `scalar → auto → scalar`。同配置更换生成器仍未验，028 不能充作第二个获准生成器。
- [1461](../../../auto-lang/docs/plans/1461-m5-aace-dialect-plugin-rebuild.md) 可并行准备空目录复建与插件。待 028 交出已验提交后，在 V-01、V-02 重放两份真实 Overlay 的直读与对照，另验插件升级、实际效果和回退。1457 的 T-04、1460、1462 和 UI-292 均不阻塞 028，1458、1463、1464 已归档。022 仍等 M5 冻结输入及必要 M6 服务，M7 验完整自举与五文件发射，M8 验独立候选。Windows、Aunix 验收及 RACE 正式替换归 M8.5。

**开工核对（2026-12-25）。** 对比语言仓 C4、M2 与 `master@38a98df708`，§6 三份语法文件的 Git 对象逐份相同。语言仓 `Cargo.lock` 从 C4 到 M2 有变化，M2 到本次核对点相同。以上只核输入身份。T-01 仍按原案核宿主和锁兼容性，保持 C4 原件来源。

## 5. 详细设计

1. 新增 `bootstrap/auto-parser-auto/overlay_reader.at`，独立字符串入口，零 `std.*` 依赖。读 LF、CRLF、空白和 `//` 注释，按两份原文的结构和字段序处理一个 `grammar(name, revision, extends)`、一个 `contextual.name(id)` 的 `spelling/token/role`、一条具名规则中的 `name(of, field)`。首版限 `extends="auto-source"`、正整数 revision、`token="ident"` 与原件所需的简单字符串和带连字符的名称。未覆盖语法明确报不支持。
2. 成功输出固定次序的字段值、标记声明、规则名、`of` 指向的本地声明、`field` 和各值原文 UTF-8 半开字节区间 `[start,end)`。字符串范围取引号内原文。错误输出首个稳定的类别和区间，缺失符号定位到意外 token 或空 EOF 区间，重复定位到第二处，引用错误定位到 `of` 值。禁止部分成功、丢弃尾随输入或保留上次状态。
3. 新增 `crates/auto-parser-dialect/tests/plan028_overlay_reader.rs`。对同一原件独立运行 `auto_parser_core::compile_grammar_with_overlays`（`crates/auto-parser-core/src/lib.rs`）。核编译成功与 manifest 的基名、名称、版本和内容摘要。规则关系、拼写和原文位置另以手写预期核对，清单未提供的内容不能据此报通过。测试须可从独立输入目录重放，拒绝缺件及身份错误。
4. 交付时记录读取器、测试、语言仓源、宿主和工具锁，各自用完整提交及摘要。以 C4 为基准，按 M2 和接收时已验 `master` 核原文、profile、锁、工具链与依赖差额。仍在途则保留本仓专树并对变更组合另跑受影响检查，已归档则由 1461 在接收记录内补验。原组合与新结果分列。合流回退或差额未闭时暂停新组合采用，保留 C4 和本仓原证据，无须回写 `aace-dev`。

### 规范增量

| delta_id | 动作 | 目标 | 变更与理由 | 验收 |
|---|---|---|---|---|
| SD-01 | modify | `docs/design/06-aace-generated-auto-frontend.md#m5-overlay-reader` | 从行式原型扩至两份真实源的事实、错误与对照记录，供 1461、022 独立重放。保留 Phase 7 容器和生成器接口 | AC-01～03 |

合回时据实回填 Design 06 实测范围，更新 Phase 8 状态、提交与接收限制。未验证的完整读源、插件行为和自举仍归原案。

## 6. 测试设计

**以下均待实施。** V-01 在新增代码前先复跑原型。其输入拒绝部分与 V-02～04 共用下列拟新增测试入口，最后一条命令待 T-02 后执行。三份 C4 原件摘要按下表核对，测试必须检查实际运行的各组及断言数，禁止零例通过。

```bash
set -eu
export RUSTC_WRAPPER=""
export P=~/autostack/plan-artifacts/parser-plan-028
export PARSER028_INPUT_ROOT="$P/c4"
mkdir -p "$P/c4/grammars/overlays"
for path in grammars/auto-source.at grammars/overlays/auto-age.at grammars/overlays/auto-ui-component.at
do
    git -C ../auto-lang show "a62544e3e83b3881a8a265ec37bd3101fc8ea1fb:$path" > "$P/c4/$path"
    sha256sum "$P/c4/$path"
done
cargo test --release --offline --locked -j 4 -p auto-parser-dialect --test plan021_aace_integration t05_m5_pure_auto_direct_reader_prototype_and_apg_checks -- --exact
cargo test --release --offline --locked -j 4 -p auto-parser-dialect --test plan028_overlay_reader
```

| C4 文件 | SHA-256 |
|---|---|
| `grammars/auto-source.at` | `f5d5b424d6fb98207410b9eab2d0864fd2b5ab8d7f977f0bfdef66fa1a55a988` |
| `grammars/overlays/auto-age.at` | `57851d77d36eda0bd4cd0f58c2263b48dc195c186fe97518ac18c8db906d68a9` |
| `grammars/overlays/auto-ui-component.at` | `b953c2489738e3172e73087fe0cda9c7d664af5156b0a32444e08c1a4bc64c24` |

| 检查 | 输入、预期与负控 | 验收 |
|---|---|---|
| V-01 | 核专树、真实提交、锁、路径依赖和三份摘要，原型精确运行 1 例。临时副本缺件、错摘要须明确失败，不能改读默认目录 | AC-01 |
| V-02 | 真实 `auto-age` 配 `age-h0`，核 `age-overlay-marker`、`age_overlay`、`age-overlay-meta`。真实 `auto-ui-component` 配 `age-component`，核 `ui-overlay-marker`、`ui_overlay`、`ui-component-overlay-meta`。均为 revision 1，角色分别为 `age overlay marker`、`ui component overlay marker`，引用指回本地标记，field 为 `marker`。逐项切片，核 Rust 清单，错换预期必须被检出 | AC-02 |
| V-03 | 原件校验后在内存改拼写、同步改声明与引用，检查对应事实变化。加中文注释、换 CRLF 仅改变偏移。冷启与同实例 A→B→A 重放一致，连续失败后重读 A 仍一致 | AC-02、03 |
| V-04 | 分测重复字段、缺字段、错基名、仅改声明造成悬空引用、未闭字符串和缺右括号、额外块与尾随垃圾。核拒绝类别、首错字节区间、无部分输出、无挂起。将合法但超子集语法与真正错误分列，不强求 Rust 参考拒绝合法扩展 | AC-03 |
| V-05 | 独立复审固定提交的真实调用、隔离、反例和 V-01～04 证据。合回前核基面、输入与代码差额，发生变化须重验对应检查并复审。保留实际命令、退出码、用例数、摘要、首次失败和未测项 | AC-04、05 |

## 7. 验收标准

- AC-01 · work · V-01 核实三类身份，021 原型仍通过，缺错输入明确失败。无外仓写入、无 C4 重锁。
- AC-02 · work · V-02、03 两份原件均由纯 Auto 直读。逐字段、切片、引用、内容差异、重复性与独立对照均相符，错误预期可被识别。
- AC-03 · work · V-03、04 逐例核错误位置、完整拒绝、失败后无污染及范围外语法的显式报告。
- AC-04 · review · V-05 独立复审绑定实际提交和证据，确认无预处理替代、硬编码样本或静默回退，触面无新增警告。未闭差异按真实影响阻塞相应结论。
- AC-05 · merge · V-05 核已审提交与落地版本，交接可重放命令、身份、子集及限制，更新设计与路线并归档。若合流回退则只登记待接收，不阻塞本仓交付。

## 8. 执行步骤

- [x] T-01 · work · 接 §4 已归档输入，确认后置 `executing`。按 §3 建树，冻结 C4 与宿主依赖，重放 021 T-05。V-01，AC-01。
- [x] T-02 · work · 接 T-01，新增 §5 的 `overlay_reader.at` 与测试入口，跑通双原件事实和清单对照。V-02，AC-02。
- [x] T-03 · work · 接 T-02，补齐位置、拒绝、变体和错误恢复，验证丢件、错摘要与错预期。V-01～04，AC-01～03。
- [x] T-04 · work · 接 T-03，在专树固定提交重放 §6，Auto 与 Rust 路径、人工预期和交接范围逐项记入 §9，置 `execution_done`。V-01～04，AC-01～03。
- [x] T-05 · review · 接 T-04，独立复审读取器、测试与冻结证据，记录审查提交和结论。通过后置 `reviewed`。V-05，AC-04。
- [x] T-06 · merge · 接 T-05，核差额后 `--ff-only` 回本仓 `main`，落实 SD-01 与路线，折叠证据，置 `archived` 并移入 `docs/plans/archived/`，修正引用。按规约先守卫再清理专树与暂存。V-05，AC-05。

## 9. 复审记录

2026-12-25 · stage: new · PLAN-028 r1 · outcome: pass · next: work / T-01。按用户批准的第三批方案，在 Spark 本仓主检出取号 `2dcb83a`。核 `main@c72274ca` 的 021、027、原型和参考入口，以及语言仓 1451、1454 报告、C4 原文与摘要。仅规划，尚无实施、测试、独立复审或跨仓实际采用结论。

2026-12-25 · stage: work · PLAN-028 r1 · outcome: execution_done（T-01～T-04 完成）· next: T-05 独立复审。
- **专树与提交**：`~/.codex/worktrees/parser-028/auto-parser`（`plan-028-dev`，base `main@3f11ce8b`，实现提交 `939d0eb2e340911c487a1c463c841dfaa7801f45`）；只读同级 `../auto-lang` 位于 `7f98e9c2a6`。新增 `bootstrap/auto-parser-auto/overlay_reader.at`（1010 行，`sha256: c1535521…8d34`，0 `std.*`，AV `analysis_bytes = 8,576,880 B`）与 `crates/auto-parser-dialect/tests/plan028_overlay_reader.rs`（1263 行，`sha256: ab8d5d97…5f2`）。
- **C4 与锁核查**：三份 C4 原文 SHA-256 与 §6 逐字节一致，且在 C4 `a62544e3e8`、M2 `67eb8bdc2d` 与 `master@7f98e9c2a6` 的 Git blob 完全相同。`--locked` 在四处 `auto-lang` 提交均仅因 Linux aarch64 既有的 `ace-native -> "rustix"` 一行 `Cargo.lock` 差额失败（同 PLAN-027 §9）；按仓规用 `RUSTC_WRAPPER=""` + `--offline -j 4` 并在每次运行后恢复 `Cargo.lock`（0 diff）。
- **验证摘要（`939d0eb2`）**：dev/debug 下 `plan021` 原型 1/1（0.408s）、`plan028_overlay_reader` 4/4（4.022s；单测 `v01=0.588s`、`v02=0.635s`、`v03=1.786s`、`v04=0.908s` 均 ≤10s）；release 下 `plan021` 1/1（0.179s）、`plan028_overlay_reader` 4/4（0.579s；单测 `0.070s`～`0.203s`）。首败：Auto 8 处 `vals.set` 改为 `.clone()`、`analysis_bytes` 签名改为 `u64`、组合 `prog.name` 改为精确核 `auto-source/<profile>+<overlay>`；`rustfmt --edition 2021 --check` 通过、触面零编译告警。

2026-12-25 · stage: review · PLAN-028 r1 · review_scope: final · outcome: pass（reviewed 5/6）· next: T-06 merge。
- **复审文档**：[docs/reviews/plan-028.md](../../reviews/plan-028.md)（doc-only commit `adc59e357df11862dd4b7afc7ee4e96d17ba32bd`），冻结 `reviewed_commit: 939d0eb2e340911c487a1c463c841dfaa7801f45`。
- **独立重放**：dev/debug `plan021` 1/1（0.389s）、`plan028` 4/4（4.072s；`v01=0.587s`、`v02=0.641s`、`v03=1.790s`、`v04=0.923s`）；空闲主机 release `plan021` 1/1（0.160s）、`plan028` 串行 4/4（0.620s；`0.070s`～`0.218s`）与并行 4/4（0.350s）；`unset PARSER028_INPUT_ROOT` 实败（rc=101）。确认纯 Auto 零 `std.*`/零硬编码/零 Rust 分词/零隐式构建/零告警，SD-01 锚点核准。

2026-12-25 · stage: merge · PLAN-028 r1 · outcome: pass（archived 6/6）· next: 交 1461 与 022。
- **落地与归档**：`plan-028-dev` 无代码/依赖漂移，复用冻结复审证据，`git merge --ff-only` 合回 `auto-parser/main`。SD-01 已写入 `docs/design/06-aace-generated-auto-frontend.md#m5-overlay-reader`，更新 `docs/design/roadmap.md#m5-third`，`git mv` 归档至 `docs/plans/archived/028-m5-auto-overlay-source-reader.md`。
- **守卫清理**：核实 `/home/zpm/.codex/worktrees/parser-028` 零符号链接、全部提交已落地、工作树干净后移除 `auto-parser`/`auto-lang` 工作树、空组目录、`plan-028-dev` 分支与 `/home/zpm/autostack/plan-artifacts/parser-plan-028`，刷新 `.retention/policy.json`。

## 10. 待澄清事项

无开工阻塞。若实际接收所需语法超出两份原件，028 负责人记录未支持结构，1461 负责人裁定接收范围并复核补充样本。若宿主依赖与锁不兼容，由本仓负责人核定兼容的只读宿主组合并重跑 V-01 后继续，禁止修改 C4 或借其他专树绕过。
