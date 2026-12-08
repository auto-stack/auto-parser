# AutoParser Agent Guidelines & Workflows

## Standard (Design + Plan + Worktree) Workflow

All AI coding assistants working in `D:\autostack\auto-parser` must follow AutoStack repository discipline:

> **Worktree 布局与红线（Plan 529）**：
> - `main` 分支保持零代码 WIP，仅允许计划簿记类改动（`docs/plans/**`、`.next-id`、`docs/design/**`）；
> - 特性开发与 Bug 修复使用独立 sibling-group worktree：
>   `D:/autostack/.wt/parser-<NNN>/auto-parser`（分支 `plan-<NNN>-dev`，基面钉 `main`），
>   若跨仓依赖 `auto-lang` 开发则在同一组目录下检出兄弟仓 `D:/autostack/.wt/parser-<NNN>/auto-lang`；
> - **禁止在 worktree 内创建任何 junction/symlink**；
> - 移除任何 worktree 前**必须**先执行：
>   `pwsh -NoProfile -File D:/autostack/wt-guard.ps1 D:/autostack/.wt/parser-<NNN>/auto-parser`
>   （必须输出 `clean` 才允许移除）。
> - 计划证据与临时产物统一置于 `D:/autostack/plan-artifacts/parser-plan-<NNN>/`（`docs/plans/attachments/` 整目录不入 git），merge 归档时折叠摘要进计划文档的复审记录后整体删除。

---

### 1. Task Sizing & Triage

- **L0（轻微修正）**：拼写/注释/1-2 行小修仍走轻量 worktree `D:/autostack/.wt/fix-<slug>/auto-parser`，验证并提交后合回 `main`。
- **L1（特性/模块任务）**：
  1. 在 `main` 从 `docs/plans/.next-id` 读取下一个 `<NNN>` 编号并原子递推 `.next-id`；
  2. 编写 `docs/plans/<NNN>-<slug>.md`（`status: drafting` → 确认后 `executing`）；
  3. 在 `D:/autostack/.wt/parser-<NNN>/auto-parser`（分支 `plan-<NNN>-dev`）完成全部代码实现、构建与测试；
  4. **环境变量纪律**：Cargo 命令统一设置 `$env:RUSTC_WRAPPER=""` 且使用 `--offline -j 4`；若路径依赖导致 `Cargo.lock` 被意外改动且非本计划意图，提交前恢复之。
- **L2（架构级任务）**：先在 `docs/design/` 更新正式架构文档，再拆分为多个可独立验收的 `PLAN-NNN` 顺序执行。

### 2. Independent Review & Archiving

- 合入 `main` 前执行独立复审（核对 `V-01..` 逐条真跑证据、零 workaround、触面零新增编译警告）。
- 复审通过并 `--ff-only` 合并回 `main` 后：
  1. 将完整验证摘要写入计划文件 `§4 复审记录`，全部任务打 `[x]`，置 `status: archived`；
  2. `git mv docs/plans/<NNN>-<slug>.md docs/plans/archived/<NNN>-<slug>.md`；
  3. 同步更新 `docs/design/roadmap.md`（及受影响的 `docs/design/*.md`）后提交归档。
  4. 执行 `wt-guard.ps1` 检查 → 移除 worktree → 删除 `plan-<NNN>-dev` 分支 → 清理 `D:/autostack/plan-artifacts/parser-plan-<NNN>/`。
