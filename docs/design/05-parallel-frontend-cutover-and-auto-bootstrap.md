# 05 · Phase 6–7：双轨并行前端替换、规则族分波迁移与两阶段 Auto 自举架构

> **状态**：Completed（`PLAN-016` ～ `PLAN-019` 全部已交付并归档；Rust `auto-parser` 进入参考/离线 Oracle 冻结态） · **日期**：2026-12-20 · **适用范围**：`auto-parser` Phase 6A & `auto-lang` / AACE Phase 6B–7
> **前置基准**：[01-architecture.md](01-architecture.md) · [03-dialect-hir-architecture.md](03-dialect-hir-architecture.md) · [04-overlay-dialect-v2-and-codegen.md](04-overlay-dialect-v2-and-codegen.md) · `PLAN-011` ～ `PLAN-014`

---

## 1. 背景与核心目标

截至 `2026-12-19` 的实测盘点，`auto-lang` 仓内手写前端栈规模如下：

- `grammars/auto-source.at`：**5,020 行**（20+ profile 门控单文件）；
- `crates/core/src/source/cst/project.rs`：**19,131 行**（**302 个函数**），承担从 CST 到 `source::ast::Program`、首诊断四元组（`stage`/`code`/`span`/`message`）、`config_document`、`age_h0`/`age_component` 的全部投影与校验；
- `crates/core/src/source/cst/frontdoor.rs`：**5,509 行**；`units.rs`：**2,345 行**。

同时，`auto-lang` 的 AutoUI / AGE / AutoOS / M3.5 正在多线并行推进，**绝不允许一次性就地重写 `project.rs` 导致主线回归或阻塞**。经用户拍板，采用**双轨并行独立 crate + Feature Flag 瞬时回退 + 规则族分波迁移 + 两阶段 Auto 自举**架构：

1. **零阻断主线**：默认构建 100% 走原手写 `project.rs`，AutoUI / AGE / AutoOS / M3.5 零感知；
2. **独立 crate 隔离**：生成版前端全部落在独立 crate `crates/ace-frontend-autoparser`，不污染 `crates/core/src/source/cst/`；
3. **瞬时可回退**：通过非默认 Cargo feature（`autoparser-frontend` / `autoparser-shadow-diff`）切换与差分对拍，遇问题随时切回；
4. **全生态验收门**：只有全量 `auto-lang` 测试 + 真实 AutoUI / AGE / AutoOS 端到端程序全部通过后，才切换默认 feature 并退役手写 `project.rs`；
5. **同源双模衔接 Auto 自举**：Rust 版替换完成后，由同源 `grammar.at + overlays + dialects` 经 `--lang auto` 生成 Auto 版 ACE 前端（AACE），待规则冻结后重写 `auto-parser-auto` 并达成 **0-Byte-Diff 自举不动点**。

---

## 2. 双轨并行 Crate 与 Feature Flag 架构（`auto-lang` 侧）

### 2.1 破解 `ace-core ↔ ace-frontend-autoparser` 循环依赖

当前 `ace-core`（`crates/core`）同时定义了 `source::ast::*`、`atom_text::Diagnostic` / `Span` 与 `source::cst::project`，且直接依赖 `ace-syntax-runtime` 与 `ace-syntax-grammar`。若让独立 crate `ace-frontend-autoparser` 依赖 `ace-core`，同时 `ace-core` 又可选依赖 `ace-frontend-autoparser`，会形成 Cargo 循环依赖。

**解法**：沿用 `ace-core` 既有的 `ace-foreign-contract` 纯数据叶 crate 模式，抽离 **`crates/ace-source-ast`**：

