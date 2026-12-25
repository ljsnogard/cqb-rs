//! 注释适配器：从语法层给出的原始注释 token 中识别文档注释并生成 [`DocBlock`]。
//!
//! 标签解析不绑定 `///`：当前适配器识别 Rust 的 `///`、`//!`、`/** */`、`/*! */`，
//! 以后要支持 `/***cqb */` 等普通多行注释时，只需替换这里的适配规则。

use alloc::vec::Vec;
use core::alloc::Allocator;

use abs_str::String as AbsString;

use crate::{
    model::{DiagnosticKind, DocBlock, ScanDiagnostic, Tag},
    span::{LineIndex, SourcePath, SourceSpan, TextRange},
    syntax::{CommentKind, CommentToken},
};

use super::tags::parse_tag_text_;

/// doc comment 的种类。
///
/// @role::define
/// @ability analyze
/// @domain rs_scan_analyze_document, rs_scan_analyze_comment
/// @layer rs_scan_analyze_layer
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DocKind {
    /// `///` 外置行文档。
    OuterLine,
    /// `//!` 内置行文档。
    InnerLine,
    /// `/** */` 外置块文档。
    OuterBlock,
    /// `/*! */` 内置块文档。
    InnerBlock,
}

/// 一段尚未解析的 doc comment 原始范围。
///
/// @role::define
/// @ability analyze
/// @domain rs_scan_analyze_document, rs_scan_analyze_text
/// @layer rs_scan_analyze_layer
pub(crate) struct RawDoc {
    /// 文档种类。
    pub(crate) kind_: DocKind,
    /// 整个注释节点（含注释标记）的字节范围。
    pub(crate) node_range_: TextRange,
    /// 注释内容的字节范围（不含注释标记与 `*/`）。
    pub(crate) content_range_: TextRange,
}

/// 从语法层的原始注释 token 识别文档注释。
///
/// 普通注释返回 `None`；行注释节点可能包含行尾换行，这里会先去掉它再判断标记。
pub(crate) fn raw_doc_from_comment_(token: &CommentToken, source: &str) -> Option<RawDoc> {
    let start = token.node_range_.start;
    let end = token.node_range_.end.min(source.len());
    let raw = source.get(start..end)?;
    match token.kind_ {
        CommentKind::Line => {
            let line = raw.strip_suffix('\n').unwrap_or(raw);
            let line = line.strip_suffix('\r').unwrap_or(line);
            let (kind_, marker_len) = if line.starts_with("////") || !line.starts_with('/') {
                return None;
            } else if line.starts_with("///") {
                (DocKind::OuterLine, 3usize)
            } else if line.starts_with("//!") {
                (DocKind::InnerLine, 3usize)
            } else {
                return None;
            };
            let content_start = start + marker_len;
            let content_end = start + line.len();
            Some(RawDoc {
                kind_,
                node_range_: TextRange {
                    start,
                    end: start + line.len(),
                },
                content_range_: TextRange {
                    start: content_start,
                    end: content_end,
                },
            })
        }
        CommentKind::Block => {
            if !raw.ends_with("*/") {
                return None;
            }
            let (kind_, marker_len) = if raw.starts_with("/**/") || raw.starts_with("/***") {
                return None;
            } else if raw.starts_with("/**") {
                (DocKind::OuterBlock, 3usize)
            } else if raw.starts_with("/*!") {
                (DocKind::InnerBlock, 3usize)
            } else {
                return None;
            };
            let close = raw.rfind("*/")?;
            let content_start = start + marker_len;
            let content_end = start + close;
            Some(RawDoc {
                kind_,
                node_range_: TextRange { start, end },
                content_range_: TextRange {
                    start: content_start,
                    end: content_end.max(content_start),
                },
            })
        }
    }
}

/// 解析过程中的文档输出目标。
///
/// @role::operate
/// @ability analyze
/// @domain rs_scan_analyze_document, rs_scan_analyze_tag
/// @layer rs_scan_analyze_layer
struct DocSink<'a, A: Allocator> {
    lines_: &'a mut Vec<AbsString<A>, A>,
    tags_: &'a mut Vec<Tag<A>, A>,
    diagnostics_: &'a mut Vec<ScanDiagnostic<A>, A>,
}

