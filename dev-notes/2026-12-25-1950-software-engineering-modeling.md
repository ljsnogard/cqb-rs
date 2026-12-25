# CQB-rs 软件工程建模记录（第一步 / 第二步初稿）

> 状态：第一、二步完成一轮初稿，等待用户审阅词表后再做第三步；
> 本文件是建模讨论草稿，非设计定稿。第三步约束见用户要求：必须基于 cqb 查询结果，
> 先查类型引用/使用关系得到函数清单，再把类型标签传播给函数并标注 operate/integrate。

## 范围与排除

本轮以 cqb 查询结果中的生产类型为对象，共 **121 个**（`struct` / `enum` / `trait` /
`type_alias` / `union`）：

- 排除测试辅助类型（`tests` 模块/`tests/` 文件中的 TestRepo、Server、TestDir、
  ExpectedDecl 共 4 个）；
- 排除非独立类型的关联类型项（`TrDecode::Alloc`、`FromStr::Err`、
  `TrMessageEncoder::Value`、`TrMessageDecoder::Output`，以及 trait 内抽象的
  `IntoCommit::Date`/`Id`、`TrVersioned::Commit` 共 9 个）；
- 其余 121 个生产类型均在类型 doc comment 上补齐 ability/domain/layer 标签。
- 已有 `@role` 标签先原样保留（见待审阅问题 4），本轮不新增/删除类型的 role。

## 词表

### Ability（用户直接需求 / 架构能力）

| ability | 含义 |
| --- | --- |
| `scan` | 扫描源码：发现项目/目录/文件，解析语法与注释 token |
| `analyze` | 分析标签、文档、符号、关系，建立代码模型及其变化 |
| `report` | 生成并报告版本快照、增量、诊断与构建检查状态 |
| `index` | 在 cidb 中存储、版本化、维护索引与历史 |
| `search` | 解析查询并检索符号、标签、关系与历史 |
| `serve` | 以常驻 UDS HTTP 服务接入索引与查询，并编排 rs_scan 子进程 |
| `model` | 定义共享标签词表、协议数据模型与查询规格模型（供其他能力复用） |

### Domain（操作对象）

| domain | 含义 |
| --- | --- |
| `source` | Rust 源码文件/文本 |
| `syntax` | 语法树、声明轮廓、语法条目 |
| `comment` | 原始注释 token |
| `document` | 文档块与文档文本 |
| `tag` | 标签语法及标签出现 |
| `label` | 标签元模型（MetaLabel/RoleLabel/ArchLabel） |
| `symbol` | 符号身份、快照、声明目标 |
| `relation` | 符号关系与关系目标 |
| `index` | 索引、快照、增量、版本与当前指针 |
| `history` | 历史演变与历史查询 |
| `commit` | 提交与版本键 |
| `query` | 查询表达式、查询规格、查询结果 |
| `diagnostic` | 错误、诊断与检查状态 |
| `project` | 项目/仓库 |
| `workspace` | Cargo workspace |
| `directory` | 目录 |
| `path` | 路径 |
| `file` | 文件 |
| `line` | 行 |
| `text` | 文本 |
| `position` | 字节范围与行列位置 |
| `git` | git 版本、分支与脏文件 |
| `cargo` | Cargo 清单与构建检查 |
| `protocol` | 线协议与 JSON 编解码 |
| `command` | 命令行命令与参数 |
| `schema` | 查询字段 schema |
| `allocator` | arena/分配器 |

### Layer（架构层，类型可归类时标注）

| layer | 含义 |
| --- | --- |
| `modeling` | 标签/元模型词表 |
| `data` | 共享协议、数据与结果模型 |
| `syntax` | rs_scan 语法与注释解析 |
| `scanning` | rs_scan 扫描流程、增量、项目/文件与 CLI |
| `storage` | cidb 存储/查询实现 |
| `service` | cqb_svr 服务编排 |
| `tooling` | cqb_query 与 cqb CLI 工具 |

### 现有 Role 标签

`role` 是已有模型标签（define/integrate/operate）。本轮只保留类型上已有的 role：
13 个类型带 `role::define`，MetaLabel 另带 `role::integrate`，2 个类型（DocSink、
TagError）带 `role::operate`，合计 15 个类型。函数的 role 留待第三步按类型引用与函数
意图统一判断。

## 第一步：类型标注结果