```text
ace-source-ast (纯数据叶 crate：零语义 / 零解析器 / 零 HIR / 零 auto-parser 依赖)
  ├── ast.rs               (Program / Item / FnItem / TypeItem / EnumItem / Stmt / Expr / TypeAnn / ...)
  ├── diag.rs              (Span / Stage / Diagnostic 四元组合同)
  ├── profile.rs           (SourceProfile)
  └── metadata.rs          (SourcePragmas / SourceMode / SourceMetadata / SourceAnnotation)
        ▲                                      ▲
        │                                      │
ace-syntax-runtime / ace-syntax-grammar        │
        ▲                                      │
        │                                      │
ace-frontend-autoparser (独立前端 crate)        │
  ├── grammars/overlays/*.at                   │
  ├── grammars/dialects/*.at                   │
  └── src/generated/*.rs   (auto-parser codegen --lang rust --target host-crate 产出；
                            零 auto-parser-* 运行时依赖；遵守 PLAN-929 唯一 CST 引擎约束)
        ▲  (optional dep: feature = "autoparser-frontend" / "autoparser-shadow-diff")
        │
ace-core (pub use ace_source_ast::*; 外部调用方 0 破坏)
```

关键约束：
- `ace-core` 对外原位 `pub use ace_source_ast::*;`，下游 `ace-semantics`、`ace-lowering`、`a2x-*` 等零代码改动；
- `ace-frontend-autoparser` **仅**依赖 `ace-source-ast`、`ace-syntax-runtime`、`ace-syntax-grammar`（共享唯一 CST 扫描/解析引擎，完全符合 `PLAN-929` `retirement_gate_929`）；
- `ace-frontend-autoparser` **零 `auto-parser-*` 运行时依赖**（`auto-parser` 仅在离线生成/CI `--check` 阶段运行）。

### 2.2 Feature Flag 三档切换契约

在 `crates/core/Cargo.toml` 沿用 `legacy-syntax-oracle = []` 的成熟惯例，新增两个**默认关闭**的 feature：

| 构建模式 | Feature 配置 | 前端执行路径 | 回退方式 |
| :--- | :--- | :--- | :--- |
| **默认轨（生产/其他线）** | 无新增 feature | 100% 原手写 `crates/core/src/source/cst/project.rs` | 即基线 |
| **切换轨（新前端验证）** | `--features autoparser-frontend` | 经 `ace-frontend-autoparser` 执行已迁入波次的投影与 Overlay 装配 | 去掉 `--features` 瞬时回退 |
| **影子对拍轨（CI/迁移）** | `--features autoparser-shadow-diff` | 同时执行手写 `project.rs` 与 `ace-frontend-autoparser`，逐字段严格比对 `Program` AST + 首诊断四元组（`stage`/`code`/`span`/`message`）+ `SourceMetadata`/`SourcePragmas` | 任一差异立即 fail-closed 报错，**禁止静默 fallback** |

### 2.3 与 `PLAN-014` 试点及 `PLAN-015` 动态插件的关系

- **`PLAN-014` 试点迁移**：`auto-lang` 分支 `parser-014-dev`（`@ a566ba7bf9`）已验证首个 Overlay `grammars/overlays/auto-file-mode.at`（14 个冻结 `GrammarId` 零漂移）及 6 类外围声明 AOT 替换（净减 153 行）。在 `PLAN-017` 中，这批产出直接迁入 `crates/ace-frontend-autoparser` 作为 **Wave 0**，不再直接修补 `project.rs`。
- **静态内置 vs 动态插件（`PLAN-015`）**：
  - 核心语言语法与官方内置方言（`auto-source`、`auto-config`、`auto-age`、`auto-ui-component`）走本设计文档的 **静态 AOT 生成轨**（`ace-frontend-autoparser`，零运行时查表）；
  - 第三方/业务外部方言走 `PLAN-015` 的 **APE `compiler.dialect/v1` `.apepkg` 动态插件轨**；
  - 两者共享完全同一套 `grammar.at + overlay + dialect-schema/2` 源规范。

---

## 3. `project.rs`（19,131 行）按规则族分波迁移矩阵

基于对 `D:\autostack\auto-lang\crates\core\src\source\cst\project.rs` 的逐函数实测盘点，划分为 5 个可独立验证、逐波推进的迁移波次：

