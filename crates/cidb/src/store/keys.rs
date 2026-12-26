//! cidb 存储层的路径、符号键与关系键编解码。

use abs_str::String as AbsString;
use cqb_core::{
    indexing::{
        DeclKind, RelationSnapshot, RelationTarget, SymbolId, TagKind, TagOccurrence,
        Visibility,
    },
    labels::MetaLabel,
};

use crate::error::DbError;

/// 把路径段编码为存储文本。
pub(super) fn encode_path_(path: &[AbsString]) -> String {
    let mut out = String::new();
    for (index, part) in path.iter().enumerate() {
        if index > 0usize {
            out.push('\u{1f}');
        }
        out.push_str(part.as_str());
    }
    out
}

/// 解码存储中的路径段。
pub(super) fn decode_path_(text: &str) -> Vec<AbsString> {
    let mut out = Vec::new();
    if text.is_empty() {
        return out;
    }
    for part in text.split('\u{1f}') {
        out.push(AbsString::from_str_in(
            part,
            std::alloc::Global,
        ));
    }
    out
}

/// 把模块路径编码为 `::` 连接文本。
pub(super) fn encode_module_path_(module_path: &[AbsString]) -> String {
    let mut out = String::new();
    for (index, part) in module_path.iter().enumerate() {
        if index > 0usize {
            out.push_str("::");
        }
        out.push_str(part.as_str());
    }
    out
}

/// 解码模块路径。
pub(super) fn decode_module_path_(text: &str) -> Vec<AbsString> {
    let mut out = Vec::new();
    if text.is_empty() {
        return out;
    }
    for part in text.split("::") {
        out.push(AbsString::from_str_in(
            part,
            std::alloc::Global,
        ));
    }
    out
}

/// 符号身份的存储键。
pub(crate) fn encode_symbol_key_(id: &SymbolId) -> String {
    let mut key = String::new();
    key.push_str(id.file.as_str());
    key.push('\u{1e}');
    key.push_str(id.kind.name());
    key.push('\u{1e}');
    key.push_str(&encode_path_(&id.path));
    key
}

/// 从存储键解析符号身份。
pub(crate) fn decode_symbol_key_(key: &str) -> Result<SymbolId, DbError> {
    let mut parts = key.splitn(3usize, '\u{1e}');
    let file = parts
        .next()
        .ok_or_else(|| DbError::database("符号键缺少文件"))?;
    let kind = parts
        .next()
        .and_then(DeclKind::parse_name)
        .ok_or_else(|| DbError::database("符号键种类非法"))?;
    let path = parts
        .next()
        .ok_or_else(|| DbError::database("符号键缺路径"))?;
    Ok(SymbolId {
        file: AbsString::from_str_in(file, std::alloc::Global),
        kind,
        path: decode_path_(path),
    })
}

/// 可见性的存储文本。
pub(super) fn visibility_to_string_(visibility: &Visibility) -> String {
    visibility.to_string()
}

/// 从存储文本恢复可见性。
pub(super) fn visibility_from_string_(text: &str) -> Visibility {
    match text {
        "pub" => Visibility::Public,
        "private" => Visibility::Private,
        "pub(crate)" => Visibility::Crate,
        "pub(super)" => Visibility::Super,
        "pub(self)" => Visibility::Self_,
        other => other
            .strip_prefix("pub(in ")
            .and_then(|inner| inner.strip_suffix(')'))
            .map(|path| {
                Visibility::Restricted(AbsString::from_str_in(
                    path,
                    std::alloc::Global,
                ))
            })
            .unwrap_or(Visibility::Private),
    }
}

/// 标签类别名。
pub(super) fn tag_kind_name_(kind: TagKind) -> &'static str {
    match kind {
        TagKind::Meta => "meta",
        TagKind::User => "user",
    }
}

/// 解析标签类别名。
pub(super) fn tag_kind_from_name_(name: &str) -> Result<TagKind, DbError> {
    match name {
        "meta" => Ok(TagKind::Meta),
        "user" => Ok(TagKind::User),
        other => Err(DbError::database(format!("未知标签类别：{other}"))),
    }
}

/// 标签身份键：由类别、元标签与用户标签名组成。
///
/// 元标签的 `label` 为 `None`，与空字符串用户标签区分（用户标签名不可能为空）。
pub(super) fn tag_identity_key_(
    kind: TagKind,
    meta: MetaLabel,
    label: Option<&str>,
) -> String {
    let mut key = String::new();
    key.push_str(tag_kind_name_(kind));
    key.push('\u{1f}');
    key.push_str(meta.meta_tag_name());
    key.push('\u{1f}');
    if let Some(label) = label {
        key.push_str(label);
    }
    key
}

/// 计算写入 FTS 的标签文本。
pub(super) fn tags_text_of_(tags: &[TagOccurrence]) -> String {
    let mut out = String::new();
    for tag in tags {
        for part in [
            tag.meta.meta_tag_name(),
            tag.meta.category_name(),
            tag.meta.value_name(),
        ] {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(part);
        }
        if let Some(label) = &tag.label {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(label.as_str());
        }
    }
    out
}

/// 关系目标的存储表示。
pub(super) fn relation_target_parts_(target: &RelationTarget) -> (&'static str, String) {
    match target {
        RelationTarget::Symbol(id) => ("symbol", encode_symbol_key_(id)),
        RelationTarget::External(path) => ("external", path.as_str().to_string()),
    }
}

/// 关系边的存储键。
pub(crate) fn encode_relation_key_(relation: &RelationSnapshot) -> String {
    let (target_kind, target_ref) = relation_target_parts_(&relation.target);
    let mut key = String::new();
    key.push_str(&encode_symbol_key_(&relation.source));
    key.push('\u{1d}');
    key.push_str(relation.kind.name());
    key.push('\u{1d}');
    key.push_str(target_kind);
    key.push('\u{1d}');
    key.push_str(&target_ref);
    key.push('\u{1d}');
    key.push_str(relation.span.file.as_str());
    key.push('\u{1d}');
    key.push_str(&relation.span.range.start.to_string());
    key.push('\u{1d}');
    key.push_str(&relation.span.range.end.to_string());
    key.push('\u{1d}');
    key.push_str(&relation.span.start.line.to_string());
    key.push('\u{1d}');
    key.push_str(&relation.span.start.column.to_string());
    key.push('\u{1d}');
    key.push_str(&relation.span.end.line.to_string());
    key.push('\u{1d}');
    key.push_str(&relation.span.end.column.to_string());
    key
}
