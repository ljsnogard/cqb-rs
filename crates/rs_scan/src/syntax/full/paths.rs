//! 路径、可见性与语法条目查询辅助。

use core::alloc::Allocator;

use abs_str::String as AbsString;
use cqb_core::indexing::{DeclKind, Visibility};
use syn::{Type, spanned::Spanned};

use crate::syntax::quick::SyntaxItem;

use super::span::range_of_span_;

/// 判断字符是否属于 Rust 标识符组成字符。
fn is_ident_char_(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// 把文本中作为独立标识符出现的自身名字替换为占位符，避免改名影响内容指纹。
pub(super) fn normalize_own_name_<A: Allocator + Clone>(
    text: &str,
    name: &str,
    alloc: &A,
) -> AbsString<A> {
    if name.is_empty() {
        return AbsString::from_str_in(text, A::clone(alloc));
    }
    let mut out = AbsString::with_capacity_in(text.len(), A::clone(alloc));
    let mut index = 0usize;
    while index < text.len() {
        if text[index..].starts_with(name) {
            let before_ok = !text[..index]
                .chars()
                .next_back()
                .is_some_and(is_ident_char_);
            let after = index + name.len();
            let after_ok = !text[after..]
                .chars()
                .next()
                .is_some_and(is_ident_char_);
            if before_ok && after_ok {
                out.push_str("<self>");
                index = after;
                continue;
            }
        }
        let Some(ch) = text[index..].chars().next() else {
            break;
        };
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

/// 读取 impl 的类型基名（第一个 `<` 之前并去掉空白）。
pub(super) fn impl_type_base_<A: Allocator + Clone>(
    ty: &Type,
    source: &str,
    alloc: &A,
) -> AbsString<A> {
    let range = range_of_span_(ty.span());
    let start = range.start.min(source.len());
    let end = range.end.min(source.len()).max(start);
    let base = source[start..end]
        .split('<')
        .next()
        .unwrap_or("")
        .trim();
    AbsString::from_str_in(base, A::clone(alloc))
}

/// 把 syn 路径转换为 `a::b::C` 文本。
pub(super) fn path_string_<A: Allocator + Clone>(
    path: &syn::Path,
    alloc: &A,
) -> AbsString<A> {
    let mut out = AbsString::new_in(A::clone(alloc));
    for (index, segment) in path.segments.iter().enumerate() {
        if index > 0usize {
            out.push_str("::");
        }
        out.push_str(&segment.ident.to_string());
    }
    out
}

/// 把 syn 可见性转换为协议可见性。
pub(super) fn visibility_of_<A: Allocator + Clone>(
    visibility: &syn::Visibility,
    alloc: &A,
) -> Visibility<A> {
    match visibility {
        syn::Visibility::Public(_) => Visibility::Public,
        syn::Visibility::Inherited => Visibility::Private,
        syn::Visibility::Restricted(restricted) => {
            let text = path_string_(&restricted.path, alloc);
            match text.as_str() {
                "crate" => Visibility::Crate,
                "super" => Visibility::Super,
                "self" => Visibility::Self_,
                _ => Visibility::Restricted(AbsString::from_str_in(&text, A::clone(alloc))),
            }
        }
    }
}

/// 在语法条目树中按文件内路径查找声明。
pub(super) fn find_syntax_<'a, A: Allocator>(
    items: &'a [SyntaxItem<A>],
    path: &[AbsString<A>],
    kind: DeclKind,
) -> Option<&'a SyntaxItem<A>> {
    for item in items {
        if item.kind_ == kind
            && item.path_.len() == path.len()
            && item
                .path_
                .iter()
                .zip(path.iter())
                .all(|(left, right)| left.as_str() == right.as_str())
        {
            return Some(item);
        }
        if let Some(found) = find_syntax_(&item.children_, path, kind) {
            return Some(found);
        }
    }
    None
}