标注写入各生产类型的 `///` 文档注释，统一使用：

```text
/// @ability <...>
/// @domain <...>
/// @layer <...>
```

分布（按生产类型统计，一个类型可携带多个标签）：

- ability：`analyze` 32、`model` 31、`search` 31、`scan` 29、`index` 19、
  `report` 13、`serve` 1；
- layer：`data` 71、`syntax` 18、`scanning` 12、`storage` 8、`tooling` 6、
  `modeling` 5、`service` 1；
- domain：共 27 个取值，较集中的有 `query` 25、`symbol` 18、`index` 18、`diagnostic` 12、
  `relation` 12、`syntax` 11、`tag` 9、`position` 8、`file` 7、`project` 7、`source` 7、
  `cargo` 6、`document` 6 等。

按 crate 的主要归类原则：

- `cqb_core::labels`：`ability model` / `domain label` / `layer modeling`；
- `cqb_core::history` 与 `cqb_core::indexing` 的共享协议：`model` 为主，版本快照/
  增量/请求响应归 `report,index`，查询协议归 `search`，检查诊断归 `analyze,report`；
- `rs_scan::syntax`：`scan` + `syntax/source/comment`，`layer syntax`；
- `rs_scan::comments`：`analyze` + `document/tag`，`layer syntax`；
- `rs_scan::model`：`analyze` 为主（指纹/增量等 `scan`），`layer data`；
- `rs_scan::project/scope/incremental/main/error`：`scan` 为主，`layer scanning`；
- `cidb`：`index`/`search`，`layer storage`；
- `cqb_query` 与 `cqb`：`search`，`layer tooling`；
- `cqb_svr`：`serve,search`，`layer service`。

## 第二步：cqb_svr 查询核验与清理

查询依据（使用已建立的 `.cqb` 索引，服务 health：版本 1，符号 790，关系 8973，
`cargo check` passed）：

```bash
./target/debug/cqb query 'kind:struct' --limit 1000 --socket .cqb/cqb_svr.http.uds
# 同法查询 kind:enum / trait / type_alias / union / function
./target/debug/cqb query 'tag:"@ability model"' --limit 1 --socket .cqb/cqb_svr.http.uds
```

查询确认：

- 121 个生产类型 **全部**同时具备 ability、domain、layer 标签（缺失 0）；
- `tag:"@ability error"`、`tag:"@ability display"`、`tag:"@domain tree_sitter"` 均为 0，
  旧的 `@ability error`/`@ability display`/`@ability scan` 类型标签已清理并由新词表替代；
- 原 `@ability scan` 中不属于扫描的类型（如 DocSink/TagError）按语义改为 `analyze`；
  `ScanError` 改为 `scan, analyze`；
- 函数上旧的 ability/domain/layer 标签（7 个函数：RoleLabel 的 meta/cont、
  collect_piece_lines_、build_doc_block_、skip_ws_、parse_ident_、item_kind_）已删除，
  只保留既有 `@role::operate`，等待第三步统一按类型引用传播重新生成；本轮查询确认函数
  不再携带旧词表中的 ability/domain/layer 标签；
- 词表整理中把 `cli` 域更名为 `command`；去掉 `storage`/`service`/`cli` 作为 domain
  的用法，改由它们各自的 layer + 操作对象（`index`/`query`）表达；
- 保留的既有 domain 中，`path`/`file`/`directory`/`line`/`text` 与 `document`/`syntax`
  有细粒度重叠，暂保留以表达具体错误与解析对象，待用户决定是否合并。

## 待用户审阅的问题（审阅后才进入第三步）

1. **ability 是否接受 `model` 与 `serve`**：`model` 用于 cqb_core 共享词表/协议，
   `serve` 用于 cqb_svr 服务编排；是否把它们并入 `report`/`index`/`search`，或保留为
   独立能力？
2. **domain 粒度**：是否合并 `path`/`file`/`directory`、`line`/`position`/`text`、
   `commit`/`history`、`protocol`/`schema`/`command`/`allocator` 等细粒度域？是否保留
   `diagnostic` 作为统一错误/诊断对象？
3. **layer 划分**：`data` 目前覆盖共享协议与 rs_scan 结果模型；`syntax`/`scanning`
   的拆分、`tooling`/`service`/`storage` 的命名是否符合预期？
