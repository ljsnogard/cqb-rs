# CQB-rs 生产类型 allocator 泛型化记录（2026-12-27 20:50）

> 分支：`feat/cqb-navi`。设计与验收以 GitHub Issue #14 为准；本文只做 issue 索引、
> 决策摘要与实施记录。

## Issue 索引

- **#14**：CQB 生产类型 allocator 泛型化：补齐 `A: AllocatorClone` 与 allocator 容器
  - 状态：实施完成（四个 crate 已提交；保留边界与 denco 限制已记录）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/14
- **#6**：共享 HTTP/UDS crate（allocator 边界讨论来源）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/6
- **#13**：静态类型化查询 schema/分析报告/任务响应（本轮改动的直接前置）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/13

## 定稿于 #14 的决策摘要

1. 范围：`cqb_query`/`cqb_svr`/`rs_scan`/`cqb_navi` 中 CQB 自有的生产类型与 API；
   保留 `Global` 的边界包括 GUI/nsh 内部状态与组件 props、`PathBuf`、`std::thread`/
   `mpsc`、`serde_json`/`serde`+TOML、git/cargo 外部命令与网络 I/O 文本、CLI
   `std::env::args`、`json_denco` 的 `Vec<u8>` 编码缓冲。
2. denco wire 类型使用 `A: Allocator = Global`，其余运行时类型与入口使用
   `A: AllocatorClone = Global`。原因：denco 为嵌套容器生成的状态机只发出
   `A: Allocator` 约束，嵌套元素若声明 `AllocatorClone` 会编译失败。
3. 纯数值/索引容器同样泛型化（`Vec<usize>`、`Vec<(f64, f64)>`、`BTreeMap<usize, f64>`、
   `BTreeSet<RelationKind>` 等）。
4. wire 的 `BTreeMap`/`BTreeSet` 容器壳保留 `Global`：标准库该容器要求
   `A: AllocatorClone`，与 denco 的 `A: Allocator` 子机约束冲突；键/值仍用调用方
   allocator。此边界经确认接受并记录。
5. denco 叶子识别按类型末段 `String`：wire 字段必须写 `abs_str::String<A>`，不能用
   `use abs_str::String as AbsString;` 后的 `AbsString<A>`。
6. 入口不强制全部加 `TrBumpListAlloc` 约束（类型默认 `Global`），但 `cqb_navi` 无头 CLI
   分析入口使用 `BumpListAlloc`，与 `cqb_svr`/`rs_scan` 现有路径一致。

## 实施记录

- `25dfa76`、`ffecbcf`（`cqb_query`）：
  - `QueryError<A: AllocatorClone = Global>`；错误文本、候选列表使用 A；
  - schema 输出新增 `_in` 入口，保留原有 `Global` 便捷函数；schema wire 类型为
    `A: Allocator`；新增 BumpListAlloc 单元测试。
- `bf87d66`（`cqb_svr`）：
  - `JobValue_<A: Allocator = Global>` 改为持有 `abs_str::String<A>` 字段；
    `job_value_` 要求 `AllocatorClone` 克隆状态字段；响应 JSON 的 `null` 形状不变；
  - 新增 BumpListAlloc 响应编码测试。
- `70ba030`（`rs_scan`）：
  - `GitInfo<A: AllocatorClone = Global>` 与 `git_info_with`/`git_rev_parse_with`/
    `git_changed_files_with`/`git_show_file_with`；保留 Global 返回 `String` 的兼容入口；
  - cargo check 行类型（denco Decode wire）改为 `A: Allocator = Global`，缺失 `spans`
    用 `Option<Vec<MessageSpan_<A>, A>>` 表达（嵌套 `Vec` 无 `Default`）；
  - `FileContext`、Builder imports、路径/语义辅助、协议索引、CLI run 管道接入 allocator；
  - 注意：`protocol::snapshot_of_outlines`/`snapshot_of_outlines_ref` 公共约束由
    `A: Allocator` 收紧为 `A: AllocatorClone`（allocator-aware BTreeMap 所需）。
