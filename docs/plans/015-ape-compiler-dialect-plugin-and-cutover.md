---
plan_id: PLAN-015
status: drafting
feature_name: Phase 5B：APE compiler.dialect/v1 插件契约与 .apepkg 动态方言闭环
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 1
current_step: 0
total_steps: 6
depends_on: [PLAN-011, PLAN-012, PLAN-014]
---

# PLAN-015: Phase 5B — APE `compiler.dialect/v1` 插件契约与 `.apepkg` 动态方言闭环

> **架构设计**：[04-overlay-dialect-v2-and-codegen.md](../design/04-overlay-dialect-v2-and-codegen.md) §2.4 · 上游对齐：[auto-lang Design 70 (APE)](../../../auto-lang/docs/design/70-auto-plugin-engine.md)

## 1. 目标

完成从“工具链”到“生态插件机制”的最后闭环：让任意第三方或业务仓（如 `auto-ui`、`auto-man`、`auto-shell`）只需发布一个经过签名的 **`.apepkg` 方言插件包**，无需修改 `auto-lang` 编译器源码或重编编译器二进制，即可在 `ace-core` / `auto-man` 中即插即用新方言（同时支持热更新、回滚与权限隔离）。

1. 在 `auto-lang/crates/auto-ape` 定义正交的 **`compiler.dialect/v1`** 贡献点与载荷/权限校验合同；
2. 扩展 `auto-parser pack` / `inspect-pkg` 支持将 `grammar.apg`（含 Overlay）+ `dialect.apd`（编译校验后的 `dialect-schema/2`）+ 可选 `lower.abc`（Level 2 CTE 降落插件）封装并 Ed25519 签名进 `.apepkg`；
3. 在 `ace-core::source::domain`（及 `auto-man` 宿主侧试点）打通从 `PackageStore` 按需发现、验签、加载、代际切换与故障回滚的动态方言插件全链路；
4. 验证成熟插件通过 `PLAN-014` `auto-parser codegen` 一键晋升为静态内置代码的平滑路径。

非目标：不建立远端商业插件市场；不开放编译期 `fs`/`net`/`process`/`ffi` 任意宿主权限给插件；不迁移全部历史 UI/AGE 代码（仅以代表性真实外部方言包完成端到端闭环验证）。

## 2. 架构与接口合同

### 2.1 `auto-ape` 新增贡献点

- 常量：`pub const COMPILER_DIALECT_POINT: &str = "compiler.dialect/v1";`（登记入 `crates/auto-ape/src/pkg.rs::Contribution::verify_decl` 白名单）；
- 贡献描述符字段约束：
  - `point`: `"compiler.dialect/v1"`
  - `language`: 方言 ID（如 `"pac-config"` / `"age-lite"`）
  - `suffixes`: 关联文件后缀或显式激活键
  - `payload`: 指向包内 `dialect_manifest` / 资源包（含 `grammar.apg`、`dialect.apd`、可选 `lower.abc` 的摘要绑定）
  - **权限红线**：默认零宿主权限；`lower.abc` 仅允许纯计算 CTE 预算（fuel / 内存 / 最大输出节点数 / 取消令牌），请求越权 capability（如 `fs.workspace.read`、`net.http`、`process.task`）在安装与加载期 fail-closed 拒止。

### 2.2 `.apd` 编译态方言容器与 `auto-parser pack`

- 定义 `dialect.apd`（Magic `b"APD1"` + schema 版本 + 绑定 `GrammarId` + `BLAKE3` 校验和），确保装载时 `dialect.apd` 的 `GrammarId` 与同包 `grammar.apg` 严格匹配；
- `auto-parser pack <dir> -o <dialect.apepkg>` 自动检测 `dialect.at`（与可选 `lower.abc`），生成 `compiler.dialect/v1` 贡献条目并支持 `--sign-key` Ed25519 签名；
- `auto-parser inspect-pkg` 输出 `.apg`/`.apd`/`.abc` 摘要与绑定一致性校验结果。

### 2.3 动态加载与热重载事务

