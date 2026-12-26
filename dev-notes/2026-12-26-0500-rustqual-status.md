# rustqual 重构状态与交接记录（2026-12-26 05:00）

> 分支：`refactor/code-qual`；当前 HEAD：`8b75bb9`；工作区干净，本轮未改代码。
> 2026-12-26 后续更新：共享 HTTP/UDS crate 与 cqb_svr allocator 已按 Issue #6 实施，
> 最新指标与下一阶段见 `2026-12-26-0530-shared-http-crate.md`。
> 本文记录上一轮重构后的 rustqual 未完成目标、已确认的重构方向和下一会话需要的上下文。
> 按 `AGENTS.md`，涉及公开 API / 工作区新 crate 的决定仍需先在 cqb-rs issue 定稿；本文是交接记录，不替代 issue。

## 一、当前验证状态

上一轮代码变更完成后已通过：

- `cargo test --workspace`
- `cargo clippy --workspace --all-targets`（仅剩既有的 workspace `license` 字段提示）
- `python3 ../format_use_imports.py --check .`

本轮只新增/更新 dev-notes 文档，没有代码变更。

## 二、当前 rustqual 基线（1.12.1）

- 函数 652 个，findings 758 条。
- IOSP：89.30%，49 个 violation。
- Complexity warnings 74；magic number warnings 243；unsafe 3。
- SRP module warnings 19；SRP struct warnings 2；SRP params warnings 10。
- DRY：`duplicate_groups=60`、`dead_code=28`、`dead_type=2`、`unread_field=1`。
- Test Quality：`tq_untested=94`。
- 综合 `quality_score` 仍显示 0.0%，与维度分数加权结果不一致（原因未查明，不能直接用于 CI 阈值）。

### 已完成的改进（保留基线）

- `cqb_graph/src/main.rs` 已从单文件拆分为 `client/params/options/graph/graph_build/layout/architecture_layout/render/render_arch/contract/algorithms/community/async_report/analysis/*`。
- `analyze_graph_`：1498 行、认知复杂度 325 → 108 行、认知复杂度 0。
- `cidb` 的 `query.rs` / `store.rs` 已拆为目录子模块，`deps_`、`search_`、`history_`、表达式翻译已分解。
- `cqb_svr/src/main.rs` 已拆为 `http/util/jobs/analysis_task/analysis_create/analysis_handlers/handlers`。
- `cqb/src/main.rs` 已拆为 `cli/client/run`。
- 已补充 `parse_response_`、`query_params_` 等纯函数的中英双语测试。
- 移除 `GraphStats_.layout_root_` 未读字段。

### 仍未完成的 rustqual 目标

1. **跨 crate HTTP/JSON/UDS 辅助去重**（已确认方案，见下）：
   - `encode_json_` / `decode_json_` 仍有 4 份；
   - HTTP 头/响应解析仍有 3 份；
   - UDS POST 客户端仍有 cqb_graph 同步版与 cqb/rs_scan 异步版；
   - `find_repo_root_` 仍有 3 份；
   - 相邻重复：query 值 quote（cqb/cqb_graph/cidb）、cqb_svr 内 `locate_rs_scan_`/`locate_cqb_graph_` 等。
2. **rs_scan 结构**（当前最大 SRP/IOSP 来源）：
   - `syntax/full.rs` 生产代码约 1301 行，`protocol.rs` 约 563 行，`main.rs` 约 545 行；
   - `syntax/full.rs`、`parse.rs`、`project.rs`、`comments/adapter.rs`、`syntax/quick.rs`、`main.rs` 有大量 IOSP/长函数/IOSP 违规；
   - 涉及解析器不变量、取消约定与扫描模型，建议单独排期。
3. **cqb_graph 其余长函数/模块**：
   - `render_svg_` 376 行、`render_architecture_svg_` 311 行、`build_label_conflicts_` 256 行；
   - `render.rs` 410 行、`render_arch.rs` 326 行、`community.rs` 325 行、`graph_build.rs` 304 行；
   - `layout_radial_` / `layout_architecture_` / `build_graph_` 等仍可继续拆为纯布局/输出子函数。
