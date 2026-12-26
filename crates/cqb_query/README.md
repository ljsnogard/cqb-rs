# cqb_query

查询语法适配层：使用 `tantivy-query-grammar` 0.27（MIT，独立于 Tantivy 引擎）解析
GitHub/Lucene 风格查询文本，校验字段与取值，并生成 `cqb_core::indexing::QuerySpec`。
字段白名单、标签规范化与 schema 输出集中在此，`cqb_svr` 与 `cqb` 共用同一套规则。

## 接口

- `parse_query(text) -> Result<QuerySpec<Global>, QueryError>`；
- `parse_query_with(text, alloc)`：使用调用者 allocator；
- `schema_json()` / `schema_json_pretty()` / `schema_text()`：字段、取值与示例；
- `fields()` / `field_names()`：schema 元数据。

## 语法与字段

- 空白或 `AND` 为与，`OR` 为或，`-`/`NOT` 为非，`(...)` 分组；
- 裸词为全文搜索（带引号为短语，词尾 `*` 为前缀；字段值加引号时引号内的词尾 `*` 同样按前缀处理）；
- 字段：`kind`、`name`、`path`、`crate`、`module`、`file`、`tag`、`references`、
  `referenced-by`、`calls`、`called-by`、`implements`、`implemented-by`、`contains`、
  `contained-by`、`depends`、`depended-by`、`nests`、`nested-by`、`external-depends`、
  `external-depended-by`、`resolution`、`external`、`relation-kind`、`rev`；
- 关系字段集合：`references`/`referenced-by` = Uses/Calls/TypeRef，
  `implements`/`implemented-by` = Impl，`contains`/`contained-by` = TypeContains，
  `depends`/`depended-by` = SignatureDepends + TypeDepends，
  `nests`/`nested-by` = 词法 Contains，`external-depends`/`external-depended-by` =
  ExternalDepends；语义字段默认排除 unresolved，外部目标只保留 crate 根名；
- 关系结果可用 `resolution:resolved|external|unresolved`、`external:true|false`、
  `relation-kind:<关系种类>` 过滤；
- `kind` 支持 `fn`/`mod`/`type` 等别名并归一化；`tag` 支持 `@role::define`、
  `@domain label`、`@arch::domain label` 并规范化为 `@meta::value [label]`；
- `rev` 从表达式中提取为 `QuerySpec.revision`，值为十六进制提交号或 `v<编号>`；
- 不支持 boost、range、set、exists、regex、slop/fuzzy 等扩展，会返回解释错误；
  非法字段或取值错误附带候选列表。

## 测试

```bash
cargo test -p cqb_query
```