- 沿用 `auto-ape::PackageStore` 既有原子索引、代际切换、回滚与排空机制：
  - **首次命中**：仅当用户代码显式激活该方言时才验签解码 `.apg` / `.apd` / `.abc`；
  - **热更新**：新版本旁路验签 + 静态校验（Overlay 冲突 / `GrammarId` / ABC verify），全部通过才原子切代；失败保留上一可用版本继续服务；
  - **隔离红线**：旧 `CheckedModule` 与缓存键绑定 `(plugin_id, version, grammar_id, apd_blake3, abc_blake3)`，插件更新后自动失效重验，绝不串代。

## 3. 验收标准（V-01..V-05）

- **V-01（`auto-ape` 契约与权限隔离）**：`compiler.dialect/v1` 通过 `auto-ape` 单元与负控测试；要求越权能力（`net.http`/`fs.*`/`process.*`）或 `grammar_id` 错配的包在安装/准入期被拒绝。
- **V-02（打包与验签）**：`auto-parser pack` 产出同时包含 `editor.syntax/v2` 与 `compiler.dialect/v1` 的复合 `.apepkg`（支持 Ed25519 签名）；`inspect-pkg` 校验通过；翻转 `.apg`、`.apd` 或 `.abc` 任一字节均被拒载。
- **V-03（真实宿主端到端闭环）**：在**不重编 `auto-lang` / `auto-man` 主二进制**的情况下，将外部真实方言包（精简 `AGE` 或 `pac.at`）通过 `sideload_apepkg` 安装并真实编译执行（`AV == A2R`），随后安装 v2 更新包（修改语法/脱糖行为）观察输出按新代变化且缓存自动失效。
- **V-04（失败回滚与唯一 `verify` 门）**：安装损坏或产生非法 HIR 类型的 v2 插件包时，候选被拒、旧版 v1 仍正常服务，诊断精准指向原源码。
- **V-05（全量门禁与红线）**：`auto-parser` 全工作区、`--no-default-features` 与 `auto-lang` 受影响固定组（`auto-ape`、`ace-source`）全绿，零新增警告。

## 4. 任务清单（T-01..T-06）

- [ ] **T-01**：冻结 `compiler.dialect/v1` 描述符 Schema、`APD1` 二进制容器、权限白名单与缓存键绑定规则
- [ ] **T-02**：在 `auto-lang/crates/auto-ape` 注册 `COMPILER_DIALECT_POINT` 并实现清单/权限/载荷完整性校验
- [ ] **T-03**：在 `auto-parser-core`/`auto-parser-dialect`/`auto-parser-cli` 实现 `APD1` 编解码、`pack` 复合打包与 `inspect-pkg` 校验
- [ ] **T-04**：在 `auto-lang/crates/core::source::domain`（及 `auto-man` 宿主试点）接通从 `PackageStore` 动态加载、代际切换与回滚
- [ ] **T-05**：执行真实外部方言包安装→执行→v2 热更新→损坏包回滚→越权拒绝端到端验收测试
- [ ] **T-06**：独立复审、按顺序合入双仓、更新设计/路线图文档并清理 `.wt/parser-015/`

## 5. 依赖、跨仓边界与风险

- **前置依赖**：`PLAN-011`、`PLAN-012`、`PLAN-014`（其中 `T-01`/`T-02` 在 `PLAN-012` 冻结 `dialect-schema/2` 后即可提前开展只读调研）。
- **跨仓布局**：需要兄弟 worktree 组 `D:/autostack/.wt/parser-015/{auto-parser, auto-lang}`（`auto-man` 联调时按需加入同组 sibling；严禁 junction/symlink）。
- **风险与缓解**：
  - *风险*：`auto-parser-core` 打包 `dialect.apd` 时若直接依赖 `auto-parser-dialect` 会破坏 Layer A 零语义红线。
  - *缓解*：`APD1` 外层字节容器校验（magic/checksum/GrammarId 头）放在 `auto-parser-core`（零语义依赖），语义编译 `dialect.at → .apd` 留在 `auto-parser-dialect`，`auto-parser-cli` 在启用 `dialect` feature 时串联两者。

## 6. 复审记录

- 2026-12-19 · stage: new · PLAN-015 r1 · 规划草案落盘（`status: drafting`, `0/6`），未建 worktree、未修改任何代码。待用户确认后开工。
