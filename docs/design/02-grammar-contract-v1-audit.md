# 02 · `grammar-contract v1` 示范语言实测能力边界与 Phase 2 扩展输入

> **日期**：2026-12-08 · **关联计划**：[PLAN-002](../plans/002-corpus-test-runner-and-starter-grammars.md) · **Phase 2 输入**：`PLAN-006`
> **评测依据**：`grammars/json/`、`grammars/toml/`、`grammars/sql/` 完整编写与 `auto-parser test` / `auto-parser bench --release` 实测（`auto-lang` 运行时零修改约束下）。

---

## 1. 实测性能与复用基准（Release Profile）

测试环境：Windows 主机，`cargo build --release --bin auto-parser --offline`，`warmup=1`，`full_parse_runs=5`，`edits=20`（合成 `>100 KB` 文档，全程强制开启 `final_lossless_verified` 与 `final_eq_fresh_verified`）。

| 语言包 | 输入体积 | 冷编译 (`.at`→`.apg`) | `.apg` 装载 + Scanner | 全量解析均值 | 全量吞吐 | 增量 Edit 均值 | 增量 Edit P95 | 平均重扫字节 | `DeclUnit` 复用率 | 回退次数 |
|---|---|---|---|---|---|---|---|---|---|---|
| `json`（单根嵌套对象，2,200 项） | 127,585 B | 457 μs | 38 μs | 3,035 μs | 40.09 MB/s | 1,683 μs | 1,857 μs | 38.8 B | 0.0%（单顶层 `value`） | 0 |
| `toml`（1,100 节 / 5,500 top items） | 105,050 B | 380 μs | 34 μs | 23,225 μs | 4.31 MB/s | 12,174 μs | 13,613 μs | 36.25 B | 99.95%（5,497 / 5,500） | 0 |
| `sql`（1,600 条 `SELECT` + Pratt） | 150,890 B | 759 μs | 40 μs | 35,292 μs | 4.08 MB/s | 7,410 μs | 8,343 μs | 29.8 B | 99.92%（1,598.75 / 1,600） | 0 |

### 核心观测

1. **`.apg` 编译与装载极轻量**：三种语法冷编译 `.at -> .apg` 均低于 `800 μs`，`.apg` 解码 + BLAKE3 校验 + `CompiledScanner` 构建仅 `34–43 μs`。
2. **词法重扫收敛极快**：三门语言在 `100–150 KB` 文档上的 `20` 次局部编辑，`avg_rescan_bytes` 均收敛在 `30–39 B`（`0` 次回退）。
3. **增量单位依赖顶层列表形态**：SQL（1,600 句）与 TOML（5,500 项）达到 `99.92%`–`99.95%` 声明级嫁接复用；而 JSON 因语法顶层只有一个根 `value`，`DeclUnit` 粒度无法下沉到嵌套对象/数组元素（`0.0%`）。
4. **全量 token 序列平移成本**：TOML 与 SQL 虽然 `DeclUnit` 复用率超过 `99.9%`，但每轮编辑仍需 O(tokens) 扫描/构建嫁接与全量节点索引，P95 分别在 `13.6 ms` 和 `8.3 ms` 量级。

---

## 2. 已验证的 `grammar-contract v1` 强项

1. **零外置编译器构建与确定性产物**：`auto-parser compile` 可把包含 `tokens` / `rules` / `pratt` / `outline` 的语言规范直接编成带 `BLAKE3` 与四重 ABI 校验头的 `.apg`，无需 C/Rust 编译器工具链即可跨会话确定性复现。
2. **Pratt + Ordered-Choice 组合清晰**：`sql` 中 5 级优先级的逻辑/比较/算术 Pratt 表达式（`OR < AND < 比较 < +- < */`）与括号分组规则（`alt { tok(lparen) pratt(expr) tok(rparen) }`）零左递归编译通过，CST 结合性与优先级严格准确。
3. **换行语义旋钮可用**：`toml` 启用 `newline: true` + `list-nl` 成功在不引入显式换行 token 的情况下隔离多行语句边界与数组内换行容错。
4. **原生支持声明级无损恢复与 `outline`**：`sql` 残缺语句与 `toml` 断行恢复均能在保持 100% 原文无损拼接的同时，抽取后续幸存 `CREATE TABLE` 与 `[recovered]` 节头。

---

## 3. 实测暴露的能力边界与上游运行时问题（8 项清单）

在编写 `json` / `toml` / `sql` 并实测错误恢复与 100KB+ 编辑过程中，暴露出以下 **8 项** 真实限制（含 **2 项** 在 `ace-syntax-runtime` 实测到的边界现象）：

1. **关键词严格大小写敏感，无 `case-insensitive` / 词类标记**：
   - `Matcher::Literal` 只支持精确字节匹配，导致 `grammars/sql` 目前仅能约定大写关键字（`SELECT`/`FROM`/`CREATE`），无法同时接受 `select`/`Select` 而不手动穷举或引入后置上下文规则。
   - **Phase 2 建议**：在 `tokens` 规则中支持 `ignore-case: true` 或大小写折叠字面量组。

2. **缺少多行 / 多字节界定字符串与原始字符串（TOML `"""` / `'''` / SQL `$$`）**：
   - `Matcher::StringLit` 仅支持单字节 `quote: "\"" | "'"` + 布尔 `escape`，无法表达 TOML 多行字符串 `"""..."""`、无转义 `'''...'''` 或 PostgreSQL dollar-quoted 字面量。
   - **Phase 2 建议**：扩展 `Matcher` 支持多字符开闭定界符（类似 `block-comment` 的 `close` + `multiline` + `token` 类型）。