/// 把一段 doc comment 内容拆成行，并把行内标签加入 `tags` 或 `diagnostics`。
///
/// @role::operate
fn collect_piece_lines_<A: Allocator + Clone>(
    piece: &RawDoc,
    source: &str,
    file: &SourcePath<A>,
    line_index: &LineIndex<A>,
    alloc: &A,
    sink: &mut DocSink<'_, A>,
) {
    let content = &source[piece.content_range_.start..piece.content_range_.end];
    let content = match piece.kind_ {
        DocKind::OuterLine | DocKind::InnerLine => content.strip_suffix('\n').unwrap_or(content),
        DocKind::OuterBlock | DocKind::InnerBlock => content,
    };
    let mut rel_start = 0usize;
    for raw_line in content.split('\n') {
        let raw_no_cr = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let line_abs = piece.content_range_.start + rel_start;
        let (text, prefix_len) = match piece.kind_ {
            DocKind::OuterLine | DocKind::InnerLine => match raw_no_cr.strip_prefix(' ') {
                Some(rest) => (rest, 1usize),
                None => (raw_no_cr, 0usize),
            },
            DocKind::OuterBlock | DocKind::InnerBlock => {
                let trimmed = raw_no_cr.trim_start();
                let whitespace = raw_no_cr.len() - trimmed.len();
                let (after_star, star) = match trimmed.strip_prefix('*') {
                    Some(rest) => (rest, 1usize),
                    None => (trimmed, 0usize),
                };
                let (text, space) = match after_star.strip_prefix(' ') {
                    Some(rest) => (rest, 1usize),
                    None => (after_star, 0usize),
                };
                (text, whitespace + star + space)
            }
        };
        let text_abs = line_abs + prefix_len;
        sink.lines_
            .push(AbsString::from_str_in(text, A::clone(alloc)));

        let trimmed_start = text.trim_start();
        if trimmed_start.starts_with('@') {
            let extra = text.len() - trimmed_start.len();
            let raw_tag = trimmed_start.trim_end();
            let tag_abs = text_abs + extra;
            let range = TextRange {
                start: tag_abs,
                end: tag_abs + raw_tag.len(),
            };
            let span = SourceSpan::from_range_(file, range, source, line_index);
            match parse_tag_text_(raw_tag, alloc) {
                Ok(parsed) => {
                    for (kind, meta, label) in parsed {
                        sink.tags_.push(Tag {
                            kind,
                            meta,
                            label,
                            span: span.clone(),
                        });
                    }
                }
                Err(error) => {
                    let error_abs = (tag_abs + error.offset_).min(range.end);
                    let error_range = TextRange {
                        start: error_abs,
                        end: range.end,
                    };
                    sink.diagnostics_.push(ScanDiagnostic {
                        kind: DiagnosticKind::InvalidTag,
                        message: error.message_,
                        span: SourceSpan::from_range_(file, error_range, source, line_index),
                    });
                }
            }
        }
        rel_start += raw_line.len() + 1;
    }
}

/// 把一组同属一段文档的原始注释节点解析为 [`DocBlock`]。
///
/// `pieces` 为空时返回 `None`。
///
/// @role::operate
pub(crate) fn build_doc_block_<A: Allocator + Clone>(
    pieces: &[RawDoc],
    source: &str,
    file: &SourcePath<A>,
    line_index: &LineIndex<A>,
    alloc: &A,
    diagnostics: &mut Vec<ScanDiagnostic<A>, A>,
) -> Option<DocBlock<A>> {
    let (first, rest) = pieces.split_first()?;
    let mut end = first.node_range_.end;
    for piece in rest {
        if piece.node_range_.end > end {
            end = piece.node_range_.end;
        }
    }
    let range = TextRange {
        start: first.node_range_.start,
        end,
    };
    let mut lines = Vec::new_in(A::clone(alloc));
    let mut tags = Vec::new_in(A::clone(alloc));
    let mut sink = DocSink {
        lines_: &mut lines,
        tags_: &mut tags,
        diagnostics_: diagnostics,
    };
    for piece in pieces {
        collect_piece_lines_(piece, source, file, line_index, alloc, &mut sink);
    }
    Some(DocBlock {
        span: SourceSpan::from_range_(file, range, source, line_index),
        lines,
        tags,
    })
}

/// 把一组注释 token 过滤为文档注释后构建 [`DocBlock`]。
pub(crate) fn build_doc_block_from_tokens_<A: Allocator + Clone>(
    tokens: &[CommentToken],
    source: &str,
    file: &SourcePath<A>,
    line_index: &LineIndex<A>,
    alloc: &A,
    diagnostics: &mut Vec<ScanDiagnostic<A>, A>,
) -> Option<DocBlock<A>> {
    let mut pieces = Vec::new();
    for token in tokens {
        if let Some(doc) = raw_doc_from_comment_(token, source) {
            pieces.push(doc);
        }
    }
    build_doc_block_(
        &pieces,
        source,
        file,
        line_index,
        alloc,
        diagnostics,
    )
}
