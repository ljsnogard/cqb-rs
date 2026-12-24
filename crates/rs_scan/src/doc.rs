//! 从 doc comment 中提取标签。

use alloc::vec::Vec;
use core::alloc::Allocator;

use abs_str::String as AbsString;
use cqb_core::{indexing::TagKind, labels::MetaLabel};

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

/// 解析出的一个标签展开项：类别、元标签、用户标签名。
type ParsedTag<A> = (TagKind, MetaLabel, Option<AbsString<A>>);

/// 解析出的标签展开项列表。
type ParsedTags<A> = Vec<ParsedTag<A>, A>;

/// 解析一行标签文本（已去掉行首空白与行尾空白）。
///
/// 规则：
/// - `@meta::value` 或 `@meta::[v1, v2, ...]` 是元标签，`[` 列表允许尾逗号；
/// - `@meta label` 或 `@meta label1, label2,` 是用户标签，逗号分隔，允许尾逗号；
/// - 裸 `@meta` 非法；换行终结标签单元，行内不能有多余内容。
fn parse_tag_text_<A: Allocator + Clone>(line: &str, alloc: &A) -> Result<ParsedTags<A>, TagError> {
    if !line.starts_with('@') {
        return Err(TagError {
            offset_: 0,
            message_: "标签必须以 @ 开头",
        });
    }
    let mut pos = 1usize;
    let meta_start = pos;
    pos = parse_ident_(line, pos)?;
    let meta_name = &line[meta_start..pos];
    let mut tags = Vec::new_in(A::clone(alloc));

    if line[pos..].starts_with("::") {
        pos += 2;
        if line[pos..].starts_with('[') {
            pos += 1;
            pos = skip_ws_(line, pos);
            if line[pos..].starts_with(']') {
                return Err(TagError {
                    offset_: pos,
                    message_: "元标签列表不能为空",
                });
            }
            loop {
                pos = skip_ws_(line, pos);
                let start = pos;
                pos = parse_ident_(line, pos)?;
                let meta =
                    MetaLabel::from_meta_tag(meta_name, &line[start..pos]).ok_or(TagError {
                        offset_: start,
                        message_: "未知元标签",
                    })?;
                tags.push((TagKind::Meta, meta, None));
                pos = skip_ws_(line, pos);
                if line[pos..].starts_with(',') {
                    pos += 1;
                    let after = skip_ws_(line, pos);
                    if line[after..].starts_with(']') {
                        pos = after + 1;
                        break;
                    }
                    continue;
                }
                if line[pos..].starts_with(']') {
                    pos += 1;
                    break;
                }
                return Err(TagError {
                    offset_: pos,
                    message_: "元标签列表元素之间必须用逗号分隔并以 ] 结束",
                });
            }
        } else {
            let start = pos;
            pos = parse_ident_(line, pos)?;
            let meta = MetaLabel::from_meta_tag(meta_name, &line[start..pos]).ok_or(TagError {
                offset_: start,
                message_: "未知元标签",
            })?;
            tags.push((TagKind::Meta, meta, None));
        }
        if !line[pos..].chars().all(char::is_whitespace) {
            return Err(TagError {
                offset_: pos,
                message_: "标签语法单元必须结束于换行，当前行还有多余内容",
            });
        }
        return Ok(tags);
    }

    let Some(next) = line[pos..].chars().next() else {
        return Err(TagError {
            offset_: pos,
            message_: "标签必须包含 :: 元标签列表或空格后的用户标签列表",
        });
    };
    if !next.is_whitespace() {
        return Err(TagError {
            offset_: pos,
            message_: "标签必须包含 :: 元标签列表或空格后的用户标签列表",
        });
    }
    let meta = MetaLabel::from_value_name(meta_name).ok_or(TagError {
        offset_: meta_start,
        message_: "未知元标签",
    })?;
    pos = skip_ws_(line, pos);
    if pos == line.len() {
        return Err(TagError {
            offset_: pos,
            message_: "缺少用户标签",
        });
    }
    loop {
        let start = pos;
        pos = parse_ident_(line, pos)?;
        tags.push((
            TagKind::User,
            meta,
            Some(AbsString::from_str_in(&line[start..pos], A::clone(alloc))),
        ));
        pos = skip_ws_(line, pos);
        if pos == line.len() {
            break;
        }
        if !line[pos..].starts_with(',') {
            return Err(TagError {
                offset_: pos,
                message_: "用户标签列表元素之间必须用逗号分隔",
            });
        }
        pos += 1;
        pos = skip_ws_(line, pos);
        if pos == line.len() {
            break;
        }
    }
    Ok(tags)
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

    use cqb_core::labels::{ArchLabel, MetaLabel, RoleLabel};

    use super::*;

    /// 测试目标：标签语法把元标签与用户标签按类别展开，并拒绝非法写法。
    /// Test goal: the tag grammar expands meta tags and user tags by kind and rejects
    /// malformed forms.
    ///
    /// - 手段：逐个解析元标签单值/列表（含尾逗号）、用户标签逗号列表（含尾逗号），
    ///   以及裸元标签、连字符、行尾多余内容等非法输入。
    /// - 判定：合法输入的类别、MetaLabel 与用户标签名完全符合预期；非法输入返回错误。
    /// - Method: parse meta single values/lists (with trailing comma), user comma lists
    ///   (with trailing comma), and invalid inputs such as bare meta, hyphenated labels
    ///   and trailing content.
    /// - Verdict: valid inputs produce the expected kind, MetaLabel and user label; invalid
    ///   inputs return errors.
    #[test]
    fn parse_tag_syntax_() {
        let alloc = Global;

        let tags = parse_tag_text_("@role::define", &alloc).expect("元标签单值应合法");
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].0, TagKind::Meta);
        assert_eq!(tags[0].1, MetaLabel::Role(RoleLabel::Define));
        assert!(tags[0].2.is_none());

        let tags = parse_tag_text_("@role::[define, operate,]", &alloc).expect("元标签列表应合法");
        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].1, MetaLabel::Role(RoleLabel::Define));
        assert_eq!(tags[1].1, MetaLabel::Role(RoleLabel::Operate));

        let tags = parse_tag_text_("@arch::layer", &alloc).expect("arch 元标签应合法");
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].0, TagKind::Meta);
        assert_eq!(tags[0].1, MetaLabel::Arch(ArchLabel::Layer));

        let tags = parse_tag_text_("@ability display", &alloc).expect("用户标签单值应合法");
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].0, TagKind::User);
        assert_eq!(tags[0].1, MetaLabel::Arch(ArchLabel::Ability));
        assert_eq!(
            tags[0].2.as_ref().map(|label| label.as_str()),
            Some("display")
        );

        let tags =
            parse_tag_text_("@domain document, comment,", &alloc).expect("用户标签列表应合法");
        assert_eq!(tags.len(), 2);
        assert_eq!(
            tags[0].2.as_ref().map(|label| label.as_str()),
            Some("document")
        );
        assert_eq!(
            tags[1].2.as_ref().map(|label| label.as_str()),
            Some("comment")
        );

        let tags = parse_tag_text_("@layer modeling", &alloc).expect("arch 用户标签应合法");
        assert_eq!(tags[0].1, MetaLabel::Arch(ArchLabel::Layer));

        assert!(parse_tag_text_("@role", &alloc).is_err(), "裸元标签应非法");
        assert!(parse_tag_text_("@Role::define", &alloc).is_err());
        assert!(parse_tag_text_("@role::[]", &alloc).is_err());
        assert!(parse_tag_text_("@role::[define", &alloc).is_err());
        assert!(parse_tag_text_("@role::define extra", &alloc).is_err());
        assert!(parse_tag_text_("@role:define", &alloc).is_err());
        assert!(parse_tag_text_("@ability display label", &alloc).is_err());
        assert!(parse_tag_text_("@domain tree-sitter", &alloc).is_err());
        assert!(parse_tag_text_("@unknown label", &alloc).is_err());
    }
}
