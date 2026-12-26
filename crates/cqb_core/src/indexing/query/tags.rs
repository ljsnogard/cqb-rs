//! 标签过滤条件解析。

use crate::{
    indexing::model::TagKind,
    labels::MetaLabel,
};

/// 解析后的标签过滤条件。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TagFilter<'a> {
    /// 标签类别（元标签或用户标签）。
    pub kind: TagKind,
    /// 元标签部分。
    pub meta: MetaLabel,
    /// 用户标签名；元标签为 `None`。
    pub label: Option<&'a str>,
}

/// 解析标签查询值。
///
/// 接受以下形式（前导 `@` 可省略）：
/// - `role::define` / `@role::define`：元标签；
/// - `domain label` / `@domain label` / `@arch::domain label`：用户标签；
/// - `define` / `@define`：以取值名书写的元标签。
pub fn parse_tag_filter(text: &str) -> Option<TagFilter<'_>> {
    let text = text.trim();
    let text = text.strip_prefix('@').unwrap_or(text);
    if text.is_empty() {
        return None;
    }
    let mut parts = text.splitn(2usize, char::is_whitespace);
    let meta_text = parts.next()?.trim();
    let label = parts.next().map(str::trim);
    let meta = if meta_text.contains("::") {
        let (category, value) = meta_text.split_once("::")?;
        MetaLabel::from_meta_tag(category, value)?
    } else {
        MetaLabel::from_value_name(meta_text)?
    };
    match label {
        Some(label) if !label.is_empty() && !label.chars().any(char::is_whitespace) => {
            Some(TagFilter {
                kind: TagKind::User,
                meta,
                label: Some(label),
            })
        }
        Some(_) => None,
        None => Some(TagFilter {
            kind: TagKind::Meta,
            meta,
            label: None,
        }),
    }
}
