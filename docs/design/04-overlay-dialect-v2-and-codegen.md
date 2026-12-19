# 04 · Phase 4–5：Grammar Overlay、`dialect-schema/2`、增量骨架、双模 AOT Codegen 与 APE 方言插件

> **状态**：In Progress（`PLAN-011` / `PLAN-012` / `PLAN-013` / `PLAN-015` 已交付并归档；`PLAN-014` 生成器已合入 `main` 且 `auto-lang` 试点分支已通过全部测试待迁入 `PLAN-017` Wave 0） · **日期**：2026-12-19 · **适用范围**：`D:\autostack\auto-parser` Phase 4–5（`PLAN-011` ～ `PLAN-015`）
> **后续架构**：双轨并行独立 crate 替换 `project.rs`、规则族分波迁移及两阶段 Auto 自举见 [05-parallel-frontend-cutover-and-auto-bootstrap.md](05-parallel-frontend-cutover-and-auto-bootstrap.md)（`PLAN-016` ～ `PLAN-019`）。
> **前置基准**：[01-architecture.md](01-architecture.md) · [03-dialect-hir-architecture.md](03-dialect-hir-architecture.md) · `PLAN-001` ～ `PLAN-010`（全部已归档）
> **上游对齐**：`auto-lang` `v0.6-M2` 已签收（ACE crate 已毕业入 `crates/*`）；对接 [Design 39](../../../auto-lang/docs/design/39-ac-incremental-syntax-and-language-platform.md)、[Design 70 (APE)](../../../auto-lang/docs/design/70-auto-plugin-engine.md)、[Design 76 (按需流式管线)](../../../auto-lang/docs/design/76-ace-demand-driven-streaming-pipeline.md) 与 [v0.6 Roadmap M4/M5/M7](../../../auto-lang/docs/roadmap-v0.6.md#joint-m4-m13)

---

## 1. 现状与演进定位

### 1.1 Phase 1–3 已交付基准（`PLAN-001` ～ `PLAN-010`）

- **Layer A（`crates/auto-parser-core`）**：`.apg`（`APG1` + `BLAKE3` 校验 + ABI 版本头）、`highlights.at` / `folds.at` / `outline.at` / `injections.at`、语料回归与 `bench`、`grammar-schema/2`（`scanner/3`, `parser/4`）、`auto-parser pack / pack-all / verify-dist` 与 `AutoEdit`/`AutoDown` 真实宿主闭环；`cargo check -p auto-parser-cli --no-default-features` 保持零语义/HIR 依赖。
- **Layer B（`crates/auto-parser-dialect`）**：`dialect-schema/1`（`dialect.at`）fail-closed 静态校验、保留 UTF-8 Span 的 `CST → ace_core::source::ast::Program` 投影、覆盖 `scalar-i32`/`text`/`record`/`text-record`/`collections` 五档 M1 Profile、`AV VM == rustc (A2R) == zig cc/clang (A2C)` 三后端真机差分 Oracle 与 `.dtest` 语料运行器。

### 1.2 与 `auto-lang` 主仓的 5 个架构断层

当前 `auto-lang` 主仓虽然完成了 M2 退役并毕业了 `crates/*`，但自身前端仍高度手写且单体膨胀：
- `auto-lang/grammars/auto-source.at` 已达 **301 KB**（20+ profile 门控全挤在同一文件中）；
- `auto-lang/crates/core/src/source/cst/project.rs` 已膨胀至 **19,436 行（825 KB）**，`frontdoor.rs` 达 **256 KB**。

对应 `auto-lang` 的 **M4（前端与语义统一）→ M5（模块化治理）→ M7（AACE 完整自举）**，`auto-parser` Phase 4–5 一次性补齐 5 块拼图：

| 断层 | Phase 3 现状 | Phase 4–5 目标 | 对应 Plan |
| :--- | :--- | :--- | :--- |
| **1. 单体语法无法叠加扩展** | `auto-source.at` 单文件 `profiles` 裁剪；`dialect.at` 仅支持独立小语言 | `extends` + `@slot(...)` 命名插槽 + 局部 `contextual` 槽位合并的 **Grammar Overlay** | `PLAN-011` (4A) |
| **2. Profile 过窄且仅 1:1 语法换皮** | 仅对接 5 档 M1 窄 Profile，无领域结构侧表与脱糖 | **`dialect-schema/2`**：接入完整 `Auto` 语言车道（`SourceProfile::Auto`）+ `AC Native`/`A2PY` 四端差分 + 领域双产出（`DomainRow` + Level 1 模板 / Level 2 AV CTE `.abc`） | `PLAN-012` (4B) |
| **3. 仅支持全树批处理投影** | 每次 `project_cst_to_ast` 全量遍历 CST | 对接 `Design 76`：**Tier A 浅层骨架（`ItemTree`）+ `UnitCatalog` 单声明增量投影**（改单函体时未改声明投影计数 = 0） | `PLAN-013` (4C) |
| **4. 运行期解释投影难以取代手写 `project.rs`** | 纯表驱动运行期遍历 CST | **同源双模 AOT Codegen**（`auto-parser codegen --lang rust\|auto`）：核心语法与主力方言静态生成 Rust/Auto `enum`/`match`（零查表开销，服务 RACE 减法与 M7 AACE 自举），外部方言运行期表驱动动态加载 | `PLAN-014` (5A) |
| **5. 缺编译器方言插件包契约** | `auto-parser pack` 仅覆盖 `editor.syntax/v2` 等编辑器扩展点 | 在 `auto-ape` 新增 **`compiler.dialect/v1`** 贡献点，打包 `.apg` + `.apd` + 可选 `.abc` 为 Ed25519 签名 `.apepkg`，接入 `ace-core`/`auto-man` 动态发现与热重载 | `PLAN-015` (5B) |

---

## 2. 架构红线与分层蓝图

严格延续并细化 [03-dialect-hir-architecture.md](03-dialect-hir-architecture.md) §1 的单向隔离红线：

```text
auto-lang/crates/*
  ├── syntax-runtime (CstBlock 32B POD / GrammarProgram / Incremental Lex+Parse)
  ├── syntax-grammar (compile / compile_profile / [4A] compile_overlay)
  ├── auto-ape       (Contribution / PackageStore / [5B] compiler.dialect/v1)
  ├── core           (source::{adapter, domain, cst} / verify_auto_language)
  ├── lowering       (hir_adapter::lower_checked_auto_language)
  ├── av-core        (Typed MIR / ABC Verify / Execute)
  ├── native         (AC Native COFF/ELF)
  └── a2x-{core,rust,c,python}
         ▲                                         ▲
         │ Layer A (零语义/HIR 依赖)                 │ Layer B / C (HIR/领域/Codegen)
         │                                         │
auto-parser-core (APG1/APG2 / Overlay Link / Query / APE Pack)
         ▲                                         ▲
         └──── auto-parser-dialect (dialect-schema/1+2 / Tier A+B / CTE Plugin / Diff Oracle)
                       ▲
                       └──── [5A] auto-parser-dialect::codegen (或独立 auto-parser-codegen)
                                  └── --lang rust (RACE project.rs 减法) | --lang auto (M7 AACE)
```

### 2.1 Layer A：`auto-parser-core` + `ace-syntax-grammar`（Grammar Overlay）

- **依赖红线**：`auto-parser-core` 继续**禁止**引入 `ace-core`、`ace-lowering`、`ace-av-core`、`ace-a2x-*` 或 `auto-parser-dialect`；`cargo check -p auto-parser-cli --no-default-features` 始终编译出零 HIR/语义依赖的纯语法 CLI。
- **Grammar Overlay 模型（`PLAN-011`）**：
  - 基语法可在 `rules` 中声明命名扩展点 `@slot(<slot-name>)`（如 `top-item`、`stmt`、`primary-expr`、`type-member`）；
  - 方言语法文件使用 `grammar(name: "age", revision: 1, extends: "auto-core") { ... }` 挂载规则到指定插槽，并声明**局部 `contextual` 关键字表**（沿用 `PLAN-979` 已验证的 `CtxNameSpec` 机制，绝不把方言词晋升为全局保留字）；
  - **链接与确定性身份**：`ace-syntax-grammar` 按 `(base, [overlays...])` 确定性拓扑顺序合并 `tokens`、`rules`、`pratt`、`ctx_names` 与 `rule_expects`，执行全量静态校验（左递归、可空 repeat、未知 slot、重复 token/rule 名冲突、同槽歧义规则一律 fail-closed 拒止），按合并后的 canonical bytes 计算组合 **`GrammarId`**；
  - **`.apg` 兼容策略**：保持 `APG1`（`APG_CONTAINER_VERSION = 1`）完全可读不变；Overlay 元数据（基语法 ID、叠加层摘要列表）及可选的 `dialect-schema` 二进制段（`.apd`）以向后兼容 flag 或 `APG2`（`ContainerVersion = 2`）封装，禁止静默破坏现有 9 门语言的 `APG1` 产物。

### 2.2 Layer B：`auto-parser-dialect`（`dialect-schema/2` + 完整 Auto 车道 + 领域双产出 + Tier A/B）

1. **向下兼容的 `dialect-schema/2`（`PLAN-012`）**：
   - `dialect-schema/1`（`version: 1`）保持原样可用，现有 `pymini` / `tsmini` 全部 5 档测试零改动通过；
   - `version: 2` 新增 `profile: "auto"`，对接 `auto-lang` 完整语言前门：
     - `ace_core::source::adapter::compile_language_source_with_metadata` / `SourceProfile::Auto`
     - `ace_core::verify::verify_auto_language`
     - `ace_lowering::hir_adapter::lower_checked_auto_language`
     - 差分 Oracle 扩展为四端：`AV VM`、`AC Native`（`ace-native`）、`A2R`（`ace-a2x-rust`）与 `A2PY`（`ace-a2x-python`），保留现有 `A2C`（`ace-a2x-c`）标量/富类型回归。
2. **领域双产出模型（`PLAN-012`）**：
   - 任何方言节点都可以产生两类严格分离的输出（对齐 `ace_core::source::domain::DomainPackage` / `DomainCandidate` / `DomainRow`）：
     1. **`domain_items`（静态结构侧表）**：保留 `role`、`name`、`span`、`aux_span`、`spelling`、`bindings`、`children` 与原文件 `SourceRef`，供渲染器、配置宿主或编辑器消费；
     2. **行为与声明脱糖（两级插件机制）**：
        - **Level 1（声明式 HIR/AST 模板）**：在 `dialect.at` 中用静态模板将方言块内的字段/事件/表达式映射为普通 Auto 声明与隐藏求值函数（覆盖 ~90% 声明式方言如 `AGE node`、`pac.at` 配置文档），零动态代码执行风险；
        - **Level 2（`AV CTE` 沙箱 `.abc` 降落插件）**：对需要复杂图变换的方言（~10%），加载用 Auto 编写并编译为可移植 `.abc` 字节码的 `lower_dialect` 插件，在受控 `AV CTE` 沙箱（无文件/网络/FFI 权限，受 fuel 与内存预算限制）下执行。
   - **唯一信任红线**：Level 1 与 Level 2 均**只能产出未受信候选 AST/HIR 片段与 `DomainCandidate`**，绝不允许签发 `CheckedModule` 凭证；所有生成片段必须连同普通源码一起经过 `ace-core` 唯一的 `resolve → typecheck → verify` 门，并保留指向用户原文的 `Span`。
   - **SD-01 落地摘要（`PLAN-012`，`7286509` / `1a26fb1`）**：
     - 保留 `dialect-schema/1`（`scalar-i32`/`text`/`record`/`text-record`/`collections`）全路径及 `A2C` 回归；`dialect-schema/2`（`profile: "auto"`、`overlay: true`）对接 `verify_auto_language` 与 `lower_checked_auto_language`，`auto-lang` 保持只读。
     - 四端真机差分 `AV == AC Native == A2R == A2PY`（Windows `x86_64-pc-windows-msvc` 实跑 `excluded=None`；`oracle.rs` 以 `AC_NATIVE_LOCK` 串行化进程内 `MnDriver` 调用避免并发争用，解析 `d_{entry}` 单元名与非 `i32` 值输出）。
     - Level 2 `AV CTE` `.abc` 插件准入：校验 `decode_abc` + `auto.abc.* → auto.mir.*` owner 映射 + `verify_abc`、纯计算能力白名单（`ac.runtime.text.v1`、`av.text-entry.str/1`、`av.language-values/1`、`av.aggregates/1`）、扫描拒绝 `PlatformCall`/`ForeignCall`/调度指令，并施加 `ExecLimits` 预算与 `CancelFlag`。
     - fail-closed 拒绝码：`dialect.unsupported-version`、`dialect.requires-v2`、`dialect.cte.{bad-abc,fuel-exceeded,unauthorized-capability,unauthorized-host-call}`；插件生成的非法类型经 `verify_auto_language` 拒止且诊断行号回指用户原文声明行。
3. **增量单元投影与 Tier A 浅层骨架（`PLAN-013`，对接 `Design 76`）**：
   - `dialect.at` 支持标注 `unit-decl`（顶层可增量投影单元）与 `signature-fields` / `body-field`；
   - **Tier A（`ItemTree` 骨架）**：仅扫描顶层声明头、导出签名、`contextual` 组件头与 `{...}` 切片边界，跳过所有冷函数体/handler 体投影；
   - **Tier B（单单元增量投影）**：复用 `ace-syntax-runtime` 块级 `Rc<CstBlock>` 与 `UnitCatalog` 身份模型；编辑单个函数体时，未改声明的投影调用计数严格为 **`0`**，全树结果与 fresh 投影严格等价（`Incremental == Fresh`）。
   - **SD-01 落地摘要（`PLAN-013`，`dc5be80`）**：
     - `dialect-schema/2` 新增 `units { unit(rule, kind, name, sig, body) }` 标注（`fn`/`record`/`enum`/`const`/`domain`）；缺失时显式标记 `whole_file_fallback = true` 且禁止伪造复用计数。
     - Tier A `extract_item_tree` 仅抽取头部签名与 `body_span` 切片，`body_projections == 0`（显式 `project_unit_body_by_key` 正控 `== 1`）。
     - Tier B `DialectUnitSession` 使用不可变 `Rc<SealedUnit>`（铸造绝对跨度 `mint_span` 取自 `tree.abs_range`，绝不原地 mutate）+ 包装层 `current_span`；`materialize_program` 克隆并按差值平移（复用 `domain.rs::map_item_spans`）。
     - 事务回滚：`ParserSession::apply_edits_transactional` 在语法或投影失败时完整回滚 CST 与旧快照并记 `last_discarded_units`；签名/记录字段变更触发 `SignatureChanged` 并按标识符引用失效依赖单元；同名增删触发 `TopologyReordered`。

### 2.3 Layer C：同源双模 AOT Codegen（`PLAN-014`）

消除“动态 Schema 性能劣于手写 Rust `enum`”的疑虑，同一份 `grammar.at + dialect.at` 同时驱动两种执行模式：

| 模式 | 适用对象 | 运行形态 | 性能特征 |
| :--- | :--- | :--- | :--- |
| **模式 1：编译期 AOT 生成（`auto-parser codegen --lang rust\|auto`）** | Auto 核心语法 + 官方成熟主力方言（AutoUI / AGE / AutoConfig） | 生成原生 Rust（`enum` + 静态 `match` 跳转表，供当前 RACE 逐步取代 19,436 行 `project.rs`）与 Auto 源码（供 M7 AACE 自举） | 100% 静态 `enum`/`match` 机器码，零运行时查表开销 |
| **模式 2：运行期表驱动动态加载（`auto-parser-dialect` + `compiler.dialect/v1`）** | 第三方扩展方言 / 实验 DSL / 外部新语言 | 运行期毫秒级编译为密集 `u32` ID `GrammarProgram` → 32B 平坦 POD `CstBlock` 数组（零 JSON 堆节点）→ Schema 表 / `.abc` 插件脱糖 → 立即汇入静态 `enum` 的 `Checked HIR` | 无字符串 Hash 查找与 `Box<enum>` 指针追逐，95% 表达式路径仍在静态 HIR/MIR 执行 |

**一键晋升路径**：成熟后的动态方言插件无需重写代码，直接纳入 `auto-parser codegen` 的 AOT 清单即可晋升为静态内置实现。

- **SD-01 落地摘要（`PLAN-014`，`auto-parser` `005efb1` / `auto-lang` 分支 `parser-014-dev` @ `a566ba7bf9`）**：
  - **统一入口**：`auto-parser codegen --grammar <g.at> [--overlay <o.at>...] [--profile <p>] --dialect <d.at> --lang rust|auto -o <out-file> [--check] [--json]`（仅在 `dialect` feature 下注册，`--no-default-features` 保持零语义依赖）；失败前写入临时文件，不破坏已有有效输出；`--check` 只比对不改文件，1 字节篡改即非零退出。
  - **规范化 IR 与确定性身份**：`CodegenIr` 消费 `(GrammarProgram, DialectProgram, source_hash)`，以 `BLAKE3` 哈希生成器版本、目标语言、`grammar_id`、`dialect.at` 字节及有序 Overlay 字节（无时间戳、无绝对路径 leakage）；跨含空格与中文目录重复生成逐字节一致。
  - **支持集合与 fail-closed 拒止**：
    - `--lang rust` 双模：① `full-dialect`（`pymini` / `tsmini` scalar+text-record+collections / `auto-mini`，零堆借用 `CstView` + 静态 `const` IDs + 显式迭代帧栈防深嵌套爆栈 + 与表驱动 `project_cst_to_ast` 逐字节等价）；② `pilot-decls`（零 `auto-parser` 依赖宿主模块，覆盖 `file-mode-item`、`tag-item`、`extern-type-item`、`use-rs-item`、`use-c-item`、`use-py-item`，含 `PilotDispatch::STATIC` O(1) 命中与 `from_program` 跨 profile 绑定）。
    - `--lang auto`：输出纯 `SourceProfile::Auto` `.at`（保留字避让 + 辅助函数常量 + `for cond` 迭代 wire 投影器），真实经 `ace-core::verify_auto_language` → `ace-lowering` → `ace-av-core` 在 **AV VM** 上执行并通过负控（篡改生成分派即失配）。
    - fail-closed 拒止码：`codegen.unsupported-dialect`、`codegen.unsupported-domain-desugar`（暂不支持动态 CTE `domain` 脱糖）、`codegen.missing-core-rule`、`codegen.drift-detected`（`--check` 漂移）。
  - **`auto-lang` 重生成命令（试点）**：
    `auto-parser codegen --grammar grammars/auto-source.at --overlay grammars/overlays/auto-file-mode.at --profile auto --dialect grammars/dialects/auto-pilot-decls.at --lang rust -o crates/core/src/source/cst/generated_pilot.rs`（`12,208` 字节，`source_hash=abf4921ccc113327435af8942fca0e982f9a06599eded84f97f6c9acf01ead24`）。
  - **未迁范围**：`project.rs` 剩余核心声明/表达式/AGE 组件/包模板单态化规则（当前净删 153 行手写分支；剩余 ~19,283 行按后续计划分族滚动迁移）。

### 2.4 APE 编译器方言插件契约 `compiler.dialect/v1`（`PLAN-015`）

在 `auto-lang/crates/auto-ape` 中新增贡献点常量 `COMPILER_DIALECT_POINT = "compiler.dialect/v1"`（落位 `pkg.rs::Contribution::verify_decl` 白名单，与 `editor.syntax/v2`、`folding`、`outline` 正交）：
- `.apepkg` 载荷内容：`grammar.apg`（含 Overlay 与 `APG2` 摘要）+ `dialect.apd`（编译并校验过的 `dialect-schema/2`）+ 可选 `lower.abc`（Level 2 CTE 降落插件）；
- 安全与生命周期：沿用 `auto-ape` 既有 SHA-256 + Ed25519 验签、原子发布、代际切换与回滚机制；`lower.abc` 仅授予纯计算 CTE 预算（无 `fs`/`net`/`process`/`ffi` 权限）；
- 宿主发现：供 `ace-core::source::domain` 与 `auto-man` 按需加载，无需修改编译器源码即可热插拔方言。
- **SD-01 落地摘要（`PLAN-015`，`auto-lang` `a2edf5ab2eccd026f74c97ac9b66ee6b91dd47f7` / `auto-parser` `fe9c69e1c1cf0e57bf466bdc853797ed2659910a`）**：
  - `auto-ape` 合同（`crates/auto-ape/src/dialect.rs` + `{lib,pkg,store,host_sdk,tests}.rs`）：新增 `COMPILER_DIALECT_POINT = "compiler.dialect/v1"`、`COMPILER_DIALECT_SCHEMA = "compiler.dialect.manifest/v1"`、`CompilerDialectManifest`、`DialectBundleBytes`、`sha256_hex`、`ApeHostSdk::select_dialect_bundle` 与零宿主权限红线校验（拒绝 `fs.*`/`net.*`/`process.*`/`ffi` 等越权能力）；`ExtensionRegistry::automan_default()` 注册 `compiler.dialect/v1`、`editor.syntax/v2`、`folding`、`outline`；支持文件+目录资产 SHA-256 校验、GC 引用追踪及热重载回滚。
  - `APD1` 容器与打包（`crates/auto-parser-core/src/{apd,pack}.rs` + `auto-parser-cli`）：定义 `APD1` LE 容器（`source_blake3` + 尾部 `container_blake3` + `grammar_id` 绑定），扩展 `pack_grammar_dir_with_dialect` / `inspect_apepkg_file` 及 CLI `--overlay` / 方言自动封装；`--no-default-features` 保持 Layer A 零语义依赖。
  - `DialectPluginHost` 与 Bug 修复（`crates/auto-parser-dialect/src/plugin_host.rs` + `pipeline.rs:500`）：实现惰性激活、发布前语义校验、`Arc` 代际 Pinning、代际隔离缓存与 `AV == A2R` 执行；修复 `pipeline.rs:500` 在 `EmitTarget::Rust` + `HirDomain::Closures` 路径上 `let mut written =` 遮蔽外层 `written` 导致产物为空的既有缺陷。
  - 真实宿主与静态晋升验证：不改 `auto-man` 源码在隔离 `target` 构建 `auto.exe`（`SHA-256: 22bf09f3f4826d262a5f575f44a94a91af6983542472ae307531f575dfa77a3d`），完成 `acme.mini-cte-0.1.0.apepkg` `host-install`（rev 1）与 `host-list`（`gen=1, authorized=true`）闭环；同源 `PLAN-014` 静态晋升对照一致；Windows `x86_64-pc-windows-msvc` 完整通过（Linux ARM64/AMD64 未纳入本次 Windows 交付）。

---

## 3. 计划拆分、DAG 依赖与跨仓边界

| 顺序 | Plan | 阶段 | 前置依赖 | 是否需 `auto-lang` 兄弟 worktree | 核心上游触面 |
| :---: | :--- | :---: | :--- | :---: | :--- |
| 1 | [PLAN-011](../plans/archived/011-grammar-overlay-and-slots.md) | 4A | `PLAN-010` | **是** | `crates/syntax-runtime::program`、`crates/syntax-grammar` |
| 2 | [PLAN-012](../plans/archived/012-dialect-schema-v2-full-auto-and-domain.md) | 4B | `PLAN-010`, `PLAN-011` | 否（只读消费；若需小接口扩展再建兄弟树） | `crates/core::source::{adapter,domain}`、`crates/core::verify`、`crates/lowering::hir_adapter`、`crates/av-core`、`crates/native`、`crates/a2x-python` |
| 3 | [PLAN-013](../plans/archived/013-incremental-unit-projection-and-tier-a.md) | 4C | `PLAN-011`, `PLAN-012` | 否（默认只读消费 `UnitCatalog`/CST 契约） | `crates/syntax-runtime::cst`、`crates/core::source::cst::units`、`Design 76` |
| 4 | [PLAN-014](../plans/014-aot-dual-mode-codegen-rust-and-auto.md) | 5A | `PLAN-011`, `PLAN-012`, `PLAN-013` | **是**（试点替换 `project.rs` 子集） | `grammars/auto-source.at`、`crates/core/src/source/cst/project.rs` |
| 5 | [PLAN-015](../plans/archived/015-ape-compiler-dialect-plugin-and-cutover.md) | 5B | `PLAN-011`, `PLAN-012`, `PLAN-014` | **是** | `crates/auto-ape`、`crates/core::source::domain`、`auto-man` 宿主联调 |

```mermaid
flowchart LR
    P10["PLAN-010 (已归档)<br/>dialect-schema/1"] --> P11["PLAN-011 (4A)<br/>Grammar Overlay + @slot"]
    P11 --> P12["PLAN-012 (4B)<br/>dialect-schema/2<br/>Auto 全车道 + 领域双产出"]
    P11 --> P13["PLAN-013 (4C)<br/>增量单元投影 + Tier A 骨架"]
    P12 --> P13
    P13 --> P14["PLAN-014 (5A)<br/>双模 AOT Codegen (Rust/Auto)<br/>project.rs 试点替换"]
    P12 --> P15["PLAN-015 (5B)<br/>APE compiler.dialect/v1<br/>.apepkg 动态插件闭环"]
    P14 --> P15
```

> **并行提示**：`PLAN-012` 稳定 `dialect-schema/2` 契约后，若人力/资源允许，`PLAN-013`（增量 Tier A/B）与 `PLAN-015` 中 `auto-ape` 的纯契约定义部分可提前并行调研；实际改码仍遵守每 Plan 独立 `.wt/parser-<NNN>/` worktree 组单写纪律。

---

## 4. 全局硬不变量与风险护栏

1. **Layer A 零污染门禁**：每个 Plan 必跑 `cargo check --offline -j 4 -p auto-parser-cli --no-default-features` 并核对 `crates/auto-parser-core/Cargo.toml` 无语义/HIR/backend 依赖。
2. **双不变量零回退**：所有 Overlay 合成与增量投影用例必须 100% 通过 **无损逐字节重建（Lossless Roundtrip）** 与 **增量等价（`Incremental == Fresh`）**。
3. **唯一语义权威（Zero Bypass）**：无论声明式模板脱糖、AV CTE `.abc` 插件，还是 AOT 生成代码，产出的 AST/HIR 必须经过 `ace-core` 唯一 `verify` 门；禁止插件伪造 `CheckedModule` 或静默回落旧路径。
4. **跨仓变更控制**：`PLAN-011` / `014` / `015` 修改 `auto-lang` 时必须同步通过受影响的 `auto-lang` 固定职责组（如 `ace-syntax`、`ace-source`、`auto-ape`），确保不破坏 M3/M3.5 在途工作。
5. **等价对拍切换**：`PLAN-014` 替换 `auto-lang` `project.rs` 规则时，**以现有 `auto-lang` 冻结语言语料做逐字节 AST/诊断等价对拍**，试点稳定后再按规则族渐进扩大替换范围，禁止“一次性重写 1.94 万行”。
6. **未知项 fail-closed**：未知 `@slot`、重复/冲突 token、未授权权限、版本/ABI 错配、`.apg`/`.apd`/`.apepkg` 1 字节篡改一律在加载期或校验期显式拒绝并带精确路径/行列诊断。
