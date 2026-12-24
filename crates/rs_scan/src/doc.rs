//! 从 doc comment 中提取标签。

use alloc::vec::Vec;
use core::alloc::Allocator;

use abs_str::String as AbsString;

use crate::{
    model::{DiagnosticKind, DocBlock, ScanDiagnostic, Tag},
    span::{LineIndex, SourcePath, SourceSpan, TextRange},
};

/// doc comment 的种类。
///
/// @role::define
/// @domain document, comment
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

impl DocKind {
    /// 是否为内置文档。
    pub(crate) fn is_inner_(self) -> bool {
        matches!(self, Self::InnerLine | Self::InnerBlock)
    }
}

/// 一段尚未解析的 doc comment 原始范围。
///
/// @role::define
/// @domain document, text
pub(crate) struct RawDoc {
    /// 文档种类。
    pub(crate) kind_: DocKind,
    /// 整个注释节点（含注释标记）的字节范围。
    pub(crate) node_range_: TextRange,
    /// 注释内容的字节范围（不含注释标记与 `*/`）。
    pub(crate) content_range_: TextRange,
}

/// 标签语法解析失败的说明。
///
/// @role::operate
/// @ability error
/// @domain tag
#[derive(Debug)]
struct TagError {
    /// 相对于标签行的字节偏移。
    offset_: usize,
    /// 面向人的说明。
    message_: &'static str,
}

/// 跳过一个标签行中的空白。
///
/// @role::operate
/// @domain line
fn skip_ws_(line: &str, mut pos: usize) -> usize {
    while let Some(c) = line[pos..].chars().next() {
        if c.is_whitespace() {
            pos += c.len_utf8();
        } else {
            break;
        }
    }
    pos
}

/// 解析一个用户标签标识符，返回其结束偏移。
///
/// @role::operate
/// @domain line
fn parse_ident_(line: &str, pos: usize) -> Result<usize, TagError> {
    let mut pos = pos;
    let Some(first) = line[pos..].chars().next() else {
        return Err(TagError {
            offset_: pos,
            message_: "缺少用户标签",
        });
    };
    if !(first.is_alphabetic() || first == '_') {
        return Err(TagError {
            offset_: pos,
            message_: "用户标签必须是标识符",
        });
    }
    pos += first.len_utf8();
    while let Some(c) = line[pos..].chars().next() {
        if c.is_alphanumeric() || c == '_' {
            pos += c.len_utf8();
        } else {
            break;
        }
    }
    Ok(pos)
}

/// 解析出的元标签与用户标签列表。
///
/// @role::define
/// @domain tag
type ParsedTag<A> = (AbsString<A>, Vec<AbsString<A>, A>);

/// 解析一行标签文本（已去掉行首空白与行尾空白），返回元标签和用户标签列表。
fn parse_tag_text_<A: Allocator + Clone>(
    line: &str,
    alloc: &A,
) -> Result<ParsedTag<A>, TagError> {
    if !line.starts_with('@') {
        return Err(TagError {
            offset_: 0,
            message_: "标签必须以 @ 开头",
        });
    }
    let mut pos = 1usize;
    let meta_start = pos;
    let Some(first) = line[pos..].chars().next() else {
        return Err(TagError {
            offset_: pos,
            message_: "缺少元标签",
        });
    };
    if !first.is_lowercase() {
        return Err(TagError {
            offset_: pos,
            message_: "元标签必须以小写字母开头",
        });
    }
    pos += first.len_utf8();
    while let Some(c) = line[pos..].chars().next() {
        if c.is_lowercase() || c.is_numeric() || c == '_' {
            pos += c.len_utf8();
        } else {
            break;
        }
    }
    let meta = &line[meta_start..pos];
    let mut labels = Vec::new_in(A::clone(alloc));

    // 元标签后要么直接到行尾（没有用户标签列表），要么是 `::` 加列表。
    if line[pos..].chars().all(char::is_whitespace) {
        return Ok((AbsString::from_str_in(meta, A::clone(alloc)), labels));
    }
    if !line[pos..].starts_with("::") {
        return Err(TagError {
            offset_: pos,
            message_: "元标签后只能跟 :: 或行尾",
        });
    }
    pos += 2;

    if line[pos..].starts_with('[') {
        pos += 1;
        pos = skip_ws_(line, pos);
        if line[pos..].starts_with(']') {
            return Err(TagError {
                offset_: pos,
                message_: "用户标签列表不能为空",
            });
        }
        loop {
            pos = skip_ws_(line, pos);
            let start = pos;
            pos = parse_ident_(line, pos)?;
            labels.push(AbsString::from_str_in(&line[start..pos], A::clone(alloc)));
            pos = skip_ws_(line, pos);
            if line[pos..].starts_with(',') {
                pos += 1;
                let after_comma = skip_ws_(line, pos);
                if line[after_comma..].starts_with(']') {
                    return Err(TagError {
                        offset_: pos,
                        message_: "逗号后缺少用户标签",
                    });
                }
                continue;
            }
            if line[pos..].starts_with(']') {
                pos += 1;
                break;
            }
            return Err(TagError {
                offset_: pos,
                message_: "用户标签列表元素之间必须用逗号分隔并以 ] 结束",
            });
        }
    } else {
        let start = pos;
        pos = parse_ident_(line, pos)?;
        labels.push(AbsString::from_str_in(&line[start..pos], A::clone(alloc)));
    }

    if !line[pos..].chars().all(char::is_whitespace) {
        return Err(TagError {
            offset_: pos,
            message_: "标签语法单元必须结束于换行，当前行还有多余内容",
        });
    }
    Ok((AbsString::from_str_in(meta, A::clone(alloc)), labels))
}

