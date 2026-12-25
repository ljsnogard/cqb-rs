# rustqual 驱动的代码结构重构记录

> 分支：`refactor/code-qual`。本文记录本轮重构的输入、拆分边界、验证结果与后续候选；
> 涉及公开 API / 配置格式变更的候选仍按 README 与父级 AGENTS 走 issue 讨论，不在此定稿。

## 输入与基线

- 工具：`rustqual` 1.12.1，先对 CQB-rs 工作区跑出基线，再按建议分批重构。
- 基线结构问题（rustqual 文本报告）：
  - `cqb_graph/src/main.rs` 单文件承接抓取、图投影、布局、渲染与架构分析，`analyze_graph_`
    1498 行、认知复杂度 325，模块生产代码约 4732 行；
  - `cidb/src/query.rs`、`cidb/src/store.rs` 各约 899 行，`deps_` 198 行、`search_` 114 行；
  - `cqb_svr/src/main.rs` 约 952 行，`handle_analysis_job_create_` 169 行、`run_analysis_task_` 116 行；
  - `cqb/src/main.rs` 约 542 行，`parse_cli_` 170 行、`run_async_` 130 行；
  - 4 个 crate 各自复制一份 `encode_json_`/`decode_json_`/`parse_response_` 等 HTTP/JSON 辅助；
  - rustqual 同时报告 `SRP_MODULE`、`LONG_FN`、`COGNITIVE`、`DUPLICATE`、`UNREAD_FIELD` 与
    `TQ_UNTESTED` 等建议。

## 已实施的重构（小步提交）

每个提交在提交信息中写明对应的 rustqual 建议与提交目的，主要提交链路如下：

1. `cqb_graph`
   - 拆出 `client.rs`（同步 UDS HTTP 客户端与符号/关系抓取）；
   - 拆出 `params.rs`/`options.rs`（分析参数与 CLI 选项）；
   - 拆出 `graph.rs` + `graph_build.rs`（节点模型与投影构建）；
   - 拆出 `layout.rs` + `architecture_layout.rs`（径向与声明架构布局）；
   - 拆出 `render.rs` + `render_arch.rs`（两种 SVG 渲染）；
   - 拆出 `contract.rs`、`algorithms.rs`、`community.rs`、`analysis/` 目录（`analyze_graph_`
     按图准备、簇/DSM、层方向、标签冲突、契约检查、凝聚 DAG、入口流、漂移建议、SARIF 分文件）；
   - 拆出 `async_report.rs`，移除未读统计字段 `GraphStats_.layout_root_`。
2. `cidb`
   - `query.rs` 拆为 `query/{mod,sql,expr,fields,search,deps,history}.rs`；
   - `store.rs` 拆为 `store/{mod,state,keys,rows,versions,write,read}.rs`；
   - 分解 `deps_`、`search_`、`history_`、`relation_field_expr_` 等长函数，保持 SQL、排序与
     状态转换语义不变。
3. `cqb_svr`
   - 拆分 `http.rs`、`util.rs`、`jobs.rs`、`analysis_task.rs`、`analysis_create.rs`、
     `analysis_handlers.rs`、`handlers.rs`；`main.rs` 只保留入口、CLI 与 UDS 启动。
4. `cqb`
   - 拆分 `cli.rs`、`client.rs`、`run.rs`；入口与测试留在 `main.rs`。
5. 测试补充
   - 为 `parse_response_`（两个客户端）与 `query_params_` 增加中英双语文档测试。

## 验证结果

- `cargo test --workspace`：通过。
- `cargo clippy --workspace --all-targets`：无新增建议（仅保留既有的 workspace 未使用 license 字段提示）。
- `python3 ../format_use_imports.py --check .`：全部合规。
- rustqual 关键指标变化（同一工具版本、工作区根目录）：
  - `analyze_graph_`：1498 行 → 108 行，认知复杂度 325 → 0（`cqb_graph` 当前最长函数为
    `render_svg_` 376 行，后续可继续拆）；
  - 全仓最大生产模块：约 4732 行（`cqb_graph/src/main.rs`）→ 1301 行（仍是未拆分的
    `rs_scan/src/syntax/full.rs`）；
  - `cqb_graph/src/main.rs` 生产代码已低于 300 行阈值，`cidb` 的 query/store 最大模块约 250 行；
  - IOSP 分数 88.52% → 89.3%，`TQ_UNTESTED` 103 → 94；
  - 公共 API、CLI 参数、报告字段、SARIF 内容与数据库行为均未改变。

## 后续候选（待 issue 决策或下一轮）

1. **跨 crate HTTP/JSON 客户端辅助去重**：`encode_json_`/`decode_json_`/`header_end_`/
   `parse_response_`/`find_repo_root_` 仍存在于 `cqb`、`cqb_graph`、`cqb_svr`、`rs_scan`。
   收敛会新增共享模块/公开导出，先按流程讨论落点与导出方式。
2. **`rs_scan` 模块拆分**：`syntax/full.rs`（约 1301 行）、`protocol.rs`、`main.rs` 与
   `parse.rs` 仍是 SRP_MODULE/LONG_FN 的主要来源；涉及解析器不变量与取消约定，建议单独排期。
3. **渲染与图构建进一步瘦身**：`render_svg_`（376 行）、`render_architecture_svg_`（311 行）、
   `build_label_conflicts_`（256 行）、`layout_radial_`（176 行）可继续拆为纯布局/输出子函数。
4. **公共 API 死代码/仅测试调用项**：`IndexDb::migrate`、`symbol_from_decl`、`cqb_query::fields`
   等由 rustqual 标为 uncalled/test-only；删改属于公开 API 变更，需先确认是否保留并决定是否
   使用 rustqual 的 `// qual:api` 标注。
5. **rustqual 质量总分**：本地报告的综合质量分显示为 0.0%，与各维度分数的加权结果不一致；
   后续需要核对配置权重或工具版本，避免 CI 阈值被误用。

> 当前未完成目标的细化、已确认的共享 HTTP/UDS crate 方案和下一会话交接提示词见
> [2026-12-26-0500-rustqual-status.md](2026-12-26-0500-rustqual-status.md) 与
> [2026-12-26-0500-next-session-prompt.md](2026-12-26-0500-next-session-prompt.md)。
