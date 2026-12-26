//! cidb 查询字段过滤表达式。

use cqb_core::indexing::{
    DeclKind, QueryField, RelationKind, RelationResolution, TagStatus, parse_tag_filter,
};
use turso::Value as SqlValue;

use crate::error::DbError;

use super::sql::{
    Params_, fts_query_string_, match_column_, push_int_, push_text_, subject_match_,
    target_subject_match_,
};

/// 字段表达式的作用域（版本与表别名）。
pub(super) struct FieldScope_<'a> {
    /// 当前查询的版本 id。
    pub(super) version_id_: i64,
    /// 符号表别名。
    pub(super) alias_: &'a str,
}

/// FTS 匹配表达式。
///
/// Turso 0.9 的 FTS 索引只识别形如
/// `SELECT * FROM symbols WHERE fts_match(cols, ?)` 的固定查询；带版本过滤与布尔
/// 条件的查询把 FTS 子查询包成 `IN` 集合后再在外层做结构化过滤。
pub(super) fn text_expr_(
    version_id: i64,
    params: &mut Params_,
    value: &str,
    phrase: bool,
    prefix: bool,
) -> String {
    let query = fts_query_string_(value, phrase, prefix);
    let query_placeholder = params.push_(SqlValue::Text(query));
    let version_placeholder = push_int_(params, version_id);
    format!(
        "s.key IN (SELECT key FROM (SELECT * FROM symbols WHERE fts_match(name, full_path, signature, doc, tags_text, {query_placeholder})) f WHERE f.version_id = {version_placeholder})"
    )
}

/// 标签过滤表达式。
fn tag_expr_(
    scope_: &FieldScope_,
    value_: &str,
    params_: &mut Params_,
) -> Result<String, DbError> {
    let Some(filter) = parse_tag_filter(value_) else {
        return Err(DbError::InvalidQuery(format!("非法标签：{value_}")));
    };
    let kind = params_.push_(SqlValue::Text(
        match filter.kind {
            cqb_core::indexing::TagKind::Meta => "meta",
            cqb_core::indexing::TagKind::User => "user",
        }
        .to_string(),
    ));
    let meta = params_.push_(SqlValue::Text(filter.meta.meta_tag_name().to_string()));
    let label = params_.push_(SqlValue::Text(
        filter.label.unwrap_or("").to_string(),
    ));
    let locked = params_.push_(SqlValue::Text(TagStatus::Locked.name().to_string()));
    let approved = params_.push_(SqlValue::Text(TagStatus::Approved.name().to_string()));
    let v = params_.push_(SqlValue::Integer(scope_.version_id_));
    let sql = format!(
        "EXISTS (SELECT 1 FROM tag_decisions d WHERE d.symbol_key = {alias}.key AND d.kind = {kind} AND d.meta = {meta} AND d.label_key = {label} AND (d.status = {locked} OR (d.status = {approved} AND EXISTS (SELECT 1 FROM tags t WHERE t.version_id = {v} AND t.symbol_key = {alias}.key AND t.kind = d.kind AND t.meta = d.meta AND COALESCE(t.label, '') = d.label_key))))",
        alias = scope_.alias_,
    );
    Ok(sql)
}

/// 非关系字段过滤表达式。
pub(super) fn field_expr_(
    scope_: &FieldScope_,
    field_: QueryField,
    value_: &str,
    prefix_: bool,
    params_: &mut Params_,
) -> Result<String, DbError> {
    let raw = match field_ {
        QueryField::Kind => {
            let kind = DeclKind::parse_name(value_)
                .ok_or_else(|| DbError::InvalidQuery(format!("未知符号种类：{value_}")))?;
            let placeholder = push_text_(params_, kind.name());
            format!("{}.kind = {placeholder}", scope_.alias_)
        }
        QueryField::Name => {
            match_column_(params_, &format!("{}.name", scope_.alias_), value_, prefix_)
        }
        QueryField::Path => {
            match_column_(params_, &format!("{}.full_path", scope_.alias_), value_, prefix_)
        }
        QueryField::Crate => {
            match_column_(params_, &format!("{}.crate_name", scope_.alias_), value_, prefix_)
        }
        QueryField::Module => {
            match_column_(
                params_,
                &format!("{}.module_path", scope_.alias_),
                value_,
                prefix_,
            )
        }
        QueryField::File => {
            match_column_(params_, &format!("{}.file", scope_.alias_), value_, prefix_)
        }
        QueryField::Tag => tag_expr_(scope_, value_, params_)?,
        _ => {
            return Err(DbError::InvalidQuery(format!(
                "字段 {} 不能用于符号过滤",
                field_.name()
            )));
        }
    };
    Ok(format!("COALESCE(({raw}), 0)"))
}

