//! cidb 查询表达式的 SQL 翻译。

use cqb_core::indexing::{
    DeclKind, QueryExpr, QueryField, QuerySpec, RelationKind, RelationResolution, parse_tag_filter,
};
use turso::Value as SqlValue;

use crate::{error::DbError, store::WorkerState_};

use super::sql::{
    Params_, fts_query_string_, match_column_, push_int_, push_text_, subject_match_,
    target_subject_match_,
};

/// FTS 匹配表达式。
///
/// Turso 0.9 的 FTS 索引只识别形如
/// `SELECT * FROM symbols WHERE fts_match(cols, ?)` 的固定查询；带版本过滤与布尔
/// 条件的查询把 FTS 子查询包成 `IN` 集合后再在外层做结构化过滤。
fn text_expr_(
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
    version_id: i64,
    alias: &str,
    value: &str,
    params: &mut Params_,
) -> Result<String, DbError> {
    let Some(filter) = parse_tag_filter(value) else {
        return Err(DbError::InvalidQuery(format!("非法标签：{value}")));
    };
    let v = params.push_(SqlValue::Integer(version_id));
    let kind = params.push_(SqlValue::Text(
        match filter.kind {
            cqb_core::indexing::TagKind::Meta => "meta",
            cqb_core::indexing::TagKind::User => "user",
        }
        .to_string(),
    ));
    let meta = params.push_(SqlValue::Text(filter.meta.meta_tag_name().to_string()));
    let mut sql = format!(
        "EXISTS (SELECT 1 FROM tags t WHERE t.version_id = {v} AND t.symbol_key = {alias}.key AND t.kind = {kind} AND t.meta = {meta}"
    );
    if let Some(label) = filter.label {
        let label_ph = params.push_(SqlValue::Text(label.to_string()));
        sql.push_str(&format!(" AND t.label = {label_ph}"));
    }
    sql.push(')');
    Ok(sql)
}

/// 非关系字段过滤表达式。
fn field_expr_(
    version_id: i64,
    alias: &str,
    field: QueryField,
    value: &str,
    prefix: bool,
    params: &mut Params_,
) -> Result<String, DbError> {
    let raw = match field {
        QueryField::Kind => {
            let kind = DeclKind::parse_name(value)
                .ok_or_else(|| DbError::InvalidQuery(format!("未知符号种类：{value}")))?;
            let placeholder = push_text_(params, kind.name());
            format!("{alias}.kind = {placeholder}")
        }
        QueryField::Name => match_column_(params, &format!("{alias}.name"), value, prefix),
        QueryField::Path => match_column_(params, &format!("{alias}.full_path"), value, prefix),
        QueryField::Crate => match_column_(params, &format!("{alias}.crate_name"), value, prefix),
        QueryField::Module => {
            match_column_(params, &format!("{alias}.module_path"), value, prefix)
        }
        QueryField::File => match_column_(params, &format!("{alias}.file"), value, prefix),
        QueryField::Tag => tag_expr_(version_id, alias, value, params)?,
        _ => {
            return Err(DbError::InvalidQuery(format!(
                "字段 {} 不能用于符号过滤",
                field.name()
            )));
        }
    };
    Ok(format!("COALESCE(({raw}), 0)"))
}

/// 关系字段过滤表达式。
fn relation_field_expr_(
    field: QueryField,
    value: &str,
    prefix: bool,
    params: &mut Params_,
) -> Result<String, DbError> {
    match field {
        QueryField::Resolution => {
            let resolution = RelationResolution::parse_name(value).ok_or_else(|| {
                DbError::InvalidQuery(format!("未知关系解析状态：{value}"))
            })?;
            let placeholder = push_text_(params, resolution.name());
            return Ok(format!(
                "COALESCE((r.resolution = {placeholder}), 0)"
            ));
        }
        QueryField::External => {
            let external = match value {
                "true" => true,
                "false" => false,
                _ => {
                    return Err(DbError::InvalidQuery(format!(
                        "external 字段只接受 true/false：{value}"
                    )));
                }
            };
            let placeholder = push_text_(params, "external");
            let sql =
                format!("(r.target_kind = 'external' AND r.resolution = {placeholder})");
            return Ok(if external {
                format!("COALESCE(({sql}), 0)")
            } else {
                format!("COALESCE((NOT {sql}), 0)")
            });
        }
        QueryField::RelationKind => {
            let kind = RelationKind::parse_name(value)
                .ok_or_else(|| DbError::InvalidQuery(format!("未知关系种类：{value}")))?;
            let placeholder = push_text_(params, kind.name());
            return Ok(format!("COALESCE((r.kind = {placeholder}), 0)"));
        }
        _ => {}
    }
    let (kinds, incoming, semantic): (&[RelationKind], bool, bool) = match field {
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
                field.name()
            )));
        }
    };
    let mut placeholders = Vec::new();
    for kind in kinds {
        placeholders.push(push_text_(params, kind.name()).to_string());
    }
    let kind_sql = format!("r.kind IN ({})", placeholders.join(", "));
    let subject_sql = if incoming {
        target_subject_match_(params, value, prefix)
    } else {
        subject_match_(params, "s", value, prefix)
    };
    let mut sql = format!("(({kind_sql}) AND {subject_sql}");
    if semantic {
        let unresolved =
            push_text_(params, RelationResolution::Unresolved.name());
        sql.push_str(&format!(" AND r.resolution <> {unresolved}"));
    }
    sql.push(')');
    Ok(format!("COALESCE(({sql}), 0)"))
}

impl WorkerState_ {
    /// 递归构建查询表达式的 SQL。
    pub(super) fn build_expr_(
        &self,
        version_id: i64,
        spec: &QuerySpec,
        index: u32,
        relation_mode: bool,
        params: &mut Params_,
    ) -> Result<String, DbError> {
        let node = spec
            .node(index)
            .ok_or_else(|| DbError::InvalidQuery("查询节点越界".to_string()))?;
        match node {
            QueryExpr::Text {
                value,
                phrase,
                prefix,
            } => {
                let raw = text_expr_(
                    version_id,
                    params,
                    value.as_str(),
                    *phrase,
                    *prefix,
                );
                Ok(format!("COALESCE(({raw}), 0)"))
            }
            QueryExpr::Field {
                field,
                value,
                prefix,
            } => {
                if field.is_relation() {
                    if !relation_mode {
                        return Err(DbError::InvalidQuery(format!(
                            "关系字段 {} 需要关系查询模式",
                            field.name()
                        )));
                    }
                    relation_field_expr_(*field, value.as_str(), *prefix, params)
                } else {
                    field_expr_(
                        version_id,
                        "s",
                        *field,
                        value.as_str(),
                        *prefix,
                        params,
                    )
                }
            }
            QueryExpr::And {
                children,
            } => {
                let mut parts = Vec::new();
                for child in children {
                    parts.push(self.build_expr_(
                        version_id,
                        spec,
                        *child,
                        relation_mode,
                        params,
                    )?);
                }
                Ok(format!("({})", parts.join(" AND ")))
            }
            QueryExpr::Or {
                children,
            } => {
                let mut parts = Vec::new();
                for child in children {
                    parts.push(self.build_expr_(
                        version_id,
                        spec,
                        *child,
                        relation_mode,
                        params,
                    )?);
                }
                Ok(format!("({})", parts.join(" OR ")))
            }
            QueryExpr::Not {
                child,
            } => {
                let inner = self.build_expr_(
                    version_id,
                    spec,
                    *child,
                    relation_mode,
                    params,
                )?;
                Ok(format!("NOT (COALESCE(({inner}), 0))"))
            }
        }
    }
}
