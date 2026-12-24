//! `cqb_rs_scan`：扫描 Rust 源码中的 `@` 文档标签，并维护可增量更新的代码轮廓。
//!
//! # 扫描内容
//!
//! - doc comment 中以 `@` 开头的标签行，语法为 `@` + 小写元标签 + 可选
//!   `::` 与用户标签列表（单个标识符，或 `[a, b, ...]`）；
//! - 标签所在的文档块、字节范围与 1-based 行列号；
//! - 文档关联的 Rust 声明（类型、函数、模块等）及其文件内语法路径；
//! - 每个文件的代码轮廓，供增量重建使用。
//!
//! 第一版只扫描 Rust 源码，不解析 `Cargo.toml`；跨文件的 crate 模块路径也暂不推导。
//!
//! # 增量扫描
//!
//! [`Scanner`] 按文件缓存 [`FileOutline`]；[`Scanner::refresh`] 只重新解析内容发生
//! 变化的文件，未变文件直接复用已有轮廓，并通过 [`ScanDelta`] 报告增删改。
//! [`Scanner::set_file`] 用于在内存中更新单个文件。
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
//! use bumplist_alloc::{BumpListAlloc, PageSize};
//! use cqb_rs_scan::Scanner;
//! use std::path::Path;
//!
//! let alloc = BumpListAlloc::new(PageSize::P64K)?;
//! let mut scanner = Scanner::new_in(Path::new("."), alloc)?;
//! scanner.scan_all()?;
//! for hit in scanner.hits() {
//!     println!("{}: {}", hit.file.as_str(), hit.tag.raw.as_str());
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![feature(allocator_ext, btreemap_alloc)]

extern crate alloc;

mod doc;
mod error;
mod model;
mod project;
mod rust;
mod span;

pub use error::ScanError;
pub use model::{
    DeclKind, DeclTarget, DiagnosticKind, DocBlock, FileFingerprint, FileOutline, FileUpdate,
    LabelHit, OutlineItem, ScanDelta, ScanDiagnostic, Tag,
};
pub use project::Scanner;
pub use span::{SourcePath, SourcePos, SourceSpan, TextRange};