- `2c2f1d8`（`cqb_navi`）：
  - report/SARIF、params/contract、async 请求/状态为 wire `A: Allocator`；
    graph/analysis/layout/render/options/client 等运行时模型为 `A: AllocatorClone`；
  - 无头 CLI 在 `run_async_` 创建 `NaviAlloc = BumpListAlloc<BigPage>` 并贯穿
    `parse_options_` → 抓取 → `build_graph_` → 布局 → 渲染 → 分析 → 报告；
  - 新增 `BumpListAlloc` 与 `Global` 的报告/SARIF pretty JSON 字节一致测试，并保留
    `cqb-architecture-report/v2` 与 SARIF 2.1.0 形状断言；
  - GUI 内部状态与 nsh 组件保持 `Global` 边界。
- `9650fbf`（`cqb_navi` 数值/索引容器收尾）：
  - 新增 `src/alloc_util.rs`（`vec_in_`/`vec_with_capacity_in_`/`vec_resized_in_`/
    `collect_in_`/`map_in_`/`set_in_`/`deque_in_`/`hash_set_in_`），统一 allocator
    aware 容器构造；
  - `GraphView_`、`Prepared_`、`Clustering_`、`Layout_`、`ArchitectureLayout_`、
    `Legend_` 的数值/索引容器改为 `Vec<_, A>`/`BTreeMap<_, _, A>`/
    `BTreeSet<_, A>`/`VecDeque<_, A>`/`HashSet<_, _, A>`；
  - `algorithms.rs`/`community.rs` 的函数改为泛型 A 并接收 allocator，输出
    allocator-aware 容器；顺序与确定性保持不变；分析内部的数值 map/vec 同步接入；
  - 新增 `BumpListAlloc` 与 `Global` 的 Leiden section JSON、径向/架构布局坐标与
    两份 SVG 文本一致测试；
  - `graph_build.rs` 的 `name_counts` 由 `HashMap` 改为 `BTreeMap<_, _, A>`（仅查表，
    不依赖遍历顺序）。

## 保留的 Global 边界（经 #14 确认）

- GUI 内部状态与 nsh `SharedString`/组件 props（`src/gui/**` 未改动）。
- `PathBuf`/OS 路径、`std::env::args` CLI 参数、`std::thread`/`mpsc`、`run_blocking_`。
- `serde_json`/`serde`+TOML、`json_denco` 的 `Vec<u8>` 编码缓冲、git/cargo 子进程与
  网络响应/错误文本、CLI/解析错误 `String`。
- wire 类型的 `BTreeMap`/`BTreeSet` 容器壳保留 `Global`（键/值仍为 A 分配）；标准库
  BTreeMap 要求 `A: AllocatorClone`，与 denco 嵌套子机的 `A: Allocator` 冲突。
- `cqb_query` 保留 `schema_json`/`schema_json_pretty`/`schema_text`/`field_names`
  的 Global 便捷入口；`cqb_svr` 的任务响应编码缓冲为 json_denco 汇聚边界。

## 验证

- `cargo test --workspace`：通过。
- `cargo test -p cqb_navi`：16 个单元测试 + 2 个 CLI 测试通过。
- `cargo test -p cqb_navi --features gui`：49 个单元/GUI 测试 + 2 个 CLI 测试通过。
- `cargo test -p cqb_rs_scan`：30 项测试通过。
- `cargo test -p cqb_query`：8 项测试通过。
- `cargo test -p cqb_svr`：8 个单元 + 5 个集成测试通过。
- `cargo clippy --workspace --all-targets`、`cargo clippy -p cqb_navi --features gui
  --all-targets`：通过（仅既有 workspace manifest license 警告）。
- `python3 ../format_use_imports.py --check .`：通过（144 个文件）。
- 报告 JSON `cqb-architecture-report/v2` 与 SARIF 2.1.0 的现有形状断言继续通过；
  `BumpListAlloc` 与 `Global` 的报告/SARIF/布局/SVG 输出字节一致测试通过。

## 提交列表

- `25dfa76`、`ffecbcf`：cqb_query
- `bf87d66`：cqb_svr
- `70ba030`：rs_scan
- `2c2f1d8`、`9650fbf`：cqb_navi（主体 + 数值/索引容器）
