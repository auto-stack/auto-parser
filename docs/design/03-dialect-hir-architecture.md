# 03 · Phase 3：HIR 方言降落架构与 `dialect-schema/1` 契约设计

> **状态**：Accepted · **适用范围**：`D:\autostack\auto-parser` Phase 3（`PLAN-009`、`PLAN-010`）
> **前置基准**：[01-architecture.md](01-architecture.md) · **上游基准**：`auto-lang` ACE M2（已毕业 `crates/{core,lowering,av-core,a2x-core,a2x-rust,a2x-c}`）

---

## 1. 架构红线与双层隔离

Phase 3 在保持 Phase 1–2.5 纯语法基础设施**零侵入、零膨胀**的前提下，建立独立的 Layer B 方言降落通道：

1. **Layer A 零污染（`crates/auto-parser-core`）**：
   - `auto-parser-core` 只依赖 `ace-syntax-grammar`、`ace-syntax-runtime`、`auto-ape`、`auto-atom`、`auto-val`、`blake3`、`serde`/`serde_json`。
   - **禁止**向 `auto-parser-core` 添加 `ace-core`、`ace-lowering`、`ace-av-core`、`ace-a2x-*` 或 `auto-parser-dialect` 依赖；`.apg`（`APG1`）与 `.apepkg` 二进制容器契约保持完全不变。
2. **Layer B 独立解耦（`crates/auto-parser-dialect`）**：
   - 单向依赖 `auto-parser-core`（CST / `GrammarProgram` / `ParserSession` / `.apg` 装载）以及上游 `auto-lang/crates/{core, lowering, av-core, a2x-core, a2x-rust, a2x-c}`。
   - 在 `auto-parser-cli` 中通过可裁剪 feature `dialect`（默认启用）暴露 `auto-parser dialect <subcmd>`；使用 `--no-default-features` 编译 `auto-parser-cli` 时可得到零 HIR/后端依赖的纯语法 CLI。
3. **零反向依赖**：`auto-lang` 不依赖 `auto-parser`，且上游仓在本阶段保持只读。

```text
auto-lang/crates/* (只读上游: syntax-grammar, syntax-runtime, core, lowering, av-core, a2x-core, a2x-rust, a2x-c)
         ▲                                                      ▲
         │ Layer A (纯语法)                                      │ Layer B (HIR/VM/A2X)
         │                                                      │
auto-parser-core (APG1 / CST / Query / APE Pack) ◄── auto-parser-dialect (dialect.at / Projection / Run / Emit)
         ▲                                                      ▲
         └────────────── auto-parser-cli (--features dialect) ──┘
```

---

## 2. 上游路径毕业迁移

随着 `auto-lang` 完成 ACE M2 毕业，原 `experimental/ace/crates/*` 已迁入 `crates/*`。`auto-parser` 根 `Cargo.toml` 同步迁移：
- `ace-syntax-grammar` → `../auto-lang/crates/syntax-grammar`
- `ace-syntax-runtime` → `../auto-lang/crates/syntax-runtime`
并新增 workspace 成员 `crates/auto-parser-dialect`。

---

## 3. `dialect-schema/1` 声明式映射规范（`dialect.at`）

每个方言包目录（如 `grammars/pymini/`、`grammars/tsmini/`）可在保留原有 `grammar.at` / 查询资产不变的同时增加 `dialect.at`，声明如何将 CST 规则、字段槽位与 Token 投影到 `ace_core::source::ast::Program`。

### 3.1 顶层头与配置段

```atom
dialect(
    version: 1,
    grammar: "pymini",
    profile: "scalar-i32",
    entry: "main",
    default-type: "int",
    implicit-var-on-assign: true
) {
    unwrap {
        rule(of: "stmt")
    }
    types {
        map(from: "number", to: "int")
        map(from: "boolean", to: "bool")
    }
    binops {
        op(token: "plus", to: "add")
        ...
    }
    rules {
        fn(rule: "def-stmt", name: "name", params: "params", body: "body")
        param-list(rule: "param-list", item-token: "ident")
        block(rule: "block")
        assign(rule: "assign-stmt", target: "target", value: "value")
        if(rule: "if-stmt", cond: "cond", then: "then",
           elif-rule: "elif-clause", elif-cond: "cond", elif-body: "body",
           else-rule: "else-clause", else-body: "body")
        while(rule: "while-stmt", cond: "cond", body: "body")
        return(rule: "return-stmt")
        noop(rule: "pass-stmt")
        int-lit(token: "number")
        bool-true(token: "kw-true")
        bool-false(token: "kw-false")
        unary(rule: "neg-expr", op: "neg")
        unary(rule: "not-expr", op: "not")
        call-or-var(rule: "call-or-var", ident-token: "ident", call-rule: "call-args", args-rule: "arg-list", arg-sep-rule: "comma-arg")
        group(open-token: "lparen", close-token: "rparen")
    }
}
```

### 3.2 Fail-Closed 静态校验

