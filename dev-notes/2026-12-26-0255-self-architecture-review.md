# CQB-rs 自分析：domain / layer / ability 与标签复核

> 使用 Issue #2 的架构分析能力对 CQB-rs 自身做的事实核查；本 note 是标签复核与后续
> issue（#3）的输入。标签变更（尤其是 `@` 文档注释）需先在 issue 讨论定稿，本文不修改
> 源码标签。

## 数据与方法

- 索引版本 11（提交 `d1f02bb`，949 个符号、15643 条关系，`cargo check` passed）；
  类型图 160 个类型节点、23 个外部 crate 节点、866 条聚合边（2150 条关系命中）。
- 报告命令：`cqb_graph --report ... --async --params ... --format json`，参数：
  `cluster=leiden`、`seed=42`、`min_cluster_size=1`、`hub_threshold=20`、
  `cochange_commits=0`、`max_paths=200`、`max_path_length=8`。
- 分辨率敏感性：同一图在 `resolution=1.0` 时得到 28 簇（modularity 0.1166，其中一簇
  含 124 个类型）；`resolution=3.0` 时 33 簇（modularity 0.2927，本文主要依据）；
  `resolution=10.0` 时 47 簇（modularity 0.0139，过分裂）。Leiden/Louvain 的 resolution
  是重要调参项，不能把单一阈值的簇当唯一事实。

## 观察到的 domain 候选（resolution=3）

33 个簇中，显著类型集合如下（括号内是该簇成员实际声明的 domain 集合）：

1. `cluster-1`（46 个类型，混合 `cargo/diagnostic/history/index/project/query/service`）：
   `cidb::db/*`、`cidb::store/*`、`cidb::query::Params_`、`cqb_core` 的 `Query*`/`Snapshot`/
   `Version*`/`History*`/`Index*`、`cqb_query::adapter::Adapter_`/`QueryError`、
   `cqb_rs_scan` 扫描范围类型、`cqb_svr::AnalysisJobs_*`/`JobState_`/`JobTask_`/`AppState_`、
   `cqb_graph` 的 `AnalysisParams_`/`Analysis_`/`Violation_`/`Options_`/`ClusterBy_`/
   `ColorBy_`/`ReportFormat_` 等。
   - 观察：index/query/持久化/服务/分析编排在类型图上是同一个大的索引-查询-服务簇；
     现有 `index`、`query`、`history`、`service` 是其中的细分子域，而非彼此独立的图社区。
2. `cluster-19`（30 个类型，混合 `comment/diagnostic/document/file/project/protocol/relation/source/symbol/syntax/tag`）：
   `cqb_rs_scan::model::*`、`span::*`、`comments::*`、`syntax::*`、`project::Scanner`、
   `wire_enum::WireStringDecoder_`。
   - 观察：rs_scan 的采集/语义模型在类型图上是一个大簇；`source/file/document/comment/tag/
     syntax` 是其中的子域，类型间通过 `FileOutline`/`DocBlock`/`Tag`/`SourceSpan`/
     `ScanDiagnostic` 等互相包含。
3. `cluster-14`（14 个类型，混合 `label/protocol/query/source/tag`）：
   `labels::*`、`SourcePos`/`SourceSpan`/`TextRange`、`TagKind`/`TagOccurrence`、
   `TagFilter`、`ParsedTag`/`ParsedTags`、`WireEnum` 的 trait。
   - 观察：标签词表（label/tag）与位置类型（source）强耦合；`label` 与 `tag` 当前边界
     在图上并不清晰。
4. `cluster-9`（13 个类型，混合 `file/index/protocol/relation/source/symbol`）：
   `DeclId/DeclKind/DeclSnapshot/DeclChange`、`SymbolId`、`RelationTarget`、`IndexOp/
   IndexUpdate`、`ScanDelta`、`SourcePath`、`Builder_`、`cqb_graph::TypeNode_`。
   - 观察：`symbol`、`file`、`source`、`index` 的模型类型紧密；`cqb_graph::TypeNode_`
     与 `DeclKind/SymbolId` 同簇，说明它更像 symbol 投影而不是独立 analysis 域。
5. `cluster-2`（12 个类型，混合 `query/relation`）：
   `DepsRequest/Entry/Response`、`RelationDirection/Query/Kind/Resolution/Snapshot/Change`、
   `cidb::query::DepsEdge_/DepsNode_`、`cqb_graph::EdgeData_`。
   - 观察：`EdgeData_` 更贴近 relation 模型；BFS 辅助类型与 query 协议同簇。
