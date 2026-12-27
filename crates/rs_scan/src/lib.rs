//! `cqb_rs_scan`：扫描 Rust 源码中的 `@` 文档标签，并维护可增量更新的代码轮廓。
//!
//! # 扫描内容
//!
//! - doc comment 中以 `@` 开头的标签行：
//!   - `@role::[define, operate]` 是元标签列表，展开为多个元标签；
//!   - `@domain document, comment` 是用户标签列表（逗号分隔，允许尾逗号）；
//!   - 元标签与用户标签都统一成 `TagKind` + [`cqb_core::labels::MetaLabel`] + 用户名；
//! - 标签所在的文档块、字节范围与 1-based 行列号；
//! - 文档关联的 Rust 声明（类型、函数、模块等）及其文件内语法路径；
//! - 每个文件的代码轮廓，供增量重建使用。
//!
//! 第一版只扫描 Rust 源码，不解析 `Cargo.toml`；跨文件的 crate 模块路径也暂不推导。
//!
//! # 增量扫描
//!
//! [`Scanner`] 按文件缓存 [`FileOutline`]；[`Scanner::refresh_async`] 只重新解析内容
//! 发生变化的文件，未变文件直接复用已有轮廓，并通过 [`ScanDelta`] 报告增删改。
//! [`Scanner::set_file`] 用于在内存中更新单个文件。
//!
//! # 异步 IO 与取消
//!
//! 扫描器不枚举目录：调用方把要扫描的文件列表传给 [`Scanner::scan_all_async`] 或
//! [`Scanner::refresh_async`]。扫描根校验通过 `compio::fs::metadata` 完成，文件内容
//! 读取通过 `compio::fs::read` 完成，全部文件系统访问都是 compio 异步接口。
//!
//! 公开异步入口按 `abs_cancel` v0.2 约定不强制接收取消令牌，而是返回 `{Op}Async`
//! 类型（例如 [`ScanAllAsync`]）：不需要取消时直接 `.await`；需要取消时先
//! `.may_cancel_with(token)` 再 `.await`，取消会映射为 [`ScanError::Cancelled`]。
//! 异步入口必须运行在 compio 运行时内。
//!
//! # allocator
//!
//! 公共结果类型接受 allocator 类型参数 `A`（默认 [`alloc::alloc::Global`]），字符串使用
//! [`abs_str::String<A>`]，容器使用带 allocator 的 `Vec`。扫描入口要求
//! `A: `[`bumplist_alloc::TrBumpListAlloc`]` + `[`core::alloc::AllocatorClone`]，
//! 调用者可直接传入 `bumplist_alloc::BumpListAlloc`。
//!
//! # 示例
//!
//! ```no_run
//! use abs_cancel::{NonCancellableToken, TrMayCancel};
//! use bumplist_alloc::{BumpListAlloc, PageSize};
//! use cqb_rs_scan::Scanner;
//! use std::path::{Path, PathBuf};
//!
//! # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
//! let alloc = BumpListAlloc::new(PageSize::P64K)?;
//! let mut scanner = Scanner::new_in_async(Path::new("crates/cqb_core"), alloc).await?;
//! let files = vec![PathBuf::from("src/lib.rs"), PathBuf::from("src/labels.rs")];
//! // 不可取消路径 / non-cancellable path
//! scanner.scan_all_async(&files).await?;
//! // 可取消路径 / cancellable path（取消错误为 ScanError::Cancelled）
//! scanner
//!     .refresh_async(&files)
//!     .may_cancel_with(NonCancellableToken::new())
//!     .await?;
//! for hit in scanner.hits() {
//!     println!(
//!         "{}:{} {:?} {:?} {:?}",
//!         hit.file.as_str(),
//!         hit.tag.span.start.line,
//!         hit.tag.kind,
//!         hit.tag.meta,
//!         hit.tag.label.as_ref().map(|label| label.as_str()),
//!     );
//! }
//! # Ok(())
//! # }
//! ```

#![feature(allocator_ext, btreemap_alloc, impl_trait_in_assoc_type)]

extern crate alloc;

mod comments;
mod context;
mod error;
pub mod incremental;
mod model;
mod parse;
mod project;
pub mod protocol;
mod semantics;
mod syntax;
mod span;

pub use cqb_core::{indexing::TagKind, labels::MetaLabel};
pub use error::ScanError;
pub use incremental::{
    CheckRun, GitInfo, git_changed_files, git_changed_files_with, git_info, git_info_with,
    git_repo_root, git_rev_parse, git_rev_parse_with, git_show_file, git_show_file_with,
    parse_cargo_check_output, run_cargo_check,
};
pub use model::{
    DeclKind, DeclTarget, DiagnosticKind, DocBlock, FileFingerprint, FileOutline, FileUpdate,
    LabelHit, OutlineItem, ScanDelta, ScanDiagnostic, Tag,
};
pub use project::{RefreshAsync, ScanAllAsync, Scanner, ScannerNewAsync};
pub use span::{SourcePath, SourcePos, SourceSpan, TextRange};
