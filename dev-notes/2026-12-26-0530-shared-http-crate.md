# 共享 HTTP/UDS crate 与 allocator 阶段记录（2026-12-26 05:30）

> 分支：`refactor/code-qual`；本记录对应 GitHub Issue #6（共享 crate 与 cqb_svr allocator
> 定稿/实现记录）。本文只做 issue 索引、实现记录与稳定结论摘要；公开 API 与最终约定以
> Issue #6 为准。未推送远端。

## Issue 索引

- **#6**：共享 HTTP/UDS crate（cqb_http）：收敛 JSON/HTTP 客户端与服务端辅助，并评估
  cqb_svr allocator 泛型化
  - 状态：本轮实现完成（共享 crate、客户端/服务端迁移与 cqb_svr allocator 泛型化已完成；
    任务表保留策略仍待确认）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/6
  - 关联文档：`2026-12-26-0423-rustqual-refactor.md`、`2026-12-26-0500-rustqual-status.md`
- **denco #27**：json_denco 动态 JSON / `serde_json::Value` 缺口（已开，不重复开）
  - 状态：open；本轮维持 `serde_json` 与 `json_denco` 共存，协议消息继续用 `json_denco`
  - 链接：https://github.com/ljsnogard/denco.rs/issues/27

## 定稿与实现摘要（定稿于 #6）

### 1. 新建 `crates/cqb_http`

- feature：`client`（默认开启）、`server`（默认关闭，仅 `cqb_svr` 启用）；`wire` 与
  `path` 始终编译。
- `wire`：集中 `encode_json` / `decode_json`；返回 `HttpError`（`Json` / `Http` /
  `Cancelled`），`decode_json` 保留 allocator 注入。
- `client`：hyper legacy client + 薄 UDS connector（compio `UnixStream` +
  `cyper_core::HyperStream` + `CompioExecutor` / `CompioTimer`）；HTTP/1.1 请求序列化、
  响应解析与连接复用交给 hyper；不再手写 header/`Content-Length`/`parse_response`。
- 异步取消：`post` / `get` 返回宏生成 `PostAsync` / `GetAsync`，支持 `.await` 与
  `.may_cancel_with(token).await`；取消映射 `HttpError::Cancelled`。实现按 `rs_scan`
  现有的 `abs_cancel::ok_or::XtOkOr` 上层竞速；**compio 取消令牌不会中断 hyper 在途
  请求**的限制已写入 crate 模块文档，底层取消需另行评估/上游支持。
- `server`：`json_response`、`error_response`、`query_params<A>`；`query_params` 的键、
  值、哈希表与解码缓冲使用调用方 allocator（`AllocatorClone`）。
- `path`：`find_repo_root`（compio 异步，找不到返回 `NotFound`）、`uds_path`。
- 版本保持：compio 0.19.2、hyper 1.13.x、hyper-util 0.1.22、cyper-core 0.9.0；
  未升级到需要 compio 0.20 的 cyper 0.10 beta。

### 2. 客户端/服务端迁移

- `cqb`、`cqb_graph`、`rs_scan` 全部改用 `cqb_http::client::UdsClient`；删除手写 HTTP
  解析、`header_end_`/`content_length_`/`parse_response_` 与 `post_http_`。
- `cqb_graph` 删除同步 `std::os::unix::net::UnixStream` 传输，入口改用 compio 运行时，
  异步轮询使用 `compio::time::sleep`；绘图/分析等 CPU 逻辑保持同步。
- `cqb_svr` 使用共享 `server`/`path` 辅助，保留 `db_error_response_`、`blocking_db_` 与
  分析任务业务；路由、状态码与响应 JSON 保持不变。
- 4 份 JSON 编解码已收敛为 1 份；`cqb_svr` 集成测试的 JSON 编码也复用 `wire`。
- 默认 socket 路径仍为 `<repo>/.cqb/cqb_svr.http.uds`；`cqb`/`cqb_graph` 找不到 `.git` 时
  保留回退当前目录的旧 CLI 行为，`cqb_svr` 仍返回错误。

### 3. cqb_svr allocator（仅本 crate）

