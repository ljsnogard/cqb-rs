# CQB-rs serde_json 收敛阶段记录（2026-12-27 17:50）

> 分支：`feat/cqb-navi`。设计与验收以 GitHub Issue #13（关联 Issue #6 与
> denco.rs#27 新评论）为准；本文记录已完成的阶段 1 实现、决策与剩余工作。

## Issue 索引

- **#13**：静态类型化查询 schema/分析报告/任务响应，逐步收敛 serde_json 边界
  - 状态：阶段 1/2/3 已实施；仅保留明确记录的开放边界与可选 GUI 迁移
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/13
- **#6**：共享 HTTP/UDS crate 与 allocator 边界（本记录承接其 serde_json 边界讨论）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/6
- denco.rs #27 新评论：https://github.com/ljsnogard/denco.rs/issues/27#issuecomment-8116603988

## 已确认决策

1. 允许移除 `cqb_query::FieldSpec` 的公开 `serde::Serialize`。
2. `cqb` CLI 的任意响应 pretty-print 继续保留 `serde_json`。
3. 分析任务 `params_hash` 改变时升级 `K_ALGORITHM_VERSION`，接受缓存失效。
4. 报告/SARIF **存在已文档化契约**：JSON 为 `cqb-architecture-report/v2`，SARIF 为
   SARIF 2.1.0；后续静态类型化必须保持字段/嵌套形状并补回归测试，不能按“无契约”跳过。

## 阶段 1 已完成（本轮）

- `cqb_query`：
  - 查询 schema 输出改为静态 `SchemaJson_`/`SchemaSyntaxJson_`/`FieldSpecJson_` 类型，
    通过 `json_denco` 编码紧凑 JSON；新增本地 pretty formatter 生成格式化输出；
  - 移除 `FieldSpec` 的 `serde::Serialize` impl（已确认公开 API 变更）；
  - 移除 `serde`/`serde_json` 正常依赖，`serde_json` 仅留在 dev-dependencies 供测试解析；
  - 新增紧凑/格式化 schema 语义一致的测试。
- `cqb_svr`：
  - `jobs.rs` 的任务状态响应改为静态 `JobValue_<'a>` + `OptionRepr::Null` 编码；
    响应 JSON 字段与可空 `null` 字段保持不变，测试改为直接检查静态字段；
  - `analysis_create.rs` 的开放 `params`/`contract` 请求信封仍保留 `serde_json::Value`，
    属于阶段 3；`cqb_svr` 仍依赖 `serde_json`。
- `rs_scan`：
  - `cargo check --message-format=json` 的 `CargoLine_`/`CompilerMessage_`/`MessageSpan_`
    改用 denco `Decode` derive，并配置未知字段 `UnknownPolicy::Skip`、缺省字段默认值；
  - 移除 `serde_json` 正常依赖；`serde` 仍用于 Cargo.toml 的 TOML 解码，不在本轮范围；
  - 新增未知字段跳过的解析测试。
- 报告/SARIF 与 CLI：本轮未改；`cqb` pretty-print 按决策保留 `serde_json`，报告/SARIF
  静态类型化留阶段 2。

## 验证

- `cargo test --workspace`：通过。
- `cargo test -p cqb_navi --features gui`：47 个单元/GUI 测试 + 2 个 CLI 测试通过。
- `cargo clippy --workspace --all-targets`、`cargo clippy -p cqb_navi --features gui
  --all-targets`：通过（仅既有 workspace manifest license 警告）。
- `python3 ../format_use_imports.py --check .`：通过。

## 阶段 2 已完成（本轮）

- 新增 `crates/cqb_navi/src/report.rs`，定义架构报告全部 section、顶层
  `ArchitectureReport_`、报告参数/摘要/契约与 SARIF 2.1.0 的静态 `Encode` 类型。
- `analysis/*`、`algorithms.rs`、`contract_check`、`prepare` 等不再用
  `serde_json::Value`/`json!` 构造报告；`Analysis_ { report_ }` 改为
  `AnalysisSections_`；`sarif_report_` 返回静态 `SarifReport_`。
- 报告编码使用 `OptionRepr::Null`，保持 `revision`/`cochange_error`/`violations` 等
  可空字段的 `null` 形状；SARIF 也使用 `OptionRepr::Null` 保留 properties 的 `null`
  字段，`locations`/`startColumn` 改为始终存在（当前违规均有文件/列时与旧输出一致）。
- `lib.rs` 提取 `architecture_report_` 顶层组装函数；新增顶层报告 key 集合、SARIF
  顶层 key/版本/规则与 properties null 形状断言，锁定 v2 与 SARIF 2.1.0 契约。
- `serde_json` 现在在 `cqb_navi` 仅用于报告/SARIF 的 pretty-print 边界、仍待阶段 3 的
  `params`/`contract`/`async_report` 解析，以及 GUI settings/history。

## 阶段 3 已完成（本轮）

- `cqb_navi`：
  - `params.rs` 参数文件改为 denco `Decode` + 未知字段跳过；`params_report_` 提供静态
    报告/请求参数结构；
  - `contract.rs` 契约文件改为静态 `ContractFile_` 解码，支持规范键与 `layers`/`domains`
    别名；`report_contract_` 提供请求/报告用契约结构；
  - `async_report.rs` 的提交请求、任务状态响应和错误响应改为静态类型；状态解码跳过未知
    字段，契约先类型化再发送规范 JSON；
  - 额外覆盖异步请求/状态静态形状的单元测试。
- `params_hash`：`K_ALGORITHM_VERSION` 与报告 `algorithm_version` 升级为
  `cqb-analysis/2`，接受旧分析缓存失效；同步更新服务端测试断言。
- `cqb_svr`：
  - 任务响应以 `OptionRepr::Null` 编码（提交 1abf74b），保持可空字段 `null` 形状；
  - `analysis_create.rs` 的开放 `params`/`contract` 顶层信封仍保留 `serde_json::Value`
    边界（没有 raw JSON 字段支持前，不在服务端重复解析用户 JSON），这是当前明确的剩余
    生产边界。
- `cqb_navi` 的 `serde_json` 剩余用途：报告/SARIF pretty-print 边界、GUI settings/history
  的 serde derive；`cqb` CLI 任意 JSON pretty-print 按决策保留。

## 剩余/接受边界

- `cqb_svr` 分析请求的 `params`/`contract` 开放信封继续使用 `serde_json::Value`；若未来
  需要静态请求信封 + raw JSON 透传，应单独评估 raw JSON 类型与服务端哈希/缓存语义。
- `cqb_navi` 报告/SARIF 的 pretty-print 边界和 GUI settings/history 仍保留 `serde_json`；
  `cqb` CLI 任意 JSON pretty-print 按已确认决策保留。
- `rs_scan` 的 `serde` 仍用于 Cargo.toml/TOML 解码，不属于 `serde_json` 收敛范围。