| 波次 | 范围（`project.rs` 行段 / 估算行数） | 主要规则族与 Overlay 拆分 | 出口门禁（必须通过才推进下波） |
| :--- | :--- | :--- | :--- |
| **Wave 0**<br>地基 + 试点 | L1–122 + `PLAN-014` 试点（6 类声明） | 抽离 `ace-source-ast`、建 `ace-frontend-autoparser`、`autoparser-frontend`/`shadow-diff` feature、迁入 `auto-file-mode.at`（`file-mode`/`retired-decl`/`extern-type`/`use-foreign`/`use-py`） | ✅ 已交付（`PLAN-017`，`auto-lang` `6a85db0f00` / `auto-parser` `6a577ab`）：默认轨 0 变更；14 个冻结 `GrammarId` 零漂移；三档全绿（`shadow-diff` 1,436/1,436 PASS，0 差异） |
| **Wave 1**<br>核心声明 | L9320–10727, L11491–12250（~2,170 行） | `use`、`const`/`var`、`type`/泛型/别名、`enum`、`fn`/`fn proto`/`@host`/`require`、`spec`/`ext`、`task` | ✅ 已交付（`PLAN-018` T-01，`auto-lang` `1e0e60c76b` / `0091bfbdaa`）：`shadow-diff` 1,440/1,440 PASS，0 差异 |
| **Wave 2**<br>语句与表达式 | L12251–19131（~6,880 行） | 全量语句、表达式、模式匹配、`if`/聚合匹配、`f-string`、集合、闭包、类型化字面量与迭代帧引擎 | ✅ 已交付（`PLAN-018` T-02，`auto-lang` `ab2b3d5e3e` / `00bea2bbb7`）：含 260 层深嵌套压测，`shadow-diff` 1,444/1,444 PASS，0 差异 |
| **Wave 3**<br>诊断规则化 | L891–4109（~3,220 行） | `structural_first_diag`、`walk_expectations`、`Walker` 首诊断四元组（`stage`/`code`/`span`/`message`）声明式 `diag-rules` 化 | ✅ 已交付（`PLAN-018` T-03，`auto-lang` `099771ea5e` / `auto-parser` `85d0c06`）：`shadow-diff` 1,447/1,447 PASS，0 差异 |
| **Wave 4**<br>领域 Overlay & 收口 | L4737–9319, L10728–11490（~5,343 行） | 拆分 `auto-config.at`（25 条 `cfg-*` 规则，`auto-source.at` 净减 153 行）与 `auto-age.at` / `auto-ui-component.at` Overlay；T-05 全生态门禁 + T-06 默认切换 | ✅ 已交付（`PLAN-018` T-04..T-06，`auto-lang` `32913f2c1b` / 回退 tag `pre-autoparser-default` @ `6de0a9ac6a`）：6/6 `codegen-bundle --check`、14 冻结 `GrammarId` 零漂移、T-05 `6,267/6,267 PASS` + 7/7 真实生态探针一致；默认开启 `autoparser-frontend`（Wave 0–4 手写分支默认编译期不可达，宿主 `Frame` 步进驱动按计划保留） |

---

## 4. 两阶段 Auto 化与 `auto-parser` 自举闭环（Stage A → Stage B）

`auto-parser` 长期目标是彻底消除运行期 Rust 依赖，同时避免“规则尚在剧烈变化时过早双语重写导致双倍维护”：

### Stage A（M7 前置）：Rust `auto-parser --lang auto` 生成完整 Auto 版 ACE 前端

- **输入**：与 Rust 版 `ace-frontend-autoparser` 100% 同源的 `grammar.at + overlays/*.at + dialects/*.at`；
- **产出**：纯 `SourceProfile::Auto` `.at` 前端源码，直接定义并构造真实 Auto AST 结构体（`AutoSpan` / `AutoDiag` / `AutoProgramSummary` 逐步演进为完整 `Program`/`Item`/`Stmt`/`Expr`/`Diagnostic`）并经迭代状态机完成 CST → AST 投影；
- **验收**：在真实 `ace-av-core` AV VM 与 AACE 中编译运行，与 Rust 生成版逐项对照（AST 摘要、校验和、首诊断四元组 100% 对齐），**AACE 运行期零 Rust 依赖**。