- `main` 创建 `BumpListAlloc<BigPage<MostFullFirst>>`（`PageSize::P64K`），把它注入
  `AnalysisJobs_`/`AppState_` 等共享状态；大页承接超页请求，最满页优先 free-list 便于
  长期服务复用与整页归还。
- 泛型化范围：`JobState_`、`JobTask_`、`AnalysisJobs_`、`AnalysisJobsInner_`、
  `AppState_`、`ServerArgs_`、任务表 `JobsMap_`、handler、`query_params`、`fnv1a_`。
- `Global` 边界（文档/验收已明确）：cidb 公共 API/Turso 行值与协议类型（
  `IndexRequest<Global>` 等）、axum/hyper `Response`/`Bytes`、`std::path::PathBuf`、
  `std::sync::mpsc` 内部节点、`std::thread`、`serde_json::Value`、格式化/错误临时
  `String`，以及 `cqb_http::wire` 输出与 `cqb_http::client` 响应体。
- 任务表长期保留：当前**不清理**已完成/失败/取消任务，`GET /analysis/jobs/{job_id}`、
  result 与缓存命中依赖这些记录；是否增加 TTL、数量上限或 `DELETE` 清理语义属于行为
  变更，已在 Issue #6 评论提出，待确认后再实施。

## 验证结果

- `cargo test --workspace`：通过（含新增 `cqb_http` 的 4 个集成测试、4 个单元测试与
  doctest）。
- `cargo clippy --workspace --all-targets`：无新增建议（仅保留 workspace `license`
  字段提示）。
- `python3 ../format_use_imports.py --check .`：全部合规（103 个文件）。
- rustqual 1.12.1（同一工具版本、工作区根目录）关键指标：

  | 指标 | 上一轮基线 | 本轮 |
  | --- | ---: | ---: |
  | 函数数 | 652 | 662 |
  | IOSP | 89.30%（49 violations） | 89.66%（48 violations） |
  | complexity warnings | 74 | 72 |
  | magic number warnings | 243 | 231 |
  | duplicate groups | 60 | 38 |
  | dead code | 28 | 30 |
  | dead type / unread field | 2 / 1 | 2 / 1 |
  | fragment groups | 51 | 39 |
  | boilerplate warnings | 28 | 27 |
  | SRP module / struct / param | 19 / 2 / 10 | 18 / 3 / 10 |
  | TQ_UNTESTED | 94 | 85 |
  | quality_score | 0.0% | 0.0%（仍未查明） |

  - 新增 dead code 为 `post_async_` / `get_async_` 两个 step 函数：它们由
    `gen_may_cancel_future` 生成的 future 调用，rustqual 看不到宏展开调用；是否为这类
    宏生成入口添加 `// qual:api` 标注待后续确认。
  - 新增 SRP struct warning 来自 `UdsClient`（方法按 get/post/new 分组为 3 个簇）。

## 下一阶段目标

1. `rs_scan` 结构拆分：`syntax/full.rs`（约 1300 行）、`protocol.rs`、`main.rs`、
   `parse.rs` 的 SRP/IOSP/长函数问题仍最大。
2. `cqb_graph` 长函数/模块：`render_svg_`、`render_architecture_svg_`、
   `build_label_conflicts_`、`render.rs`、`render_arch.rs`、`community.rs` 等继续拆纯布局/
   输出子函数。
3. `cqb_core` / `cqb_query` 模块：`indexing/symbol.rs`、`query.rs`、`adapters.rs`、
   `convert_field_`。
4. 测试与死代码：继续降低 `TQ_UNTESTED`；对公共 API 仅测试调用/未调用项（
   `IndexDb::migrate`、`cqb_query::fields`、`symbol_from_decl` 等）确认保留策略与
   `// qual:api` 标注；确认宏生成入口的标注方式。
5. `cqb_svr` 任务表保留/清理策略（与 allocator 改造相关的行为决策）待 Issue #6 确认。
6. rustqual `quality_score` 仍显示 0.0%，需核对配置权重或工具版本；不可直接用于 CI
   阈值。
7. denco #27：若后续需要动态 `serde_json::Value` 等价物或 serde 适配层再跟进，本轮不重复
   开 issue、不替换协议编解码。
