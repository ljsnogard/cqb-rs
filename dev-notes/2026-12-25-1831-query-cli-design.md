# 搜索小工具与查询语法（草案）

> 2026-12-25；最终以 issue 定稿为准。

## 结论

建议使用**字段化关键字 DSL**（agent/CLI 侧）+ **类型化 JSON QuerySpec**（HTTP/库侧），两者 1:1 映射；SQL 只留在 cidb 内部。不建议直接 SQL：LLM 不知道表结构和 FTS5 方言，容易生成报错 SQL；暴露 schema、注入面和性能风险，也破坏 cqb_svr 不接触 SQL/Turso 的边界。语法解析直接用现成 crate `tantivy-query-grammar` 0.27（MIT，独立于 Tantivy 引擎），不重写通用解析器。

## 文本语法

沿用现有布尔：空白 AND、`OR`、`-`/`NOT`、括号；裸词全文搜索，`键:值` 过滤，带空格或 `::` 等特殊字符的值加引号。字段：`kind:function`、`name:foo`、`path:"a::b"`、`crate:`、`module:`、`file:`；`tag:"@role::define"`（多个 tag 为 AND）；`references:"foo::Bar"`（foo 使用了什么）/`referenced-by:"foo::Bar"`（foo 在哪里被使用）；`calls:`/`called-by:`、`implements:"Trait"`/`implemented-by:"Type"`；`rev:<commit>`（兼容 SHA-256）。关系查询返回使用位置/关系边，符号查询返回符号；默认当前版本。

解析器实测支持字段、引号、AND/OR/NOT、`-`、括号、前缀；值必须正确加引号（裸写 `referenced-by:foo::Bar` 会解析失败）。不支持的 Lucene 扩展（boost、range、regex、fuzzy 等）由适配层明确拒绝。建议新增薄适配 crate `cqb_query`（或先放 cqb_svr）：负责字段白名单与标签取值校验、AST → `QuerySpec`、错误提示与 `schema` 输出；`QuerySpec` 放 cqb_core。严格解析的错误信息较粗，可用 `parse_query_lenient` 补充位置提示。

## 工具与输出

新增独立二进制（暂名 `cqb`），只做 cqb_core UDS HTTP 客户端，不依赖 cidb/Turso。`cqb query '<expr>'` 为通用入口，`refs`/`uses`/`calls`/`history` 为常用别名；默认输出 JSON：`{"query":...,"revision":...,"results":[...],"total":...}`，支持 `--pretty`、`--limit`、`--rev`。支持 `--json-query` 提交 QuerySpec；`cqb schema --json`/`--help` 列出字段、取值和示例，错误指出非法字段和候选。只读限流，不给 agent 任意 SQL 入口。

## 实现记录（2026-12-25，草案状态）

- 新增 `cqb_query`：用 `tantivy-query-grammar` 0.27 解析并拒绝 boost、range、set、
  exists、regex、slop 等扩展；`rev` 从表达式中提取为 `QuerySpec.revision`；`kind`
  归一化别名，`tag` 规范化为 `@role::define` / `@arch::domain label`，错误附带候选；
  `schema_json_pretty` / `schema_text` 输出字段/取值/示例。
- 查询字段语义：`references`/`referenced-by` 匹配 uses+calls+type_ref 边，
  `calls`/`called-by` 匹配 calls 边，`implements:"Trait"` 返回指向 trait 的 impl 边，
  `implemented-by:"Type"` 返回以该类型为源符号的 impl 边；其余字段过滤符号。
- 新增 `cqb` 二进制：`query`、`refs`、`uses`、`calls`、`history`、`schema`；默认/文本
  JSON 输出与 `--pretty`、`--limit`、`--offset`、`--rev`、`--socket`、`--root`，
  `--json-query <file|->` 提交 QuerySpec；别名约定为 `refs=referenced-by`、
  `uses=references`、`calls=called-by`。CLI 只依赖 cqb_core/cqb_query 与 UDS HTTP。
- 已实现限制：全文值统一加引号传给 FTS，前缀以 `*` 结尾；未提供任意 SQL 入口；
  单个 `rev` 只能指定一次；服务端/客户端共享同一套字段白名单与候选提示。
