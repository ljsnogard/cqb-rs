//! 扫描错误类型。

use core::{alloc::Allocator, fmt};
use std::{io, path::Path};

use abs_str::String as AbsString;
use alloc::alloc::Global;

use crate::span::SourcePath;

/// 扫描 Rust 源码或维护增量索引时出现的错误。
///
/// 错误中的路径文本同样由 allocator `A` 分配。
///
/// @role::define
/// @ability scan
/// @domain diagnostic
/// @layer acquisition_layer
pub enum ScanError<A: Allocator = Global> {
    /// 读取目录、文件或元数据失败。
    Io {
        /// 出错路径（可能不是 UTF-8，因此使用宽松转换后的文本）。
        path: AbsString<A>,
        /// 底层 I/O 错误。
        source: io::Error,
    },
    /// 路径不是有效的 UTF-8。
    NonUtf8Path {
        /// 经宽松转换后的路径文本。
        lossy: AbsString<A>,
    },
    /// 源文件内容不是有效的 UTF-8。
    InvalidUtf8 {
        /// 源文件路径。
        path: SourcePath<A>,
        /// UTF-8 校验错误。
        error: core::str::Utf8Error,
    },
    /// 扫描根路径不是目录。
    RootNotDirectory {
        /// 扫描根路径文本。
        path: AbsString<A>,
    },
    /// 待更新文件不在扫描根目录内。
    PathOutsideRoot {
        /// 越界的路径文本。
        path: AbsString<A>,
    },
    /// tree-sitter 无法解析源文件。
    ParseFailed {
        /// 源文件路径。
        path: SourcePath<A>,
    },
    /// 操作被调用者的取消令牌取消。
    Cancelled,
}

impl<A: Allocator> ScanError<A> {
    /// 构造 [`ScanError::Io`]，把路径按 UTF-8 宽松转换为 allocator 字符串。
    pub(crate) fn io_<P: AsRef<Path>>(path: P, source: io::Error, alloc: A) -> Self {
        let lossy = path.as_ref().to_string_lossy();
        Self::Io {
            path: AbsString::from_str_in(&lossy, alloc),
            source,
        }
    }

    /// 构造 [`ScanError::NonUtf8Path`]，把路径按 UTF-8 宽松转换为 allocator 字符串。
    pub(crate) fn non_utf8_path_(path: &Path, alloc: A) -> Self {
        let lossy = path.to_string_lossy();
        Self::NonUtf8Path {
            lossy: AbsString::from_str_in(&lossy, alloc),
        }
    }
}

impl<A: Allocator> fmt::Debug for ScanError<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => f
                .debug_struct("ScanError::Io")
                .field("path", path)
                .field("source", source)
                .finish(),
            Self::NonUtf8Path { lossy } => f
                .debug_struct("ScanError::NonUtf8Path")
                .field("lossy", lossy)
                .finish(),
            Self::InvalidUtf8 { path, error } => f
                .debug_struct("ScanError::InvalidUtf8")
                .field("path", path)
                .field("error", error)
                .finish(),
            Self::RootNotDirectory { path } => f
                .debug_struct("ScanError::RootNotDirectory")
                .field("path", path)
                .finish(),
            Self::PathOutsideRoot { path } => f
                .debug_struct("ScanError::PathOutsideRoot")
                .field("path", path)
                .finish(),
            Self::ParseFailed { path } => f
                .debug_struct("ScanError::ParseFailed")
                .field("path", path)
                .finish(),
            Self::Cancelled => f.write_str("ScanError::Cancelled"),
        }
    }
}

impl<A: Allocator> fmt::Display for ScanError<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "访问 {path} 时发生 I/O 错误：{source}"),
            Self::NonUtf8Path { lossy } => write!(f, "路径不是有效的 UTF-8：{lossy}"),
            Self::InvalidUtf8 { path, error } => {
                write!(f, "源文件 {path} 不是有效的 UTF-8：{error}")
            }
            Self::RootNotDirectory { path } => {
                write!(f, "扫描根路径不是目录：{path}")
            }
            Self::PathOutsideRoot { path } => {
                write!(f, "文件路径不在扫描根目录内：{path}")
            }
            Self::ParseFailed { path } => {
                write!(f, "tree-sitter 无法解析源文件：{path}")
            }
            Self::Cancelled => f.write_str("操作已取消"),
        }
    }
}

impl<A: Allocator> std::error::Error for ScanError<A> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：`ScanError::io_` 保留原始路径与 IO 错误来源。
    /// Test goal: `ScanError::io_` preserves the original path and IO error source.
    ///
    /// - 手段：用 `NotFound` IO 错误调用 `ScanError::<Global>::io_` 并匹配 `Io` 变体。
    /// - 判定：路径文本为 `src/lib.rs`，错误种类为 `NotFound`。
    /// - Method: call `ScanError::<Global>::io_` with a `NotFound` IO error and match the
    ///   `Io` variant.
    /// - Verdict: the path text is `src/lib.rs` and the error kind is `NotFound`.
    #[test]
    fn io_error_keeps_path_and_source_() {
        let error = ScanError::<Global>::io_(
            "src/lib.rs",
            io::Error::new(io::ErrorKind::NotFound, "missing"),
            Global,
        );
        match error {
            ScanError::Io { path, source } => {
                assert_eq!(path.as_str(), "src/lib.rs");
                assert_eq!(source.kind(), io::ErrorKind::NotFound);
            }
            other => panic!("应得到 Io 错误：{other:?}"),
        }
    }
}
