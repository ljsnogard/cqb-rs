//! `@` 标签语法解析：只处理去掉注释标记后的文本行，不依赖 Rust 注释形式。

use alloc::vec::Vec;
use core::alloc::Allocator;

use abs_str::String as AbsString;
use cqb_core::{indexing::TagKind, labels::MetaLabel};

/// 标签语法解析失败的说明。
///
/// @role::operate
/// @ability analyze
/// @domain rs_scan_analyze_tag
/// @layer rs_scan_analyze_layer
#[derive(Debug)]
pub(crate) struct TagError {
    /// 相对于标签行的字节偏移。
    pub(crate) offset_: usize,
    /// 面向人的说明。
    pub(crate) message_: &'static str,
}

/// 跳过一个标签行中的空白。
///
/// @role::operate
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
///
/// @ability analyze
/// @domain rs_scan_analyze_tag
/// @layer rs_scan_analyze_layer
type ParsedTag<A> = (TagKind, MetaLabel, Option<AbsString<A>>);

/// 解析出的标签展开项列表。
///
/// @ability analyze
/// @domain rs_scan_analyze_tag
/// @layer rs_scan_analyze_layer
type ParsedTags<A> = Vec<ParsedTag<A>, A>;

/// 解析一行标签文本（已去掉行首空白与行尾空白）。
///
/// 规则：
/// - `@meta::value` 或 `@meta::[v1, v2, ...]` 是元标签，`[` 列表允许尾逗号；
/// - `@meta label` 或 `@meta label1, label2,` 是用户标签，逗号分隔，允许尾逗号；
/// - 裸 `@meta` 非法；换行终结标签单元，行内不能有多余内容。
pub(crate) fn parse_tag_text_<A: Allocator + Clone>(
    line: &str,
    alloc: &A,
) -> Result<ParsedTags<A>, TagError> {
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
