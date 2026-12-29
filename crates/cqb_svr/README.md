# cqb_svr

面向 coding agent 的代码搜索后台服务，通过 Unix domain socket 提供 HTTP/JSON 接口。
所有数据访问经 `cidb` 的类型化 API；本服务只做 HTTP、查询语法解析、协议编解码与
`rs_scan` 子进程生命周期管理，不直接接触 Turso、表或 SQL。

## 启动与 socket 位置

先构建整个 workspace（生成 `cqb_svr`、`rs_scan` 与 `cqb_navi` 等可执行文件），再在目标
仓库内启动：

```bash
cargo build --workspace
./target/debug/cqb_svr
```

服务会向上查找包含 `.git` 的目录，创建 `.cqb/`，把 SQLite/Turso 数据库放在：

```text
<项目根>/.cqb/cidb.db
```

socket 绑定到：

```text
<项目根>/.cqb/cqb_svr.http.uds
```

启动时打开/迁移数据库、绑定 socket，然后拉起同目录（或 PATH 中）的 `rs_scan` 子进程，
使用项目根的 `Cargo.toml` 作为初始扫描范围执行初始化快照；`rs_scan` 通过
`POST /index` 提交 `IndexRequest::Snapshot`。可用 `--rs-scan <path>` 指定可执行文件。
服务退出时回收子进程并清理 socket。

传入 `--no-initial-scan` 可跳过启动时的初始快照子进程，适用于由外部调用方自行启动并
跟踪 `rs_scan`（例如 `cqb_navi` 的图形界面）的场景；不传时行为保持不变。

索引保存在 `.cqb/cidb.db` 中，按版本保留当前与历史快照；不主动监听文件变化，等待
`rs_scan --incremental` 主动推送增量（常驻进程的增量触发通知尚未实现）。

## HTTP 接口

所有请求/响应体都是 JSON（由 `json_denco` 编解码，类型定义在 `cqb_core::indexing`）。

- `POST /index`：接收 `IndexRequest`（`{"Snapshot": ...}` 或 `{"Delta": ...}`），
  交给 cidb 事务应用并原子切换当前版本；返回 `IndexResponse`（版本、符号/关系数、
  应用变化数）。快照/增量中的用户标签只记录出现位置，词汇表未锁定时自动收录为未批准；
  元标签（如 `@role::define`）是引擎内置枚举，始终有效。批准是词汇表级的，批准后该标签
  的全部出现生效。
- `POST /query`：接收 `QueryRequest`：

  ```bash
  curl --unix-socket .cqb/cqb_svr.http.uds -sS \
    -X POST http://localhost/query \
    -H 'Content-Type: application/json' \
    -d '{"query":"kind:function domain label","spec":null,"revision":null,"limit":10,"offset":null}'
  ```

  `query` 与 `spec` 必须且只能提供一个：前者为字段化查询文本，后者为 `cqb_core` 类型化
  `QuerySpec`。`revision`（提交号或 `v<编号>`）、`limit`、`offset` 可覆盖规格内的值。
  返回 `{"query":...,"revision":...,"results":[...],"total":...}`；符号结果包含
  文件、字节/行列、种类、名称、全路径、签名、标签与版本，不返回源码原文；关系结果
  返回关系边、源符号与（若已解析的）目标符号。
- `POST /history`：接收 `HistoryRequest { symbol, revision }`，返回该符号跨版本历史
  `HistoryResponse`。
- `POST /deps`：接收 `DepsRequest`，执行任意度数依赖的 BFS 最短路径查询；请求字段包括
  `symbol`、`direction`（outgoing/incoming，缺省 outgoing）、`kinds`（缺省
  TypeContains/SignatureDepends/TypeDepends）、`max_depth`（缺省 5，上限 32）、
  `include_external`（缺省 false；true 时额外允许 ExternalDepends 边并返回外部 crate
  终点，外部 crate 不继续展开）与 `revision`。响应 `DepsResponse` 回显方向/深度/外部参数，
  `entries` 每项含 `symbol`、`degree`（最短度数）、`path`（含起止点）、最后一条边的
  `kind` 与 `resolution`。unresolved 边不参与遍历；环与自环不会导致无限循环。
