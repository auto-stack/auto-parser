# AutoParser Agent Guidelines & Workflows

## Standard (Design + Plan + Worktree) Workflow

All AI coding assistants working in `auto-parser` follow AutoStack repository discipline.

**Spark 路径**　主检出为 `~/autostack/auto-parser`。下文 D 盘示例用于 Windows。Spark 专树按 `~/.codex/worktrees/parser-<NNN>/auto-parser` 同组平铺，材料登记到 `~/autostack/plan-artifacts/parser-plan-<NNN>/`。先核 `git worktree list`，在途计划沿用原树。Bash 用 `export RUSTC_WRAPPER=""`，Cargo 保留 `--offline -j 4`。

> **Worktree 布局与红线（Plan 529）**：
> - `main` 分支保持零代码 WIP，仅允许计划簿记类改动（`docs/plans/**`、`.next-id`、`docs/design/**`）；
> - 特性开发与 Bug 修复使用独立 sibling-group worktree：
>   `D:/autostack/.wt/parser-<NNN>/auto-parser`（分支 `plan-<NNN>-dev`，基面钉 `main`），
>   若跨仓依赖 `auto-lang` 开发则在同一组目录下检出兄弟仓 `D:/autostack/.wt/parser-<NNN>/auto-lang`；
> - AACE 生成器工作从本仓 `main` 建独立专树，复审后只回 `main`。M4～M8 只在 Spark Linux ARM64 开发验收，生产默认 RACE，Windows 和 Aunix 验收及正式替换交 M8.5。
> - [M5 第三批 Parser-028](docs/design/roadmap.md#m5-third) 可与语言仓 1455 及第二批并行并独立归档。只读同组指定语言仓提交，分记 C4 原件、构建依赖及读取器版本。禁止借用 1455、1457～1459 专树或产物，禁止改动生成器锁、SDK、宿主和合流候选。新版本须显式交接，不能通过跟随本仓 `main` 自动采用。
> - 以 [1455 生效记录](../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#mainline) 判定语言仓主线。生效后语言案按实际 `master` 移交，本仓不换树。按 [Design 06 §4.2](docs/design/06-aace-generated-auto-frontend.md#m5-overlay-reader) 核差额并复验，归档后交接收方补证。失败或回退暂停语言主线采用，保留已验组合。
> - **禁止在 worktree 内创建任何 junction/symlink**；
> - 移除任何 worktree 前**必须**先执行：
>   `pwsh -NoProfile -File D:/autostack/wt-guard.ps1 D:/autostack/.wt/parser-<NNN>/auto-parser`
>   （必须输出 `clean` 才允许移除）。
> - 计划证据与临时产物统一置于 `D:/autostack/plan-artifacts/parser-plan-<NNN>/`（`docs/plans/attachments/` 整目录不入 git），merge 归档时折叠摘要进计划文档的复审记录后整体删除。

---

### 1. Task Sizing & Triage

- **L0（轻微修正）**：拼写/注释/1-2 行小修仍走轻量 worktree `D:/autostack/.wt/fix-<slug>/auto-parser`，验证并提交后合回 `main`。
- **L1（特性/模块任务）**：
  1. 按 2026-12-21 用户裁定，各仓新计划只在 Spark 主检出分配。auto-parser 在 Spark 的 `main` 从 `docs/plans/.next-id` 取号，核在途和 `archived/` 后原子递推，计划与取号簿一起提交。Windows 及其他检出沿用 Spark 的提交、编号和文件名。auto-lang 由 Spark 的 `master` 运行 `bash scripts/new-plan.sh <slug>`，按各仓编号互引。
  2. 编写 `docs/plans/<NNN>-<slug>.md`（`status: drafting` → 确认后 `executing`）；
  3. 在 `D:/autostack/.wt/parser-<NNN>/auto-parser`（分支 `plan-<NNN>-dev`）完成全部代码实现、构建与测试；
  4. **环境变量纪律**：Cargo 命令统一设置 `$env:RUSTC_WRAPPER=""` 且使用 `--offline -j 4`；若路径依赖导致 `Cargo.lock` 被意外改动且非本计划意图，提交前恢复之。
- **L2（架构级任务）**：先在 `docs/design/` 更新正式架构文档，再拆分为多个可独立验收的 `PLAN-NNN` 顺序执行。

### 2. Independent Review & Archiving

- 合入 `main` 前执行独立复审（核对 `V-01..` 逐条真跑证据、零 workaround、触面零新增编译警告）。
- 复审通过并 `--ff-only` 合并回 `main` 后：
  1. 将完整验证摘要写入计划文件的复审记录（028 为 §9，旧案沿用原章节），全部任务打 `[x]`，置 `status: archived`；
  2. `git mv docs/plans/<NNN>-<slug>.md docs/plans/archived/<NNN>-<slug>.md`；
  3. 同步更新 `docs/design/roadmap.md`（及受影响的 `docs/design/*.md`）后提交归档。
  4. 执行 `wt-guard.ps1` 检查 → 移除 worktree → 删除 `plan-<NNN>-dev` 分支 → 清理 `D:/autostack/plan-artifacts/parser-plan-<NNN>/`。
