# CQB-rs

CQB（Code Query Base）的 Rust 实现：扫描 Rust 项目源码，建立带版本的符号/关系/标签索引，
并通过后台服务与 CLI 向 coding agent 提供代码搜索与历史查询。

## 核心思想与愿景

CQB-rs 的核心定位不是静态符号检索，而是面向人机协同的代码结构索引与分析引擎。
它将 domain、layer 与 ability 视为从真实代码关系图中涌现出的结构抽象，
而非预设的目录规范：领域（Domain）：
- 由强内聚类型构成的社区簇（高模块度子图），承载相对封闭的数据模型与业务不变量；
- 分层（Layer）：由领域间签名级依赖（参数、返回值、接口/Trait 契约）诱导出的有向偏序或分层结构；
- 能力（Ability）：跨越多个分层的垂直调用流或端到端执行切片，体现某项完整业务/系统职责。


在此基础上，人工标签扮演的是意图锚点（Intent Anchors）而非先验分类器：
编写阶段记录第一手设计意图，缺失阶段则借助多维关系图（包含、签名依赖、调用、外部 crate 依赖）、
$k$-跳邻域查询与图聚类进行候选反推与一致性校验。
最终，Coding Agent 既能通过少量标签快速定位结构分布、抑制上下文噪声，也能在重构时以真实依赖图为依据校验标签是否漂移。

## Workspace

- `crates/cqb_core`：共享标签/位置/版本化索引协议与类型化查询模型（allocator 化 +
  `json_denco` 编解码）；
- `crates/rs_scan`：Rust 源码扫描器，产出初始化 `Snapshot` 或 `Delta`；
- `crates/cidb`：Turso FTS 存储层，封装版本、符号、关系、标签、历史与查询；
- `crates/cqb_svr`：UDS HTTP 服务，编排查询语法、cidb 与 rs_scan 子进程；
- `crates/cqb_query`：GitHub/Lucene 风格查询语法适配与 schema；
- `crates/cqb`：查询小工具（`query`/`refs`/`uses`/`calls`/`history`/`deps`/`schema`）；
- `crates/cqb_graph`：从服务抓取类型关系生成 SVG 与架构分析报告（JSON/SARIF）。

## 快速开始

```bash
cargo build --workspace

# 在目标 git 仓库中启动服务（会拉起 rs_scan 做初始化快照）
./target/debug/cqb_svr

# 另一个终端查询
./target/debug/cqb query 'kind:function tag:"@role::define"' --pretty
./target/debug/cqb refs 'some::Symbol'
./target/debug/cqb query 'contains:"cqb_core::labels::MetaLabel"' --pretty
./target/debug/cqb query 'depends:"cqb_core::indexing::symbol::SymbolId"' --pretty
./target/debug/cqb deps 'cqb_core::labels::MetaLabel' --depth 2 --kind type_contains --pretty
./target/debug/cqb history some_fn
./target/debug/cqb schema --help
```

语义关系、外部 crate 归一化、任意度数依赖查询与架构分析报告（层次方向、垂直流、DSM、
SCC、标签一致性与契约 SARIF）见 Issue #1 的实现说明与各 crate README：

```bash
# 生成类型关系 SVG 与架构分析 JSON/SARIF
./target/debug/cqb_graph --output docs/type-graph.svg
./target/debug/cqb_graph --output docs/type-graph.svg \
  --report architecture.json --format json --cluster scc
./target/debug/cqb_graph --report architecture.sarif --format sarif
# 重型分析推荐走异步任务并由 cqb_graph 驱动（HTTP 接口公开但不推荐直接调用）
./target/debug/cqb_graph --report architecture.json --async --cluster leiden
```

服务 socket 位于 `<repo>/.cqb/cqb_svr.http.uds`，Turso 数据库位于 `.cqb/cidb.db`。
增量扫描可手动执行：

```bash
./target/debug/rs_scan --root <repo> --socket <repo>/.cqb/cqb_svr.http.uds \
  --cargo Cargo.toml --incremental --base HEAD --once
```

## 设计文档

`dev-notes/` 保存当前草案、实现记录与 GitHub issue 索引约定；设计定稿与公开 API 变更
需按 `AGENTS.md` 走 issue 讨论。已知限制（Turso 预发布版本与 `branches` 厂商补丁、
FTS 分值排序、单 worker 并发、常驻增量通知、历史改名链等）见各 crate README 与
`dev-notes/2026-12-25-1817-overview.md`。

## 验收

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
python3 ../format_use_imports.py --check .
```