3. **受限 `charset/cont` 对字面量合法性表达偏粗**：
   - `charset` + `cont` 仅支持首字节集 + 后续字节集（无序列结构约束或负前瞻），因此 JSON `"-123"` 与 `"1-2-3"` 或 TOML 日期/下划线数字无法在词法阶段精细拒错；同时多字符标点（如 TOML `[` `[`）与嵌套数组 `[[1, 2]]` 冲突，必须拆成双单 `[` 令牌由语法层顺序区分。
   - **Phase 2 建议**：支持有界确定性词法序列模式（如常见数字/转义模板或可控多态模式切换）。

4. **`group: ["(", ")"]` 对 Pratt 规则的隐含依赖**：
   - `pratt(...)` 中的 `group: ["(", ")"]` 在运行时只调整 `self.bracket` 状态与换行自由度，不会自动生成括号表达式分支；语法作者必须在 `primary` 中显式写出 `alt { tok(lparen) pratt(expr) tok(rparen) }`，否则如 `(vip = TRUE OR age > 18)` 会触发回溯失败。
   - **Phase 2 建议**：在 `syntax-grammar` 编译检查提示文档中显式约束或为 `pratt` 增加 `auto-group` 选项。

5. **`outline` 仅支持单层扁平声明与单 `name-field`**：
   - `outline { decl-rule, name-field, params-field }` 只能对 `tree.decls` 中匹配 `decl_rule` 的顶层节点抽取一维列表：
     - 当 `decl` 同时覆盖声明与普通语句（如 TOML `key-value` vs `[section]`、SQL `SELECT` vs `CREATE TABLE`）时，无 `name-field` 的项会产出 `name == ""`，需要上层消费端（已在 `ParserSession::outline` 中修复过滤）手动剔除；
     - 无法表达层次化折叠/嵌套结构（如 `[server.tls]` 下的子键、`CREATE TABLE` 内部的列定义），这些需求将由 `PLAN-003` 的独立 `folds.at` 与多级 `outline` 查询补齐。

6. **缺乏增量式容器元素级复用（JSON 单根困境）**：
   - `ace-syntax-runtime` 当前仅对根 `list`/`list-nl` 的直接子 `DeclUnit` 做子树嫁接复用；对 JSON 这种单根文档（2,200 键值对装在唯一根 `object` 内），即使局部改动 1 字节，`decl_reuse_ratio` 也只能是 `0.0%`。
   - **Phase 2 建议**：探索两级或显式 `@incremental-boundary` 标记规则，使大数组/对象成员可局部嫁接。

7. **无 `INDENT` / `DEDENT` 缩进栈钩子**：
   - 当前词法 `mode` 仅支持静态模式号切换，无列宽/缩进栈状态机，尚不能完整描述 YAML / Python / Makefile 等强缩进敏感语言（对应 Phase 2 `PLAN-006` 既定目标）。

8. **实测发现的上游 `ace-syntax-runtime::parse` 无损与结尾处理边界（`auto-lang` 未修改，已在工作区外侧记录）**：
   - **现象 A（非 `list` 根规则尾部纯空白触发 `trailing unparsed tokens`）**：在 `parse/mod.rs` 的 `finish()` 中，当根规则是普通单引用（如旧版 JSON `program { ref(of: "value") }`）且输入末尾含 `\n` trivia 时，`self.i < self.toks.len()` 仍无条件报告 `"trailing unparsed tokens"`，即使全部剩余 token 均为 `FLAG_TRIVIA`（PLAN-002 中 JSON 通过 `program { list { ref(of: "value") } }` 规避）。
   - **现象 B（`self.pending` 前导 trivia 在错误恢复/列表中止时偶发丢字节）**：当 `list-nl` 或带 `recover: true` 的规则通过 `self.peek()` 将换行 trivia 缓存入 `self.pending` 后遇到失败并止步于 `sync` 令牌或直接触发 `finish()` 时，若未先排空 `self.pending` 即结束/报错，会引发 `assert_lossless` 报错 `leaf gap/overlap`（实测于 TOML 无价值误输入后接换行及 `bench` 误将 `true` 改坏为非法标识符时在 byte 2723 触发）；在 `parse_snapshot` 之外的 `auto-parser` 中已通过收紧基准测试变异位点（优先数值位）及只在声明级设 `recover` 规避，建议在 `auto-lang` 后续 ACE 修复中补齐 `finish()` / `recover` 对 `self.pending` 的无损排空与纯 trivia 尾随放行。

---

## 4. Phase 2（`PLAN-006`）优先级排序建议

1. **P0（生态刚需）**：多行/多字符定界字符串 + 大小写不敏感关键字 + 修复上游 `finish()/recover` 对 `self.pending` 纯 trivia 的边界处理；
2. **P1（大文档编辑体感）**：为大型嵌套结构（JSON/XML/AST 块）引入容器元素级 `@reuse` / 局部嫁接与更低开销的 token 偏移索引；
3. **P2（全语言族扩展）**：引入 `INDENT`/`DEDENT` 状态机钩子与层级式 `outline`/`folds` 查询，支撑 Python / YAML 语言包落地。