- `POST /targets`：计算项目的高价值结构目标并按四象限/边界返回。请求 `TargetsRequest`：
  `revision`（提交号或 `v<编号>`，缺省当前版本）、`scope`（`production`/`test`/`all`，
  缺省 `production`）、`formula`（当前只支持 `weighted`）、`profiles`（共识排名档位，
  可取 `default`/`structural`/`call_usage`/`syntax`/`perturbed`，缺省等价于
  `["default"]`）、`weights`（关系种类名 -> 权重覆盖，未列出的使用默认值）、`kinds`
  （候选符号种类，缺省 `function/struct/enum/union/trait/type_alias`）、`thresholds`
  （`fan_in_low`、`fan_in_high`、`fan_out_low`、`fan_out_high` 的绝对值覆盖；缺省按
  候选值分布的 p25/p75）、`limit`（每组默认 100、上限 1000）与 `offset`（每组跳过数）。
  可选字段为 `None` 时在 JSON 中省略（`json_denco` 约定，不要写 `null`）。响应
  `TargetsResponse` 回显 `revision`、`algorithm_version` 与实际生效的
  `scope`/`formula`/`profiles`/`weights`/`kinds`/`thresholds`/`limit`/`offset`；`groups`
  固定按 `high_in_low_out`、`low_in_high_out`、`high_in_high_out`、`low_in_low_out`、
  `external_surface` 顺序返回，每组含分页前 `total` 与当前页 `entries`；`stats` 给出
  `symbols`（作用域内活动符号数）、`candidates`、`resolved_edges` 与 `external_edges`。
  每个条目含与 `/query` 相同结构的 `hit`（`SymbolHit`）、`fan_in`/`fan_out`、按关系
  种类拆分的 `fan_in_by_kind`/`fan_out_by_kind`、`instability`（平滑扇出比值）、
  `consensus_rank`、`category_support`、`rank_median` 与 `profile_measures`（每档位的
  `profile`/`category`/`rank`/`fan_in`/`fan_out`）。

  `/targets` 的默认 `weighted` 公式为 `Σ w_kind × 不同邻居数`。关系按
  `(source, target, kind, resolution)` 归并并保留源码出现次数；只统计 resolved 的内部边
  与 `ExternalDepends` 外部边，忽略自环与 unresolved。默认权重为 `contains=0`、`impl=2`、
  `uses=0.5`、`calls=2`、`type_ref=1`、`depends=0.5`、`type_contains=4`、
  `signature_depends=3.5`、`type_depends=3`、`external_depends=0`。阈值判定为
  `value ≤ low -> Low`、`value ≥ high -> High`，中段符号不进入四类列表；`low == high`
  时退化为二值切分。分析算法与协议/数据库分离在 `cqb_rs_analyze` crate 中，新增计算方法
  实现 `DegreeFormula` 扩展点即可；`cidb` 通过 `IndexDb::snapshot(revision)` 提供完整
  版本快照。

  **作用域与可见性**：`production` 只使用非 test 配置符号及其间/发起的边（test-only
  符号与测试边不参与生产扇入/扇出）；`test` 作用域的候选为 test-only 符号（生产符号可
  作为扇出目标）；`all` 保留旧的全量口径。测试入口（`#[test]`/`#[compio::test]`）与
  production/all 下 `pub` 且内部扇入不足以判高的符号进入 `external_surface`，不进入低
  扇入类别（`pub` 的内部扇入只是外部扇入的下界）。符号的精确 `Visibility` 保留在
  `hit.symbol.visibility`，cfg 条件保留在 `hit.symbol.cfg`。

  **共识排名与比值**：`profiles` 的第一个档位为主档位，决定分组与展示的
  `fan_in`/`fan_out`；其余档位提供分类/排名证据，`category_support` 表示与主档位分类
  一致的比例，`rank_median` 为同分类档位排名中位数，`consensus_rank` 为组内按支持率
  降序、中位名次升序后的共识名次。平滑比值为
  `instability = (fan_out + 0.5) / (fan_in + fan_out + 1.0)`，作为解释性 tie-breaker。
  当前 `algorithm_version` 为 `cqb-rs-analyze/targets/2`。设计详情见 Issue #15 与
  Issue #16。