/// 解析过程中的文档输出目标。
///
/// @role::operate
/// @ability scan
/// @domain document, line, tag
struct DocSink<'a, A: Allocator> {
    lines_: &'a mut Vec<AbsString<A>, A>,
    tags_: &'a mut Vec<Tag<A>, A>,
    diagnostics_: &'a mut Vec<ScanDiagnostic<A>, A>,
}

/// 把一段 doc comment 内容拆成行，并把行内标签加入 `tags` 或 `diagnostics`。
///
/// @role::operate
/// @domain document, line, path
fn collect_piece_lines_<A: Allocator + Clone>(
    piece: &RawDoc,
    source: &str,
    file: &SourcePath<A>,
    line_index: &LineIndex<A>,
    alloc: &A,
    sink: &mut DocSink<'_, A>,
) {
    let content = &source[piece.content_range_.start..piece.content_range_.end];
    // tree-sitter 的 `_line_doc_content` 会把行尾换行符包含进 `doc_comment` 节点，
    // 这里去掉它，避免每行文档多出一个空行。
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
            match parse_tag_text_(raw_tag, alloc) {
                Ok((meta, labels)) => {
                    sink.tags_.push(Tag {
                        meta,
                        labels,
                        raw: AbsString::from_str_in(raw_tag, A::clone(alloc)),
                        span: SourceSpan::from_range_(file, range, source, line_index),
                    });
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
/// @domain document, path, line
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

#[cfg(test)]
mod tests_ {
    use alloc::alloc::Global;

    use super::*;

    /// 测试目标：合法标签语法能够解析出元标签与用户标签列表。
    /// Test goal: valid tag syntax parses into the meta label and user label list.
    ///
    /// - 手段：逐个解析单标识符、中括号列表、不带列表三类标签文本。
    /// - 判定：元标签与用户标签内容、顺序均与输入一致，非法输入返回错误。
    /// - Method: parse single-identifier, bracketed-list and bare tag texts one by one.
    /// - Verdict: meta label and user labels match the input in content and order; invalid
    ///   inputs return errors.
    #[test]
    fn parse_tag_syntax_() {
        let alloc = Global;

        let (meta, labels) = parse_tag_text_("@role::define", &alloc).expect("单标识符应合法");
        assert_eq!(meta.as_str(), "role");
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].as_str(), "define");

        let (meta, labels) =
            parse_tag_text_("@ability::[display, operate]", &alloc).expect("列表应合法");
        assert_eq!(meta.as_str(), "ability");
        assert_eq!(labels.len(), 2);
        assert_eq!(labels[0].as_str(), "display");
        assert_eq!(labels[1].as_str(), "operate");

        let (meta, labels) = parse_tag_text_("@role", &alloc).expect("不带列表应合法");
        assert_eq!(meta.as_str(), "role");
        assert!(labels.is_empty());

        assert!(parse_tag_text_("@Role::define", &alloc).is_err());
        assert!(parse_tag_text_("@role::[]", &alloc).is_err());
        assert!(parse_tag_text_("@role::[define,]", &alloc).is_err());
        assert!(parse_tag_text_("@role::define extra", &alloc).is_err());
        assert!(parse_tag_text_("@role:define", &alloc).is_err());
    }
}