`compile_dialect(source, grammar)` 在解析任何用户代码前对照 `GrammarProgram` 校验：
1. `version == 1`，`profile == "scalar-i32"`（Phase 3A），`default-type ∈ {"int", "bool"}`；
2. 若声明 `grammar`，必须与 `GrammarProgram.name` 严格一致；
3. 所有 `unwrap` / `rules` / `binops` 引用到的 rule 名、token 名、field 名必须全部存在于 `GrammarProgram`（未知项直接搜集并返回诊断，绝不静默跳过）；
4. 必需子句：`fn`、`block`、`return`；未识别节点与未覆盖句法在投影期直接报错并附带原方言字节区间与 1-based 行列坐标。

### 3.3 投影与四阶段管线

1. **CST → Spanned AST**：借助 `ParserSession` 解析方言源码（若有语法错误/缺失/ERROR 节点则 fail-closed 拒止），按 `DialectProgram` 构造 `ace_core::source::ast::Program`。每个 AST `Span` 保留原方言 UTF-8 字节偏置；当 `implicit-var-on-assign: true` 时维护词法作用域栈，首次赋值自动降落为可变 `Stmt::Let`，后续赋值降落为 `Stmt::Assign`。
2. **Checked HIR（`ace-core`）**：调用 `compile_program_parts(..., SourceProfile::Scalar)` 与 `verify_scalar`，产出规范 Atom HIR 与 `CheckedModule`，类型/变量错误回指原方言行列。
3. **AV 虚拟机执行（`ace-lowering` + `ace-av-core`）**：`lower_checked` → `verify_mir` → `encode_abc` → `verify_abc_bytes` → `execute`，输出 `ExecOutcome` 与预算/栈深指标。
4. **多后端降落（`ace-a2x-*` / ABC）**：经 `SemanticView::from_checked` + `RustTargetProvider::v1()` / `CTargetProvider::v1()` 生成 `Family::Scalar` 的 Rust（`main.rs`, `a2x_runtime.rs`, `generated.rs`, `manifest.json`）、C11（`main.c`, `a2x_c_runtime.h`, `generated.c`, `manifest.json`）或已验证 `.abc` 字节码文件集。

### 3.4 Phase 3B 扩展：富类型 Profile、三后端差分 Oracle 与 `.dtest` 语料（PLAN-010）

1. **Profile 分级扩展（`DialectProfile`）**：
   - `scalar-i32` 之外新增 `text`、`record`、`text-record` 与 `collections` 四档 Profile，静态校验期间对 `str`/`Str`/`char`、`str-lit`、`record`、`member-rule`/`member-token`、`list-lit`、`for-in` 严格按 Profile 能力门控（fail-closed `dialect.type-outside-profile` / `dialect.clause-outside-profile`）；
   - `pipeline.rs` 按 Profile 对称路由至 `verify_{text,record,text_record,collections}`、`lower_checked_{data,owned,collections}` 与 `Family::{RecordText, Collections}`（自动采集 `capture_prelude_seed` 与 `Collections` `source_sha256`）。
2. **三后端真机差分 Oracle（`oracle.rs`）**：
   - 统一规范化 `AV VM`、`rustc --edition 2021` 原生产物与本机 C11 编译器（优先探测 `clang`/`gcc`/`cc`/`zig cc`）产物的退出状态、返回值（`value:<i32>`）与 Trap 分类（如 `DivByZero`、`Overflow`），对应 CLI 命令 `auto-parser dialect diff`。
3. **声明式方言语料运行器（`corpus.rs`）**：
   - 支持 `.dtest` 用例格式（`expect: value | trap | error`、`code`、`line`、`entry`、`diff`），对应 CLI 命令 `auto-parser dialect test`。

---

## 4. 分期交付划分

- **Phase 3A（[PLAN-009](../plans/archived/009-dialect-hir-scalar-closed-loop.md)，✅ 已归档）**：完成路径毕业迁移、`auto-parser-dialect` `scalar-i32` 闭合、`dialect {check, hir, run, emit}` CLI、以及 `pymini`（缩进敏感）+ `tsmini`（花括号显式类型）双示范方言跨语法同源 HIR/AV/A2R/A2C 闭环。
- **Phase 3B（[PLAN-010](../plans/archived/010-dialect-rich-profiles-diff-oracle-and-release.md)，✅ 已归档）**：扩展 `text`/`record`/`text-record`/`collections` profiles、接入 `AV == Rust == C11` 真机执行差分 Oracle 与 `.dtest` 方言语料回归，完成独立库发布元数据与文档对齐。
- **Phase 4B 演进说明（[PLAN-012](../plans/archived/012-dialect-schema-v2-full-auto-and-domain.md)，✅ 已归档，`SD-01`）**：在完整保留 `dialect-schema/1` 全路径与既有 5 套 `.dtest` 语料零改动的前提下，新增向下兼容的 `dialect-schema/2`（`profile: "auto"`、`overlay: true`、`domain` 双产出）、`AV == AC Native == A2R == A2PY` 四端真机差分（v1 保留 `A2C` 回归）以及纯计算 `AV CTE` `.abc` 插件沙箱；详细契约与拒绝码见 [04-overlay-dialect-v2-and-codegen.md](04-overlay-dialect-v2-and-codegen.md) §2.2。
