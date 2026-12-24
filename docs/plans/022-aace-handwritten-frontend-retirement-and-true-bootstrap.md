---
plan_id: PLAN-022
status: drafting
feature_name: "Phase 8C · M7 纯 Auto 自举与 M8 生产接管"
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-21
plan_revision: 2
current_step: 0
total_steps: 6
depends_on: [PLAN-021]
---

# PLAN-022 · M7 纯 Auto 自举与 M8 生产接管

[Design 06](../design/06-aace-generated-auto-frontend.md#handoff) · [Parser-021](archived/021-aace-frontend-integration-and-m4-m5-parity.md) · [M7 自举合同](../../../auto-lang/docs/design/78-v06-aace-and-product-architecture.md#bootstrap) · [M8 生产接管](../../../auto-lang/docs/design/78-v06-aace-and-product-architecture.md#cutover)

## 1. 目标

使 `auto-parser-auto` 从声明式语法源直接生成 AACE 使用的完整 Auto 前端。M7 在 `aace-dev` 内默认使用生成版，先证明不依赖旧实现即可完成原生自举和 Rust 源码恢复，再删除手写语法机。M8 在真实产品重建、安装与恢复均通过后切换生产默认入口。

## 2. 开工与交接

- **输入条件**　M5 由 021 先做 Auto 直读原型与 SDK 固化。022 主体接 021 已验接口、[语言仓 M4 首批](../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#spark-first) 和 M5 冻结清单，核 [M6 实际所需 Rust 服务](../../../auto-lang/docs/design/strategy/ace-ffi-completion-roadmap.md#v06-m6) 的逐项可用证据。缺失服务阻塞对应迁移，其他输入可先核对。M8 接 M7 正式结果。
- **分仓**　Spark 从 `auto-parser/main` 建 `plan-022-dev`，专树 `~/.codex/worktrees/parser-022/auto-parser`，同组只读对应语言仓提交。材料登记到 `~/autostack/plan-artifacts/parser-plan-022/`。语言仓的切换、清理、恢复及产品变更由各责任计划实施，在 Spark 各仓主检出统一取号。沿用 [独立分支约定](../../../auto-lang/docs/design/78-v06-aace-and-product-architecture.md#aace-dev)。分阶段复审并交付，M7 不等待本案 M8 部分归档。
- **历史证据**　[019 的三个输出](../specs/phase7-frozen-contracts.md) 使用 Rust 准备的 APIR1，020 的五文件由 Rust 工具发射。M7 要求 Auto 解析 Grammar、Schema、profile、Overlay 和方言映射，完成校验、合并、构造及发射，可复用语言仓 `aac/support/atom_data.at`。正式路径不能调用 Rust 解析器代读源码或预置下一代输出。
- **失败处理**　保留兼容种子、最后成功版本、独立预期与重建材料。缺种子、缺服务或模块摘要错误明确拒绝，不能静默退回旧前端。列明仍允许使用的原生服务及 rustc。保留上一代已验 ACE、Rust 快照和冻结 RACE 的独立恢复入口。

## 3. 验收标准（均未执行）

| ID | 验证动作 | 通过条件 |
|---|---|---|
| V-01 | 冻结版本后从构建及运行路径隔离手写语法机、旧表、Rust 生成器和 APIR1 制备，保留源码供独立对照。核实际加载、依赖图和调用记录 | 仅生成版驱动 AACE，规则与字段按同一版本的整型标识查询。故意移走必需生成文件或错配版本时受控失败。旧实现仍在磁盘时也不能被消费 |
| V-02 | 复验 021 的原固定组、四个 Overlay、八门语言、增量、语义和实际编译器源码。逐行复核 1375 的 `source.syntax`、数组、切片、绑定、源码变更、对象与空值等历史差异 | 共同语法逐字节核 CST、AST 和诊断，绑定、类型、结果与资源另有独立预期。真实前端缺口通过或有明确裁定。67 项 `AC-SCOPE-PYTHON` 按 [Gen1](../../../auto-lang/crates/auto-test-cases/src/ac_gen1.rs) 的 `use.py` 外部服务范围交责任方，保留状态及后续重验，不计缩进语法成果 |
| V-03 | 上一已验种子制备第一代，逐代用刚生成的编译器重建 Auto 生成器，再读同份语法源重生成五模块并编译后继代。隔离 Auto 二进制和手写 RACE 后用 AA2R 快照独立重建再生成 | 每代记录工具来源、输入、ABI 与五模块摘要。生成源码 Gen1、Gen2、Gen3 逐字节一致，篡改一字节被检出。原生 ABC 与机器产物按同宿主同目标的既定字段规则核固定点。恢复后再验行为、源码一致性和原生固定点，禁止手修快照 |
| V-04 | V-01 至 V-03 同一候选通过，独立复核并确认恢复可用后，再由语言仓删除 `syntax_program.at`、`syntax_lexer.at`、`syntax_parse.at`、`syntax_grammar_data.at` 及失效引用。重新干净构建并重跑 V-01 至 V-03 | 删除前能隔离，删除后能重建，真实代码、测试与制备脚本无残留调用。复验增量、性能与真实工程，形成 M7 候选及回退说明 |
| V-05 | M8 排除 Rust `project.rs`、`ace-frontend-autoparser` 及旧 Rust 生成器，重建 CLI、SDK、IDE、AGE、AutoUI、AutoOS 与应用，演练三条恢复路径 | Windows 核安装更新与回滚，Spark 核 ARM64 开发链，Aunix x64 核实际应用、Wayland、持久化和失败恢复。同版验收后才生产切换并冻结 RACE |

**验证入口**　同组固定两仓与依赖锁，在 Spark 设置 `RUSTC_WRAPPER=""`，以 `cargo test --workspace --offline -j 4` 覆盖历史组和拟增的纯 Auto 直读、篡改、隔离与生成对照。原 `bootstrap-verify` 仅作历史参考。语言仓按采用版本运行 `cargo t ace-aac ace-aac-frontend ace-aac-incremental ace-aac-host ace-aac-bridge ace-aac-gen1` 适用组与完整认证，Windows 加 `ace-aac-syntax`。T-01 锁定各代实际命令、必要预制与快照重建步骤，固定组不能替代整链自举。Spark 和 Windows 各验原生三代与恢复，Aunix x64 验 Linux 输出与产品，跨架构不比较机器码。

## 4. 任务清单

- [ ] T-01 · work · 接 021 与 M6 对应服务。在两仓明确写入方、版本、预制、工具和恢复入口，冻结独立预期及删除前的对照。V-01、V-02。
- [ ] T-02 · work · 接 T-01，在 `bootstrap/auto-parser-auto/` 补齐完整语法源直读与五模块发射。语言仓使生成版成为 AACE 研发默认，隔离手写路径并核受检结果，保留旧源码。V-01、V-02。
- [ ] T-03 · work · 接 T-02，完成原生三代、篡改负控及无 Auto 种子的 AA2R 快照恢复。逐项复核语料、服务和回退。V-01 至 V-03。
- [ ] T-04 · review / work · 独立核 T-03 同版证据。通过后语言仓删除旧语法机和表，重建并复验，交 M7-W、M7-A 和 M7 联签。V-04。
- [ ] T-05 · work · 接 M7 签收，M8 隔离 Rust 过渡桥，核产品迁移、恢复及两端验收。V-05。
- [ ] T-06 · review / merge · 独立复核 V-01 至 V-05、性能与失败样本、跨仓采用和冻结身份。更新路线、规范与归档，守卫通过后清理。

## 5. 复审记录

### r1 历史记录

- 2026-12-20 · stage: new · PLAN-022 r1 · 规划草案落盘（`status: drafting`, `0/6`），等待 `PLAN-021` 与 M6 服务就绪后启动。

2026-12-21 · stage: new · PLAN-022 r2 · outcome: pass · next: 021 与所需 M6 服务交付并确认后进入 work。直读原型前移到 021 的 M5 部分，正式自举和恢复先于物理删除，修正 Python 归属。r1 无已执行证据，仍为 drafting，0/6。
