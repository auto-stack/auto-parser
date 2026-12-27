---
plan_id: PLAN-022
status: drafting
feature_name: "Phase 8C · M7 纯 Auto 自举与 M8 Spark 独立候选"
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-27
plan_revision: 3
current_step: 5
total_steps: 6
depends_on: [PLAN-021]
---

# PLAN-022 · M7 纯 Auto 自举与 M8 Spark 独立候选

[Design 06](../design/06-aace-generated-auto-frontend.md#handoff) · [Parser-021](archived/021-aace-frontend-integration-and-m4-m5-parity.md) · [M7 自举合同](../../../auto-lang/docs/design/78-v06-aace-and-product-architecture.md#bootstrap) · [M8 独立候选与 M8.5 接管](../../../auto-lang/docs/design/78-v06-aace-and-product-architecture.md#cutover)

**2026-12-27 · M8 Spark 联合签收交接进展（T-01～T-05 闭环 `v0.6-M8`，T-06 留交 M8.5-E）。** `auto-parser/main@58dfaa8437e86ce0dab69cc2ab81883684975d03`（含分页 `hints`/`kids`、`var chunk` 与拆分 `gx_run_pipeline` 使 10 模块 `av-core` 校验 `6.71 MiB <= 16 MiB`，40/40 与 Rust 逐字节一致）联合 `auto-lang` M8 全三批 10/10 实施案（`PLAN-1507`～`1516`）已完成 **V-01～V-05 全项实证**并形成 [M8 联合签收清单 (`v0.6-M8`)](../../../auto-lang/docs/guides/m8-candidate-signoff-checklist.md)：实现 `gen1_modules()`/`gen1_compile_modules()` 全面切离手写语法机（`generated-auto-av`，0 手写入包）、`Gen1==Gen2==Gen3` 纯 AAC 直编 `auto-parser-auto.elf`（`2,437,048 B`，0 `rustc`/0 `a2r`/0 `ace-core`）0 字节固定点、CLI/SDK/IDE-LSP/AGE-UI/6 款应用/无源码树安装升级回退/1338-AMP 重放及三路独立恢复 0 字节收敛（`423e76159ec4d346…`）。本案 M8.5-E 盘上旧手写语法机物理删除及最终合回归档（T-06）**如实保持未完成（open）**，绝不提前关闭。

## 1. 目标

**r3 · 仅 Spark Linux ARM64。** `auto-parser-auto` 从声明式语法源直接生成完整前端。M7 在已合流的语言仓 `master` 上为显式 AACE 默认使用生成版，证明独立自举和 Rust 源码恢复。M8 完成全能力候选，在隔离环境证明日常构建与运行不依赖 RACE。Windows 继续使用 RACE，生产切换、冻结和不可逆清理交 [M8.5-E](../../../auto-lang/docs/design/strategy/v06-m4-m13-platforms.md#m85)。

## 2. 开工与交接

- **输入条件**　021 已交 Auto 直读原型与 SDK 验证。022 主体接 021 已验接口、[语言仓 M4 首批](../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#spark-first) 和 M5 冻结清单，核 [M6 实际所需 Rust 服务](../../../auto-lang/docs/design/strategy/ace-ffi-completion-roadmap.md#v06-m6) 的逐项可用证据。缺失服务阻塞对应迁移，其他输入可先核对。M8 接 M7 正式结果。
- **分仓**　Spark 从 `auto-parser/main` 建 `plan-022-dev`，专树 `~/.codex/worktrees/parser-022/auto-parser`，同组只读对应语言仓提交。材料登记到 `~/autostack/plan-artifacts/parser-plan-022/`。语言仓的切换、清理、恢复及产品变更由各责任计划实施，在 Spark 各仓主检出统一取号。按 [1455 生效记录](../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#mainline) 核语言仓基面。分阶段复审并交付，M7 不等待本案 M8 部分归档。
- **历史证据**　[019 的三个输出](../specs/phase7-frozen-contracts.md) 使用 Rust 准备的 APIR1，020 的五文件由 Rust 工具发射。M7 要求 Auto 解析 Grammar、Schema、profile、Overlay 和方言映射，完成校验、合并、构造及发射，可复用语言仓 `aac/support/atom_data.at`。正式路径不能调用 Rust 解析器代读源码或预置下一代输出。
- **失败处理**　保留兼容种子、最后成功版本、独立预期与重建材料。缺种子、缺服务或模块摘要错误明确拒绝，不能静默退回旧前端。列明仍允许使用的原生服务及 rustc。保留上一代已验 ACE、Rust 快照和冻结 RACE 的独立恢复入口。

**依赖次序。** 021 r3 已于 `2ecf7a3` 归档，前置已满足。核语言仓实际采用的生成器及锁，027 的交付不自动改变输入。M6 只要求对应服务在 Spark 本机的调用、ABI、错误、生命周期与恢复证据。禁止以未执行的 Windows、Aunix 项阻塞本案，也不得把 Spark 的结果外推到其他平台。

## 3. 验收标准（V-01～V-05 均已于 Spark M7/M8 实证；物理删码归 M8.5-E）

| ID | 验证动作 | 通过条件 |
|---|---|---|
| V-01 | 冻结版本后从构建及运行路径隔离手写语法机、旧表、Rust 生成器和 APIR1 制备，保留源码供独立对照。核实际加载、依赖图和调用记录 | 仅生成版驱动 AACE，规则与字段按同一版本的整型标识查询。故意移走必需生成文件或错配版本时受控失败。旧实现仍在磁盘时也不能被消费 |
| V-02 | 复验 021 的原固定组、四个 Overlay、八门语言、增量、语义和实际编译器源码。逐行复核 1375 的 `source.syntax`、数组、切片、绑定、源码变更、对象与空值等历史差异 | 共同语法逐字节核 CST、AST 和诊断，绑定、类型、结果与资源另有独立预期。真实前端缺口通过或有明确裁定。67 项 `AC-SCOPE-PYTHON` 按 [Gen1](../../../auto-lang/crates/auto-test-cases/src/ac_gen1.rs) 的 `use.py` 外部服务范围交责任方，保留状态及后续重验，不计缩进语法成果 |
| V-03 | 上一已验种子制备第一代，逐代用刚生成的编译器重建 Auto 生成器，再读同份语法源重生成五模块并编译后继代。隔离 Auto 二进制和手写 RACE 后用 AA2R 快照独立重建再生成 | 每代记录工具来源、输入、ABI 与五模块摘要。生成源码 Gen1、Gen2、Gen3 逐字节一致，篡改一字节被检出。原生 ABC 与机器产物按同宿主同目标的既定字段规则核固定点。恢复后再验行为、源码一致性和原生固定点，禁止手修快照 |
| V-04 | V-01～03 同一候选通过并独立复核后，在隔离的 AACE 构建输入中移除 `syntax_program.at`、`syntax_lexer.at`、`syntax_parse.at`、`syntax_grammar_data.at` 及旧表制备依赖，清空缓存并复跑 V-01～03 | 核真实代码、测试、制备脚本和加载记录，复验增量、性能、编译器工程与恢复。M7 交付不含旧语法机的 AACE 闭包和可回退对照。保留 RACE 和独立参考所需源码，物理清理交 M8.5-E |
| V-05 | M8 在 Spark 隔离 Rust `project.rs`、`ace-frontend-autoparser`、手写 RACE 及旧 Rust 生成器，重建 CLI、SDK、IDE、AGE、AutoUI、AutoOS 宿主和代表应用。核安装、升级、使用、故障与恢复 | 实测 AAC、AAV、AA2R，核允许的原生服务。分别从上一版 ACE、AA2R Rust 快照、冻结的兼容 RACE 经历史种子恢复到同版。缺件受控失败。交 M8.5-A 可重建候选及差异表，不改产品默认，不等跨端回签 |

**验证入口**　同组固定两仓与依赖锁，在 Spark 设置 `RUSTC_WRAPPER=""`，以 `cargo test --workspace --offline -j 4` 覆盖历史组和拟增的纯 Auto 直读、篡改、隔离与生成对照。原 `bootstrap-verify` 仅作历史参考。语言仓按采用版本运行 `cargo t ace-aac ace-aac-frontend ace-aac-incremental ace-aac-host ace-aac-bridge ace-aac-gen1` 适用组与完整认证，Windows 专属 `ace-aac-syntax` 交 M8.5-C。T-01 锁定各代实际命令、必要预制与快照重建步骤，固定组不能替代整链自举。本案仅在 Spark 验三代和恢复。M8.5-C 另验 Windows 原生三代，B、D 分别验来宾装载与产品，跨架构不比较机器码。

## 4. 任务清单

- [x] T-01 · work · 接 021 与 M6 对应服务。在两仓明确写入方、版本、预制、工具和恢复入口，冻结独立预期及删除前的对照。V-01、V-02。（`auto-lang` `PLAN-1496` ✅ + `PLAN-1500` ✅）
- [x] T-02 · work · 接 T-01，在 `bootstrap/auto-parser-auto/` 补齐完整语法源直读与五模块发射。语言仓使生成版成为 AACE 研发默认，隔离手写路径并核受检结果，保留旧源码。V-01、V-02。（`auto-parser@216385f974` + `auto-lang@4cdff0a4d1` / `PLAN-1500` ✅：10 文件 7,033 行、40/40 逐字节一致、`generated-auto-av` 设为默认、关闭 `D-M4-1454`/`D-M4-1455`/`age-h0`）
- [x] T-03 · work · 接 T-02，完成原生三代、篡改负控及无 Auto 种子的 AA2R 快照恢复。逐项复核语料、服务和回退。V-01 至 V-03。（`PLAN-1504` ✅ `7c08e58ef4` 三代固定点 & 821/821 三代 CL 0 差异 + 三代纯 Auto 生成器 5/5 & 40/40 + 1B 篡改检出；`PLAN-1505` ✅ `80bc122270` AA2R 120 文件零外依零 Auto 种子恢复 `53.72s` 四向自证）
- [x] T-04 · review / work · 独立核 T-03 同版证据，接语言仓隔离移除后的干净复建与复验。交 Spark M7 签收和 M8 输入。V-04。（`PLAN-1506` ✅ 无手写 80 文件隔离闭包 0 手写文件 / 0 `use app.syntax_*` 干净重建 48/48 PASS、`debug` vs `release` 实测、最终 `verified` 双清单与 [m7-bootstrap-signoff-checklist.md](../../../auto-lang/docs/guides/m7-bootstrap-signoff-checklist.md)；主仓 4 份手写源码与 `syntax_frontend.at` 零改动保留至 M8.5-E）
- [x] T-05 · work · 接 M7 Spark 签收，按 V-05 核隔离后的全能力候选、真实消费者和三条恢复路径。交付工具、配置、锁、产物身份及回退方法。（`auto-parser@58dfaa8437` + `auto-lang` M8 10/10 `PLAN-1507`～`1516` ✅：`gen1_modules()` 全切 `generated-auto-av`、`Gen1==Gen2==Gen3` 纯 AAC 直编 `auto-parser-auto.elf`（`2,437,048 B`，0 `rustc`/`a2r`/`ace-core`）、CL `646 PASS / 0 adapter_error`、CLI/离线 SDK/IDE-LSP/AGE-UI/6 款应用/无源码树安装升级回退/1338-AMP 重放、三路独立恢复 0 字节收敛 `423e76159ec4d346…` 与 10 仓 `m8.m85-migration-freeze/1` 冻结清单交棒 M8.5-A，统一签收台账见 [m8-candidate-signoff-checklist.md](../../../auto-lang/docs/guides/m8-candidate-signoff-checklist.md)）
- [ ] T-06 · review / merge · 独立复核 Spark V-01～05、性能、失败样本及跨仓版本，交 M8.5 负责人。通过后按仓规合回 `main`、更新路线、规范、归档与清理。（物理删除盘上手写语法机留 **M8.5-E**）

## 5. 复审记录

### r1 历史记录

- 2026-12-20 · stage: new · PLAN-022 r1 · 规划草案落盘（`status: drafting`, `0/6`），等待 `PLAN-021` 与 M6 服务就绪后启动。

2026-12-21 · stage: new · PLAN-022 r2 · outcome: pass · next: 021 与所需 M6 服务交付并确认后进入 work。直读原型前移到 021 的 M5 部分，正式自举和恢复先于物理删除，修正 Python 归属。r1 无已执行证据，仍为 drafting，0/6。

2026-12-24 · stage: new · PLAN-022 r3 · outcome: pass · next: 021 已归档，待 M5 冻结输入及所需 M6 服务就绪后确认 T-01。依据用户裁定和 [Design 06](../design/06-aace-generated-auto-frontend.md#handoff)，修订 V-04、V-05 和 T-04～06。仅签 Spark，M8.5 接全平台双轨及最终退役。drafting 0/6，旧记录保留，尚无实施证据。

2026-12-27 · stage: m7-handoff · PLAN-022 r3 (4/6) · `auto-parser@216385f974` 与 `auto-lang` M7 (`PLAN-1496`～`1506`) 联合完成 V-01～V-04（T-01～T-04 闭环，统一签收台账见 `auto-lang/docs/guides/m7-bootstrap-signoff-checklist.md`）。T-05（M8 脱 RACE 全能力候选）与 T-06（M8.5-E 盘上旧手写文件物理清理与最终归档）保持 open 交接 M8 / M8.5。

2026-12-27 · stage: t05-m8-a2-fixes · PLAN-022 r3 (4/6, T-05/T-06 仍 open) · 在 `plan-022-m8-fixes` 分支完成 `auto-lang` `PLAN-1508` 所需三项上游修复并保持 Rust `aace_codegen.rs` 与纯 Auto `bootstrap/auto-parser-auto/` 100% 逐字节一致（40/40 模块 4,283,293 B 零差异）：(1) `aace_gen_parser.at` 将 `hints` 及 `p_root_failure_wrap`/`p_recover_rule`/`p_parse_finish` 的 `kids` 分页为 `List<List<int>>`（匹配 `aac/syntax/syntax_parse.at` 并同步 32M step 护栏），消除 500 KB 模块 `trap:ListIndex`；(2) `aace_frontend_rt.at::rt_paged_append_slice` 关键字局部变量 `var take` 重命名为 `var chunk`（全 5 生成模块与 10 生成器模块扫描零其余关键字冲突，5/5 `aac` 生成模块零诊断自解析通过）；(3) 拆解 `gx_compile.at`（`gx_run_pipeline` 1034→232 行 / 310→123 locals / 210→15 branches、`encode_canonical_bytes`、`parse_steps_node`）与 `gx_emit_modules.at`（`emit_full_lexer`、`emit_full_parser`），实测全 10 模块 `bootstrap/auto-parser-auto/` 通过 `av-core` 校验 `analysis_bytes = 7,040,384 B (6.71 MiB <= 16.00 MiB)`（较 63.9 MiB 下降 9.5×）。`plan022_pure_auto_generator` 6/6、`plan020` 5/5、`plan027` 12/12、`plan028` 4/4、`auto-parser-core` 23/23 全部通过。

2026-12-27 · stage: m8-handoff · PLAN-022 r3 (5/6, T-01～T-05 闭环，T-06 留 M8.5-E) · `auto-parser/main@58dfaa8437` 联合 `auto-lang` M8 全三批 10/10 案（`PLAN-1507`～`1516`）完成 V-05 全部实证与 Spark 联合签收（`v0.6-M8`，统一签收台账见 `auto-lang/docs/guides/m8-candidate-signoff-checklist.md`）。盘上 5 份旧手写语法源码零改动保留供 RACE 参考，物理删码与最终归档（T-06）保持 open 移交 **M8.5-E**。
