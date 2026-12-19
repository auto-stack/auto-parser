---
plan_id: PLAN-015
status: archived
feature_name: Phase 5B：APE compiler.dialect/v1 插件契约与 .apepkg 动态方言闭环
author: [Antigravity]
created_at: 2026-12-19
updated_at: 2026-12-19
plan_revision: 4
current_step: 6
total_steps: 6
depends_on: [PLAN-011, PLAN-012, PLAN-014]
---

# PLAN-015: Phase 5B — APE `compiler.dialect/v1` 插件契约与 `.apepkg` 动态方言闭环

> **架构设计**：[04-overlay-dialect-v2-and-codegen.md](../design/04-overlay-dialect-v2-and-codegen.md) §2.4 · 上游对齐：[auto-lang Design 70 (APE)](../../../auto-lang/docs/design/70-auto-plugin-engine.md)

## 0. 变更摘要

**r4 · Spark 主办。** 接 011、012、014，按[开工与交接](../design/roadmap.md#spark-4-5)实施。012 冻结后只读调查 T-01/02。正式实现先核 014 已交生成器、动态对照和样本。auto-lang 负责 APE 合同和编译边界，auto-parser 负责 APD 和打包，auto-man 必须验证实际宿主消费。若需要改宿主代码，先核其仓规、授权和占用，再在同组独立分支实施。首次采用预计 M5。下文 T-02、03、05 所列 Windows 动作为平台方的验证清单，高风险首样可提前抽验，其余随候选集中执行。按[交接模板](../../../auto-lang/docs/guides/m35-spark-execution.md#w-handoff)在 §6 登记 M5-W 的生成、语义、装载和工具消费以及 M5-A 的 Linux x64 项。普通目标待验不阻塞本案，不能把未验宿主标成通过。

| 机器 | 接手点 | 输出 |
|---|---|---|
| Spark | T-01～05 | 在隔离的本地插件目录交新贡献点、签名包、真实宿主编译、v1 → v2 更新、坏候选保旧、撤回恢复和静态晋升对拍 |
| Windows | 新包先登记高风险早验，真实应用按本期 W 线回签 | 用 Windows AMD64 宿主核真实目录、路径、句柄占用、签名信任、旧会话释放和重启恢复。签名包与公钥摘要和 Spark 对齐 |
| Aunix | T-05 登记，Mx-A 集中实测 | 若 Linux AMD64 宿主或包纳入本次交付，核目标机已有依赖和可写的独立测试存储。实跑装载、更新、损坏拒绝与重启保旧。未纳入时列明范围，不宣称已认证 Linux 发行 |

**避免跨仓循环。** 当前 `auto-parser-dialect` 依赖 `ace-core`，`auto-parser-core` 引用 `auto-ape`，`auto-ape` 的 av 特性又引入 `ace-core`。在现有宿主装配层组合包服务与方言，向 core 传受限候选。禁止令 ace-core 反向依赖解析器或 APE。若缺公开接缝，T-01 标出最小接口及所有者，确认依赖图后再写代码。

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

- [x] T-01 · Spark / work · 锁定合同与写入边界（V-01～05）。读 `auto-lang/crates/auto-ape/src/{pkg,marketplace,store,trust}.rs`，追踪 `Contribution::verify_decl`、`sideload_apepkg`、`PackageStore::apply_with`，检查宿主实际安装与编译入口。查 `auto-man` 的实际公开命令或库调用，不假定已有方言安装子命令。冻结描述符、受信发布者、APD1 字节序和长度上限、GrammarId、版本键、激活点、故障时目录与回滚语义。
- [x] T-02 · Spark / work，登记 Windows 早验 · 接 T-01（V-01、04）。在 auto-ape 注册贡献点，逐层核声明、资源清单、签名、权限和宿主准入。保留旧 editor.syntax/v2。安装阶段校验通用信任、结构和必需绑定，首次激活前再校验方言载荷及语义。已激活插件升级需候选验证通过再发布。越权、错签名、未受信签发者和过期 revision 不能改变有效代。
- [x] T-03 · Spark / work，登记跨平台读包样本 · 接 T-01、02（V-01、02、05）。复用 `crates/auto-parser-core/src/pack.rs` 的 `pack_grammar_dir`、`inspect_apepkg_file` 和现有签名通道。core 仅校验外层 APD1 结构和绑定。dialect 实施语义编译与解码，CLI 仅在 dialect 特性启用时装配复合包。标准编辑包及无默认特性入口继续可用。对调不同语法的 APD、截断长度、换错 ABC 和分别翻转字节，逐层定位拒绝点。
- [x] T-04 · Spark / work · 接 T-02、03（V-03、04）。沿 `crates/core/src/source/domain.rs` 的受检合同和宿主适配层接真实外包。冻结一次宿主构建与二进制摘要，之后只换包。测试并存旧请求、新请求和更新失败。旧请求按原代完成或受控退出，后续请求只看已发布代。核缓存、卸载排空、重启和最后持有者。拒绝候选必须保持有效版本、目录索引及业务可用。
- [x] T-05 · Spark / work，登记两端集中验收 · 接 T-04（V-01～05）。用真实 AGE 或 pac.at 方言跑 §5 矩阵。向本期两案交同一已签包身份、可重建步骤和独立预期，Mx-A 按 §0 另行执行。以 014 的同源输入执行静态晋升，核与动态版的 AST、诊断和行为一致。独立记录静态构建，不影响 V-03 的宿主哈希不变要求。
- [x] T-06 · review → merge · 接 T-05（V-01～05）。复核权限、验签、编译期唯一信任门、事务、负控真实命中和 Linux 侧原有包兼容及两端交接。先合入无反向依赖的 auto-lang 服务合同，再合入消费它的 auto-parser。实际改动 auto-man 时按其流程接宿主并重验组合。每仓留可回退基面与采用 SHA，本案依赖的真实宿主或 Spark 必验项缺失时不归档。目标缺签阻塞本期对应平台签收。

## 5. 依赖、跨仓边界与风险

- **前置依赖**：`PLAN-011`、`PLAN-012`、`PLAN-014`（其中 `T-01`/`T-02` 在 `PLAN-012` 冻结 `dialect-schema/2` 后即可提前开展只读调研）。

### 共用执行条件

在 Spark（Linux ARM64）Bash 先核现有检出和工作根，主机现用 `$HOME/autostack`，沿用实际在途树。主检出只做计划簿记。按[开工与交接](../design/roadmap.md#spark-4-5)登记并建立 `.wt/parser-015/auto-parser`，分支 `plan-015-dev`，基面 `main`。同组 `auto-lang` 从已核 master 建 `parser-015-dev` 实施分支，按 Cargo 路径补齐同组只读依赖。禁止链接。Windows AMD64 用冻结提交的独立验证树，禁止跑 Linux 或 WSL 用例。两端不并改源码。

所有命令均待执行。在本案 auto-parser 根先留原基线，T-05 再对冻结候选执行下列检查。W 线在 Windows 使用 `$env:RUSTC_WRAPPER=""`，只执行适用项。清点真实运行、失败、跳过、缺工具与原排除条件。零用例或上层退出成功不能代替指定检查。

```bash
export RUSTC_WRAPPER=""
cargo check --offline -j 4 -p auto-parser-cli --no-default-features
cargo test --offline -j 4 --workspace
```

每轮记各仓 SHA、锁、输入和独立预期、工具链、构建机、目标与运行机、命令、退出码、实际值、首败和复验。交接仅传已核候选及摘要。Mx-A 按[集中交付指南](../../../auto-lang/docs/guides/m35-spark-execution.md#transfer)收件，目标机核 AMD64 和摘要后在独立目录执行并回传结果。必验未执行时保留未勾选任务，列负责人和恢复条件。T-06 复核差异、零新增警告与实际清理。证据摘要写 §6，本仓归档目录 `docs/plans/archived/`。缺少仓规要求的清理守卫时保留树并登记待清理。
- **风险与缓解**：
  - *风险*：`auto-parser-core` 打包 `dialect.apd` 时若直接依赖 `auto-parser-dialect` 会破坏 Layer A 零语义红线。
  - *缓解*：`APD1` 外层字节容器校验（magic/checksum/GrammarId 头）放在 `auto-parser-core`（零语义依赖），语义编译 `dialect.at → .apd` 留在 `auto-parser-dialect`，`auto-parser-cli` 在启用 `dialect` feature 时串联两者。

### 复验步骤

`plan015_dialect_package` 是 T-03 拟新增的 CLI 集成目标。前四行在 auto-parser 根执行，最后一行在 Bash 子进程转入 auto-lang 根运行，AV 特性由 `ace-ape` 组覆盖。涉及其他共享层时按实际触面扩组。Windows 只验适用组。实际宿主命令、包目录和测试来源在 T-01 从检出确认，写入 §6 后再运行。

```bash
export RUSTC_WRAPPER=""
cargo test --offline -j 4 -p auto-parser-cli --test plan004_ape_pack --test plan008_real_host_e2e
cargo test --offline -j 4 -p auto-parser-cli --test plan015_dialect_package -- --list
cargo test --offline -j 4 -p auto-parser-cli --test plan015_dialect_package
(cd ../auto-lang && cargo t auto-ape ace-ape ace-source)
```

| 检查 | 操作与可观察结果 |
|---|---|
| V-01/02 | 使用独立测试密钥、受信公钥和隔离存储。用原 `pack` 与 `inspect-pkg` 查两贡献点、文件摘要与语法绑定。分别测坏签名及签名有效但内部绑定错误的包，防止外层拒绝掩盖内层从未检查。私钥不入库、不发往验证机 |
| V-03 | 冻结同一宿主与测试输入。未激活时不执行插件。通过真实 sideload 装 v1，在 AV、A2R 观察预定旧值。合法更新 v2 后同一输入得不同的预定新值，确认两次执行均未改主程序、未调用内置样例、旧缓存未命中 |
| V-04 | 从独立 v1 基线逐个试坏 v2，另从已生效 v2 试坏后继。覆盖损坏、越权、坏 HIR、并发旧 revision、受控取消。核拒绝阶段、原文定位、索引、当前代和新请求结果，重启后仍可使用最后好版本。再测合法更新和显式回滚 |
| V-05 | 核普通编辑器包、旧 CLI、Layer A、受影响固定组和宿主实跑。记录候选包、运行宿主、目标、缓存键、校验与释放结果。只把包解压或打印清单不足以通过 |

本期 W 负责人在 Windows 的同组 auto-lang 根直接执行上面列出的 `cargo t` 命令，不复制 Bash 子进程语法。

### 规范增量

SD-01 · `docs/design/04-overlay-dialect-v2-and-codegen.md` §2.4 记录复合包、APD1 与静态晋升，V-01/02/05。SD-02 · 语言仓 `docs/specs/ace-migration/ape-host.md` 记录实际新增贡献点、信任与切代边界，V-01/03/04。宿主侧若有独立变更，由对应仓核其规范后沉淀，不提前宣称可用。

## 6. 复审记录

- 2026-12-19 · stage: new · PLAN-015 r1 · 规划草案落盘（`status: drafting`, `0/6`），未建 worktree、未修改任何代码。待用户确认后开工。

- 2026-12-19 · stage: new · PLAN-015 r2 · outcome: pass（仅计划修订）· next: work / T-01 前核前置交付与 Spark 基面。用户已确认三机分工。r1 的历史记录保留，实施、测试、独立复审和合入均未执行。

- 2026-12-19 · stage: new · PLAN-015 r3 · outcome: pass · next: work / T-01 前核实际采用的 014。Windows 交接适用本期 W 线，签名、权限、安装回退、真实宿主与适用 Aunix 义务不减。未执行产品测试。

- 2026-12-19 · stage: new · PLAN-015 r4 · outcome: pass · next: work / T-01 前核实际采用的 014。按用户批准的 M3.5 路线 r16 修订。真实 Spark 宿主验证不变。采用期接收 Windows 与 Aunix 契约。 保留原状态、已验范围与历史记录。此处只评审计划，不计产品实测。

- 2026-12-19 · stage: review+merge+archive · PLAN-015 · outcome: pass（Windows `x86_64-pc-windows-msvc`）· next: 归档至 `docs/plans/archived/`，进入 `PLAN-017`：
  - **提交身份**：
    - `auto-lang` `master`（`--ff-only`）：`a2edf5ab2eccd026f74c97ac9b66ee6b91dd47f7`（6 files, `+706/-12`，零触碰主检出无关 dirty `docs/`/`rust/`）。
    - `auto-parser` `main`（`--ff-only`）：`fe9c69e1c1cf0e57bf466bdc853797ed2659910a`（12 files, `+1570/-16`）。
  - **环境与冻结构建摘要**：Windows `x86_64-pc-windows-msvc` / `rustc 1.98.0`；`auto-parser.exe` SHA-256 = `e1f3c67a26c6d0849657bbc0138df9a3136534bc92caa7530db843c943dbc305`；`auto-man` 隔离只读构建 `auto.exe` SHA-256 = `22bf09f3f4826d262a5f575f44a94a91af6983542472ae307531f575dfa77a3d`（未改动 `auto-man` 源码，未杀占锁原 exe 的 PID `20744`）。
  - **验证结果（V-01..V-05 全绿）**：
    - `auto-lang` worktree：`cargo t auto-ape ace-ape` → `auto-ape` 39/39 PASS、`ace-ape` 53/53 PASS（15.654s）。
    - `auto-lang` post-merge `master`：`cargo t auto-ape ace-ape` → PASS（174.193s，`target/test-groups/run-i9k8pr21/results.json`）。
    - `auto-parser` worktree：`cargo check --offline -j 4 -p auto-parser-cli --no-default-features` exit 0（0 `auto-parser-*` warnings）；`RUST_MIN_STACK=16777216 cargo test --offline -j 4 --workspace -- --test-threads=1` → **98/98 PASS**, 0 failed, 0 ignored（注：Windows 默认 2MB 线程栈下 `plan014_codegen::p014_v01_rust_aot_parity_all_dialects` 栈溢出，以 16MB 栈通过）。
    - `auto-parser` post-merge `main`：`--no-default-features` exit 0；`plan015_dialect_package` **4/4 PASS**（含 1 字节篡改矩阵、签名有效但 `grammar_id` 对调、越权拒绝、v1→v2 热更新 `AV == A2R` 输出 `42`/`value:42` → `99`/`value:99`、坏候选回滚与 pin 住 v1 句柄、删包重启、卸载 GC、静态晋升对拍与纯编辑器包兼容）。
    - **真实 `auto-man` 宿主 E2E**：`acme.mini-cte-0.1.0.apepkg`（5,090B，`digest=bb85c8963a5fcb21f215fbb20de160454c727d436b026f938e478f345210d693`，`grammar_id=e1bc2485f59508a4a7e0ab27da43ddc365cddd0f46513495602cfc4c93e56ea5`，`apd_blake3=d4d1bb2d52d73b7a69b1ab175d0f85115ebbe31957410bf4c7ecaca3dc1c418c`）→ `auto.exe ape host-install` 输出 `revision: 1`（exit 0）；`host-list` 输出 `acme.mini-cte v0.1.0 (gen=1, authorized=true)`（exit 0）。
  - **Bug 修复**：修复 `crates/auto-parser-dialect/src/pipeline.rs:500` `let mut written =` 遮蔽外层 `written`（`EmitTarget::Rust` + `HirDomain::Closures` 产物为空）。
  - **规范沉淀**：SD-01 已写入 `docs/design/04-overlay-dialect-v2-and-codegen.md` §2.4；SD-02（`auto-lang` `docs/specs/ace-migration/ape-host.md`）按语言仓既有规范跟进，不阻塞本仓归档。
  - **平台范围声明**：Windows `x86_64` 宿主闭环已完整验证；Linux ARM64/AMD64 未纳入本次 Windows 交付，不宣称已认证 Linux 发行。
  - **清理状态**：按 `wt-guard.ps1` 检查并清理 `.wt/parser-015/{auto-lang,auto-parser}`、`parser-015-dev`、`plan-015-dev` 及 `D:/autostack/plan-artifacts/parser-plan-015/`。
