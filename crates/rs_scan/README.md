# rs_scan

服务于 CQB 的 Rust 源码扫描工具：把标签、符号、关系与文档位置整理成版本化快照或增量，
通过 `.cqb/cqb_svr.http.uds` 的 HTTP 接口提交给 `cqb_svr`（不直接访问数据库）。

## 能力

- 独立语法层：
  - `syntax/quick.rs` 用 tree-sitter 提取声明轮廓与原始注释 token；
  - `syntax/full.rs` 用 syn 提取完整 AST 符号与关系；
  - `syntax/token.rs` 只描述注释种类与字节范围。
- 注释/标签层（`comments/`）只消费语法层的注释 token：
  - 当前识别 `///`、`//!`、`/** */`、`/*! */`，标签语法保留 `@role::[define, operate]`、
    `@domain document, comment`、`@arch::layer` 等形态；
  - 标签解析与 `///` 形式解耦，后续可替换适配器支持 `/***cqb */` 等普通多行注释。
- 符号：mod、trait、enum、struct、union、fn、impl，以及 type/const/static/macro；
  记录名称、种类、文件内路径、crate/module 全路径、可见性、签名、文档、位置与内容指纹。
- 关系：`contains`、`impl`、`uses`、`calls`、`type_ref`、`depends`，以及语义关系
  `type_contains`（字段/变体类型包含）、`signature_depends`（函数签名依赖）、
  `type_depends`（关联函数向 owner 类型/trait 提升）、`external_depends`（外部 crate
  依赖）；带位置与解析状态。快照阶段按关系种类做 kind-aware 路径解析，外部目标归一化为
  crate 根（`std`/`core`/`alloc`/`proc_macro`、固定 prelude 表与 use 导入别名），
  泛型参数/`Self`/primitive 不产生语义边，未解析本地名称保持 `unresolved` 诊断；
  并补充 `mod foo;` 到 `foo.rs` 根模块的跨文件 contains 关系。
- 标签与文档：`@` 标签展开为 `TagKind::Meta` / `TagKind::User`，保留字节范围与 1-based 行列。
  扫描器只提交标签出现位置；用户标签由 `cidb` 收录进唯一词汇表，默认未批准，只有词汇表
  中已批准的标签才作为有效标签参与查询与分析。元标签是引擎内置枚举，不进入词汇表。
- 增量：文件内容指纹缓存；`refresh_async` 只重建变化文件；`set_file` 可在内存中更新单文件。
- 版本协议：`Snapshot` / `Delta` / `IndexRequest` / `IndexResponse`（共享类型定义在
  `cqb_core::indexing`），旧 `DeclSnapshot` / `DeclChange` / `IndexOp` 转换函数保留兼容。

## 扫描范围（`rs_scan` 可执行文件）

```text
rs_scan --socket <uds> [--root <dir>] --cargo <Cargo.toml>
rs_scan --socket <uds> [--root <dir>] --dir <目录>
rs_scan --socket <uds> [--root <dir>] --file <file.rs> [--lines a-b | --bytes a-b]
         [--init | --incremental [--base <rev>]] [--no-check] [--once]
```

- `--cargo`：读取 workspace members（支持 glob 与 exclude），扫描各成员目录下 `.rs` 文件。
- `--dir`：递归扫描目录下所有 `.rs` 文件。
- `--file`：只扫描指定文件；`--lines` 为 1-based 闭区间，`--bytes` 为左闭右开范围。
- 默认 `--init`：全量解析并提交 `IndexRequest::Snapshot`；`--incremental --base <rev>`
  （缺省 `HEAD`）用 `git diff --name-only` 与未跟踪文件确定脏文件，运行
  `cargo check --workspace --message-format=json`（可用 `--no-check` 跳过）并提交
  `IndexRequest::Delta`。仅文档/标签等非结构性变化走脏文件局部差分；符号结构、关系或
  字节范围变化升级为基线/当前全量快照差异。
- 版本元数据：git 分支/提交/父提交、工作区标记、构建检查状态与诊断。
- 默认在提交后保持进程存活；`--once` 扫描完即退出。

## 共享协议

`cqb_core::indexing` 定义 rs_scan 与 cqb_svr/cidb 之间的全部类型，均带 allocator 参数并
使用 `json_denco` 编解码：

- 版本化模型：`VersionMeta`、`SymbolSnapshot`、`RelationSnapshot`、`Snapshot`、`Delta`、
  `SymbolChange`、`RelationChange`、`CheckDiagnostic`；
- 请求响应：`IndexRequest`、`IndexResponse`、`HealthResponse`、`QueryRequest`、`QuerySpec`、
  `QueryResponse`、`HistoryRequest`、`HistoryResponse`；
- 扫描范围：`ScanScope`、`ScanRange`；
- 旧协议兼容：`DeclSnapshot`、`DeclChange`、`IndexOp`、`symbol_from_decl`。

## 模块

- `syntax/`：tree-sitter 快速轮廓、syn 完整符号/关系解析与注释 token；`syntax/full/` 按
  模型、位置/路径辅助、AST visitor、构建器、关系/遍历、解析与 use 收集拆分子模块；
- `semantics.rs`：关系目标种类匹配、泛型/primitive 排除、prelude 与外部 crate 分类；
- `comments/`：文档注释适配器与 `@` 标签语法；
- `parse.rs`：组合语法、注释与符号解析，生成 `FileOutline`；
- `context.rs`：从最近 `Cargo.toml` 推导 crate 与文件级模块路径；
- `model.rs`：`DocBlock`、`DeclTarget`、`OutlineItem`、`LabelHit`、`FileOutline` 等扫描结果；
- `project.rs`：compio 异步文件读取、指纹、可取消 future 与增量 `Scanner`；
- `protocol/`：轮廓到共享协议快照/增量的转换、快照解析与范围过滤/索引操作；
- `incremental.rs`：git 脏文件/版本/旧文件读取与 `cargo check` 诊断解析；
- `span.rs` / `error.rs`：位置类型与错误；
- `main.rs` / `cli.rs` / `run.rs` / `scope.rs` / `http.rs`：入口、CLI、扫描执行流程、扫描范围与
  UDS 提交入口；HTTP 传输与 JSON 编解码使用共享 `cqb_http`（compio 异步客户端 + `wire`）。

## 边界

- 调用/类型解析为语法级启发式（全路径、crate/module 前缀、唯一名匹配与文件级 use 别名
  展开），不绑定 rustc 内部；当前工具链无 rust-analyzer/SCIP，解析器评估见
  `dev-notes/2026-12-26-0139-parser-evaluation.md`。
- crate/module 路径依赖 `Cargo.toml` package 名与 `src/` 布局约定，尚未读取完整
  `cargo metadata` 目标信息。
- 不解析 `#[doc = "..."]` 属性形式的文档。
- 增量一次性模式以 git base 重建旧快照；常驻进程的变更通知/增量触发协议尚未接入。
- 全部文件 IO 使用 compio 异步接口；公开异步入口遵守 `abs_cancel` v0.2 +
  `gen_may_cancel_future` 约定（`.await` 或 `.may_cancel_with(token).await`）。
- 结果类型 allocator 化，扫描入口约束 `A: TrBumpListAlloc + AllocatorClone`，可使用
  `bumplist_alloc::BumpListAlloc`。
