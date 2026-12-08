---
plan_id: PLAN-005
status: executing
feature_name: 通用父子语言注入引擎（泛化 PLAN-1058）
author: [Antigravity]
created_at: 2026-12-08
updated_at: 2026-12-08
plan_revision: 1
current_step: 1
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

- [ ] T-01 设计并校验 `injections.at` Atom Schema 与二进制序列化格式
- [ ] T-02 实现基于 `ParserSession` 的通用 `InjectionSession` 与 `Rc` 子树复用缓存
- [ ] T-03 实现联合 CST 投影与联合视口高亮合并器
- [ ] T-04 接入 `parse`/`highlight` CLI 参数并编写 AutoDown + 多子语言端到端回归测试
- [ ] T-05 独立复审、合并归档并清理 worktree

## 4. 复审记录

- 2026-12-08 · stage: draft · PLAN-005 r1 · 随 Phase 2 启动创建，待 `PLAN-004` 完成后按需启动。
- 2026-12-08 · stage: executing · PLAN-005 r1 · `PLAN-004` 已完成归档，正式启动通用父子语言注入引擎开发。