4. **类型的 role**：当前只有 15 个历史类型带 role 标签。是否把所有生产类型统一标为
   `role::define`（数据定义），还是让 role 只用于函数（第三步）？
5. **排除范围**：测试辅助类型与关联类型项本轮未标注；是否需要纳入建模？
6. **函数已有 role**：7 个函数原有 ability/domain/layer 已清掉，9 个函数仍保留
   `@role::operate`；第三步是否也应重新检查/清除这些旧 role，再由引用传播和函数意图
   重新标注（operate / integrate / 两者）？

## 第三步预留（待词表确认后执行）

第三步将使用 cqb_svr 查询（`type_ref` / `uses` / `calls` 及 `references` /
`referenced-by` 等关系）导出函数清单与类型引用关系，并写入本文件；随后依据类型标签
传播 ability/domain/layer，并按每个函数的意图标注 `role::operate` / `role::integrate`
（可同时具备）。**当前不执行第三步，等待用户对上述词表与问题给出意见。**

## 附录：生产类型标签清单（cqb_svr 查询导出）

由 `.cqb` 索引按 `kind:struct|enum|trait|type_alias|union` 查询并过滤测试/关联类型后生成；
每个类型列出当前 ability/domain/layer。

### `cidb`

- `cidb::db::Command_` (`type_alias`): `@ability index, search` / `@domain index, query` / `@layer storage`
- `cidb::db::Inner_` (`struct`): `@ability index, search` / `@domain index, query` / `@layer storage`
- `cidb::db::IndexDb` (`struct`): `@ability index, search` / `@domain index, query` / `@layer storage`
- `cidb::error::DbError` (`enum`): `@ability index, search` / `@domain diagnostic` / `@layer storage`
- `cidb::query::Params_` (`struct`): `@ability search` / `@domain query` / `@layer storage`
- `cidb::store::WorkerState_` (`struct`): `@ability index, search` / `@domain index, query` / `@layer storage`
- `cidb::store::SqlParams_` (`type_alias`): `@ability index, search` / `@domain query` / `@layer storage`
- `cidb::store::VersionRow_` (`struct`): `@ability index, search` / `@domain index, history` / `@layer storage`

### `cqb`

- `cqb::Command_` (`enum`): `@ability search` / `@domain command` / `@layer tooling`
- `cqb::Args` (`struct`): `@ability search` / `@domain command` / `@layer tooling`
- `cqb::Cli_` (`enum`): `@ability search` / `@domain command` / `@layer tooling`

### `cqb_core`

