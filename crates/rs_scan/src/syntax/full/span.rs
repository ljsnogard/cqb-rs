//! 源码位置与空白折叠辅助。

use core::alloc::Allocator;

use abs_str::String as AbsString;
use cqb_core::indexing::{SourcePos as WirePos, SourceSpan as WireSpan, TextRange as WireRange};
use proc_macro2::Span;

use crate::span::{LineIndex, SourcePath, TextRange};

/// 把 proc-macro2 span 转为源码字节范围。
pub(super) fn range_of_span_(span: Span) -> TextRange {
    let range = span.byte_range();
    if range.start <= range.end {
        TextRange {
            start: range.start,
            end: range.end,
        }
    } else {
        TextRange { start: 0, end: 0 }
    }
}

/// 把字节下标调整到字符边界。
fn boundary_floor_(source: &str, index: usize) -> usize {
    let mut index = index.min(source.len());
    while index > 0usize && !source.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// 把字节范围夹到源码长度并构造源码位置。
pub(super) fn source_span_of_<A: Allocator + Clone>(
    file: &SourcePath<A>,
    source: &str,
    line_index: &LineIndex<A>,
    range: TextRange,
    alloc: &A,
) -> WireSpan<A> {
    let start = boundary_floor_(source, range.start);
    let end = range.end.min(source.len()).max(start);
    let end = boundary_floor_(source, end);
    let start_pos = line_index.pos_(source, start);
    let end_pos = line_index.pos_(source, end);
    WireSpan {
        file: AbsString::from_str_in(file.as_str(), A::clone(alloc)),
        range: WireRange {
            start: u64::try_from(start).unwrap_or(u64::MAX),
            end: u64::try_from(end).unwrap_or(u64::MAX),
        },
        start: WirePos {
            line: start_pos.line,
            column: start_pos.column,
        },
        end: WirePos {
            line: end_pos.line,
            column: end_pos.column,
        },
    }
}

/// 把本地源码位置转换为协议位置。
pub(super) fn wire_span_from_local_<A: Allocator + Clone>(
    span: &crate::span::SourceSpan<A>,
    alloc: &A,
) -> WireSpan<A> {
    WireSpan {
        file: AbsString::from_str_in(span.file.as_str(), A::clone(alloc)),
        range: WireRange {
            start: u64::try_from(span.range.start).unwrap_or(u64::MAX),
            end: u64::try_from(span.range.end).unwrap_or(u64::MAX),
        },
        start: WirePos {
            line: span.start.line,
            column: span.start.column,
        },
        end: WirePos {
            line: span.end.line,
            column: span.end.column,
        },
    }
}

/// 构造本地源码位置（用于诊断）。
pub(super) fn local_span_of_<A: Allocator + Clone>(
    file: &SourcePath<A>,
    source: &str,
    line_index: &LineIndex<A>,
    range: TextRange,
) -> crate::span::SourceSpan<A> {
    let start = boundary_floor_(source, range.start);
    let end = boundary_floor_(source, range.end.min(source.len()).max(start));
    crate::span::SourceSpan::from_range_(
        file,
        TextRange { start, end },
        source,
        line_index,
    )
}

/// 折叠空白为单行文本。
pub(super) fn collapse_ws_<A: Allocator + Clone>(source: &str, range: TextRange, alloc: &A) -> AbsString<A> {
    let mut out = AbsString::new_in(A::clone(alloc));
    let mut pending_space = false;
    let start = range.start.min(source.len());
    let end = range.end.min(source.len()).max(start);
    for ch in source[start..end].chars() {
        if ch.is_whitespace() {
            if !out.as_str().is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

