---
plan_id: PLAN-002
status: drafting
feature_name: 语料回归测试运行器、bench 与首批三大示范语法
author: [Antigravity]
created_at: 2026-12-08
updated_at: 2026-12-08
plan_revision: 1
current_step: 0
total_steps: 5
depends_on: [PLAN-001]
---

# PLAN-002: 语料回归测试运行器、`bench` 与首批三大示范语法

## 1. 目标

对标 `tree-sitter test` / `tree-sitter parse --time`，在 [PLAN-001](001-workspace-core-and-cli-mvp.md) 的基础上补齐面向语言包作者的自动化测试、基准测量与真实多语言语料库，并用 3 个典型通用语言验证与压力测试上游 `grammar-contract v1`：

1. **声明式语料测试运行器（`auto-parser test`）**：
   - 定义可读、零编程的语料格式（`corpus/*.txt`：头部测试名、源码输入、`---`、期望 CST S-expr、可选 `=== outline` / `=== edit <span=text>` 增量测试块）；
   - 每条语料自动强制执行三项 Oracle 断言：**期望 CST 树匹配（含空白无关/节点名比对模式）** + **100% 字节无损重建** + **若有 edit 步则增量 == Fresh 等价**；支持 `--update` 生成/刷新基线与 `--json` 汇总。
2. **解析性能基准工具（`auto-parser bench`）**：
   - 测量 `.grammar.at` 冷编译耗时、`.apg` 装载耗时、首次全量词法+解析耗时与吞吐（MB/s）、以及 N 轮局部编辑增量解析（Mean / P95 μs、子树/Token 复用率）。
3. **首批三大示范语言包（`grammars/`）**：
   - **`grammars/json/`**：对象、数组、数字、引号转义字符串、布尔/`null`、逗号恢复与嵌套对象；
   - **`grammars/toml/`**：表头 `[section]` / `[[array]]`、`dotted.key = value`、行内表、注释、基础值类型与 Outline（节声明树）；
   - **`grammars/sql/`**：`CREATE TABLE`、`SELECT ... FROM ... WHERE ... ORDER BY ...`、`INSERT`、`UPDATE`、Pratt 表达式优先级与 Outline（表/视图声明）。
4. **实测差距审计报告**：结合三大真实语法撰写过程中遇到的痛点，输出一篇实事求是的 `grammar-contract v1` 能力与限制盘点（如多行字符串、上下文相关字面量、缩进敏感边界），作为 Phase 2（`PLAN-006`）输入。

## 2. 验收标准（V-01..V-05）

- **V-01（语料运行器正负控）**：`auto-parser test grammars/` 能发现并跑通全部三大语言语料；故意破坏某条预期 S-expr 或某条文法产生 `ERROR` 节点Mismatch 时，CLI 明确报出 diff 与失败用例数且非零退出。
- **V-02（JSON 语言包闭环）**：覆盖合法嵌套、科学计数法/转义字符及缺逗号/缺右花括号错误恢复，无损还原 100% 且局部值改写增量 == Fresh。
- **V-03（TOML 语言包闭环）**：覆盖标准 `[section]`、数组表、字符串/数值/数组及错误恢复，Outline 正确提取所有节名。
- **V-04（SQL 语言包闭环）**：覆盖常见 DDL/DML 语句与带嵌套括号的二元/比较/逻辑 Pratt 表达式，无左递归报错且优先级解析准确。
- **V-05（`auto-parser bench` 真实测量）**：能针对生成的 100KB+ 合成文档（如大 JSON/SQL）跑出冷启、全量解析吞吐与增量 edit P95 μs（无硬编码数值）。

## 3. 任务清单

- [ ] T-01 在 `auto-parser-core` 设计并实现 `CorpusParser`（用例解析、结构匹配比对与彩色/文本 Diff 渲染、`--update` 更新器）
- [ ] T-02 在 `auto-parser-cli` 接入 `auto-parser test` 与 `auto-parser bench` 命令（支持目录扫描与 `--json`）
- [ ] T-03 编写 `grammars/json/`、`grammars/toml/`、`grammars/sql/` 的 `grammar.at`、典型 `.sample` 文件及完整 `corpus/`（含正面、错误恢复与增量编辑用例）
- [ ] T-04 用真实大文档跑通 `auto-parser test` 与 `auto-parser bench`，并整理《`grammar-contract v1` 示范语言实测能力边界与 Phase 2 扩展输入》
- [ ] T-05 独立复审、验证离线全测通过、合并归档并清理 worktree

## 4. 复审记录

- 2026-12-08 · stage: draft · PLAN-002 r1 · 随 `auto-parser` 建仓一并创建，待 `PLAN-001` 完成后启动。