/// 关系字段中直接比较标量列的部分。
fn relation_scalar_expr_(
    field_: QueryField,
    value_: &str,
    params_: &mut Params_,
) -> Result<Option<String>, DbError> {
    match field_ {
        QueryField::Resolution => {
            let resolution = RelationResolution::parse_name(value_)
                .ok_or_else(|| DbError::InvalidQuery(format!("未知关系解析状态：{value_}")))?;
            let placeholder = push_text_(params_, resolution.name());
            Ok(Some(format!(
                "COALESCE((r.resolution = {placeholder}), 0)"
            )))
        }
        QueryField::External => {
            let external = match value_ {
                "true" => true,
                "false" => false,
                _ => {
                    return Err(DbError::InvalidQuery(format!(
                        "external 字段只接受 true/false：{value_}"
                    )));
                }
            };
            let placeholder = push_text_(params_, "external");
            let sql = format!("(r.target_kind = 'external' AND r.resolution = {placeholder})");
            Ok(Some(if external {
                format!("COALESCE(({sql}), 0)")
            } else {
                format!("COALESCE((NOT {sql}), 0)")
            }))
        }
        QueryField::RelationKind => {
            let kind = RelationKind::parse_name(value_)
                .ok_or_else(|| DbError::InvalidQuery(format!("未知关系种类：{value_}")))?;
            let placeholder = push_text_(params_, kind.name());
            Ok(Some(format!("COALESCE((r.kind = {placeholder}), 0)")))
        }
        _ => Ok(None),
    }
}

/// 返回关系字段对应的关系种类集合、方向与是否排除未解析边。
fn relation_kinds_(
    field_: QueryField,
) -> Result<(&'static [RelationKind], bool, bool), DbError> {
    let mapping: (&'static [RelationKind], bool, bool) = match field_ {
        QueryField::References => (
            &[RelationKind::Uses, RelationKind::Calls, RelationKind::TypeRef],
            false,
            false,
        ),
        QueryField::ReferencedBy => (
            &[RelationKind::Uses, RelationKind::Calls, RelationKind::TypeRef],
            true,
            false,
        ),
        QueryField::Calls => (&[RelationKind::Calls], false, false),
        QueryField::CalledBy => (&[RelationKind::Calls], true, false),
        QueryField::Implements => (&[RelationKind::Impl], true, false),
        QueryField::ImplementedBy => (&[RelationKind::Impl], false, false),
        QueryField::Contains => (&[RelationKind::TypeContains], false, true),
        QueryField::ContainedBy => (&[RelationKind::TypeContains], true, true),
        QueryField::Depends => (
            &[RelationKind::SignatureDepends, RelationKind::TypeDepends],
            false,
            true,
        ),
        QueryField::DependedBy => (
            &[RelationKind::SignatureDepends, RelationKind::TypeDepends],
            true,
            true,
        ),
        QueryField::Nests => (&[RelationKind::Contains], false, false),
        QueryField::NestedBy => (&[RelationKind::Contains], true, false),
        QueryField::ExternalDepends => (&[RelationKind::ExternalDepends], false, true),
        QueryField::ExternalDependedBy => (&[RelationKind::ExternalDepends], true, true),
        _ => {
            return Err(DbError::InvalidQuery(format!(
                "字段 {} 不是关系字段",
                field_.name()
            )));
        }
    };
    Ok(mapping)
}

/// 生成 `r.kind IN (...)` 条件。
fn relation_kinds_sql_(kinds_: &[RelationKind], params_: &mut Params_) -> String {
    let mut placeholders = Vec::new();
    for kind in kinds_ {
        placeholders.push(push_text_(params_, kind.name()).to_string());
    }
    format!("r.kind IN ({})", placeholders.join(", "))
}

/// 关系字段过滤表达式。
pub(super) fn relation_field_expr_(
    field_: QueryField,
    value_: &str,
    prefix_: bool,
    params_: &mut Params_,
) -> Result<String, DbError> {
    if let Some(sql) = relation_scalar_expr_(field_, value_, params_)? {
        return Ok(sql);
    }
    let (kinds, incoming, semantic) = relation_kinds_(field_)?;
    let kind_sql = relation_kinds_sql_(kinds, params_);
    let subject_sql = if incoming {
        target_subject_match_(params_, value_, prefix_)
    } else {
        subject_match_(params_, "s", value_, prefix_)
    };
    let mut sql = format!("(({kind_sql}) AND {subject_sql}");
    if semantic {
        let unresolved = push_text_(params_, RelationResolution::Unresolved.name());
        sql.push_str(&format!(" AND r.resolution <> {unresolved}"));
    }
    sql.push(')');
    Ok(format!("COALESCE(({sql}), 0)"))
}
