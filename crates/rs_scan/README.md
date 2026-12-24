# rs_scan

一个服务于 CQB 分析引擎的 Rust 项目源代码扫描工具。

逐项扫描项目中如下的内容：
* Rust 源代码中的 doc comment 部分（位置行号、以及相关代码片段的行号）
* 带有 CQB 引擎感兴趣的格式内容，通常以 `@` 开头。

得到这些信息后，将这些信息提交给 `cqb_svr`（提交部分尚未实现）。

## 第一版能力

- 用 tree-sitter 解析 Rust 源码，建立代码轮廓（结构体、枚举、trait、impl、函数、模块等）。
- 提取 doc comment 中以 `@` 开头的标签行：
  - 语法：`@` + 小写元标签 + 可选的 `::` 与用户标签列表；
  - 用户标签列表可以是单个标识符（`@role::define`），也可以是中括号包围的逗号分隔列表
    （`@role::[define, integrate]`）；
  - 换行终结一个标签语法单元，每行至多一个标签；
  - 外置文档（`///`、`/** */`）与内置文档（`//!`、`/*! */`）都会收录。
- 记录标签、所属文档块及其关联的 Rust 声明：文件、字节范围、1-based 行列号、声明种类、
  文件内语法路径与签名文本。没有后续声明可关联的标签文档会保留为游离文档（`target` 为
  `None`），不合法的标签行记录为诊断。
- 增量扫描：`Scanner` 按文件缓存代码轮廓。`refresh_async()` 只重新解析内容变化的文件，
  未变文件复用旧轮廓，并返回增删改的 `ScanDelta`；`set_file()` 可在内存中更新单个文件。
- 全部文件系统 IO 都走 compio 异步接口：扫描根校验使用 `compio::fs::metadata`，文件
  metadata 与内容读取使用 `compio::fs::metadata` / `compio::fs::read`。扫描器不枚举目录，
  待扫描的文件列表由调用方传入。
- 异步入口遵守 `abs_cancel` v0.2 + `gen_may_cancel_future` 约定：不强制接收取消令牌，
  而是返回 `{Op}Async` 类型。调用方 `.await` 即可执行；需要取消时先
  `.may_cancel_with(token)` 再 `.await`，取消映射为 `ScanError::Cancelled`。
- 结果类型全部 allocator 化：字符串使用 `abs_str::String<A>`，容器使用带 allocator 的
  `Vec` / `BTreeMap`，默认参数为 `Global`。扫描入口约束
  `A: TrBumpListAlloc + AllocatorClone`，可直接传入 `bumplist_alloc::BumpListAlloc`。

## 使用示例

```rust,ignore
use abs_cancel::{NonCancellableToken, TrMayCancel};
use bumplist_alloc::{BumpListAlloc, PageSize};
use cqb_rs_scan::Scanner;
use std::path::{Path, PathBuf};

let alloc = BumpListAlloc::new(PageSize::P64K)?;
let mut scanner = Scanner::new_in_async(Path::new("crates/cqb_core"), alloc).await?;
let files = vec![
    PathBuf::from("src/lib.rs"),
    PathBuf::from("src/labels.rs"),
    PathBuf::from("src/history.rs"),
    PathBuf::from("src/indexing/mod.rs"),
];
scanner.scan_all_async(&files).await?;
for hit in scanner.hits() {
    println!(
        "{}:{} @{}::{:?} -> {:?}",
        hit.file.as_str(),
        hit.tag.span.start.line,
        hit.tag.meta.as_str(),
        hit.tag.labels.iter().map(|label| label.as_str()).collect::<Vec<_>>(),
        hit.target.as_ref().and_then(|target| target.name.as_ref()).map(|name| name.as_str()),
    );
}

// 文件改动后只重建受影响的文件；需要取消时改用 may_cancel_with(token)
let delta = scanner
    .refresh_async(&files)
    .may_cancel_with(NonCancellableToken::new())
    .await?;
assert!(delta.modified.len() <= 1);
```

`new_in_async`、`scan_all_async`、`refresh_async` 必须运行在 compio 运行时内；测试使用
`#[compio::test]`。

以 `cqb_core` 为样例时共得到 8 处标签命中，涉及 7 个声明；代码字符串字面量中的
`"@role::define"` 等不会被当作标签。

## 第一版的边界

- 只扫描 Rust 源码，暂不解析 `Cargo.toml`。
- 不做目录枚举：调用方负责给出文件列表（例如自己实现 gitignore 过滤与目录遍历）。
- 暂不推导跨文件的 crate 模块路径；`DeclTarget::path` 只表示文件内的语法路径
  （例如 `RoleLabel::meta`）。
- 不解析 `#[doc = "..."]` 属性形式的文档。
- 暂不持久化索引，也不做文件内 tree-sitter 的增量重解析；项目级增量按文件复用已足够快。

## 模块

- `span`：`SourcePath`、`SourceSpan`、`TextRange`、`SourcePos` 与行列换算；
- `doc`：doc comment 行拆分与标签语法解析；
- `model`：`Tag`、`DocBlock`、`DeclTarget`、`OutlineItem`、`LabelHit`、`FileOutline`、
  `ScanDelta` 等结果类型；
- `rust`：tree-sitter 解析、doc 与声明关联、命中展开；
- `project`：compio 异步文件读取、文件指纹、可取消 future 与增量 `Scanner`；
- `error`：`ScanError`。