- `POST /tags`：用户标签词汇表列表，请求
  `TagListRequest { revision?, status?, limit?, offset? }`；`status` 可取 `pending` 或
  `approved`，缺省返回全部状态。响应 `TagListResponse { revision, locked, entries, total }`；
  `entries` 每个唯一用户标签一项，包含 `meta`、`label`、`status`、`occurrences`（所查
  版本出现次数）与 `in_vocabulary`。词汇表锁定期间扫描到但未收录的标签以
  `in_vocabulary:false`、`status:pending` 列出。
- `POST /tags/review`：词汇表标签审核，请求 `TagReviewRequest { meta, label, action }`，
  `action` 为 `approve` 或 `delete`；响应 `TagReviewResponse { meta, label, status?, locked }`。
  批准要求标签已在词汇表中，并使该标签全部出现生效；删除移除词汇表条目并使其出现不再
  生效；删除后响应 `status` 为空。未收录标签在锁定时批准返回 400。
- `POST /tags/lock`：锁定/解锁用户标签词汇表，请求 `TagVocabularyLockRequest { locked }`，
  响应 `TagVocabularyLockResponse { locked }`；锁定期间不允许新增词汇表条目，解锁时会
  补收 `tags` 表中已经记录的用户标签（未批准）。
- `POST /tags/occurrences`：用户标签出现位置，请求
  `TagOccurrenceRequest { revision?, meta, label, limit?, offset? }`，响应
  `TagOccurrenceResponse { revision, entries, total }`；每项含符号快照、标签出现与当前
  批准状态。
- `POST /tags/gaps`：缺失标签查询，请求
  `TagGapRequest { revision?, kinds?, required?, limit?, offset? }`；`kinds` 缺省为
  `struct/enum/union/trait/type_alias/function`，`required` 缺省为
  `@ability/@domain/@layer`。响应 `TagGapResponse` 的每项给出符号与缺少的元标签类别，
  只把有效标签（元标签与已批准用户标签）计入已有标签。
- `POST /analysis/jobs`：提交异步架构分析任务，请求 `{revision, params, contract}`，返回
  `job_id`、`status`、`version_id`、`params_hash`、`algorithm_version` 与 `cached`；
  同一 `(version_id, algorithm_version, params/contract 哈希)` 直接复用缓存（`cached:true`）。
  任务由独立 worker 线程运行 `cqb_navi`，不阻塞 `/query`、`/deps` 与 cidb 单 worker。
- `GET /analysis/jobs/{job_id}`：查询任务状态/进度/错误；`DELETE /analysis/jobs/{job_id}`
  请求取消；`GET /analysis/jobs/{job_id}/result?format=json|sarif` 读取已完成结果；
  `GET /analysis/latest?revision=...` 读取该版本最近缓存报告。
- `/analysis/*` HTTP 接口公开但**不推荐 Agent 直接调用**；推荐使用
  `cqb_navi --report <path> --async --params <json> [--format json|sarif|both]`，由
  `cqb_navi` 负责提交、轮询与落盘。启动服务时可用 `--cqb-navi <path>` 指定 worker 使用
  的可执行文件（默认取同目录或 PATH 中的 `cqb_navi`）；`--cqb-graph <path>` 作为过渡
  兼容别名保留。
- `GET /health`：返回当前版本、索引状态、符号数、关系数、版本数与检查状态。

### 查询语法

使用 `cqb_query` 适配的 GitHub/Lucene 风格语法：

- 空白或 `AND` 为与，`OR` 为或，`-`/`NOT` 为非，`(...)` 分组；
- 裸词走全文搜索（`symbols` 的 name/full_path/signature/doc/tags_text FTS 索引）；
- 字段：`kind:`、`name:`、`path:`、`crate:`、`module:`、`file:`、`tag:`（只匹配有效
  标签：元标签始终有效，用户标签需在词汇表中已批准；未批准或未收录用户标签不会命中；
  写法如 `@role::define`、`@domain label`）、`references:`、`referenced-by:`、`calls:`、
  `called-by:`、`implements:`、`implemented-by:`、`contains:`、`contained-by:`、
  `depends:`、`depended-by:`、`nests:`、`nested-by:`、`external-depends:`、
  `external-depended-by:`、`resolution:`、`external:`、`relation-kind:`、`rev:`；