6. `cluster-16`（9 个类型，混合 `query/symbol`）：
   `QueryResponse/QueryResult/RelationHit/SymbolHit` + `cqb_graph::Client_/Result_`。
   - 观察：`cqb_graph` 的 HTTP 客户端与查询响应模型强耦合，更像 query 客户端而非独立域。
7. 较小的内聚簇：`cqb::Args/Cli_/Command_`（command/client）、`CargoLine_/
   CompilerMessage_/MessageSpan_`（cargo）、`HistoryChange/HistoryResponse/
   SymbolHistoryEntry`（history）、`DiagnosticKind/ScanDiagnostic/FullParse`（diagnostic/
   syntax）、`CheckRun` 等。

### domain 一致性判断

- 报告在 `resolution=3` 上给出 `cluster_mixes_domains=7`、`domain_split_across_clusters=15`、
  `domain_disconnected=15`，说明：**现有 domain 词表是“人类主题/子域”命名，不等于图社区**；
  不建议仅凭 Leiden 簇把它们批量改名。更合理的做法是保留人工 domain 作为主题标签，同时把
  `cluster_id` 作为机器聚类证据单独展示、对比。
- `diagnostic`（15 个 `domain_disconnected`）跨 cqb_core/cidb/cqb_query/rs_scan 多层，
  是横切关注点而非紧密簇；若坚持“domain = 紧密簇”，它更适合作为 aspect/横切标签，或
  需要承认类型图边（尤其自由函数被投影丢失）不足以连接它的成员。
- 单类型/孤立 domain：`allocator`（仅 `ScanAlloc`）、`git`（仅 `GitInfo`）在图中孤立，
  没有同域内部边；建议考虑合并（`allocator` → `project`/`source`，`git` → `history`/
  `report`）或明确它们只是工具性单类型标签。
- `source/file/document/comment/tag/syntax` 在 rs_scan 大簇中互相包含；
  `query/index/history/service` 在索引查询大簇中互相引用。可以保留这些细分子域，但应把
  “domain 簇”与“人工子域”两个概念在文档中区分。

## 未标注的生产类型与建议标签

`fan_in_out` 中 160 个类型里 domain 为 `None` 的 36 个：其中 4 个测试辅助类型
（`ExpectedDecl`、`TestDir`、`TestRepo`、`Server`）与 6 个关联类型项
（`IntoCommit::Date/Id`、`TrVersioned::Commit`、`TrDecode::Alloc`、`FromStr::Err`、
`TrMessageDecoder::Output`）沿用原建模排除；其余 **23 个生产类型**缺少标签，主要来自
Issue #1/#2 新增代码：

| 类型 | 建议 ability / domain / layer | 依据 |
| --- | --- | --- |
| `cidb::query::DepsEdge_`、`DepsNode_` | `search` / `query` / `persistence_layer` | 与 `DepsEntry/Request/Response` 同簇；若 cidb 查询实现保留在 persistence，见 layer 建议 |
| `cqb_svr::AnalysisJobs_`、`AnalysisJobsInner_`、`JobState_`、`JobTask_` | `serve` / `service` / `service_layer` | 异步任务服务状态，与 `AppState_` 同模块职责 |
| `cqb_svr::ServerArgs_` | `serve` / `command` / `service_layer` | 服务命令行参数；与 `cqb_rs_scan::Args`、`cqb::Args` 同类 |
| `cqb_rs_scan::semantics::TargetClass_` | `analyze` / `relation` / `semantic_layer` | 关系目标分类辅助，服务于语义解析 |
| `cqb_graph::TypeNode_`、`GraphStats_`、`Layout_` | `analyze` / `symbol` 或新 `analysis` / `analysis_layer` | `TypeNode_` 与 `SymbolId/DeclKind` 同簇；统计/布局是分析输出 |
| `cqb_graph::EdgeData_` | `analyze` / `relation` 或新 `analysis` / `analysis_layer` | 与 `RelationKind/Snapshot` 同簇 |
| `cqb_graph::Client_`、`Result_` | `analyze` / `query` 或新 `analysis` / `analysis_layer` | 与 `QueryResponse/QueryResult` 同簇 |
| `cqb_graph::Analysis_`、`AnalysisParams_`、`Violation_`、`Options_`、`ClusterBy_`、`ColorBy_`、`ReportFormat_`、`ArchContract_`、`ExternalDepsAgg_` | `analyze` / 新 `analysis` / `analysis_layer` | 架构分析配置、契约与报告编排，无现成同职责域 |

