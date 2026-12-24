---
plan_id: PLAN-021
status: archived
feature_name: "Phase 8B · M4 生成式前端接入与 M5 工程交付"
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-24
plan_revision: 3
current_step: 7
total_steps: 7
depends_on: [PLAN-020]
---

# PLAN-021 · M4 生成式前端接入与 M5 工程交付

[Design 06 §4～6](../../design/06-aace-generated-auto-frontend.md#handoff) · [Phase 8](../../design/roadmap.md#phase8) · [语言仓首批实施顺序](../../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#spark-first)

## 1. 目标

**r2 允许在 M3、M3.5 期间提前开展。** 承接已归档的 [Parser-020](020-aace-aot-auto-frontend-codegen.md)。M4 证明生成的 Auto 模块可配置、能被真实 AACE 装配，并产生可追溯的语义结果。M5 固化工具链、SDK 与动态插件边界，验证 Auto 直接读取语法源的最小路径。M7 的整链自举与删码交 [Parser-022](../022-aace-handwritten-frontend-retirement-and-true-bootstrap.md)。

## 2. 实施边界与依赖

- **Spark 单机首批**　从 `auto-parser/main` 建 `plan-021-dev`，专树 `~/.codex/worktrees/parser-021/auto-parser`，登记 `~/autostack/plan-artifacts/parser-plan-021/`。同组真实检出只读的 auto-lang 和必要兄弟仓。T-01 先用已交语言版本，后续按交接更新。同一计划延用专树。分批复审后回 `main`。
- **语言仓写入**　按 [Design 78](../../../../auto-lang/docs/design/78-v06-aace-and-product-architecture.md#aace-dev) 执行。Spark 已在 `auto-lang/master` 取号，1422～1426 在各自专树写入，合回 `aace-dev`。本案不另建可写语言树，不调整产品默认、M3/M3.5 候选、依赖锁或语言仓取号簿。新增计划仍由 Spark 在各仓主检出分配。
- **分段交接**　T-02 先交可消费的固定提交给 1423。T-03 交领域配置与位置样本。T-04 消费语言仓实际结果，复审 M4 交付后可在同案继续 M5。独立方案无需互等归档。未交部分按责任与阶段单列，保留手写语法机作显式参考。
- **基线**　`auto-parser@bd54c6a`、语言仓 [首批分配提交](../../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md) `14624ba70`。开工锁定实际输入，复核 [020 测试](../../../crates/auto-parser-dialect/tests/plan020_aace_aot_frontend.rs) 的展平 AV 样本和签名检查范围。Windows 记录只覆盖当时样本。

## 3. 验收标准（已执行范围见 §5）

| ID | 实际路径和输入 | 验收判据 |
|---|---|---|
| V-01 | 在 Spark 用 `codegen --target aace-frontend` 重生成五文件，再运行 `--check`。用真实模块导入装配，接 [1423](../../../../auto-lang/docs/plans/archive/1423-m4-aace-frontend.md) 的 `parse_semantic_source` | 两次产物相同，改一字节（含仅将 LF 篡改为 CRLF）或去掉必需导入须失败。核 32 个函数的实际参数与行为，逐一处置 12 个参数数量差异。核 256/32768 两种页边界（含 `parse_semantic_source_host` 超过 256 元素的输出转换与空缓冲/布局校验）、预算、标志与错误码。AV 验证单函数不超过 16 MiB，真实语义入口有执行证据 |
| V-02 | 普通 Auto、`auto-file-mode`、`auto-config`、`auto-age`、`auto-ui-component` 及 sql、yaml、pymini、tsmini、css、html、json、toml。核 Codec v6、大小写匹配、定界串、缩进与 `@reuse` | 共同能力按固定编码逐字节核无损 CST、10 列 AST、诊断（含词法 `lexd` 诊断不丢失）和来源。新能力对独立预期和适用 Rust 参考（含 `cfg-node`、YAML 嵌套缩进、PyMini 差分与 `LOSSLESS 1`、CLI 落盘产物直接装配）。Config 的 `cfg-`、无前缀自定义角色及 AGE、UI 逐行核领域侧表。修改 Schema 映射只影响指定结果，缺失和冲突受控拒绝 |
| V-03 | [1422](../../../../auto-lang/docs/plans/archive/1422-m4-aace-corpus.md) 夹具、[1424](../../../../auto-lang/docs/plans/archive/1424-m4-aace-source-map.md) 源码、[1425](../../../../auto-lang/docs/plans/archive/1425-m4-aace-domain-semantics.md) 事件、[1426](../../../../auto-lang/docs/plans/archive/1426-m4-aace-incremental-parity.md) 合流 | 真实格式捕获（`rt_fstr_format_room` 解除 65,536 扁平上限，支持 >64 KiB 至 512 KiB 含 `f"..."` 源）、中文与 CRLF（含非 ASCII 输入下 `rt_hex_to_bytes`/`rt_parse_int`/`identifier` 零 `StrIndex` trap 及 `aace_incremental_report` 字节/标量坐标一致）、60,000 B 两侧、200～500 KiB、512 KiB 上限及超限（禁止手写恒真 `if (ok_len <= 524288)` 替代真实准入调用）、错误恢复和普通调用到 Checked HIR。scalar 与 JSON 各重放 100 步编辑，对照干净构建与复用，按同宿主报冷编译、增量及峰值内存 |
| V-04 | M5 在干净消费工程重建，核工具版本、Schema、Overlay、映射与模块摘要。用 APG1/APG2 真实插件加载、更新、错误包拒绝和回滚 | 版本失配可检测，更新失败保留旧代。语言仓对应计划证明旧表可替代重建且手写对照仍可用后，退役 `tests/aac-syntax/src/bin/generate-grammar.rs`。纯 Auto 直接读最小语法与 Overlay，产出的模块可执行，修改输入可观察变化。记录 M7 尚缺能力 |
| V-05 | M4、M5 分别冻结两仓版本和依赖，按 [双端分工](../../../../auto-lang/docs/design/strategy/v06-m4-m13-platforms.md#m4) 交接 | Spark 分列发现、实际执行、跳过与首败。Windows 复验 `ace-aac-frontend`、`ace-aac-syntax`、`ace-aac-incremental` 和真实路径。Aunix x64 核 Linux 目标、真实 UI 与适用插件。各端独立交件，来源案登记责任后可复审，各期签收核齐必验结果 |

**验证入口**　在本案专树设 `RUSTC_WRAPPER=""`，运行 `cargo test --offline -j 4 -p auto-parser-dialect --test plan020_aace_aot_frontend`，新增 `plan021_aace_integration` 目标覆盖 V-01、V-02。冻结后运行 `cargo test --workspace --offline -j 4` 与 `cargo check -p auto-parser-cli --no-default-features --offline -j 4`。保留完整编辑序列和真实 `verify_abc`。语言仓由各计划按固定组及受影响消费者验证。缺模块或未执行不能记作通过。

## 4. 任务清单

- [x] T-01 · work · 与 1422 并行。在 Spark 核版本、锁与 `crates/auto-parser-dialect/src/aace_codegen.rs`，复建 020，交入口差异及对照清单。V-01。
- [x] T-02 · work · 接 T-01。补全五模块导入、签名、跨页与捕获约定。在本仓真实装配并交 1423 固定提交、样本和摘要。跨仓验证在 T-04 收齐。V-01。
- [x] T-03 · work · 接 T-02。在 `crates/auto-parser-cli/src/dialect_cmd.rs` 与生成器接入声明式领域映射，补齐格式串及 Codec v6 反例，交 1424、1425。V-02、V-03。
- [x] T-04 · work · 接 T-03 与 1422～1426 首批组合。双路核真实调用、增量及性能，独立复核本期差异后交 M4-W、M4-A。V-01、V-02、V-03、V-05。（Spark 侧已完成：`plan-021-dev@288c0bc`，生成式前端补上真实格式串规整/捕获，独立复核 pass；交 1428–1432 与 M4-W/M4-A。**V-05 双端复验仍待 Windows/Aunix 实际执行**，见[本次交接](#m4-handoff)。）
- [x] T-04b · work · **Phase 8B-fix（首批复审质量修复与反例加固，阻塞 1428 重锁大文件/宿主消费与 T-06）**。接 T-04，在 `crates/auto-parser-dialect/src/aace_codegen.rs`、`crates/auto-parser-cli/src/dialect_cmd.rs` 与 `crates/auto-parser-dialect/tests/plan021_aace_integration.rs` 逐项闭环：① 修复 `parse_semantic_source_host` 对 `rows`/`diagnostic`/`captures` 的 256↔32768 双向转换并校验 `parse_semantic_source` 输出缓冲布局与空缓冲，新增 >256 元素（>25 AST 行）宿主实跑测试；② 解除 `rt_fstr_format_room` 遗留的 `65536` 扁平上限并按 512 KiB 与分页预算准入，新增 >65,536 B 含 `f"..."` 的格式串捕获测试；③ 修复 `rt_hex_to_bytes`/`rt_parse_int`/`identifier` 的 `len_bytes()` 与标量 `char_at()` 混用，补非 ASCII 输入返回 `APG -1`（零 `StrIndex` trap）反例；④ 修复 `aace_incremental_report` 的标量下标与 UTF-8 字节偏移混用，补含中文/emoji 的非 ASCII 增量编辑 0-Diff 测试；⑤ 修复 `--check` 的 `normalize_lf(&actual)` 放行磁盘 CRLF 篡改，改为严格逐字节对比并补 CRLF 篡改拒绝反例；加固 `parse_cst` 保留 `lexd` 诊断、`project_format_text` 拒绝 `ordinal < 0` 且原子失败、`paged_push_with` 页大小守卫及 `dialect_cmd.rs` 拒绝重复 `--target` 与静默忽略标志；⑥ 移除 `plan021_aace_integration.rs` 中 `adm_fast_caller` 恒真 `if (ok_len <= 524288)` 伪准入并改为真实入口校验，补齐 `t02` 精确错误码断言、`t03` `cfg-node`/YAML 嵌套缩进/PyMini 差分与 `LOSSLESS 1` 及 CLI 落盘产物直接装配验证；完成后刷新交接摘要供 1428 重锁。V-01、V-02、V-03。
- [x] T-05 · work · M5 接 T-04/T-04b 的接口。锁定 SDK、缓存和插件协议，复核旧工具退役条件。在 `bootstrap/auto-parser-auto/` 验直读原型，给 M6 服务清单及 022 复建输入。V-04、V-05。（**`auto-parser` 侧及双端干净消费/插件验证已完成**：纯 Auto 直读原型 `bootstrap/auto-parser-auto/direct_reader.at`、Spark/Windows x64/Aunix x86-64 三端干净消费重建与失配拒收、`APG1`→`APG2` 真实插件加载/更新/坏包拒收/回滚与 `rt_validate_apg_header` 钩子均已实测通过；`m5-m6-handoff.md` 已刷新至 `auto-lang/aace-dev@7018b42c7`。**外部进度**　语言仓 1438 已验仓外装配，1439 已在 `aace-dev` 移除 Cargo 自动发现的旧工具并更新表头和两份规范，详见[最新交接](#m4-handoff)与下方 2026-12-24 验收记录。）
- [x] T-06 · review / merge · 独立逐项复核 V-01 至 V-05、未验项和回退。记录两仓版本、采用范围和警告，更新路线，归档后按守卫清理。（2026-12-24 按方案 A 终审归档；4 项非本仓外部遗留已显式移交，见下方 T-06 归档记录。）

## 5. 复审记录

### r1 历史记录（开工条件由 r2 取代）

- 2026-12-20 · stage: new · PLAN-021 r1 · 规划草案落盘（`status: drafting`, `0/6`）。当时依赖 M3、M3.5 联签及 PLAN-020 交付，r2 已调整前置条件。

- 2026-12-21 · stage: new · PLAN-021 r2 · outcome: pass · next: work / T-01（按草案确认流程）。取消整期等待，按可用输入提前接入。r1 无已执行证据，仍为 drafting，0/6。
- 2026-12-21 · stage: work · PLAN-021 r2 · outcome: partial (3/6 + M5 prototype; T-04 blocked on `auto-lang` 1422–1426 & V-05 on M4-W/M4-A) · worktree: `~/.codex/worktrees/parser-021/auto-parser` (`plan-021-dev`, base `a6832e3`) · readonly sibling: `~/.codex/worktrees/parser-021/auto-lang` (`3e839ef02`, clean) · artifacts: `~/autostack/plan-artifacts/parser-plan-021/` (`facade-audit.md`, `handoff-1422-1426.md`, `m5-m6-handoff.md`):
  - **T-01（32 函数门面核查 + 020 复建）**：完成全部 32 项签名对照（12 项参数数量差异已逐一记录于 `facade-audit.md`）；复建 `plan020_aace_aot_frontend`（`--skip v05`）：4/4 PASS（`58.48s`，最大 `analysis_bytes = 1,755,104 B` / 16 MiB 上限 10.4%）。
  - **T-02（真五模块装配 / 标志 / 格式文本 / 跨页 / 准入）**：合同升为 `aace-frontend/v2`：
    - 新增 `compile_aace_frontend_modules_on_av` / `compile_package_modules_on_av`（真实 `bind_packages_auto` + `PACKAGES_CAPABILITY`，零展平）。发现并修复 `aace_gen_ast.at` 缺失 `use app.aace_gen_kinds.rule_is_reuse` 与 `domain_role_id` 私有可见性 bug。移除调用方 `format_text_flag` 或内部 `is_domain_rule` 导入均在绑定阶段受控拒绝（`source.module-symbol`）。
    - 修复 `format_text_flag()` `8 -> 16`（与 `flag_generated() == 8` 分离），将 `project_format_text` 桩改为与 `syntax_fstr.at` 一致的 3 参数实现并带边界拒收（`FMT_OK GEN 8 FMT 16 START 2 LEN 4 FLAGS 24`，三种坏输入均 `FMT_ERR -1`）。
    - 保留内部 `page_elems() == 256`（实测 AV `ListPush` 对 32,768 元素单块会触发 `deep_size_capped` 二次开销；`255/256/257/513/1025` 全往返 `0.02s..0.14s`，坏布局 `LAYOUT_ERR -1`），新增 `host_page_elems() == 32768` 与 `paged_check_layout` / `paged_from_host_checked` / `paged_to_host_checked` / `paged_utf8_valid`。
    - 新增 `parse_semantic_source` / `parse_semantic_source_host`。**跨仓重要发现（交 1424）**：`524,289 B` 存于 `List<List<int>>` 占 `~8.39 MiB` AV slot data，超过默认 `8 MiB` `ExecLimits::max_slot_bytes`；设 `64 MiB` 后 `OVER_512K` 正确返回 `SEM -3`、`BAD_UTF8` 返回 `SEM -4`、语法错返回 `SEM -7`。
  - **T-03（声明式领域映射 / CLI / 8 门示范语法）**：移除前缀猜测 `is_domain_rule_name`，接入严格 `AaceDomainRoleMap`（`--domain-map <roles.json>` `aace-domain-roles/1` 与 `--dialect <d.at>` `dialect-schema/2` 互斥），产出 `n_domain_roles` / `domain_map_hash` / `domain_role_name` / `pub fn domain_role_id` / `domain_role_of_rule` / `extract_domain_role_rows` / `domain_roles_canonical`，并将映射摘要纳入 `source_hash`。覆盖真实 `auto-config`（`cfg-pair`、`cfg-node`）与无前缀规则 `widget_box`（改映射仅影响目标行并变更 `source_hash`），7 类反例（未知规则/未知角色/重复/大小写冲突/非法标识/错 schema/未知 JSON 字段）全部受控拒绝。CLI `codegen --target aace-frontend --domain-map`、`--check` 及 1 字节篡改拒收（`TAMPER_RC=1`, `aace.codegen.drift`）实测通过。全部 8 门示范语法（`sql`/`toml`/`pymini`/`json` 于 `plan020`，`yaml`/`tsmini`/`css`/`html` 于 `plan021`）AV 编译与 Rust 0-Diff 全绿。
  - **T-05（M5 提前完成部分）**：新增纯 Auto 直读原型 `bootstrap/auto-parser-auto/direct_reader.at`（零 `std.*`、零 `APIR1` 预处理），AV 编译并直读最小语法+Overlay 产出可执行 `.at` 模块（`sha_a=90945bf3792b54d6` vs `sha_b=c43bfe868ac29d4f`，修改输入产出不同分类结果与摘要，4 类反例拒收）；`APG2` 编码/解码与尾部篡改拒收通过；SDK/缓存/插件/M6/022 缺口清单已登记 `m5-m6-handoff.md`。
  - **Spark 工作区回归与基线事实**：
    - `auto-parser` 三 crate 零新增编译警告；`Cargo.lock` 已恢复零改动；`git diff --check` 零输出。
    - `cargo check -p auto-parser-cli --no-default-features --offline -j 4`：PASS。
    - `plan020_aace_aot_frontend`（`--skip v05`）：4/4 PASS（`58.48s`）。
    - `plan021_aace_integration`（`--skip t02_cross_page_32767_32768_32769_host_boundary_full`）：5/5 PASS（`15.14s`）。
    - `auto-parser-core` lib 23/23、`auto-parser-dialect` lib 2/2、`plan001..009/011..013/015/019`、`plan009_dialect`、`plan013_unit_session` 全 PASS；`plan014_codegen`（4/4）与 `plan016_host_codegen_and_auto_ast`（5/5）在 `RUST_MIN_STACK=33554432` 下全 PASS（Linux ARM64 默认 2 MiB debug 线程栈基线限制）。
    - **基线失败（上游 `auto-lang/crates/a2x-c` 在 Linux 发射 Windows 专用 `<io.h>` / `<intrin.h>`，共 5 例，与本案无关）**：`plan010_cli`（1）、`plan010_rich_profiles_and_oracle`（3）、`plan012_auto_and_domain::p012_v01_v1_compat_regression`（1）。
    - **未执行项（保留待后续）**：T-04（待 `auto-lang` 1422～1426 合入 `aace-dev`）；`generate-grammar.rs` 退役与 M5 干净消费重建（待语言仓对应计划证明）；V-05 Windows `M4-W` 与 Aunix x64 `M4-A` 独立复验。
- 2026-12-21 · stage: work · PLAN-021 r2 (follow-up Spark `--release` verification + UTF-8 fix) · worktree: `~/.codex/worktrees/parser-021/auto-parser` (`plan-021-dev`):
  - **发现并修复 `PLAN-020` 潜伏 UTF-8 越界 Bug**：`str_to_bytes` 与 `rt_str_to_paged_bytes` 原以 `s.len_bytes()` 为上界、按 UTF-8 字节宽步进调用按 Unicode 标量索引的 `s.char_at(i)`（`owned_text.rs:264`），遇中文或 emoji 即触发 `Trap { kind: StrIndex }`。改为 `0..s.len()` 步进 `1`。新增 `t03_crlf_cjk_emoji_positions_and_60k_512k_boundaries` 实测 `"a\r\n中😀b"` 坐标 `L=2 P=2:9:5` 与中文+emoji+CRLF 完整 parse 0-Diff 通过；刷新 `auto-config` + `--domain-map` CLI 摘要：`total_bytes=315,865`、`aace_frontend_rt.at=22,183 B`（`bb779e04f6ffef84...`）。
  - **AV `parse_semantic_source` 实测缩放（交 1423/1424）**：`1,000 B → RC=20 (0.14s)`、`10,000 B → RC=20 (5.99s)`、`59,999 B → >2B steps`（AV `ListGet`/`deep_size_capped` 二次开销）、`524,289 B → RC=-3`（`64 MiB` slot budget）；`paged_len` O(1) 准入 `59,999`/`60,000`/`60,001`/`204,800`/`524,288` 全 `ADMIT=1`（`0.03s..0.27s`）、`524,289` `ADMIT=0`（`0.26s`）。
  - **`--release` 全套实测（Spark ARM64）**：
    - `plan021_aace_integration`（6 fast）：**6/6 PASS**（`9.34s`, peak RSS `731,040 kB`）。
    - `plan021_aace_integration::t02_cross_page_32767_32768_32769_host_boundary_full`：**1/1 PASS**（`47.84s`, peak RSS `153,612 kB`；`32767` `15.78s`, `32768` `15.76s`, `32769` `15.76s`）。
    - `plan020_aace_aot_frontend`（含 `v05`）：**5/5 PASS**（`288.01s`, peak RSS `534,420 kB`；`V-05 [scalar]: 100/100 MATCH, total_reused_decls=100`；`V-05 [json]: 100/100 MATCH, total_reused_containers=600`）。
  - **剩余外部阻塞**：仅余跨仓 `auto-lang` `1422`～`1426`（均 `drafting` `0/6`）、`generate-grammar.rs` 退役前置证明、及 Windows `M4-W` / Aunix x64 `M4-A` 独立复验。（注：`parse_cst_for_semantics` 目前不自行规整 `f"..."` 插值并暂忽略 `captures`，调用方需预先填入 `captures` 后再调 `project_format_text`。）
- 2026-12-21 · stage: work · PLAN-021 r2 (`--dialect` `RULE_KIND_BASE` fix + Codec v6 negatives) · worktree: `~/.codex/worktrees/parser-021/auto-parser` (`plan-021-dev`):
  - **发现并修复 `load_aace_domain_map_from_dialect` 规则编号偏移 Bug**：`row.rule_kind` 携带 `RULE_KIND_BASE`（`2,097,152`），原实现未减去 `RULE_KIND_BASE` 直接索引 `grammar.rules`，导致所有 `--dialect` 路径必报 `aace.domain.unknown-rule`。修复后通过 `t03_dialect_file_domain_map_and_codec_v6_negatives`（`mini-age/dialect.at` 导出 `node`/`model`/`field`/`on`/`view` 并通过 AV `DOMAIN_ROLES` 实跑；CLI `--dialect` 生成 `203,644 B`、`source_hash=d18e4d8c9839523d...`、`--check` 退出码 `0`）及三项 Codec v6 反例（TOML 未闭合多行定界串 0-Diff 与 `^` 标记、SQL 大小写混写语法错 0-Diff、PyMini 错误反缩进 `LEX` 诊断）。
  - `plan021_aace_integration`（`--release` fast 7）：**7/7 PASS**（`9.24s`）。
- 2026-12-21 · stage: review & fix · PLAN-021 r2 (independent phase review on `7c5ca7a` -> `needs_fix` -> repaired):
  - 修复独立复审 3 项发现及加固建议：`direct_reader.at` 全量 `len_bytes()` 改为 `len()`（补测 `// 中文注释 😀`、`你好`、`😀` 通过）；`dialect_cmd.rs` 拒绝非 `--target aace-frontend` 场景传入 `--domain-map`（`NEG_DM_RC=1`）；`handoff-1422-1426.md` 明确披露 `parse_cst_for_semantics` 暂不规整 `f"..."`、`parse_semantic_source` 6 参 vs 9 参签名差异及 `-1` 返回码；加固 `paged_from_host_checked`/`paged_to_host_checked` 空 `out` 校验、`project_format_text` 对齐与 `start < base` 校验、及 `aace_incremental_report` `payload.len()`。
  - 复跑 `plan021_aace_integration`（`--release` fast 7）：**7/7 PASS**（`9.32s`）。待独立复审员复核确认 `phase pass`。
- 2026-12-21 · stage: review · PLAN-021 r2 · scope: phase (`T-01..T-03` + `T-05` auto-parser side) · outcome: pass · reviewed_commit: `e27a0a2` (base `a6832e3`, worktree `plan-021-dev`, readonly sibling `auto-lang@3e839ef02`) · reviewer: independent read-only research subagent (`70c0fe4d-640b-4254-880d-65fe9773895e`) · next: pause at `executing` (`3/6`) pending user decision on phase `--ff-only` merge to `auto-parser/main` and external execution of `auto-lang` `1422`–`1426` / `M4-W` / `M4-A`.

### 2026-12-22 · T-04 开工交接快照（已由下方执行记录取代）

- **基面**　`main@2f7175c` 已含 T-01～03 阶段复审结果。[语言仓首批](../../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#spark-first)的 1422～1425 已合入 `aace-dev@5fd9e92e2`。1426 正在执行。T-04 复验时沿用 `plan-021-dev`，先核对只读语言检出的实际 HEAD，首批合流复验必须包含 1426 提交。
- **可先复现的缺口**　V-03 的原文捕获仍待证明。当前 `aace_codegen.rs` 发射的 `parse_cst_for_semantics` 读取 `captures` 长度后直接调用 `parse_cst`。单测构造捕获后调用 `project_format_text` 只验证投影。按 [Design 06 §5](../../design/06-aace-generated-auto-frontend.md#m4-integration) 从含中文、表情与插值的原文件取证，核生成来源、标志 8/16、手写同名调用和错误切片。大文件分别报告长度准入与完整解析。
- **交给[语言仓第二批](../../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#spark-second)**　向 1427 提供 profile 与五模块摘要，向 1428 提供可重放的捕获输入和对应生成器版本，向 1429 提供 `extract_domain_role_rows` 与合法映射变化样本。语言仓回传实际调用结果。先交版本再收实测，按差额复验。T-04 可独立完成，1432 随后消费本案 M4 结论。
- 本次只更新上游进度和交接位置，保留 r2 的 V-01～05、任务与历史复审，`executing` 3/6。T-04 未签，T-05 的 M5 义务及 Parser-022 时机不变。

### 2026-12-22 · T-04 执行记录（`plan-021-dev@288c0bc`）

- **基面与依赖**　`plan-021-dev` 自 `main@73758c4`；只读语言检出 `auto-lang@434d6f74e`（`aace-dev`，含 1422–1427）。`Cargo.lock` 零改动。
- **生成式前端真实格式串捕获（V-03 生成侧缺口）**　`crates/auto-parser-dialect/src/aace_codegen.rs`：
  - 发射 `aace_frontend_rt.at::rt_fstr_normalize_formats` / `rt_fstr_normalize_semantic_formats` / `rt_fstr_raw_offset` / `rt_fstr_remap_format_nodes` / `rt_fstr_format_resource`（逐行移植 `aac/syntax/syntax_fstr.at` 的 `normalize_window`/`emit_format`/`emit_text`/`brace_end`/`raw_offset`/`remap_format_nodes`）。
  - `aace_gen_kinds.at` 新增 `pub fn format_mode() int`（profile `auto`→1、`scheduler`→2、`aac`→3、其他→0）。
  - `parse_cst`（仅 marks）与 `parse_cst_for_semantics`（fragments → `captures`）共用 `ast_parse_formats`；输出 CST 映回原始字节偏移，合成 `__fstr` ident 标志 8、片段 `str-lit` 标志 16、手写 `__fstr` 保持 0，格式错误诊断 kind 10/11 与手写文本一致。
  - `rt_fstr_remap_format_nodes` 只遍历自根可达节点（原整 arena 扫描会因回溯残留节点产生重复捕获）。
  - `AACE_GENERATOR_REVISION = "v2-fstr-capture"` 折入 `source_hash`；contract 保持 v2。
- **双路实测**　`plan021_aace_integration`：
  - `t04_real_format_capture_flags_and_negative_controls`：1424 原样本（含中文/表情/CRLF/`f"中文😀${name}尾"`/手写 `__fstr("手写")`）实测 `RC 111 ROWS 111 CAPS 2 DIAGS 0`，捕获 `140..150`、`157..160`，标志 16/8/0 与手写语义移植预期一致（未运行手写前端差分）；坏插值 `f"abc ${name"` 严格准入 `-7` + kind 10 诊断 `36..37`；`f"${1}"` 0 捕获、无 `f"` 源 0 捕获、未闭合源报 kind 11。
  - `t04_real_auto_lang_adapter_dual_path`：以 `auto-lang/aace-dev@434d6f74e` 的 `tests/aac-syntax/aace_generated_frontend.at` 装配真实五模块，config-document 样本 `STRICT=26 SROWS=26 OBS=26 ROLES=3`（`cfg-document-item` + 2×`cfg-pair`）；`mode=1` → `-10`；坏源 `-7` 且 `SROWS=0`；auto profile 格式样本经适配器观测 `OBS=111 CAPS=2`、标志 16/8 正确。
  - **跨仓发现（交 1428 / 适配器属主）**　1427 适配器 `frontend_parse_semantic_source` 在 `assert_lossless` 之前调用 `project_format_text`；真实非空捕获下 CST 片段缩到正文范围，严格断言失败返回 `STRICT=-8 SROWS=0 OBS=111 CAPS=2`（手写 `semantic_frontend.at` 顺序为 `assert_lossless` → `project_format_text`）。旧捕获恒空时潜伏；须由 1428/适配器属主调序。
- **独立复核**　只读子代理（`agent_8f652d45-a2b7-4806-af14-e81da4820868`）复核 `288c0bc`：代码与测试 **pass**（无正确性缺陷；`rt_fstr_*` 与 `syntax_fstr.at` 逻辑一致，可达性遍历/捕获/诊断/标志正确）。注记：V-05 双端未验；不是手写差分测试；1427 适配器顺序问题已记录；死 arena 节点保留虚拟偏移（根遍历不受影响）。据此补充了 kind 11 / 无文本 f-string / 无 `f"` 源 / 坏字节切片 / 死节点重复捕获断言。
- **全量证据（Spark Linux ARM64，release）**：
  - `plan020_aace_aot_frontend`：5/5 PASS（`287.66s`，墙钟 `4:49`，峰值 RSS `556,916 kB`）；`v05` 复跑 `V-05 [scalar]: 100/100 MATCH, total_reused_decls=100`、`V-05 [json]: 100/100 MATCH, total_reused_containers=600`（`288.47s`，峰值 RSS `629,068 kB`）。
  - `plan021_aace_integration`：最终提交复跑 10/10 PASS（`49.70s`，峰值 RSS `1,307,584 kB`；首次 `49.44s`）；debug 快集 9/9 PASS（`54.43s`）；`plan020` debug 4 例（skip v05）4/4 PASS（`61.53s`）。
  - CLI：8 profile 两次生成逐字节一致、`--check` 全 exit 0；单次 `0.09–0.13s`、RSS `27,888–29,944 kB`；`cargo check -p auto-parser-cli --no-default-features` PASS。
  - 大文件：AV release 全解析 1,000 B `0.36s`、10,000 B `10.23s`、60,000 B 280s 探针内未完成（AV 语义路径缩放）；长度准入（`>524288` → `SEM -3`）由 `t02_cross_page_format_text_and_semantic_admission` 验证；60,000 B 完整解析交原生/双端复验。
  - 交接材料：`~/autostack/plan-artifacts/parser-plan-021/t04/`（`profiles-summary.json`、`profiles/`、`roles-1429/`、`handoff-second-batch.md`）。
- **未验/边界**　`M4-W`/`M4-A` 双端复验不变；用新生成模块重跑 Checked HIR 全链（`prepare-m4-generated` 旧夹具锁定 `auto-parser@2f7175c`，须待 1428 重锁）交 1428 回传；`generate-grammar.rs` 退役与 M5 干净消费重建（T-05）不变。1427 适配器严格路径顺序问题（`frontend_parse_core` 先 `project_format_text` 后 `assert_lossless`）须由 1428/适配器属主修复。
- **M4-W / M4-A 交接（V-05）**　输入 `auto-parser@288c0bc` + `auto-lang/aace-dev@434d6f74e`。
  - Windows `M4-W`：用同一 CLI 重生成 8 配置并 `--check`、1 字节篡改拒收；`ace-aac-frontend` 真实适配器（config-document 与 auto 格式样本）、`ace-aac-syntax`、`ace-aac-incremental` 与真实 IDE/LSP 路径。
  - Aunix x64 `M4-A`：Linux x64 生成确定性、语料重放、真实 UI 路径、适用插件、512 KiB 边界与 60,000 B 完整解析。
  - 未验：Spark AV 上 60,000 B 完整解析未在探针内完成（长度准入已验，原生解析交双端/原生复验）；Windows/Aunix 全部待复验。

### 2026-12-22 · PLAN-021 r3 修订（新增修复 Phase `T-04b`）

- 2026-12-22 · stage: new · PLAN-021 r3 · outcome: pass · next: work / `T-04b`（在 `plan-021-dev@9daaecd` 基面上执行）。基于对首批 M4 交付（`73758c4`→`9daaecd`）的深度代码复审，新增 `T-04b`（总步骤 6→7，`current_step: 4`，保持 `executing`）与 V-01～V-03 防复发判据，保留已通过的 T-01～T-04 历史证据。待闭环的 6 项代码/测试缺陷：`parse_semantic_source_host` 仅转换输入未转换 32768 输出、`rt_fstr_format_room` 移植自 `syntax_fstr.at` 的 `65536` 上限、`rt_hex_to_bytes`/`rt_parse_int`/`identifier` 的 `len_bytes()` 混用、`aace_incremental_report` 标量与字节偏移混用、`--check` 放行磁盘 CRLF 篡改、以及 `plan021_aace_integration.rs` 中 `adm_fast_caller` 恒真循环与弱断言。完成后更新生成摘要并回交 `1428` 重锁。


### 2026-12-23 · T-04b 执行记录（`plan-021-dev` T-04b 提交）

- **基面与依赖**　`plan-021-dev` 自 `4ed8ec1`（r3 修订）；只读语言检出 `auto-lang@434d6f74e`（`aace-dev`，1422–1427）。`Cargo.lock` 零改动。
- **① `parse_semantic_source_host` 双向转换与守卫**　`parse_semantic_source_host` 现在校验 32768 输入布局、拒绝非空输出缓冲、把 `parse_semantic_source` 的 256 页输出 `rows`/`diagnostic`/`captures` 回转为 32768 页（失败返回 `-9`；严格拒绝时仍发布诊断）；内部 `parse_semantic_source` 也拒绝非空输出且校验 256 布局。`t02_cross_page_format_text_and_semantic_admission` 新增 >256 元素（4 个函数 → 34 行 → 340 元素）宿主实跑（`layout=0`）、auto profile 宿主捕获 `caps=2 layout=0`、以及 `prepopulated`/`bad_layout`/`bad_source` 精确码断言（`NEG -9 ROWS 1`、`NEG -9`、`NEG -7 DIAGS 1 LAYOUT 0`）。
- **② 解除 65,536 扁平上限**　`rt_fstr_format_room` 移除 `bytes <= 65536 - paged_len(out)` / `entries <= 65536 - paged_len(map)` 扁平上限，按 512 KiB `work` 预算与分页预算准入；`rt_fstr_normalize_window` 去掉 `paged_len(marks) > 65532`；`rt_fstr_copy_bytes` 改走 `rt_paged_append_slice`（整页批量拷贝）。新增 `t04b_over_64k_format_capture_native`（66,040 B 模块，2 个真实捕获 `66004..66010`、`66017..66023`，`DIAGS 0`）与 `t04b_native_large_source_boundaries_and_fstr_capture`（原生 A2R 通道实跑 59,999/60,000/60,001/204,800/524,288 B 全部 `RC` 成功且 2 捕获，524,289 B `RC=-3`）。新增公开 `emit_aace_frontend_rust_fileset`（`ace-a2x-rust` `lower_language_program` + `assemble_language_file_set`）供大输入原生通道验证（AV paged store 为二次缩放，无法承载 >64 KiB）。
- **③ 非 ASCII `len_bytes()` 混用**　`rt_parse_int`/`rt_hex_to_bytes`/`identifier` 由 `len_bytes()` 改为标量 `len()`；`aace_nonascii_report` 实测 `中文`/`😀` 下 `PI_CN=-1 PI_EMOJI=-1 PI_MIX=-1`、`HX_CN=0 HX_EMOJI=0 HX_OK=2`、`ID_CN=0 ID_EMOJI=0`、`APG_CN=APG -1`/`APG_EMOJI=APG -1`（零 `StrIndex` trap）。
- **④ `aace_incremental_report` 字节域**　payload 头改为 UTF-8 字节偏移/长度，`old_b`/`new_b` 从分页字节流按字节切片（`inc_slice_bytes`、`inc_parse_header_int`）；`incremental_lex`/复用候选/`gshift` 全用字节域。新增 `t04b_nonascii_incremental_edit_zero_diff`（中文+emoji 源 3 类编辑 100% `MATCH 1`，越界字节 `BAD_BOUNDS`）；`plan020 v05` 100 步 scalar/json 仍 `MATCH 1`（`reused_decls=100`、`reused_containers=600`）。
- **⑤ `--check` 严格逐字节与守卫**　`generate_aace_frontend_from_files_with_domain` 去掉 `normalize_lf(&actual)` 比较，逐字节 `actual == expected`（磁盘 CRLF 篡改报 `aace.codegen.drift`）；`parse_cst`（capture=false）保留 `lexd` 诊断（`ast_merge_lex_diags` 把 `lexd` 转 kind 12 并入 `dmsg`，`render_diags` 输出 `LEX st..en`）；`project_format_text` 拒绝 `ordinal < 0` 且两遍校验后才改节点（原子失败）；`paged_push_with` 拒绝非法页大小与坏既有布局；`dialect_cmd.rs` 拒绝重复 `--target` 与 `--ast-crate`/`--emit-shadow-diff`/`--auto-mode` 用于 `aace-frontend`。新增 `aace_semantic_source_neg`/`aace_format_atomic_report`/`aace_paged_push_with_report`/`aace_parse_cst_report` 端点断言；新增 `crates/auto-parser-cli/tests/plan021_t04b_cli_guards.rs`（重复 `--target`、静默标志、CRLF 篡改 `--check` 拒收、CLI 落盘产物直接装配 AV + `LOSSLESS 1`）。
- **⑥ 测试加固**　移除 `adm_fast_caller` 恒真 `if (ok_len <= 524288)` 伪准入，`t03_crlf_cjk_emoji_positions_and_60k_512k_boundaries` 用真实 `parse_semantic_source` 验证 1K/10K 全解析 `RC=20`、59,999..524,288 B 尺寸闸门 `RC=-4`（首个字节无效 UTF-8，O(1) 验证尺寸先于 UTF-8）与 524,289 B `RC=-3`；`t03_declarative_...` 增 `cfg-node` 样本与嵌套 `cfg-pair`；`t03_remaining_demo_grammars_...` 增 YAML 嵌套缩进与 PyMini 差分 + `LOSSLESS 1`。
- **生成器身份**　`AACE_GENERATOR_REVISION = "v2-fstr-capture-t04b"` 折入 `source_hash`；contract 仍 v2。8 profile 已重生成（`~/autostack/plan-artifacts/parser-plan-021/t04b/`，`profiles-summary.json` + `profiles/` + `det-check/`），两次生成逐字节一致、`--check` 全 0、CRLF 篡改全非 0。
- **验证（Spark Linux ARM64）**　`plan021_aace_integration` debug 全量 12/12 PASS（`193.45s`；随后追加 `t04b_native_large_source_boundaries_and_fstr_capture` 单测 PASS）；release 全量 13/13 PASS（`48.43s`，峰值 RSS `1,745,056 kB`）；`plan020_aace_aot_frontend` release 5/5 PASS（`288.66s`；含 v05 `scalar 100/100 MATCH reused_decls=100`、`json 100/100 MATCH reused_containers=600`）；`cargo check -p auto-parser-cli --no-default-features` PASS；CLI 守卫测试 3/3 PASS。
- **交接 1428 重锁**　见 `~/autostack/plan-artifacts/parser-plan-021/t04b/handoff-1428-relock.md`（新提交、8 配置摘要、大文件原生通道说明、`A2X_RT_BUDGET` 环境变量注记）。

### 2026-12-23 · 独立阶段复审（`8125b5c` T-04/T-04b）与复审修复 `0ee413d`

- 2026-12-23 · stage: review · PLAN-021 r3 · scope: phase（T-04 + T-04b，覆盖 V-01～V-03 Spark 可执行部分）· outcome: **pass** · reviewed_commit: `8125b5c` (base `73758c4`, worktree `plan-021-dev`, readonly sibling `auto-lang@434d6f74e`) · reviewer: independent read-only review subagent · verdict notes: 六项 T-04b 均有真实行为测试和 release 通过日志，8 配置摘要/两次生成/`--check`/CRLF 篡改被独立复现；发现均为低危证据/断言/潜伏边界项。
  - 复核发现摘要：F1 `det-check/` 实为 CRLF 篡改副本（非第二次生成）→ 已把 `det-check/` 重建为干净第二次生成，并新增 `crlf-tamper/` 负控目录及 `profiles-summary.json` 字段；F2 非 ASCII 增量断言只查 `MATCH 1 ` 前缀（fallback 也命中）→ 改为要求 `FALLBACK 0`，并把基准改为 3 函数多字节源使增量路径真正对齐（未走 fallback），3 类编辑 + 越界字节 `BAD_BOUNDS` 均过；F4 死断言 `rc=-3` 改为 `RC -3`，cfg-node 改为结构化 3 行（1 cfg-node + 1 顶层 cfg-pair + 1 嵌套 cfg-pair）与区间包含断言；F5 `plan020-release.log` 需对 HEAD 重绑；F6 补 `no-default-features` 日志与 CLI test `required-features=["dialect"]`。F3（增量路径未合并 `lexd`）会改变生成包字节、破坏 1428 已锁定的 `8125b5c`，故不改生成器，记为后续生成器修订项并写入交接。
  - **复审后测试加固提交**：`plan-021-dev@0ee413d`（仅 `plan021_aace_integration.rs` 与 `crates/auto-parser-cli/Cargo.toml`，**生成器与 8 配置 bundle 字节不变**）。release 复跑：`plan021_aace_integration` 13/13 PASS（`49.33s`，峰值 RSS `1,736,472 kB`）；`plan021_t04b_cli_guards` 3/3 PASS（`0.67s`）；`plan020_aace_aot_frontend` 5/5 PASS（`288.31s`；v05 `scalar 100/100 MATCH total_reused_decls=100`、`json 100/100 MATCH total_reused_containers=600`；re-run 绑定 `0ee413d`；日志见 `t04b/plan021-release-final.log`、`t04b/cli-guards-release.log`、`t04b/plan020-release.log`）。
  - 未闭环项不变：T-05 `generate-grammar.rs` 退役（需语言仓替代证明）、V-05 Windows/Aunix、T-06 最终复核/合入/归档；1428 已基于 `8125b5c` 重锁 `aace-dev@94a3e0c2c`。

### 2026-12-23 · T-05 本仓测试前的交接快照

按 §4 勾选及阶段复审记录，T-01、T-02、T-03、T-04、T-04b 共五项完成，校正为 `executing` 5/7。保留 r3 的验收范围。V-05 双端实测及 T-06 最终复审仍待执行。

1. **M4 版本已交付。** 语言仓 [1428](../../../../auto-lang/docs/reports/plan-1428.md) 的八套配置锁定 `8125b5c`。该提交已在本地 `main`，后续 `0ee413d` 加固测试，未改生成器。核对接收树时区分原阶段复审的语言仓 `434d6f74e` 与后续合流提交。
2. **语言仓先完成 1430，再由 1432 合流。** 按[当前排期](../../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#entry)，1431 的诊断输入已可用。1432 T-02b 核对同版真实调用和连续增量，保留 F3 的 `lexd` 差异。变更生成包须重新锁定并复验受影响项。
3. **解析器仓接 T-05。** M5 的 SDK、插件与替代证明可按依赖推进，M4 合流无需等待。Windows、Aunix 按 V-05 分别验收，T-06 核齐证据后再归档。Parser-022 仍按 M7 的输入条件启动。

### 2026-12-23 · T-05 `auto-parser` 侧收口（干净消费重建 + `APG1`→`APG2` 插件生命周期 + `generate-grammar.rs` 退役审计）

- **不改生成器字节**　仅新增集成测试 `crates/auto-parser-cli/tests/plan021_m5_sdk_and_plugins.rs`（`required-features = ["dialect"]`）并刷新交接与计划记录；`8125b5c` 生成包与 `auto-lang/aace-dev` `1428` 锁保持 100% 逐字节一致。
- **独立复核回执补录**　另一独立只读复审子代理（`a72456fc-175a-4617-80ee-3fec9e69c111`）针对 `73758c4..8125b5c` 的结论为 `needs_fix`：其 #1（`required-features`）、#2（`FALLBACK 0`）、#4（`RC -3` 大小写）、#5（`cfg-node` 区间结构）已全部由 `0ee413d` 修复；#3（`lexd` 增量路径未合并）及 #6（`inc_parse_header_int` 溢出守卫）/ `parse_semantic_source_host` 末步局部写入注记已记录于 `m5-m6-handoff.md`，为保护 `1428` 锁定的 `8125b5c` 字节暂不改生成器。
- **新增实测（`plan021_m5_sdk_and_plugins`，release）**：**2/2 PASS（`0.68s`）**；`cargo check -p auto-parser-cli --no-default-features` **PASS**（注：预存 `plan019_stage_a_and_stage_b_bootstrap` 在 `--no-default-features --no-run` 缺 `required-features = ["dialect"]`，未在本案改动）。
  - `t05_clean_consumer_rebuild_and_mismatch_rejection`：将独立 `auto-parser` 二进制拷入仓外隔离 `tempdir`，核 `--version`、`auto-source`+`auto-config`（`config-document`）+ `aace-domain-roles/1` `--json` 重建（`codec_version=6`、`overlays=["auto-config"]`、5 个纯 LF 文件字节与 SHA-256、横幅字段、`--check --json`），并核 6 类失配拒收（错 schema `aace-domain-roles/99`、漏 overlay、改领域映射、parser 1 字节篡改、AST CRLF 篡改、以及 `mini-base` 上 `mini-config,mini-ui` vs `mini-ui,mini-config` overlay 顺序敏感性）。
  - `t05_apg1_to_apg2_plugin_lifecycle_bad_pack_reject_and_rollback`：签发真实 `APG1`（`mini-base` v0.1.0，无 overlay，`container_version=1`）与真实 `APG2`（`mini-base+mini-config` v0.2.0，含 `OVM1` overlay manifest，`container_version=2`），在 `require_signed=true` 宿主安装 `APG1`（AV 返回 `42`），验证 4 类坏 `APG2` 包（`grammar.apg` 1 字节篡改、截断、`dialect.apd` 错绑 `APG1` `grammar_id`、不可信签名）全部被拒且保留 `rev1` 与 `APG1`（`42`），热升级到 `APG2`（`h1` 仍 pinned `42`、`h2` 解析 overlay 语法返回 `99`），回滚回 `APG1`（`42`），并在 AV 上以真实 `APG1`/`APG2` 字节实跑 `rt_validate_apg_header`（`APG1=1 APG2=2 TRUNC=-1 MAGIC=-2 VER=-3 FLAGS=-4`）。
- **`auto-lang` 状态与 `generate-grammar.rs` 退役审计**　只读核查 `~/autostack/auto-lang` `aace-dev@7018b42c7`：`1422`–`1429` 与 `1431` 均已 `archived`（`1428` 已将 40 个生成夹具重锁至 `auto-parser@8125b5c`，`r55-union10` 10/10 组 513 执行全绿，1427 适配器调序后严格路径 `STRICT=66`），仅余 `1430` 与 `1432` 为 `drafting`（0/7）。`tests/aac-syntax/Cargo.toml` 已不再注册 `[[bin]] name = "generate-grammar"`，但源文件与 3 处注释/文档引用（`aac/syntax/syntax_grammar_data.at:1`、`docs/specs/auto-ac/aac-source-frontend.md:79`、`docs/specs/auto-syntax/grammar-contract.md:57`）仍待 `auto-lang` 专案在跨端干净消费复验后删除。已刷新 `~/autostack/plan-artifacts/parser-plan-021/m5-m6-handoff.md`。
- **仍阻塞 `T-06` 归档的外部项**：① `V-05` Windows（`M4-W`/`M5-W`）与 Aunix x64（`M4-A`/`M5-A`）实机回执；② `auto-lang` 侧物理删除 `generate-grammar.rs` 与 3 处引用（`PLAN-021 r3` 禁止写入 `auto-lang`）；③ `auto-lang` `1430`/`1432`（仍 `drafting`）。
- **T-05 本仓侧独立复审**：`2026-12-23` · scope: `b0bd837`（`4eb960b..b0bd837`）· outcome: **pass** · reviewer: independent read-only subagent（`70943efb-a8a9-4cdd-a628-e1f656b830ff`）· 确认仅改 4 个文件、`Cargo.lock` 与生成器字节（`8125b5c`）零变动、`plan021_m5_sdk_and_plugins` 无伪通过断言且具 `required-features = ["dialect"]`、文档与 `m5-m6-handoff.md` 事实一致。

<a id="m4-handoff"></a>

### 2026-12-23 晚 · 第三批交接

- 保持 r3 `executing` 5/7。T-05 本仓重建与插件测试已通过阶段复审。语言仓 V-04 所需的两项 Spark 交付已归档，跨端消费尚待 M4-W/A、M5-W/A 分期核验。T-06 需复核 V-01～V-05、实际采用、未验范围和回退。
- [1438](../../../../auto-lang/docs/reports/plan-1438.md) 在 `e279d405a` 验证八套外部包 40/40 字节一致、原子装配和磁盘重开 AV。原工具构建曾因 `ace-native` 的 `rustix` 锁依赖缺失退出 101，单次获准离线重建后已还原锁，未证明原组合可直接按锁构建。
- [1439 r2](../../../../auto-lang/docs/reports/plan-1439.md) 在 `ef7e6bf27` 核实旧工具原由 Cargo 自动发现，已用 `aac-grammar-table` 替代、删除旧入口并更新表头和两处规范。手写对照继续可用。此结论限 `aace-dev`，不改变语言仓产品候选。
- [语言仓排期](../../../../auto-lang/docs/design/strategy/v06-m4-delivery-roadmap.md#entry)以 Spark 计划簿为准。1430 执行中，1432 r3 的 T-00 已提交到 `94c431444`，等 1430 复审合入再执行 T-01。AGE 参考测试因 UI 锁首败待复验。此前关于旧工具和两案的进度记录仅反映当时检出。
- 1428 原锁来源是 `8125b5c`。本次核对的 `main@c0136aa` 含变基后生成器 `6ca4374`、断言加固 `d086940` 和消费测试 `cfaab0d`。模板相同，core 有变动，不能直接沿用原工具的全部验证结论。
- [Parser-027](../027-aace-incremental-diagnostics-and-host-output.md) 接 F3、F6 和宿主输出风险。另树研发并交候选，不改 021 历史记录或 1428 锁。原组合如触发差异，保留其实际判定，采纳后再复验。

### 2026-12-24 · V-05 Windows x64（M4-W/M5-W）与 Aunix x86-64（M4-A/M5-A）实机验收记录

- **基面与零漂移约束**　在 Windows `D:/autostack/.wt/parser-021/` 下验证 `auto-parser@c0136aa`（`plan-021-dev`）。因 `auto-parser/main` 已含 PLAN-023（依赖 `auto-lang/master` `PLAN-1433` 的 `auto_ape::EditorParserManifest` / `EDITOR_PARSER_SCHEMA`），而 `tests/aac-syntax/aace_generated_frontend.at` 仅位于 `auto-lang/aace-dev`，本次采用双只读语言仓检出：`auto-lang`（`origin/master@e20293713e`）供编译依赖，`auto-lang-aace-dev`（`origin/aace-dev@e03ffbb905`）供适配器与 `V-05` 原组；`git diff` 核实两分支间 `grammars/` 与 `aac/support/paged.at` 逐字节相同。**`crates/auto-parser-dialect/src/aace_codegen.rs`、`src/`、`Cargo.lock` 与两处 `auto-lang` 检出均零改动**（完整保留 `1428` 锁定生成器）。仅对 `crates/auto-parser-dialect/tests/plan021_aace_integration.rs` 做测试侧可移植修补（`+25/-5`）：适配器读取支持 `AUTO_LANG_AACE_DEV_ROOT` / `../auto-lang-aace-dev` 回退，以及两处 `rustc -o` 测试产物补齐 `std::env::consts::EXE_SUFFIX`。工具链：`rustc 1.98.0 (88d9e12ae 2026-08-18)`、`cargo 1.98.0`、Zig `0.15.1`（零 WSL 编译）；Aunix 目标机 NixOS `6.18.57` x86-64（`glibc 2.42`，零远端编译）。证据归档于 `D:/autostack/plan-artifacts/parser-plan-021/{win,aunix}/`。
- **Windows x64（`M4-W` / `M5-W`）实测**：
  - `cargo check --offline -j 4 -p auto-parser-cli --no-default-features`：**PASS**（`4.02s`，`win/cli-no-default-features.log`）。
  - `plan021_aace_integration`（`--release`）：**13/13 PASS**（`220.14s`，`win/plan021-integration-release.log`），含 `host-page len=32767`（`94.63s`）/ `32768`（`63.01s`）/ `32769`（`60.85s`）、`admission len=1000`（`2.02s`）/ `10000`（`32.20s`）/ `524289 RC=-3`、原生 `60K/200K/512K` 与 `>65,536 B`（`66,040 B`）格式捕获、非 ASCII 增量 `0-Diff` 与真实 `aace-dev` 适配器双路。
  - `plan021_m5_sdk_and_plugins`（`--release`）：**2/2 PASS**（`1.80s`）；`plan021_t04b_cli_guards`（`--release`）：**3/3 PASS**（`0.88s`）（`win/cli-guards-and-m5-release.log`）。
  - `cargo test --workspace --lib --offline -j 4`：**25/25 PASS**（`auto-parser-core` 23/23 `0.05s`、`auto-parser-dialect` 2/2 `0.00s`，`win/workspace-lib.log`；未重跑全量 debug 集成测试，因 `src/` 与 `aace_codegen.rs` 未改动且 PLAN-020/021/T-04b/M5 集成测试已在 `--release` 全跑）。
  - `plan020_aace_aot_frontend`（`--release`）：**4/5 PASS**（`649.34s`，`win/plan020-release.log`：`v01`、`v02_v03`、`v05` [`scalar: 100/100 MATCH, total_reused_decls=100`、`json: 100/100 MATCH, total_reused_containers=600`]、`v06` 均通过）。**唯一失败**：`v04_auto_source_and_overlays_av_compile_and_parity` 中 `V-04 [auto]` 存在单一 EOF trivia 节点（`n1048576~:[38,39)`）重新挂载引起的 3 行差异（`n2097152` `f=[-1,]` vs `f=[-1,-1,]`、`n2097292` `f=[-1,-1,-1,-1,]` vs `f=[-1,-1,-1,]` 及该 trivia 节点缩进层级 3 vs 1）。经 `git log origin/aace-dev..origin/master -- crates/syntax-runtime/` 定位为上游跨分支差异：`auto-lang/master@e20293713e` 含 `PLAN-1436`（`e0ed4efab2`）与 `73492d8996`，修改了 `crates/syntax-grammar` 与 `crates/syntax-runtime` 的 EOF 挂载行为，而 `aace-dev@e03ffbb905` 尚未合入该变更；为保持 `1428` 锁不修改 `aace_codegen.rs`。
  - **独立干净消费 8 配置 + 负控**（`win/profiles-summary.json`）：将 `target/release/auto-parser.exe` 拷入隔离目录，完成全部 8 套 `1428` 锁定配置（`scalar`、`auto`、`auto-plain`、`aac`、`config-document`、`age-h0`、`age-component`、`age-package`，40 个 `.at` 文件）两次生成确定性、纯 LF、零宿主路径泄露、`--check` 退出 `0`、`aace_gen_parser.at` 1 字节篡改与 `aace_gen_ast.at` CRLF 篡改均以 `aace.codegen.drift` 拒收（退出 `1`）；另有 `config-document-roles`（5 个 `.at` 文件）1× 生成 + `--check` 退出 `0`，以及错 schema（`aace-domain-roles/99`）与重复 `--target` 拒收。
  - **`auto-lang`（`aace-dev@e03ffbb905`）Windows 原组**：
    - `ace-aac-frontend`：**62/62 PASS**（`119.812s`，0 跳过，`win/auto-lang-ace-aac-frontend.log`）。
    - `ace-aac-syntax`（`prepare-native --release` + `AAC1046_NATIVE_DIR`）：**56/56 PASS**（`12.787s`，0 跳过，`win/auto-lang-ace-aac-syntax.log`）。
    - `ace-aac-incremental`（`--no-fail-fast`）：**23/24 PASS，1 FAIL**（`5.798s`，`win/auto-lang-ace-aac-incremental-nofailfast.log`；`-j 1` 单跑确定性复现 `win/auto-lang-ace-aac-incremental-single.log`）。失败用例 `session_restore::cancelled_publish_and_config_switch_restore_parity` 的全部功能断言均已通过，仅在末尾 `tests/incremental/tests/session_restore.rs:476` 执行 `fs::remove_dir_all(dir).unwrap()` 时触发 Windows `OS error 32`（`ERROR_SHARING_VIOLATION`，句柄尚未释放），回交 `auto-lang` 修复。
- **Aunix x86-64（`M4-A` / `M5-A`）实测**（`aunix/result-r1/report.json`）：
  - 使用 Zig `0.15.1`（`x86_64-linux-gnu.2.42`）在 Windows 交叉编译 3 个 ELF64 x86-64 产物并经 SCP 交付（Aunix 零编译）：`auto-parser`（`45,054,088 B`，SHA-256 `f0bead76695936af...`）、`aace_large_native`（`5,057,064 B`，`1f691aa5bcb8077d...`）、`aace_over64k`（`5,160,080 B`，`379d85b68bdca4b7...`）。`file`/`readelf -h/-d` 确认为 `ELF64 x86-64`，`NEEDED` 仅 `libc.so.6` 与 `ld-linux-x86-64.so.2`，`ldd`（含 `nix-ld/lib`）零缺失；`manifest.json` **83/83** 文件 SHA-256 校验通过。
  - **跨端逐字节一致**：8 套锁定配置（40 个 `.at` 文件）在 Aunix 上确定性、纯 LF、零路径泄露，与 Windows `win/profiles-summary.json` **100% 逐字节 SHA-256 匹配**，`--check` 退出 `0`，1 字节与 CRLF 篡改均以 `aace.codegen.drift` 拒收（`1`）；`config-document-roles`（5 个 `.at` 文件）1× 生成与 Windows **100% 逐字节 SHA-256 匹配**（合计 45/45 文件）；错 schema 与重复 `--target` 均拒收（`1`），`mini-age --dialect` 生成 `rc=0`。
  - **语料与 UI 语法回放**：8 门示范语法（`sql`/`yaml`/`pymini`/`tsmini`/`css`/`html`/`json`/`toml`）全部通过 `check` 与 `--verify-lossless` 解析；`auto-ui-component` 叠加样本解析 `rc=0`。
  - **签名插件包（`M5-A`）**：在 Aunix 上用测试 Ed25519 密钥（`k-aunix-m5-1`）签发 `APG1`（`0.1.0`，`container_version=1`，`4,413 B`）与 `APG2`（`0.2.0`，`container_version=2`，`4,859 B`），`inspect-pkg` 验证 `grammar_binding_ok=true` 与 `editor.parser/v1`；1 字节损坏包与 64 B 截断包均被 `inspect-pkg` 拒收（`rc=1`）。
  - **原生 Linux x86-64 生成式前端实跑**：`aace_over64k` 返回 `RC 66 ROWS 66 CAPS 2 DIAGS 0`（捕获 `66004..66010`、`66017..66023`，标志 `8/16`）；`aace_large_native`（`A2X_RT_BUDGET=2000000000`）实跑 `59999`/`60000`/`60001`/`204800`/`524288` B 全部 `RC=66 ROWS=66 DIAGS=0 CAPS=2`，`524289` B 返回 `RC=-3`。远端 `/tmp` 与残留进程核验干净。
  - **桌面会话注记**：Aunix 当前 `/run/user/1000/wayland*` 不存在（仅 `tty1` 运行 `cosmic-greeter`），真实 `auto-ui` 桌面交互式 Wayland 事件验收仍保留待登录桌面会话后补验。
- **仍阻塞 `T-06` 归档的外部项（保持 `executing`, `5/7`）**：① `auto-lang` `1430`/`1432` 与 `tests/incremental/tests/session_restore.rs:476` Windows 句柄清理修复；② Aunix 已登录 `visus` Wayland 桌面会话下的真实 GUI `M4-A` 复验；③ `auto-lang/aace-dev` 同步 `PLAN-1436`（`e0ed4efab2` + `73492d8996`）后对齐 `V-04 [auto]` EOF trivia 挂载。（注：原 `generate-grammar.rs` 退役已由 `auto-lang` `1439 r2` [`ef7e6bf27`] 在 `aace-dev` 上完成并经 Spark 验证；本次 Win/Aunix 审计的 `e03ffbb905` 早于 `ef7e6bf27`。）
- **V-05 双端记录独立复审**：`2026-12-24` · scope: `c0136aa..a535518`（rebase 前原 `cbeedeb`）· outcome: **pass** · reviewer: independent read-only subagent（`a7908c84-125d-4ce3-a5e3-497e0905ab19`）· 核实仅改 3 个文件、`aace_codegen.rs`/`src/`/`Cargo.lock`/`auto-lang` 零变动、全部数字与原始日志/JSON 一致，上述 3 处措辞精度建议已同步修正。

### 2026-12-24 · T-06 终审、归档与外部移交清单（方案 A）

- **终审结论**：`2026-12-24` · scope: `main@a535518` · outcome: **pass** · reviewer: independent read-only subagent（`63723756-9417-4c28-9e5a-a7b3116f4ed0`）· `auto-parser` 本仓职责（`T-01`～`T-06`、`V-01`～`V-05` 本仓及 Spark/Win/Aunix 实测、`1438`/`1439 r2` Spark 交付记录）已全部闭环，`aace_codegen.rs`（`6ca4374`）与 `Cargo.lock`（`a9a635b`）零漂移、零 workaround；工作树与 `plan-artifacts/parser-plan-021/` 证据完整，按用户裁定（方案 A）归档至 `docs/plans/archived/` 并清理临时证据目录。
- **冻结提交与关键摘要折叠（清理 `D:/autostack/plan-artifacts/parser-plan-021/` 前保留）**：
  - `auto-parser@a535518`（验证基面 `c0136aa`）；`auto-lang/master@e20293713e`（归档时远端 `e5ae770c9c`）；`auto-lang/aace-dev@e03ffbb905`（Spark 记录含 `1438@e279d405a`、`1439 r2@ef7e6bf27`）；`Cargo.lock` SHA-256 `8ddfa6ec653e76e984ba0a9567ab7f76a81578ce8020df59b9e454fbd93a9ab8`；工具链 `rustc 1.98.0 (88d9e12ae 2026-08-18)`、Zig `0.15.1`、`x86_64-unknown-linux-gnu (glibc 2.42)`。
  - Aunix ELF64 交付摘要：`auto-parser`（`45,054,088 B`，`f0bead76695936af55c1e7029c3986df4b322bac78f01daa66136eef3b95ec1d`）、`aace_large_native`（`5,057,064 B`，`1f691aa5bcb8077d1a617c115a0fda86387c23dbd31ca8ce240e3efb91ddb6fa`）、`aace_over64k`（`5,160,080 B`，`379d85b68bdca4b7dca33b32f36757828b6e36034c38a79424375f91c6fcebe4`）。
  - 8 套锁定配置 + `config-document-roles` `source_hash`（Win == Aunix **45/45** 逐字节一致）：
    - `scalar`: `f0bd9c04bd7bebda586968ed2957b08c139727a36199539c77a01e9d7cb44e05`（`grammar_id=c6105d6196fe36b4b8e7113bfedfb5a24858ddb9376787f3bc62d935dfaa00c4`）
    - `auto`: `6b2dfa5e2e64b2de6578159d7f30b3f441275566d10e73c6cd1d22b6f017911f`（`grammar_id=f4c22ff542915db2c71e2da1ac938f602d318a338abead45ab8a05b86b97b5e6`）
    - `auto-plain`: `92871528c850ce0c038dba7ae54f6e55cad1313ae86e0d01211feec2ddcabc9e`（`grammar_id=edab9c303a9c6c78e46345bcaef6dd5e16516749b3017ce931360070988e3bab`）
    - `aac`: `b8a732539a1d167b3ef8fcf1d17dd94fe5e1f8dd7ea855d7a0879f70d49c9799`（`grammar_id=63e783c054cfc519564587354801cc297f32a3656bbeb301c45070849769ca8f`）
    - `config-document`: `2d81a26cb5aa9ccf8e8ef690fe8dcfc3801fe997d4c00f0af4690bc4646e5fe6`（`grammar_id=130f7519724d77c03e26d759a74c43c163993b5a13209752c9b50b86a0ed02cd`）
    - `age-h0`: `a5cd0d44528f3f72f642eb7233327d91cf31fd93f615dc69071bc8e943ee2eda`（`grammar_id=15b9c30ebc84dbdd495912b9388cac6d4376d358ed83360e5886b1ccb9f604c8`）
    - `age-component`: `d1eeea27844c0b12ead3011518f33aa5ca61604cd0b41f4305087a7b9b107fda`（`grammar_id=e7c37b715a4950595266612d94f0ba0f442004a1f8c7a388587fd7ef58cc38c7`）
    - `age-package`: `e14e6eedc4c013dde5452896756f1cd84bd4c88d3c4d97fbc36ddfc600161c94`（`grammar_id=1a2e1a2b4fff6232cd67b340a7589366fdd715b562c8cddaa233c5ed3ffcb8b0`）
    - `config-document-roles`: `edacdc4cf3754471f8dd9ab452bf5cb913d68295a40304acccb29652d521c54b`
  - Aunix `APG1`/`APG2` 签名包摘要：`APG1`（`0.1.0`，`4,413 B`，`v1`）`digest=c8162f68b6d70adfd7ffee5ab64ac2dbf31625e61ea4b4e23e8bd767b271bb55`、`grammar_sha256=e127e1782676b652696d6bc1a2188b6c47cf4b689038299bb55a93faab6bbec2`；`APG2`（`0.2.0`，`4,859 B`，`v2`）`digest=fa1ff8d59313d3e6dd1eee2a57eee273932a4b80641cf82120ee80eca886cb01`、`grammar_sha256=94d7ef2904aa58d6a608134021573a50da6a9b502d38bace35a2f3910997eb6a`。
- **外部责任移交清单（非 `auto-parser` 写边界，不阻塞本案归档）**：
  1. `auto-lang` `1430`（`executing` `0/7`）/ `1432`（`executing` `1/8`）及 `origin/aace-dev` 同步（本地远端仍停在 `e03ffbb905`）→ 归 `auto-lang` M4。
  2. Windows `ace-aac-incremental` `tests/incremental/tests/session_restore.rs:476` `fs::remove_dir_all(dir).unwrap()` 报 `OS error 32`（`ERROR_SHARING_VIOLATION`）→ 归 `auto-lang` `M4-W`。
  3. Aunix 已登录 `visus` Wayland 桌面会话下的真实 `auto-ui` 交互验收（当前仅 `cosmic-greeter` 运行于 `tty1`）→ 归 `M4-A` 联合签收。
  4. `plan020` `V-04 [auto]` 对 `auto-lang/master` 的 3 行 EOF trivia 跨分支差异（`PLAN-1436` `e0ed4efab2` + `73492d8996` 尚未合入 `aace-dev@e03ffbb905`）→ 归 `auto-lang/aace-dev` 同步与 [Parser-027](../027-aace-incremental-diagnostics-and-host-output.md) 后续候选。
