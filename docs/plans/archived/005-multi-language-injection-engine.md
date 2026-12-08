---
plan_id: PLAN-005
status: archived
feature_name: 通用父子语言注入引擎（泛化 PLAN-1058）
author: [Antigravity]
created_at: 2026-12-08
updated_at: 2026-12-09
plan_revision: 1
current_step: 5
total_steps: 5
depends_on: [PLAN-003, PLAN-004]
---

# PLAN-005: 通用父子语言注入引擎（泛化 `PLAN-1058`）

## 1. 目标

在 Phase 1 稳定 CST / Query 模型与 `PLAN-004` `.apepkg` 容器基础上，将 `ace-syntax-runtime::autodown`（`PLAN-1058` 原型）的设计泛化为由外部配置文件驱动的 **通用 Parent-Child 混合语言注入引擎**：

1. **声明式注入规范（`injections.at`）**：
   - 定义 Atom 配置节点描述父文档中的注入宿主规则（如围栏信息串语言标签、正则/前缀边界或目标规则槽位、内容范围过滤规则与动态语言名解析）。
2. **多语言注入运行时（`InjectionSession`）**：
   - 支持从多个 `.apg` 包按语言 ID 按需加载并缓存 `GrammarProgram` / `CompiledScanner` / `HighlightProgram`；
   - 基于 `(parent_region_hash, child_lang)` 维护子解析树 `Rc` 共享缓存：编辑父层无关区域时不重解析子语言区间；跨越注入边界编辑时精确重算受影响区间并保持全文档 UTF-8 坐标映射精确对齐。
3. **CLI 联合视图**：
   - `auto-parser parse` 与 `auto-parser highlight` 支持 `--inject <lang=apg>...` 或注入目录，输出联合父子 CST、联合高亮区间及注入区间无损校对。

## 2. 验收标准（V-01..V-04）

- **V-01**：基于通用 `injections.at` 配置驱动 AutoDown/Markdown 围栏（嵌入 JSON / TOML / SQL 代码块），无需任何硬编码 Markdown 分支。
- **V-02**：在父层编辑普通段落时，未改动围栏的子语言 CST `Rc` 复用率为 `100%`。
- **V-03**：联合高亮区间严格按原文绝对字节偏移升序、无重叠，且跨语言编辑后与从头联合解析结果完全一致。
- **V-04**：打包 `.apepkg` 时可选携带并校验 `injections.at` 资源。

## 3. 任务清单

- [x] T-01 设计并校验 `injections.at` Atom Schema 与二进制序列化格式
- [x] T-02 实现基于 `ParserSession` 的通用 `InjectionSession` 与 `Rc` 子树复用缓存
- [x] T-03 实现联合 CST 投影与联合视口高亮合并器
- [x] T-04 接入 `parse`/`highlight` CLI 参数并编写 AutoDown + 多子语言端到端回归测试
- [x] T-05 独立复审、合并归档并清理 worktree

## 4. 复审记录

- 2026-12-08 · stage: draft · PLAN-005 r1 · 随 Phase 2 启动创建，待 `PLAN-004` 完成后按需启动。
- 2026-12-08 · stage: executing · PLAN-005 r1 · `PLAN-004` 已完成归档，正式启动通用父子语言注入引擎开发。
- 2026-12-09 · stage: archived · PLAN-005 r1 · 独立复审与全量验证通过（合并提交 `2caeaf0`）：
  - `cargo build --workspace --offline -j 4`、`cargo check --workspace --all-targets --offline -j 4` 全部退出 `0`，`auto-parser-core` / `auto-parser-cli` 零编译器警告；
  - `cargo test --workspace --offline -j 4` 43 项测试全部通过（`auto-parser-core` 19 项单元测试 + `plan001` 5 项 + `plan002` 5 项 + `plan003` 5 项 + `plan004` 5 项 + `plan005_injection_engine` 4 项），验证声明式 `injections.at` / `INJ1` 校验与 `.apg` 扩展、无硬编码 Markdown 的通用注入引擎、编辑父层段落时 `Rc::ptr_eq` 100% 子树复用、单围栏增量重解析等价性、联合高亮严格升序无重叠与父标签剥离、以及 `.apepkg` 携带 `injections.at` 侧载与负控拦截；
  - `auto-parser test grammars` 全量 4 个语言包（`autodown` / `json` / `sql` / `toml`）18/18 条语料测试全部通过；
  - `D:\autostack\.wt\parser-005\auto-lang` 工作区确认零改动（clean）。