4. **cqb_core / cqb_query**：
   - `cqb_core/src/indexing/symbol.rs` 约 498 行、`query.rs` 约 377 行；
   - `cqb_query/src/adapter.rs` 约 404 行，`convert_field` 187 行。
5. **测试与死代码**：
   - `TQ_UNTESTED=94`；
   - rustqual 标出的仅测试调用/未调用公共项（`IndexDb::migrate`、`IndexDb::open_in_memory`/`relations`/`diff`、`cqb_query::fields`、`symbol_from_decl` 等）属于公开 API 变更，需先确认保留策略以及是否使用 `// qual:api` 标注；
   - vendor 下 `branches` 的 findings 不属于本项目代码。
6. **测试文件过长**：`cqb_svr/tests/curl_uds.rs`、`cidb/tests/index_db.rs`、`rs_scan/tests/*`；目前是 SRP_MODULE/LONG_FN 的次要来源。

## 三、已确认的重构事项

### A. 独立共享 HTTP/UDS crate（用户已确认，下一会话实施）

已确认方向：

- 采用 **hyper + cyper-core 薄封装**，新建独立共享 crate（暂定名 `cqb_http`，最终名称/公开导出需先在 cqb-rs issue 定稿）；
- 尽可能把所有 UDS + HTTP 客户端和服务端相关实现集中到这个 crate；
- 所有客户端改为 **compio 异步**，不再保留同步/异步两套传输；
- 遵守 `abs_cancel` 异步纪律：公开异步入口返回 `{Op}Async` 类型，调用者直接 `.await` 或 `.may_cancel_with(token).await`；
- cqb_graph 等客户端的 CPU/报告逻辑可以继续同步，但网络传输必须走 compio 异步。

研究结论（已实测）：

- `cyper` 高层 `Client` 只支持 TCP/TLS；`ClientBuilder` 无可配置 connector，内部 `Connector` 私有，`HttpStream::connect` 没有 Unix domain socket 分支；仓库无 UDS 支持。
- `cyper-core` 只提供 `CompioExecutor`、`CompioTimer`、`HyperStream`；`cyper-axum` 仅服务端 `serve`。
- 已验证 **hyper legacy client + 薄 UDS connector（compio `UnixStream` + cyper-core `HyperStream`）** 可以编译并通过 UDS 发送 HTTP/1.1 POST；HTTP 编解码/头解析交给 hyper，不需要手写 HTTP 协议设施。
- 版本匹配：工作区 compio 0.19.2、cyper-axum 0.9.0、hyper 1.13.x、hyper-util 0.1.22；cyper 0.9.0 与 compio 0.19 匹配，cyper 0.10.0-beta.1 需要 compio 0.20，本轮不升级 compio。
- 取消限制：实测对 hyper 请求 future 使用 compio `CancelToken::with_cancel` 不会中断在途请求。按现有 rs_scan 对 compio IO 的做法，用 `abs_cancel::ok_or::XtOkOr` 与 `token.child_token().cancellation()` 在上层竞速并映射 `Cancelled`；这是当前项目的“上层取消”模式，不是驱动级取消。若要求底层取消，需要另行评估 hyper/cyper 适配。

建议模块/迁移范围（具体 API 以 issue 定稿）：

- `wire`：共享 `encode_json_` / `decode_json_`（json_denco + abs_denco，保留 allocator 注入）；
- `client`：UDS hyper client（compio UnixStream + cyper-core `HyperStream`/`CompioExecutor`）、UDS POST/JSON 请求、取消 future；
- `server`：通用响应构造、查询参数解析等 cqb_svr 服务端 HTTP 辅助（是否包含 `serve`/axum 路由包装需定稿）；
- UDS 路径/仓库根目录等异步发现辅助；
- 迁移：cqb_graph 去掉同步 `std::os::unix::net::UnixStream` 与手写响应解析；cqb、rs_scan、cqb_svr 共用 `wire`/client/server 辅助；
- cqb_svr 的 `db_error_response_`、`blocking_db_`、分析任务业务逻辑仍可留在 cqb_svr，避免把 cidb/业务依赖塞进共享 HTTP crate。