- `cqb_core::history::IntoCommit` (`trait`): `@ability model, index` / `@domain commit` / `@layer data`
- `cqb_core::history::TrVersioned` (`trait`): `@ability model, index` / `@domain commit` / `@layer data`
- `cqb_core::history::CommitKey` (`struct`): `@ability model, index` / `@domain commit` / `@layer data`
- `cqb_core::indexing::model::DeclKind` (`enum`): `@ability model` / `@domain symbol` / `@layer data`
- `cqb_core::indexing::model::TagKind` (`enum`): `@ability model` / `@domain tag` / `@layer data`
- `cqb_core::indexing::model::TextRange` (`struct`): `@ability model` / `@domain position` / `@layer data`
- `cqb_core::indexing::model::SourcePos` (`struct`): `@ability model` / `@domain position` / `@layer data`
- `cqb_core::indexing::model::SourceSpan` (`struct`): `@ability model` / `@domain position` / `@layer data`
- `cqb_core::indexing::model::TagOccurrence` (`struct`): `@ability model` / `@domain tag` / `@layer data`
- `cqb_core::indexing::model::DeclId` (`struct`): `@ability model` / `@domain symbol` / `@layer data`
- `cqb_core::indexing::model::DeclSnapshot` (`struct`): `@ability model` / `@domain symbol` / `@layer data`
- `cqb_core::indexing::model::DeclChange` (`enum`): `@ability model` / `@domain symbol` / `@layer data`
- `cqb_core::indexing::model::IndexOp` (`enum`): `@ability model` / `@domain index` / `@layer data`
- `cqb_core::indexing::model::IndexUpdate` (`struct`): `@ability model` / `@domain index` / `@layer data`
- `cqb_core::indexing::model::IndexUpdateResponse` (`struct`): `@ability model` / `@domain index` / `@layer data`
- `cqb_core::indexing::model::ErrorResponse` (`struct`): `@ability model` / `@domain diagnostic` / `@layer data`
- `cqb_core::indexing::model::ScanRange` (`enum`): `@ability scan` / `@domain position, source` / `@layer data`
- `cqb_core::indexing::model::ScanScope` (`enum`): `@ability scan` / `@domain source, project` / `@layer data`
- `cqb_core::indexing::query::QueryField` (`enum`): `@ability search` / `@domain query` / `@layer data`
- `cqb_core::indexing::query::QueryExpr` (`enum`): `@ability search` / `@domain query` / `@layer data`
- `cqb_core::indexing::query::QuerySpec` (`struct`): `@ability search` / `@domain query` / `@layer data`
- `cqb_core::indexing::query::QueryRequest` (`struct`): `@ability search` / `@domain query, protocol` / `@layer data`
- `cqb_core::indexing::query::RelationDirection` (`enum`): `@ability search` / `@domain query, relation` / `@layer data`
- `cqb_core::indexing::query::RelationQuery` (`struct`): `@ability search` / `@domain query, relation` / `@layer data`
- `cqb_core::indexing::query::SymbolHit` (`struct`): `@ability search` / `@domain symbol, query` / `@layer data`
- `cqb_core::indexing::query::RelationHit` (`struct`): `@ability search` / `@domain relation, query` / `@layer data`
- `cqb_core::indexing::query::QueryResult` (`enum`): `@ability search` / `@domain query` / `@layer data`
- `cqb_core::indexing::query::QueryResponse` (`struct`): `@ability search` / `@domain query` / `@layer data`
- `cqb_core::indexing::query::HistoryChange` (`enum`): `@ability search` / `@domain history, query` / `@layer data`
- `cqb_core::indexing::query::SymbolHistoryEntry` (`struct`): `@ability search` / `@domain history, symbol, query` / `@layer data`
- `cqb_core::indexing::query::HistoryRequest` (`struct`): `@ability search` / `@domain history, query` / `@layer data`
- `cqb_core::indexing::query::HistoryResponse` (`struct`): `@ability search` / `@domain history, query` / `@layer data`
- `cqb_core::indexing::query::HealthResponse` (`struct`): `@ability index, search` / `@domain index` / `@layer data`
- `cqb_core::indexing::query::TagFilter` (`struct`): `@ability search` / `@domain tag, query` / `@layer data`
- `cqb_core::indexing::symbol::SymbolId` (`struct`): `@ability model` / `@domain symbol` / `@layer data`
- `cqb_core::indexing::symbol::Visibility` (`enum`): `@ability model` / `@domain symbol` / `@layer data`
- `cqb_core::indexing::symbol::SymbolSnapshot` (`struct`): `@ability model` / `@domain symbol` / `@layer data`
- `cqb_core::indexing::symbol::RelationKind` (`enum`): `@ability model` / `@domain relation` / `@layer data`
- `cqb_core::indexing::symbol::RelationResolution` (`enum`): `@ability model` / `@domain relation` / `@layer data`
- `cqb_core::indexing::symbol::RelationTarget` (`enum`): `@ability model` / `@domain relation` / `@layer data`
- `cqb_core::indexing::symbol::RelationSnapshot` (`struct`): `@ability model` / `@domain relation` / `@layer data`
- `cqb_core::indexing::symbol::CheckStatus` (`enum`): `@ability analyze, report` / `@domain diagnostic` / `@layer data`
- `cqb_core::indexing::symbol::DiagnosticLevel` (`enum`): `@ability analyze, report` / `@domain diagnostic` / `@layer data`
- `cqb_core::indexing::symbol::CheckDiagnostic` (`struct`): `@ability analyze, report` / `@domain diagnostic` / `@layer data`
- `cqb_core::indexing::symbol::VersionMeta` (`struct`): `@ability report, index` / `@domain index` / `@layer data`
- `cqb_core::indexing::symbol::VersionInfo` (`struct`): `@ability report, index` / `@domain index` / `@layer data`
- `cqb_core::indexing::symbol::Snapshot` (`struct`): `@ability report, index` / `@domain index` / `@layer data`
- `cqb_core::indexing::symbol::SymbolChange` (`enum`): `@ability report, index` / `@domain index, symbol` / `@layer data`
- `cqb_core::indexing::symbol::RelationChange` (`enum`): `@ability report, index` / `@domain index, relation` / `@layer data`
- `cqb_core::indexing::symbol::Delta` (`struct`): `@ability report, index` / `@domain index` / `@layer data`
- `cqb_core::indexing::symbol::IndexRequest` (`enum`): `@ability report, index` / `@domain index` / `@layer data`
- `cqb_core::indexing::symbol::IndexResponse` (`struct`): `@ability report, index` / `@domain index` / `@layer data`
- `cqb_core::labels::TrLabel` (`trait`): `@ability model` / `@domain label` / `@layer modeling`
- `cqb_core::labels::TrUserLabel` (`trait`): `@ability model` / `@domain label` / `@layer modeling`
- `cqb_core::labels::MetaLabel` (`enum`): `@ability model` / `@domain label` / `@layer modeling`
- `cqb_core::labels::RoleLabel` (`enum`): `@ability model` / `@domain label` / `@layer modeling`
- `cqb_core::labels::ArchLabel` (`enum`): `@ability model` / `@domain label` / `@layer modeling`
- `cqb_core::wire_enum::TrWireName` (`trait`): `@ability model` / `@domain protocol` / `@layer data`
- `cqb_core::wire_enum::WireStringEncoder_` (`struct`): `@ability model` / `@domain protocol` / `@layer data`
- `cqb_core::wire_enum::WireStringDecoder_` (`struct`): `@ability model` / `@domain protocol` / `@layer data`