关于 cqb_graph 的新词表建议（待 issue 讨论）：

- **layer**：新增 `analysis_layer`（问题阶段：消费索引事实生成架构分析/报告；编译依赖
  `model_layer`，运行时通过服务接口取数，不把运行时交互算作层依赖）；或把 cqb_graph
  整体归入 `client_layer`。从“组件职责独立且是新问题阶段”看，建议 `analysis_layer`。
- **ability**：沿用 `analyze`（分析标签、文档、符号、关系并生成模型/报告），不新增
  `graph`/`review` 这类近义能力；若团队认为架构评审与代码解析需要区分，可再议 `review`。
- **domain**：建议按图亲缘拆分而非强行设一个 `analysis` 社区：`TypeNode_`/`GraphStats_`
  → `symbol`，`EdgeData_` → `relation`，`Client_`/`Result_` → `query`，报告/契约/聚类
  配置等编排类型 → 新 `analysis`；它们与 model/query/service 强耦合的事实说明
  `analysis_layer` 应只依赖 model 层，并通过服务接口获取事实，而不是把这些类型放进
  model_layer。

## layer 观察与边界冲突

层方向（签名依赖，resolution=3）：

- `persistence_layer -> model_layer` 84；`semantic_layer -> model_layer` 54；
  `query_layer -> model_layer` 2；`persistence_layer -> query_layer` 2；
  `acquisition_layer -> semantic_layer` 4，同时 `semantic_layer -> acquisition_layer` 2
  （双向冲突）。
- 垂直流：`acquisition -> semantic -> model`（权重 4）、
  `persistence -> query -> model`（权重 2）等，基本支持现有层顺序。

真实（非方法调用名字误报）的层越界证据：

1. `cqb_rs_scan::project::Scanner`（acquisition_layer）包含/返回
   `FileOutline`/`LabelHit`（semantic_layer），见 `project.rs:103/368/373`。Scanner 是
   解析结果缓存与扫描编排，建议改标 `semantic_layer`/`analyze`（保留 domain `project`），
   或拆分采集与轮廓缓存。
2. `syntax::quick::Parsed`/`SyntaxFile`（acquisition_layer）包含 `ScanDiagnostic`
   （semantic_layer），见 `quick.rs:54/134`。建议把 `ScanDiagnostic`/`DiagnosticKind`
   降到 acquisition_layer（或共享的低层类型），使 semantic/reporting 向下依赖。
3. `cidb::store::WorkerState_`（persistence_layer）的方法签名使用
   `cidb::query::Params_`（query_layer），见 `query.rs:397`。真实依赖是
   persistence -> query；建议把 cidb 内的查询辅助（`Params_` 及新的 `DepsEdge_`/
   `DepsNode_`）归入 persistence_layer（domain query/search/indexing），或重构
   `WorkerState_` 的查询方法；不应仅把 `WorkerState_` 改标 query_layer 来掩盖问题。
4. `layer-cycle` 唯一违规来自 acquisition <-> semantic 双向边；按 1/2 修正后应消失。
5. 26 条 `layer-direction` 违规中**大量是方法名解析误报**：例如
   `VersionRow_ -> SourcePath`（`store.rs:67` 的 `commit.as_str()` 被匹配到唯一的
   `SourcePath::as_str`）、`QuerySpec -> QueryError`（`query.rs:267` 的 `Vec::new()`）、
   `Builder_ -> QueryError`（`full.rs:450` 的 `DefaultHasher::new()`）、
   `Adapter_ -> SourcePath`（`adapter.rs:99` 的 `AbsString::from_str_in`）、
   `SymbolId -> SourcePath`（`symbol.rs:41` 的 `file.as_str()`）。在解析器升级/调用消歧前，
   契约检查应将 `Calls` 与高精度类型关系分开，或在违规报告中标注 unresolved/启发式证据，
   避免据误报改标签。

已知层不重命名：`model/acquisition/semantic/reporting/persistence/query/service/client`
这些名称本身与事实没有冲突；变化点是新增 `analysis_layer`（若采纳）以及即上述类型归属调整。
`reporting_layer`、`service_layer`、`client_layer` 在签名依赖图中边较少，主要是类型级投影
丢失自由函数/模块级关系，不代表标签错误。

## ability 观察

- `ability_disconnected=5`（`analyze/model/report/scan/search`）是横切能力在类型级图上
  缺少直接边的自然结果（能力由函数调用/跨层流程连接，而类型图丢弃自由函数），不能据此
  否定能力词表。
