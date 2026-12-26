# rustqual 持续优化记录（2026-12-26 12:30）

> 分支：`refactor/code-qual`；承接 `2026-12-26-0530-shared-http-crate.md`。本轮继续做
> rustqual 结构优化与 TQ_UNTESTED 收敛，不改共享 crate 的公开 API，不推送远端。

## 本轮完成

### 1. cqb_graph 长函数拆分

- `render.rs`：`render_svg_` 拆为图例/画框/边/节点/title 辅助函数；`render_arch.rs`：
  `render_architecture_svg_` 拆为画框、图例、扇区/环、边、节点、扇区标签辅助函数。
  用临时 fixture 对重构前后 SVG 做哈希比对，输出逐字节一致。
- `analysis/conflicts.rs`：`build_label_conflicts_` 拆为标签分组、簇内 domain、SCC
  跨层/混合 domain、domain/ability 不连通、层方向冲突等辅助函数；分析报告 fixture 哈希
  一致。

### 2. cqb_query / cqb_core 模块

- `cqb_query/src/adapter.rs`：`convert_field_` 拆为 rev/kind/tag/resolution/external/
  relation-kind 与通用字段转换方法，错误文本与候选值保持不变。
- `cqb_core/src/indexing/query.rs` 拆为 `query/{mod,fields,expr,messages,deps,tags}.rs`；
  `indexing/symbol.rs` 拆为 `symbol/{mod,model,diff}.rs`；公开路径、Wire 编解码不变。

### 3. rs_scan 结构拆分

- `syntax/full.rs` 拆为 `syntax/full/{mod,model,span,paths,collect,builder,relations,walk,walk_impl,resolve,use_paths,parse}.rs`。
- `protocol.rs` 拆为 `protocol/{mod,convert,resolve,range}.rs`，并把
  `resolve_snapshot_` 分解为符号索引、外部目标解析、类型索引、owner depends、
  external depends、跨文件 contains 与关系去重步骤。
- `main.rs` 拆出 `cli.rs`（参数解析）与 `run.rs`（初始化/增量执行）；
  `parse_args_` 改为接受参数迭代器以便测试。

### 4. 测试补充（TQ_UNTESTED）

补充中英双语文档注释的单元测试，覆盖：
- `cqb_http`：wire 往返/非法 JSON、client 错误链与缺失 socket 的 `send_request_`；
- `cqb`：usage 文本、QuerySpec 文件读取与仓库根查找；
- `cqb_graph`：options/contract/params/report 错误消息提取；
- `cqb_svr`：参数解析、辅助可执行文件查找、任务状态编码/响应、任务管理器构造、cidb 错误状态映射；
- `cqb_query`：schema JSON 与文本输出；
- `rs_scan`：CLI 范围/参数解析、run 路径/快照/裁剪辅助、scope 前缀匹配、ScanError::io_、
  project 的 unwrap_io_ 与 rescan_async_。
- 为便于合成参数测试，`cqb_graph::options::parse_options_`、`cqb_svr::parse_args_`、
  `rs_scan::cli::parse_args_` 内部改为接受 `Iterator<Item = String>`；二进制入口仍传
  `std::env::args().skip(1)`，CLI 行为不变。

## 验证结果

- `cargo test --workspace`：通过（各 crate 单元/集成/doctest 均通过）。
- `cargo clippy --workspace --all-targets`：无新增告警（仅 workspace `license` 字段提示）。
- `python3 ../format_use_imports.py --check .`：全部合规（126 个文件）。
- 带 `@` 的 Rust doc comment 未改动。
- rustqual 1.12.1（同一工具版本、工作区根目录）：

  | 指标 | 上一轮（0530） | 本轮 |
  | --- | ---: | ---: |
  | 函数数 | 662 | 752（含新增 helper 与测试） |
  | IOSP | 89.66% | 90.65% |
  | IOSP violations | 48 | 50 |
  | complexity warnings | 72 | 69 |
  | magic number warnings | 231 | 230 |
  | duplicate groups | 38 | 45 |
  | dead code | 30 | 30 |
  | fragment groups | 39 | 42 |
  | boilerplate warnings | 27 | 25 |
  | SRP module / struct / param | 18 / 3 / 10 | 16 / 3 / 13 |
  | TQ_UNTESTED | 85 | 46（crates 33 + vendor 13） |
  | quality_score | 0.0% | 0.0% |

  - `duplicate_groups`/`fragment_groups` 上升与拆分后新增的局部 helper 有关，后续可合并
    render/render_arch 等渲染辅助或提取共享模块。
  - `SRP param` 上升来自 `derive_owner_depends_` 等新增分解函数的参数数量，后续可引入
    上下文结构体。

## 未决与下一阶段

1. 继续降低 SRP module：`cqb_graph/src/render.rs`（569）、`render_arch.rs`（432）、
   `rs_scan/src/protocol/resolve.rs`（406）、`cqb_query/src/adapter.rs`（397）、
   `rs_scan/src/run.rs`（370）、`cqb_graph/src/analysis/conflicts.rs`（348）、
   `community.rs`、`parse.rs`、`graph_build.rs`、`incremental.rs` 可继续拆目录子模块。
2. cqb_graph 长函数：`build_layer_section_`（211）、`build_graph_`（185）、
   `layout_architecture_`（180）、`run_async_`（180）、`layout_radial_`（176）、
   `check_contract_`（171）、`build_entry_flows_`（151）等继续拆。
3. TQ_UNTESTED 剩余主要在 rs_scan 执行路径（`run_init_`/`run_incremental_`/
   `run_check_`/`read_base_contents_`）、cqb_svr handler/router（可用 axum oneshot 测试）、
   cqb_graph client/async_report（可用本地 UDS 测试服务）、cidb open/version；vendor 项
   不属于本项目。
4. 公共 API 死代码/仅测试调用项与宏生成入口（`post_async_`/`get_async_`）的
   `// qual:api` 标注策略仍待确认；`quality_score` 0.0% 仍未查明。
5. 沿用 Issue #6：任务表保留/清理策略仍需确认；denco #27 继续跟进，不重复开 issue。
