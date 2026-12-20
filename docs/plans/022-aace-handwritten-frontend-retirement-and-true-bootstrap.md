---
plan_id: PLAN-022
status: drafting
feature_name: Phase 8C：删除手写 AACE 前端、真纯 Auto 自举闭环与 M8 终局接管
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 0
total_steps: 6
depends_on: [PLAN-021]
---

# PLAN-022: Phase 8C — 删除手写 AACE 前端、真纯 Auto 自举闭环与 M8 终局接管

> **架构设计**：[06-aace-generated-auto-frontend.md](../design/06-aace-generated-auto-frontend.md) §4、§5
> **前置门（硬约束）**：依赖 `PLAN-021`（M4/M5 并行 0-Diff 对账完成）及 `auto-lang` **M6（Rust FFI 服务强化）** 就绪；归属 `auto-lang` v0.6 **M7（AACE 完整自举）** 与 **M8（AACE 主力替换）**。

## 1. 目标

实现 `auto-parser` 与 AACE 的终局愿景——**生产版 ACE = 100% 纯 Auto 实现的 AACE，且其整个前端由 `auto-parser` 生成的纯 Auto 代码构成，零手写前端、零 Rust `project.rs` 依赖**：

- **切换与删除手写前端（M7）**：AACE 默认且唯一使用 `auto-parser` 生成的 `aace_gen_*.at` + 极薄 `aace_frontend_rt.at`，**物理删除手写的 `syntax_program.at`、`syntax_lexer.at`、`syntax_parse.at` 及 390 KB hex 裸表 `syntax_grammar_data.at`**；同步将 `aac/source/` 与 `aac/semantics/` 的高频字符串比对迁移至编译期整型 `KIND_*` / `FIELD_*`。
- **前端/源层语料清零（M7）**：随 M7 共享层一并清零 `PLAN-1375` 记录的前端/源层未闭项（`source.syntax` 7、`array-type-syntax` 9、`array-slice` 9、`syntax-bindings` 8、`source-change` 3、`objects-null` 前端交界及依赖缩进栈的 67 条 `AC-SCOPE-PYTHON`）。
- **真端到端纯 Auto 自举（M7）**：复用 AACE 现成的 `aac/support/atom_data.at`（66 KB）与生成式前端，升级 `auto-parser-auto` 从“消费 Rust `APIR1`”变为“**纯 Auto 直读 `.at` 语法源码 → 直接生成 AACE 前端 `.at` 模块**”，与 AAC / AAV / AA2R 一并纳入 **Gen1 == Gen2 == Gen3（0-Byte-Diff）** 三代固定点与无 Auto 种子的 AA2R Rust 快照恢复。
- **退役旧 Rust 过渡桥（M8）**：随手写 RACE 在 M8 冻结隔离，正式退役旧 Rust `project.rs` 与 `PLAN-016..018` 引入的 `ace-frontend-autoparser` 过渡胶水。

## 2. 边界与约束

- **先证后删**：必须在冻结提交上通过全部 `V-01..V-03` 且无回退需求后，才能物理删除手写 `aac/syntax/` 解释器文件。
- **禁止隐藏回退**：M7/M8 隔离构建中故意移除 Rust `auto-parser` 或 RACE 种子时必须受控失败，禁止静默调用旧实现。
- **跨平台分列**：Spark Linux ARM64 与 Windows AMD64 分别记录宿主三代固定点；Aunix AMD64 记录目标输出与发行安装恢复证据，跨架构不混比二进制固定点。

## 3. 验收标准（V-01..V-05）

- **V-01（手写前端彻底清零）**：`aac/syntax/` 中手写 `syntax_program.at`、`syntax_lexer.at`、`syntax_parse.at` 与 `syntax_grammar_data.at` 已物理删除，全仓零残余引用；下游 `aac/source/` 与 `aac/semantics/` 切换至静态整型 `KIND_*`/`FIELD_*`。
- **V-02（前端语料缺口清零）**：M7 共享层前端/源层必验矩阵（含 `source.syntax`、`array-type-syntax`、`array-slice`、`syntax-bindings`、`source-change` 及 67 条 `AC-SCOPE-PYTHON`）逐行有实跑 PASS 或经裁定的明确依据，无未解释失败。
- **V-03（真纯 Auto 端到端自举不动点）**：`auto-parser-auto` 不经任何 Rust `APIR1` 预编译，纯 Auto 读取 `.at` 语法源码 + Overlays 直接发射 AACE 前端 `.at`，在 `Gen1 → Gen2 → Gen3` 上达成 0-Byte-Diff（含 1 字节篡改负控）并随 AA2R Rust 快照独立重建通过。
- **V-04（M8 无 RACE / 无 Rust `project.rs` 独立构建）**：隔离手写 RACE 与 `ace-frontend-autoparser` 过渡层后，CLI / SDK / IDE / AutoOS / AutoUI / AGE 真实产品全部由「纯 Auto AACE + `auto-parser` 生成式前端」构建与运行通过；三条工具链恢复路径可演练。
- **V-05（收官归档）**：记录最终自举收据、性能对照、删除清单与跨仓标签身份，同步更新两仓规范文档并归档 `PLAN-022`。

## 4. 任务清单（T-01..T-06）

- [ ] T-01 · 将 AACE 默认且唯一前端切换为生成式 `aace_gen_*.at`，迁移 `aac/source/` 与 `aac/semantics/` 至整型 `KIND_*`/`FIELD_*`。
- [ ] T-02 · 物理删除手写 `syntax_program.at`、`syntax_lexer.at`、`syntax_parse.at` 与 `syntax_grammar_data.at`，验证全仓零残余引用。
- [ ] T-03 · 协同 M7 共享层清零前端/源层语料缺口（含 `AC-SCOPE-PYTHON` 67 条缩进栈用例）。
- [ ] T-04 · 复用 `aac/support/atom_data.at` 升级 `auto-parser-auto` 实现纯 Auto 直读 `.at` 语法源码 → 生成 AACE 前端 `.at`，跑通 `Gen1==Gen2==Gen3` 与 AA2R Rust 快照恢复。
- [ ] T-05 ·（M8）随 RACE 冻结退役 `project.rs` 与 `ace-frontend-autoparser` 过渡层，完成隔离构建、产品实测与三条恢复路径演练。
- [ ] T-06 · 独立复审、记录终局收据与删除清单、归档 `PLAN-022` 并完成工作树与材料清理。

## 5. 复审记录

- 2026-12-20 · stage: new · PLAN-022 r1 · 规划草案落盘（`status: drafting`, `0/6`），等待 `PLAN-021` 与 M6 服务就绪后启动。