### B. serde_json / json_denco 边界（已确认共存）

- denco 仓库已有条件互操作测试 `json_denco/tests/serde_interop_.rs`（feature `serde-interop`）：只覆盖固定类型的 wire 互读，并记录了 enum 表示、`OptionRepr`、未知字段、浮点文本等差异。
- `json_denco` 没有动态 `serde_json::Value` 等价物，也没有 serde `Serialize/Deserialize` 适配层；`serde_json` 不能接受自定义 allocator。
- 已开 denco issue：https://github.com/ljsnogard/denco.rs/issues/27
  “json_denco：动态 JSON 值 / serde_json::Value 互操作缺口（CQB-rs 反馈）”。
- 结论：**接受 serde_json 与 json_denco 共存**；cqb_graph 保留 `serde_json`；协议消息继续用 `json_denco`。
- cqb_svr 的固定 job 状态后续可改为 A 泛型结构 + `json_denco`；动态 `params`/`contract` 在 issue 未解决前可保留 `serde_json` 边界，或定义类型化 schema（需另行讨论）。

### C. cqb_svr allocator 改造（范围已确认：只做 cqb_svr）

已确认范围：allocator 改造**先只做 cqb_svr**；cqb_graph 可以接受 `serde_json`；其它 crate 的标准库容器泛型化暂不扩散。

审计到的 cqb_svr 主体现状：

- `jobs.rs`：`JobState_`（String/Option<String>/Arc<AtomicBool>）、`JobTask_`（String/PathBuf/Arc）、`AnalysisJobs_`（Arc）、`AnalysisJobsInner_`（Arc<Mutex<BTreeMap<String, JobState_>>>、Mutex<mpsc::Sender<...>>、PathBuf）；
- `main.rs`：`AppState_`（IndexDb + AnalysisJobs_）、`ServerArgs_`（Option<PathBuf>）；
- `http.rs`：`json_response_` 的 `Vec<u8>`、`query_params_` 的 `HashMap<String, String>`、`error_response_` 的 `Global`；
- `util.rs`：`fnv1a_` 返回 `String`；`wire.rs`：`encode_json_` 返回 `Vec<u8>`；
- `handlers.rs`：请求解码固定为 `<Global>`；
- `analysis_handlers.rs` / `analysis_create.rs`：`AxumPath<String>`、`PathBuf`、`serde_json::Value`。

建议实施要点：

- 给 `JobState_`/`JobTask_`/`AnalysisJobs_`/`AnalysisJobsInner_`/`AppState_`/`ServerArgs_` 及 handler、query_params、响应缓冲加 `A` 参数；
- 字符串优先 `abs_str::String<A>`，容器使用 `Vec<_, A>` / `BTreeMap<_, _, A>`，`Arc` 在 nightly allocator API 下尽量带 `A`；
- main 选择 `BumpListAlloc` 并共享给状态；页策略/是否 free-list 需按常驻服务分配模式确认（倾向 `BigPage` + free-list，而不是 rs_scan 的一次性扫描策略）；
- `serde_json::Value`（动态分析 params/contract）、`cidb` 公共 API/Turso 行值、axum/hyper `Response/Bytes`、`mpsc` 内部节点、`std::thread` 仍是 Global 边界；**cqb_svr 只做自有类型**时需在文档/验收中明确这些例外；
- 任务表长期运行可能持续保留已完成任务，是否加保留/清理策略需与 allocator 改造一起确认（会影响行为）。

## 四、开工前需要处理的流程项

- 新建共享 crate 与更改公开导出属于公开 API/工作区变更：按 `AGENTS.md` 先开 cqb-rs issue 记录现象/方案/验收并定稿；确认 crate 名称、模块导出与是否 feature 化 server 部分。
- denco issue #27 已存在，不要重复开；如后续决定等待 denco 动态值支持，记录依赖关系即可。
- 所有提交继续遵守：一个提交只做一件事、提交信息写明 rustqual 建议/目的、不修改带 `@` 的 doc comment（除非先讨论）、测试函数中英双语 `///` 注释、异步测试优先 `#[compio::test]`、不擅自全仓 `cargo fmt`。