### `cqb_query`

- `cqb_query::adapter::Adapter_` (`struct`): `@ability search` / `@domain query` / `@layer tooling`
- `cqb_query::error::QueryError` (`struct`): `@ability search` / `@domain query, diagnostic` / `@layer tooling`
- `cqb_query::schema::FieldSpec` (`struct`): `@ability search` / `@domain query, schema` / `@layer tooling`

### `cqb_rs_scan`

- `cqb_rs_scan::comments::adapter::DocKind` (`enum`): `@ability analyze` / `@domain document, comment` / `@layer syntax`
- `cqb_rs_scan::comments::adapter::RawDoc` (`struct`): `@ability analyze` / `@domain document, text` / `@layer syntax`
- `cqb_rs_scan::comments::adapter::DocSink` (`struct`): `@ability analyze` / `@domain document, tag` / `@layer syntax`
- `cqb_rs_scan::comments::tags::TagError` (`struct`): `@ability analyze` / `@domain tag` / `@layer syntax`
- `cqb_rs_scan::comments::tags::ParsedTag` (`type_alias`): `@ability analyze` / `@domain tag` / `@layer syntax`
- `cqb_rs_scan::comments::tags::ParsedTags` (`type_alias`): `@ability analyze` / `@domain tag` / `@layer syntax`
- `cqb_rs_scan::error::ScanError` (`enum`): `@ability scan, analyze` / `@domain project, directory, path, document, text` / `@layer scanning`
- `cqb_rs_scan::incremental::GitInfo` (`struct`): `@ability scan` / `@domain git, commit` / `@layer scanning`
- `cqb_rs_scan::incremental::CheckRun` (`struct`): `@ability scan` / `@domain cargo, diagnostic` / `@layer scanning`
- `cqb_rs_scan::incremental::CargoLine_` (`struct`): `@ability scan` / `@domain cargo, diagnostic` / `@layer scanning`
- `cqb_rs_scan::incremental::CompilerMessage_` (`struct`): `@ability scan` / `@domain cargo, diagnostic` / `@layer scanning`
- `cqb_rs_scan::incremental::MessageSpan_` (`struct`): `@ability scan` / `@domain cargo, diagnostic` / `@layer scanning`
- `cqb_rs_scan::ScanAlloc` (`type_alias`): `@ability scan, analyze, report` / `@domain allocator` / `@layer scanning`
- `cqb_rs_scan::Args` (`struct`): `@ability scan, analyze, report` / `@domain command` / `@layer scanning`
- `cqb_rs_scan::model::Tag` (`struct`): `@ability analyze` / `@domain tag` / `@layer data`
- `cqb_rs_scan::model::DocBlock` (`struct`): `@ability analyze` / `@domain document` / `@layer data`
- `cqb_rs_scan::model::DeclTarget` (`struct`): `@ability analyze` / `@domain symbol` / `@layer data`
- `cqb_rs_scan::model::OutlineItem` (`struct`): `@ability analyze` / `@domain symbol, document` / `@layer data`
- `cqb_rs_scan::model::LabelHit` (`struct`): `@ability analyze` / `@domain tag, symbol` / `@layer data`
- `cqb_rs_scan::model::FileFingerprint` (`struct`): `@ability scan` / `@domain file` / `@layer data`
- `cqb_rs_scan::model::DiagnosticKind` (`enum`): `@ability analyze` / `@domain diagnostic` / `@layer data`
- `cqb_rs_scan::model::ScanDiagnostic` (`struct`): `@ability analyze` / `@domain diagnostic` / `@layer data`
- `cqb_rs_scan::model::FileOutline` (`struct`): `@ability analyze` / `@domain file, symbol` / `@layer data`
- `cqb_rs_scan::model::ScanDelta` (`struct`): `@ability scan, analyze` / `@domain file` / `@layer data`
- `cqb_rs_scan::model::FileUpdate` (`enum`): `@ability scan` / `@domain file` / `@layer data`
- `cqb_rs_scan::project::Scanner` (`struct`): `@ability scan, analyze` / `@domain project, source, file` / `@layer scanning`
- `cqb_rs_scan::scope::CargoManifest_` (`struct`): `@ability scan` / `@domain cargo, project` / `@layer scanning`
- `cqb_rs_scan::scope::Workspace_` (`struct`): `@ability scan` / `@domain cargo, workspace, project` / `@layer scanning`
- `cqb_rs_scan::scope::ResolvedScope_` (`struct`): `@ability scan` / `@domain project, directory, path, file` / `@layer scanning`
- `cqb_rs_scan::span::TextRange` (`struct`): `@ability scan, analyze` / `@domain position` / `@layer data`
- `cqb_rs_scan::span::SourcePos` (`struct`): `@ability scan, analyze` / `@domain position, line` / `@layer data`
- `cqb_rs_scan::span::SourcePath` (`struct`): `@ability scan, analyze` / `@domain path, file` / `@layer data`
- `cqb_rs_scan::span::SourceSpan` (`struct`): `@ability scan, analyze` / `@domain position, source` / `@layer data`
- `cqb_rs_scan::span::LineIndex` (`struct`): `@ability scan, analyze` / `@domain source, line, position` / `@layer data`
- `cqb_rs_scan::syntax::full::FileContext` (`struct`): `@ability analyze` / `@domain project, path` / `@layer syntax`
- `cqb_rs_scan::syntax::full::FullParse` (`struct`): `@ability analyze` / `@domain syntax, symbol, relation` / `@layer syntax`
- `cqb_rs_scan::syntax::full::TypeCollector_` (`struct`): `@ability analyze` / `@domain syntax, symbol, relation` / `@layer syntax`
- `cqb_rs_scan::syntax::full::CallCollector_` (`struct`): `@ability analyze` / `@domain syntax, symbol, relation` / `@layer syntax`
- `cqb_rs_scan::syntax::full::Builder_` (`struct`): `@ability analyze` / `@domain syntax, symbol, relation` / `@layer syntax`
- `cqb_rs_scan::syntax::quick::SyntaxItem` (`struct`): `@ability scan` / `@domain syntax, source` / `@layer syntax`
- `cqb_rs_scan::syntax::quick::SyntaxFile` (`struct`): `@ability scan` / `@domain syntax, source, comment` / `@layer syntax`
- `cqb_rs_scan::syntax::quick::Parsed` (`struct`): `@ability scan` / `@domain syntax` / `@layer syntax`
- `cqb_rs_scan::syntax::quick::Ctx` (`struct`): `@ability scan` / `@domain syntax` / `@layer syntax`
- `cqb_rs_scan::syntax::quick::ScopeResult` (`struct`): `@ability scan` / `@domain syntax` / `@layer syntax`
- `cqb_rs_scan::syntax::token::CommentKind` (`enum`): `@ability scan` / `@domain syntax, comment` / `@layer syntax`
- `cqb_rs_scan::syntax::token::CommentToken` (`struct`): `@ability scan` / `@domain syntax, comment` / `@layer syntax`

### `cqb_svr`

- `cqb_svr::AppState_` (`struct`): `@ability serve, search` / `@domain index, query` / `@layer service`