- 关系字段语义：`references`/`referenced-by` = Uses/Calls/TypeRef；
  `contains`/`contained-by` = TypeContains（字段/变体类型包含）；
  `depends`/`depended-by` = SignatureDepends + TypeDepends；`nests`/`nested-by` = 词法
  Contains；`external-depends`/`external-depended-by` = ExternalDepends。语义字段默认排除
  unresolved；外部目标只以 crate 根名出现（不泄漏外部具体类型/函数）；
- `resolution:resolved|external|unresolved`、`external:true|false`、
  `relation-kind:<种类>` 可过滤关系结果；
- 值含空格或 `::` 等特殊字符时加引号；词尾 `*` 表示前缀；boost/range/regex/fuzzy 等
  扩展会被明确拒绝，非法字段错误会列出候选字段；
- 完整字段、取值与示例见 `cqb schema --json` 或 `cqb schema --help`。

### 结果与限制

- 默认 `limit=100`，上限 1000；结果按文件/行列稳定排序。Turso 0.9 的 FTS 固定查询模式
  暂不支持与版本过滤组合后的分值排序。
- 历史匹配按符号名或全路径查找，尚未自动沿改名链追踪。
- 用户标签词汇表按 `(meta, label)` 全局保存并作用于各版本查询；批准是词汇表级的，
  同一标签在所有符号/版本中的出现一并生效；删除词汇表条目不会删除 `tags` 中的出现记录。
  词汇表锁定只阻止新增条目，不影响已有条目的批准/删除；当前没有审核历史审计日志。

## 测试方法

`crates/cqb_svr/tests/curl_uds.rs` 使用真实 `curl` 通过 UDS 覆盖初始化快照/增量、
`POST /query` 的布尔/括号/标签/关系/历史版本/类型化查询、`POST /history`、
`POST /targets` 的四象限与 external_surface 结果/作用域/档位共识/自定义权重与阈值/
分页/指定版本/错误路径、
`POST /tags`、`POST /tags/review`、`POST /tags/lock`、`POST /tags/occurrences`、
`POST /tags/gaps`、`GET /health`、
`Expect: 100-continue` 与 400 错误：

```bash
cargo build --workspace
cargo test -p cqb_svr
```

异步分析集成测试需要服务二进制同目录存在 `cqb_navi` worker，因此先构建整个 workspace。
手动验证时，在项目根启动 `cqb_svr` 后运行上面的 curl 命令，或使用 `cqb` 小工具。

## 实现辅助与 allocator

- 通用 HTTP 辅助来自 `cqb_http::server`（`json_response`、`error_response`、
  `query_params`），仓库根与 socket 路径来自 `cqb_http::path`；`db_error_response_`、
  `blocking_db_` 等 cidb 业务辅助留在本 crate。
- `main` 创建 `BumpListAlloc<BigPage<MostFullFirst>>`（`PageSize::P64K`）：大页承接超页
  请求，最满页优先 free-list 便于已释放块复用与整页归还；allocator 句柄随 clone 共享。
- 自有类型 `JobState_` / `JobTask_` / `AnalysisJobs_` / `AnalysisJobsInner_` /
  `AppState_` / `ServerArgs_`、任务表 `JobsMap_`、handler、`query_params` 与 `fnv1a_`
  均以 `A: AllocatorClone` 泛型化（默认 `Global`）。
- 仍是 `Global` 边界：cidb 公共 API/Turso 行值与协议类型（`IndexRequest<Global>` 等）、
  axum/hyper `Response`/`Bytes`、`std::path::PathBuf`、`std::sync::mpsc` 内部节点、
  `std::thread`、`serde_json::Value`、格式化/错误临时 `String`，以及 `cqb_http::wire`
  输出与 `cqb_http::client` 响应体。
- 任务表当前**不清理**已完成/失败/取消的任务：`GET /analysis/jobs/{job_id}` 与 result
  接口依赖任务状态与结果路径，分析缓存也按版本/参数保留。是否增加 TTL、数量上限或
  `DELETE` 清理语义属于行为变更，需在 Issue #6 确认后再实施。