- 显式 `entry_exit_flows` 51 条、`entry_exit_ability_candidates` 18 个（resolution=3）
  多数集中在 `model_layer` 协议类型链（如 `IntoCommit -> CommitKey`、
  `DeclChange -> ... -> SourcePos`、`IndexRequest -> ... -> CheckStatus`）；这说明默认入口
  （入度为 0 的公开类型）抽取到的是模型类型依赖链，不是服务/命令的真实执行流。
- 若要验证 `scan/analyze/report/indexing/search/serve` 等能力，建议用
  `entry_symbols` 指定公共 API/CLI/服务入口，或后续加入函数级节点后再做入口到出口路径；
  当前层图垂直流（acquisition→semantic→model、persistence→query→model）已支持
  “扫描→分析”“索引→查询”的分层能力方向。
- 现有 ability 名称（`scan/analyze/report/indexing/search/serve/model`）无需改名；
  cqb_graph 新能力候选可用 `analyze`（或经讨论新增 `review`），不要自动把未标注类型
  批量赋标签。

## 建议的后续动作（待 issue #3 确认）

1. 为 Issue #1/#2 新增的 23 个生产类型补 `@ability/@domain/@layer`（按上表；`@` 注释
   修改需先确认）。
2. 调整 `Scanner`、`ScanDiagnostic`/`DiagnosticKind`、`cidb::query` 辅助（`Params_`/
   `DepsEdge_`/`DepsNode_`）的 layer 标签，解决 acquisition↔semantic 与
   persistence→query 的真实反向依赖；同步更新内置 `default_contract_` 与 README 层表。
3. 评估新增 `analysis_layer` 与 `analysis` domain；若新增，更新 dev-notes/README/契约。
4. 将 `allocator`/`git` 等单类型 domain 的合并、`diagnostic` 作为横切 aspect 的定位写入
   词表讨论；`source/file/document/comment/tag/syntax` 与 `query/index/history/service`
   建议保留子域语义，另用 `cluster_id` 表示图社区。
5. 解析器改进前，契约检查不把启发式 `Calls` 与类型关系混在一起计算，或在报告/SARIF
   中标注证据置信度；并继续按 Issue #1 的解析器评估接入 rust-analyzer/SCIP。

## 定稿与实施（定稿于 #3，2026-12-26）

- 新增 `analysis_layer` + `analysis` domain，`cqb_graph` 生产类型统一 `ability` =
  `analyze`；domain 按图亲缘：`TypeNode_`→`symbol`、`EdgeData_`→`relation`、
  `Client_`/`Result_`→`query`、其余分析配置/契约/报告编排类型→`analysis`。
- `cidb::query` 的 `Params_`、`DepsNode_`、`DepsEdge_` 归 `persistence_layer`
  （domain `query`、ability `search`）；`query_layer` 修订为查询前端（cqb_query）。
- `Scanner` 改标 `semantic_layer/analyze`；`ScanDiagnostic`/`DiagnosticKind` 改标
  `acquisition_layer/scan`。
- 补齐 `cqb_svr` 异步任务类型（`serve/service/service_layer`）、`ServerArgs_`
  （`serve/command/service_layer`）、`TargetClass_`（`analyze/relation/semantic_layer`）。
- 内置契约加入 `analysis_layer -> model_layer`，共 9 层；README 与历史建模 note 已同步。
- 暂不变更：单类型 domain `allocator`/`git`、横切 `diagnostic` 及细分子域名；启发式
  `Calls` 已从契约检查（`layer-direction`/`domain-direction`/`layer-cycle`）中排除，
  留待解析器升级/置信度标注后再纳入；不据此改标签。

### 实施验证（2026-12-26，索引版本 13）

- 重建索引（950 符号、15647 关系）后同一 Leiden 参数（resolution=3）复跑
  `cqb_graph --async`：
  - 层方向：`analysis -> model` 2、`persistence -> model` 84、`query -> model` 2、
    `semantic -> acquisition` 6、`semantic -> model` 54；不再有 acquisition -> semantic
    或 persistence -> query 边；
  - 契约 `violations = 0`（`layer-direction`/`domain-direction`/`layer-cycle` 均清零；
    `Calls` 已作为低置信启发式排除在契约证据之外）；
  - 未标注生产类型为 0（剩余 13 个为测试辅助类型与关联类型项）；
  - 33 个 Leiden 簇（modularity 0.2927）；标签冲突证据仍保留为只读审阅输入
    （domain_split 16、domain_disconnected 16、cluster_mixes_domains 7、
    ability_disconnected 6），不据此自动改标签。
