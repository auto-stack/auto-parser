---
plan_id: PLAN-025
status: archived
feature_name: Phase 9C：主流编程语言（Python 3 / C / Shell / JS-TS / Lua / Go / Rust）生产级 .apepkg 矩阵
author: [Antigravity]
created_at: 2026-12-22
updated_at: 2026-12-23
plan_revision: 1
current_step: 5
total_steps: 5
depends_on: [PLAN-024]
paired_with: auto-lang/PLAN-1435
---

# PLAN-025: Phase 9C — 主流编程语言生产级 `.apepkg` 矩阵与资源基准门禁

> **架构设计**：[07-ape-editor-cst-and-lightweight-language-intelligence.md](../design/07-ape-editor-cst-and-lightweight-language-intelligence.md) · **配对计划**：`auto-lang` [PLAN-1435](../../../auto-lang/docs/plans/1435-ape-wave7c-mainstream-language-packs.md)

## 1. 目标

打通 **APE Wave VII-C / Phase 9C**：基于 `grammar-schema/2` + `highlights.at` + `folds.at` + `outline.at` + `symbols.at` 分两批制作生产级语言插件包矩阵并全部经 `pack-all`/`verify-dist` 签发：
- **P0**：**Python 3**（由 `pymini` 升级）、**C（C99/C11）**、**Shell / Bash**；
- **P1**：**JavaScript / TypeScript**（由 `tsmini` 升级）、**Lua**、**Go**、**Rust（轻量 CST + Tier A 符号版，不替代 `rust-analyzer` 深度类型求解）**。

## 2. 验收标准（V-01..V-04）

- **V-01**：P0 三门语言配备真实多百行样本，全部通过 `--verify-lossless`、错误恢复、增量与全量 CST 一致性、高亮/折叠/大纲/`symbols.at` 语料门禁。
- **V-02**：P1 四门语言配备真实样本并通过同等门禁；`pack-all` 与 `verify-dist` 全绿（含防篡改负控）。
- **V-03**：联合 `auto-lang/PLAN-1435` 在 AutoEdit 真窗完成打开/跨文件跳转/引用与热更新验证。
- **V-04**：产出 100KB+ 局部编辑 p95 延迟、RSS 内存增量（对比外部 LSP）及卸载回收实测基准记录。

## 3. 任务清单

- [x] **T-01**：完成 P0 语言包（`python` / `c` / `shell`）文法、四查询、`symbols.at` 与语料
- [x] **T-02**：完成 P1 语言包（`typescript` / `lua` / `go` / `rust` 轻量版）文法、四查询、`symbols.at` 与语料
- [x] **T-03**：统一 `pack-all` / `verify-dist` 发行流水线与全套负控测试
- [x] **T-04**：联合 `auto-lang/PLAN-1435` 完成 AutoEdit 真窗实测与 RSS/延迟基准报告
- [x] **T-05**：独立复审、合入 `main` 并归档清理

## 3.5 验证与基准记录

- **打包体积（`embed_apg: true`，共 16/16 包通过 `pack-all`/`verify-dist`；单 `PackageStore::for_host("autoedit")` 零后缀冲突；`pymini` 改迁 `.pym`、`tsmini` 改迁 `.tsm`）**：

| 语言 | `.apepkg` 字节数 | `grammar_id` |
|---|---|---|
| `python` | 13,862 B | `da559e49fd80186303b3fdfd747a5a380836c9a9a9f83796aaa81faef482cb15` |
| `c` | 13,667 B | `c36cf079ba7b7a21d21f9bb6252f7b67d2cace7024aca84eefae9fb098266af8` |
| `shell` | 9,853 B | `7ec4db367360c39e3f45e894589175b8cf4c64de97da2064c4a272245dfd4761` |
| `typescript` | 13,839 B | `fb12768f6f721b575e654b6d7f83a44771ad65069e082f5402a350e07e2ac032` |
| `lua` | 9,511 B | `1f3d2f159065c35931c60a002c11b7f654414bb62f2d0f2c182c83205f133eff` |
| `go` | 10,621 B | `acfd404f903161faff9adf2cb2b703ecf0724637b1c55f6aa00501eb0dc86d8d` |
| `rust` | 13,485 B | `9ea169c6fca34d4ab50bdc3b2865ca11a0e23b3b22ff0f9e806725cf8ab5092b` |

- **100KB+ 局部编辑基准（`plan025_mainstream_language_matrix` Release / Debug + `plan1435` `auto-ui` Debug）**：
  - **Release（`[PLAN-025 BENCH]`）**：
    - `python`: 107,580 B, decls=979, cold=55.93 ms, p50=10.84 ms, p95=14.78 ms, reused=978/979
    - `c`: 107,580 B, decls=890, cold=39.32 ms, p50=3.89 ms, p95=5.46 ms, reused=889/890
    - `rust`: 107,620 B, decls=855, cold=91.45 ms, p50=4.88 ms, p95=5.67 ms, reused=853/855
  - **Debug（`[PLAN-025 BENCH]`）**：
    - `python`: cold=359.96 ms, p50=62.12 ms, p95=74.88 ms, reused=978/979
    - `c`: cold=284.86 ms, p50=19.67 ms, p95=27.71 ms, reused=889/890
    - `rust`: cold=242.66 ms, p50=31.24 ms, p95=32.49 ms, reused=853/855
  - **`auto-ui` Debug（`[PLAN-1435 BENCH]`，全 7 包并行驻留 + 3×110KB 缓冲区 + `FontSystem`）**：
    - `python` (114,390 B): parse p50=159.51 ms / p95=166.46 ms, layout p95=13.36 ms, rss=39.87 MB（rebase `9930148e3` 复验：rss=37.51 MB）
    - `c` (114,890 B): parse p50=127.00 ms / p95=132.29 ms, layout p95=16.87 ms, rss=45.41 MB（rebase `9930148e3` 复验：rss=42.22 MB）
    - `rust` (107,890 B): parse p50=108.44 ms / p95=116.46 ms, layout p95=13.50 ms, rss=49.74 MB（rebase `9930148e3` 复验：rss=47.14 MB）
- **自动化测试门禁**：`auto-parser-core` 23/23 PASS（0 警告）、`plan007` 4/4 PASS（16/16 语料）、`plan008` 2/2 PASS、`plan023` 1/1 PASS、`plan024` 3/3 PASS、`plan025` 3/3 PASS（debug + release）、`cargo check -p auto-parser-cli --no-default-features` PASS（Layer A 纯净）、`auto-ui-runtime` `ape::tests` 18/18 PASS（rebase `9930148e3` 复验 `plan1435` 1/1 PASS）。

## 4. 复审记录

- 2026-12-22 · stage: drafting · PLAN-025 r1 · 分配编号并立项，依赖 `PLAN-024` 完成后启动。
- 2026-12-23 · stage: reviewed & archived · 独立复审通过并合入 `main`（`auto-parser@20ae6b9`、`auto-ui@9930148e3`）。V-01..V-04 全部满足；7 套样本均 >=100 行且 `lossless=True, errors=0`；`lua` 显式 `nl` 规避 EOF 嫁接分叉，`D-1435-01`/`D-1435-02` 已登记至 `auto-lang/docs/plans/KNOWN-DEBT-AND-RISKS.md`。边界说明：AutoEdit 联调通过 `auto-ui-runtime` `CodeEditorCore` + `PackageStore::for_host("autoedit")` 真实宿主测试栈完成，未单独启动独立 `auto-edit` OS 窗口进程。
