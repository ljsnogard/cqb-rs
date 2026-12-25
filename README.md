# CQB-rs

CQB（Code Query Base）的 Rust 实现：扫描 Rust 项目源码，建立带版本的符号/关系/标签索引，
并通过后台服务与 CLI 向 coding agent 提供代码搜索与历史查询。

## 核心思想与愿景

`domain`、`layer`、`ability` 并不是先验的目录名，而是对类型之间真实关系做聚类分析后得到的结构：

- 类型之间联系特别紧密时，它们会形成簇，这个簇可以成为一个 **domain**；
- 如果 `domain` 之间的联系主要体现在函数的参数和返回值等签名依赖上，这些联系就对应分层，形成 **layer**；
- 如果分层之间存在明显的多条垂直流，这些流进一步形成不同的 **ability**。

人类的抽象能力可以给这些簇命名，这也是我们最初尝试直接给类型打 `domain`/`layer` 标签的原因。但标签本质上是聚类结果的人工标记：它最好在编写代码的当下就记录下来，以保存第一手需求和思路；如果编写时没有记录，代码完成后也应该能够借助类型关系反推出来。

因此，CQB-rs 不只做符号搜索：它需要准确表达类型之间的包含、签名依赖、调用和外部 crate 依赖，提供任意度数的依赖查询和聚类/分层分析能力，使这些标签既能被真实代码关系支撑和校验，也能让后续开发与维护的 coding agent 通过简单的标签快速掌握复杂的类型关系分布，降低写代码时的信息杂音。

## Workspace

- `crates/cqb_core`：共享标签/位置/版本化索引协议与类型化查询模型（allocator 化 +
  `json_denco` 编解码）；
- `crates/rs_scan`：Rust 源码扫描器，产出初始化 `Snapshot` 或 `Delta`；
- `crates/cidb`：Turso FTS 存储层，封装版本、符号、关系、标签、历史与查询；
- `crates/cqb_svr`：UDS HTTP 服务，编排查询语法、cidb 与 rs_scan 子进程；
- `crates/cqb_query`：GitHub/Lucene 风格查询语法适配与 schema；
- `crates/cqb`：查询小工具（`query`/`refs`/`uses`/`calls`/`history`/`schema`）。

## 快速开始

```bash
cargo build --workspace

# 在目标 git 仓库中启动服务（会拉起 rs_scan 做初始化快照）
./target/debug/cqb_svr

# 另一个终端查询
./target/debug/cqb query 'kind:function tag:"@role::define"' --pretty
./target/debug/cqb refs 'some::Symbol'
./target/debug/cqb history some_fn
./target/debug/cqb schema --help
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
