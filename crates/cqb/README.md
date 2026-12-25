# cqb

CQB 查询小工具。只作为 `cqb_core` UDS HTTP 客户端调用 `cqb_svr`，不依赖 cidb、Turso
或 SQL，用于 coding agent / CLI 查询项目符号、标签、关系、历史。传输层使用
`cqb_http::client::UdsClient`（hyper + compio 异步 UDS 客户端），不再手写 HTTP 解析。

## 用法

```text
cqb query '<expr>' [--pretty] [--limit N] [--offset N] [--rev REV] [--socket UDS] [--root DIR]
cqb query --json-query <file|-> [选项]
cqb refs <symbol> [选项]      # referenced-by:"symbol"（在哪里被引用）
cqb uses <symbol> [选项]      # references:"symbol"（使用了什么）
cqb calls <symbol> [选项]     # called-by:"symbol"（被谁调用）
cqb history <symbol> [选项]
cqb deps <symbol> [--depth N] [--kind KIND]... [--direction outgoing|incoming]
                  [--include-external] [选项]
cqb schema [--json|--help]
```

- 默认在仓库根 `.cqb/cqb_svr.http.uds` 连接服务；可用 `--socket`/`--root` 覆盖。
- 默认输出服务端 JSON：`{"query":...,"revision":...,"results":[...],"total":...}`；
  `--pretty` 格式化输出。
- `--limit`/`--offset` 分页，`--rev` 选择历史版本（提交号或 `v<编号>`）。
- `--json-query` 读取 `QuerySpec` JSON（`json_denco` 格式），与文本表达式互斥。
- `deps` 调用 `/deps` 做任意度数依赖的 BFS 最短路径查询：`--depth` 为最大深度（默认 5，
  上限 32），`--kind` 可重复（缺省为 TypeContains/SignatureDepends/TypeDepends），
  `--direction` 缺省 outgoing，`--include-external` 允许返回并终止于外部 crate 节点；
  `--rev` 选择历史版本。
- `schema --json` 输出字段/取值/示例 JSON，`schema --help` 输出人类可读说明。
- 查询语法与字段说明见 `cqb_query` README；错误会显示服务端返回的字段候选提示。
- 语义关系查询示例：

```bash
cqb query 'contains:"cqb_core::labels::MetaLabel"' --pretty
cqb query 'depends:"cqb_core::indexing::symbol::SymbolId"' --pretty
cqb query 'external-depends:"cqb_core::labels::MetaLabel"' --pretty
cqb query 'referenced-by:"std" resolution:external' --pretty
```
