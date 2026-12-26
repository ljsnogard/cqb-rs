# cqb_query 引号内词尾 * 前缀匹配修复（2026-12-26 23:40）

> 分支：`feat/cqb-navi`。问题与验收以 GitHub Issue #11 为准；本文只做 issue 索引、
> 实现记录与验证摘要。

## Issue 索引

- **#11**：cqb_query：带引号字段值的尾部 `*` 前缀匹配失效
  - 状态：已修复，待用户重启服务/GUI 后验收
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/11

## 问题

`kind:struct path:"cidb::db::*"` 返回 0 条，而服务中确实存在
`cidb::db::Inner_`、`IndexDb` 等；改用 `path:"cidb::db::"*`、`crate:cidb module:db`
则能返回结果。原因是 `tantivy-query-grammar` 把引号内的 `*` 留在短语值中且
`literal.prefix=false`，`cqb_query::split_prefix_` 只在未加引号（`Delimiter::None`）
时拆前缀，导致 `path` 按精确值 `cidb::db::*` 比较。

## 修复

- `cqb_query::adapter::split_prefix_` 对任何 `UserInputLiteral` 检查词尾 `*`，去掉后
  非空即按前缀匹配；保留语法层已有的 `literal.prefix` 行为。
- `path` 字段 schema 增加 `path:"cqb_core::indexing::*"` 示例；schema JSON 与文本说明
  明确“引号内的词尾 `*` 同样按前缀匹配”。
- `cqb_navi` 搜索帮助补充说明与引号前缀示例，避免帮助文案与实际语义不一致。

## 验证

- `cargo test -p cqb_query`：新增引号字段值/裸词尾部 `*` 解析为 `prefix=true` 的测试。
- `cargo test --workspace`：通过。
- `cargo test -p cqb_navi --features gui`：45 个单元/GUI 测试 + 2 个 CLI 测试通过。
- `cargo clippy --workspace --all-targets`、`cargo clippy -p cqb_navi --features gui
  --all-targets`、`python3 ../format_use_imports.py --check .`：通过。

## 影响与注意

- 引号内过滤字段值或以 `*` 结尾的裸短语，现在会把尾部 `*` 解释为前缀；这符合
  `cqb_query` 文档与搜索帮助。
- 修复同时进入 `cqb_svr`（服务端解析）与 `cqb_navi` 的本地校验；现有运行中的
  `cqb_navi`/`cqb_svr` 需要重新构建并重启才会使用新解析器。
