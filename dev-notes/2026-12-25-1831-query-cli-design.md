# 搜索小工具与查询语法（草案）

> 2026-12-25；最终以 issue 定稿为准。

## 结论

建议使用**字段化关键字 DSL**（agent/CLI 侧）+ **类型化 JSON QuerySpec**（HTTP/库侧），两者 1:1 映射；SQL 只留在 cidb 内部。不建议直接 SQL：LLM 不知道表结构和 FTS5 方言，容易生成报错 SQL；暴露 schema、注入面和性能风险，也破坏 cqb_svr 不接触 SQL/Turso 的边界。

## 文本语法

沿用现有布尔：空白 AND、`OR`、`-`/`NOT`、括号；裸词全文搜索，`键:值` 过滤，带空格的值加引号。字段：`kind:function`、`name:`、`path:`、`crate:`、`module:`、`file:`；`tag:"@role::define"`（多个 tag 为 AND）；`references:foo`（foo 使用了什么）/`referenced-by:foo`（foo 在哪里被使用）；`calls:`/`called-by:`、`implements:`/`implemented-by:`；`rev:<commit>`（兼容 SHA-256）。关系查询返回使用位置/关系边，符号查询返回符号；默认当前版本。

## 工具与输出

新增独立二进制（暂名 `cqb`），只做 cqb_core UDS HTTP 客户端，不依赖 cidb/Turso。`cqb query '<expr>'` 为通用入口，`refs`/`uses`/`calls`/`history` 为常用别名；默认输出 JSON：`{"query":...,"revision":...,"results":[...],"total":...}`，支持 `--pretty`、`--limit`、`--rev`。支持 `--json-query` 提交 QuerySpec；`cqb schema --json`/`--help` 列出字段、取值和示例，错误指出非法字段和候选。只读限流，不给 agent 任意 SQL 入口。
