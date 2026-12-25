//! 源码位置类型。
//!
//! 所有位置都以 UTF-8 字节偏移和 1-based 行列号表示；行列号中的列按 Unicode
//! 标量计数，便于直接展示在编辑器中。

use alloc::{alloc::Global, vec::Vec};
use core::{
    alloc::Allocator,
    fmt,
    hash::{Hash, Hasher},
};

use abs_str::String as AbsString;

/// UTF-8 文件内的字节范围，左闭右开。
///
/// @ability scan
/// @domain rs_scan_scan_position
/// @layer rs_scan_scan_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TextRange {
    /// 起始字节偏移（包含）。
    pub start: usize,
    /// 结束字节偏移（不包含）。
    pub end: usize,
}

/// 1-based 行列位置。
///
/// @role::define
/// @ability scan
/// @domain rs_scan_scan_position, rs_scan_scan_line
/// @layer rs_scan_scan_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SourcePos {
    /// 行号，从 1 开始。
    pub line: u32,
    /// 列号，从 1 开始，按 Unicode 标量计数。
    pub column: u32,
}

/// 相对于扫描根的源文件路径。
///
/// 路径文本必须是 UTF-8，并以 `/` 分隔。底层字符串由调用者的 allocator `A`
/// 分配，因此结果可以落在 `bumplist_alloc::BumpListAlloc` 等 arena 中。
///
/// @role::define
/// @ability scan
/// @domain rs_scan_scan_path, rs_scan_scan_file
/// @layer rs_scan_scan_layer
pub struct SourcePath<A: Allocator = Global> {
    inner_: AbsString<A>,
}

impl<A: Allocator> SourcePath<A> {
    /// 使用给定 allocator 构造一条源文件路径。
    ///
    /// 调用者应传入相对扫描根、以 `/` 分隔的路径；本函数不做规范化和校验。
    ///
    /// @role::operate
    pub fn from_str_in(path: &str, alloc: A) -> Self {
        Self {
            inner_: AbsString::from_str_in(path, alloc),
        }
    }

    /// 以字符串切片读取路径文本。
    ///
    /// @role::operate
    pub fn as_str(&self) -> &str {
        self.inner_.as_str()
    }
}

impl<A: Allocator + Clone> Clone for SourcePath<A> {
    fn clone(&self) -> Self {
        Self {
            inner_: self.inner_.clone(),
        }
    }
}

impl<A: Allocator> fmt::Debug for SourcePath<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl<A: Allocator> fmt::Display for SourcePath<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl<A: Allocator> PartialEq for SourcePath<A> {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl<A: Allocator> Eq for SourcePath<A> {}

impl<A: Allocator> PartialOrd for SourcePath<A> {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl<A: Allocator> Ord for SourcePath<A> {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl<A: Allocator> Hash for SourcePath<A> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

/// 源码中的一段位置：文件、字节范围与起止行列。
///
/// @ability scan
/// @domain rs_scan_scan_position, rs_scan_scan_source
/// @layer rs_scan_scan_layer
pub struct SourceSpan<A: Allocator = Global> {
    /// 所属源文件。
    pub file: SourcePath<A>,
    /// 文件内的字节范围。
    pub range: TextRange,
    /// 起始位置。
    pub start: SourcePos,
    /// 结束位置。
    pub end: SourcePos,
}

impl<A: Allocator + Clone> Clone for SourceSpan<A> {
    fn clone(&self) -> Self {
        Self {
            file: self.file.clone(),
            range: self.range,
            start: self.start,
            end: self.end,
        }
    }
}

impl<A: Allocator> fmt::Debug for SourceSpan<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SourceSpan")
            .field("file", &self.file)
            .field("range", &self.range)
            .field("start", &self.start)
            .field("end", &self.end)
            .finish()
    }
}

impl<A: Allocator> PartialEq for SourceSpan<A> {
    fn eq(&self, other: &Self) -> bool {
        self.file == other.file
            && self.range == other.range
            && self.start == other.start
            && self.end == other.end
    }
}

impl<A: Allocator> Eq for SourceSpan<A> {}

impl<A: Allocator + Clone> SourceSpan<A> {
    /// 由字节范围构造位置，并用行首索引换算起止行列。
    pub(crate) fn from_range_(
        file: &SourcePath<A>,
        range: TextRange,
        source: &str,
        line_index: &LineIndex<A>,
    ) -> Self {
        Self {
            file: file.clone(),
            range,
            start: line_index.pos_(source, range.start),
            end: line_index.pos_(source, range.end),
        }
    }
}

/// 行首字节偏移表，用于把字节偏移换算为 1-based 行列号。
///
/// @ability scan
/// @domain rs_scan_scan_source, rs_scan_scan_line, rs_scan_scan_position
/// @layer rs_scan_scan_layer
pub(crate) struct LineIndex<A: Allocator> {
    starts_: Vec<usize, A>,
}

impl<A: Allocator + Clone> LineIndex<A> {
    /// 为源码建立行首索引；`starts_` 的第 0 项为 0，之后每项是某个 `\n` 后的偏移。
    pub(crate) fn new_(source: &str, alloc: &A) -> Self {
        let mut starts_ = Vec::new_in(A::clone(alloc));
        starts_.push(0usize);
        for (offset, byte) in source.bytes().enumerate() {
            if byte == b'\n' {
                starts_.push(offset + 1);
            }
        }
        Self { starts_ }
    }

    /// 把字节偏移换算成 1-based 行列号。
    ///
    /// `byte` 必须落在 `source` 的字符边界上。
    pub(crate) fn pos_(&self, source: &str, byte: usize) -> SourcePos {
        let index = self
            .starts_
            .partition_point(|start| *start <= byte)
            .saturating_sub(1);
        let line_start = self.starts_[index];
        let column = source[line_start..byte].chars().count() + 1;
        SourcePos {
            line: u32::try_from(index + 1).unwrap_or(u32::MAX),
            column: u32::try_from(column).unwrap_or(u32::MAX),
        }
    }
}