### Stage B（M7/M8 收官）：冻结 Schema 后重写 `auto-parser-auto` 并验证自举不动点

- **前置条件**：Wave 4 生态门禁已通过且 `grammar-schema`、`dialect-schema`、`CodegenIr` 已冻结；
- **实现**：用 Auto 重写精简的 `auto-parser-auto`（核心 `.apg` 装载 + `dialect` 校验 + `codegen --lang auto` 发射），由 AACE 编译为原生可执行程序；
- **自举不动点门禁（0-Byte-Diff Fixed Point）**：
  - `Gen1 = rust auto-parser codegen --lang auto (inputs)`
  - `Gen2 = auto-parser-auto (compiled by AACE from Gen1 frontend) codegen --lang auto (inputs)`
  - `Gen3 = auto-parser-auto (rebuilt using Gen2) codegen --lang auto (inputs)`
  - 断言 **`SHA256(Gen1) == SHA256(Gen2) == SHA256(Gen3)`**（0 字节差异），随后将 Rust `auto-parser` 归档为参考对照/退役。
- **交付状态（✅ `PLAN-019` 已归档，`auto-parser` `e9860e6`）**：已冻结 `grammar-schema/2` / `APG2` / `dialect-schema/2` / `CodegenIr/v1` / `APIR1`（见 [phase7-frozen-contracts.md](../specs/phase7-frozen-contracts.md)），交付纯 Auto `bootstrap/auto-parser-auto/auto_parser_auto.at`（1,072 行 / 44,333B）与 `auto-parser bootstrap-verify`，全部 7/7 方言（242,193B）达成 `Gen1 == Gen2 == Gen3` 0-Byte-Diff 且 `av_exec=true`（收据：[plan019-bootstrap-fixed-point.json](../receipts/plan019-bootstrap-fixed-point.json)）。Rust `auto-parser` 现冻结为参考/离线 Oracle 维护态。

---

## 5. `auto-parser` 侧先行就绪清单（Phase 6A / `PLAN-016`）

在不触碰 `auto-lang` 主检出的前提下，`auto-parser` 仓可先行完成以下 4 项基础设施准备，为后续 `PLAN-017` ～ `PLAN-019` 提供即开即用的工具链：

1. **Wave 1 声明与 `diag-rules` Schema 扩展**（`schema.rs`）：向后兼容地支持 `use-decl`、`type-alias`、`spec-decl`、`ext-decl`、`decl-attr` 与带稳定 1-based ID 的 `diag-rules` 声明式诊断表（fail-closed 校验）。
2. **`host-crate` 零依赖 Rust Codegen 与影子对拍器**（`codegen.rs`）：支持 `--target host-crate --ast-crate <path> --emit-shadow-diff`，产出零 `auto-parser-*` 依赖的自包含 Rust 模块、四元组 `HostDiag`、`classify_decl_kind` 以及严格 fail-closed 的 `compare_shadow_programs` / `compare_shadow_diags`。
3. **Stage A `--lang auto --auto-mode ast` 真实 Auto AST 结构体发射器**（`codegen.rs`）：在保留 `PLAN-014` `wire-parity` 模式不变的同时，新增发射真实 Auto `type` 结构体（`AutoSpan` / `AutoDiag` / `AutoProgramSummary`）及可直接在 AV VM 实跑验证的入口包装函数。
4. **多模块 `codegen-bundle` 批处理清单生成器**（`codegen.rs` + CLI）：通过 Atom 清单一次校验并原子生成多份 Rust/Auto 模块、确定性 `mod.rs` 与 `bundle-lock.json`（零时间戳、零绝对路径、`--check` 防篡改）。
