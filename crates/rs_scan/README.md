# rs_scan

一个服务于 CQB 分析引擎的 Rust 项目源代码扫描工具。

逐项扫描 Rust 源码中 doc comment 里的标签，并把扫描结果整理成带位置信息的代码轮廓；
初始版本会启动为 `cqb_svr` 的子进程，把结果通过 `cqb_svr.http.uds` 的 HTTP 接口提交给
`cqb_svr`。

## 能力

- 用 tree-sitter 解析 Rust 声明（结构体、枚举、trait、impl、函数、模块、宏等）。
- 提取 doc comment 中的标签：
  - `@role::[define, operate]`、`@role::define` 是元标签列表，展开为多个
    `TagKind::Meta`；
  - `@domain document, comment`、`@ability display` 是用户标签列表（逗号分隔，允许
    尾逗号），展开为多个 `TagKind::User`；
  - 标签值使用 `TagKind` + `cqb_core::labels::MetaLabel` + 用户名表示；裸 `@role`、
    连字符和行尾多余内容视为非法并记录诊断。
  - `///`、`/** */` 为外置 doc，`//!`、`/*! */` 为内置 doc，两类都会收录。
- 每个文件缓存代码轮廓；`refresh_async` 只重新解析内容变化的文件，`set_file` 可在内存
  中更新单个文件。
- 通过 `cqb_rs_scan::protocol` 把轮廓转换为 `cqb_core::indexing` 的共享协议：
  `DeclSnapshot` / `DeclId` / `DeclChange` / `IndexOp`。`diff_declarations`（位于
  `cqb_core::indexing`）识别新增、删除、改名、移动、内容更新；`index_ops_between`
  把它们转换为幂等的 `Upsert` / `Remove`。
- 全部文件 IO 使用 compio 异步接口；公开异步入口遵守 `abs_cancel` v0.2 +
  `gen_may_cancel_future` 约定（`.await` 或 `.may_cancel_with(token).await`）。
- 结果类型 allocator 化：字符串为 `abs_str::String<A>`，容器带 allocator 参数；
  扫描入口约束 `A: TrBumpListAlloc + AllocatorClone`，可使用
  `bumplist_alloc::BumpListAlloc`。

## 扫描范围（rs_scan 可执行文件）

`rs_scan` 接收一个扫描范围：

```text
rs_scan --socket <uds> [--root <dir>] --cargo <Cargo.toml>
rs_scan --socket <uds> [--root <dir>] --dir <目录>
rs_scan --socket <uds> [--root <dir>] --file <file.rs> [--lines a-b | --bytes a-b]
```

- `--cargo`：读取 workspace members（支持 glob 与 exclude），扫描各成员目录下的 `.rs`
  文件；若清单本身是 package，也会扫描该包目录。
- `--dir`：递归扫描目录下所有 `.rs` 文件。
- `--file`：只扫描指定文件；`--lines` 是 1-based、两端包含的行范围，`--bytes` 是
  左闭右开的字节范围。范围用于筛选参与提交的声明变化。
- 默认在提交完初始索引后保持进程存活；`--once` 便于测试时扫描完即退出。

## 共享协议

`cqb_core::indexing` 定义 rs_scan 与 cqb_svr 之间的全部数据模型，均带 allocator 参数并
派生 `denco_macro` 的 `Encode`/`Decode`，使用 `json_denco` 做 JSON 编解码：

- `DeclId` / `DeclSnapshot` / `TagOccurrence`
- `DeclChange` / `IndexOp` / `IndexUpdate` / `IndexUpdateResponse`
- `QueryRequest` / `QueryResponse` / `SearchHit`
- `ScanScope` / `ScanRange`
- `ErrorResponse` / `HealthResponse`

`TagOccurrence::meta` 直接使用 `cqb_core::labels::MetaLabel`；`DeclKind`、`TagKind` 与
`MetaLabel` 在 JSON 中编码为可读字符串（如 `"struct"`、`"meta"`、`"role::define"`）。

## 模块

- `span`：`SourcePath`、`SourceSpan`、`TextRange`、`SourcePos` 与行列换算；
- `doc`：doc comment 行拆分与标签语法解析；
- `model`：`DocBlock`、`DeclTarget`、`OutlineItem`、`LabelHit`、`FileOutline`、
  `ScanDelta` 等扫描结果类型；
- `rust`：tree-sitter 解析、doc 与声明关联、命中展开；
- `project`：compio 异步文件读取、文件指纹、可取消 future 与增量 `Scanner`；
- `protocol`：扫描结果与 `cqb_core::indexing` 协议之间的转换与声明级变化操作；
- `error`：`ScanError`。
- 可执行入口位于 `src/main.rs`，扫描范围、目录解析在 `src/scope.rs`，UDS HTTP 客户端在
  `src/http.rs`。

## 边界

- 只扫描 Rust 源码，暂不解析 `Cargo.toml` 之外的构建配置细节。
- 暂不推导跨文件的 crate 模块路径；`DeclTarget::path` 只表示文件内的语法路径
  （例如 `RoleLabel::meta`）。
- 不解析 `#[doc = "..."]` 属性形式的文档。
- 暂不持久化索引；`rs_scan` 重连/主动变更通知功能后续再加。
