//! 类型化查询翻译：把 [`QuerySpec`] 转为 Turso FTS/SQL 并组装响应。

use abs_str::String as AbsString;
use cqb_core::indexing::{
    DeclKind, Delta, HistoryChange, HistoryRequest, HistoryResponse, QueryExpr, QueryField,
    QueryResponse, QueryResult, QuerySpec, RelationDirection, RelationHit, RelationKind,
    RelationQuery, RelationResolution, RelationTarget, SourceSpan, SymbolHistoryEntry, SymbolHit,
    SymbolSnapshot, parse_tag_filter, delta_from_snapshots,
};
use turso::Value as SqlValue;

use crate::{
    error::DbError,
    store::{WorkerState_, encode_symbol_key_},
};

/// 默认返回结果数。
const K_DEFAULT_LIMIT: u64 = 100u64;

/// 最大返回结果数。
const K_MAX_LIMIT: u64 = 1000u64;

/// SQL 参数收集器。
///
/// @ability search
/// @domain query
/// @layer query_layer
struct Params_ {
    /// 按占位符出现顺序排列的参数。
    values_: Vec<SqlValue>,
}

impl Params_ {
    /// 创建空参数列表。
    fn new_() -> Self {
        Self { values_: Vec::new() }
    }

    /// 追加参数并返回 `?` 占位符。
    fn push_(&mut self, value: SqlValue) -> &'static str {
        self.values_.push(value);
        "?"
    }
}

/// 文本参数辅助。
fn push_text_(params: &mut Params_, value: impl Into<String>) -> &'static str {
    params.push_(SqlValue::Text(value.into()))
}

/// 整数参数辅助。
fn push_int_(params: &mut Params_, value: i64) -> &'static str {
    params.push_(SqlValue::Integer(value))
}

/// 转义 LIKE 前缀。
fn like_prefix_(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push('%');
    out
}

/// 构造等值或前缀匹配条件。
fn match_column_(params: &mut Params_, expr: &str, value: &str, prefix: bool) -> String {
    if prefix {
        let placeholder = params.push_(SqlValue::Text(like_prefix_(value)));
        format!("{expr} LIKE {placeholder} ESCAPE '\\'")
    } else {
        let placeholder = params.push_(SqlValue::Text(value.to_string()));
        format!("{expr} = {placeholder}")
    }
}

/// 转义 Lucene 词项中的特殊字符。
fn escape_lucene_word_(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if matches!(
            ch,
            '\\' | '+' | '-' | '!' | '(' | ')' | '{' | '}' | '[' | ']' | '^' | '"' | '~' | '*'
                | '?' | ':' | ' '
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// 把文本值包成 Lucene 引号短语。
fn lucene_quote_(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// 构造传给 Turso FTS 的查询字符串。
fn fts_query_string_(value: &str, _phrase: bool, prefix: bool) -> String {
    if prefix {
        format!("{}*", escape_lucene_word_(value))
    } else {
        lucene_quote_(value)
    }
}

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

/// 源符号主体匹配条件。
fn subject_match_(params: &mut Params_, alias: &str, value: &str, prefix: bool) -> String {
    let full_path = match_column_(
        params,
        &format!("{alias}.full_path"),
        value,
        prefix,
    );
    let name = match_column_(params, &format!("{alias}.name"), value, prefix);
    format!("({full_path} OR {name})")
}

/// 关系目标主体匹配条件（用于入向关系）。
fn target_subject_match_(params: &mut Params_, value: &str, prefix: bool) -> String {
    let external = match_column_(params, "r.target_ref", value, prefix);
    let target_full = match_column_(params, "t.full_path", value, prefix);
    let target_name = match_column_(params, "t.name", value, prefix);
    format!(
        "((r.target_kind = 'external' AND {external}) OR EXISTS (SELECT 1 FROM symbols t WHERE t.version_id = r.version_id AND t.key = r.target_ref AND ({target_full} OR {target_name})))"
    )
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
    fn build_expr_(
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

    /// 执行类型化查询。
    pub(crate) fn search_(&self, spec: &QuerySpec) -> Result<QueryResponse, DbError> {
        spec.validate()
            .map_err(|message| DbError::InvalidQuery(message.to_string()))?;
        let version = self.version_by_revision_(
            spec.revision.as_ref().map(|value| value.as_str()),
        )?;
        let version_id = version.id_;
        let revision = Some(AbsString::from_str_in(
            &version.revision_(),
            std::alloc::Global,
        ));
        let relation_mode = spec.has_relation();
        let mut params = Params_::new_();
        let version_ph = push_int_(&mut params, version_id);
        let expr_sql = self.build_expr_(
            version_id,
            spec,
            spec.root,
            relation_mode,
            &mut params,
        )?;
        let (from_sql, select_sql, where_version) = if relation_mode {
            (
                "relations r JOIN symbols s ON s.version_id = r.version_id AND s.key = r.source_key",
                "SELECT r.relation_key",
                format!("r.version_id = {version_ph}"),
            )
        } else {
            (
                "symbols s",
                "SELECT s.key",
                format!("s.version_id = {version_ph}"),
            )
        };
        let where_sql = format!("{where_version} AND ({expr_sql})");
        let count_sql = format!("SELECT COUNT(*) FROM {from_sql} WHERE {where_sql}");
        let count_rows = self.rows_(&count_sql, params.values_.clone())?;
        let total = match count_rows.first() {
            Some(row) => match row.get_value(0usize).map_err(crate::store::db_err_)? {
                SqlValue::Integer(value) => u64::try_from(value.max(0)).unwrap_or(0),
                _ => 0u64,
            },
            None => 0u64,
        };
        let limit = spec
            .limit
            .unwrap_or(K_DEFAULT_LIMIT)
            .min(K_MAX_LIMIT);
        let offset = spec.offset.unwrap_or(0u64);
        let mut main_params = params.values_.clone();
        let order_sql = if relation_mode {
            "ORDER BY r.span_file ASC, r.start_line ASC, r.start_col ASC, r.kind ASC, r.source_key ASC, r.relation_key ASC".to_string()
        } else {
            "ORDER BY s.file ASC, s.start_line ASC, s.start_col ASC, s.kind ASC, s.path ASC, s.key ASC".to_string()
        };
        main_params.push(SqlValue::Integer(
            i64::try_from(limit).unwrap_or(i64::MAX),
        ));
        main_params.push(SqlValue::Integer(
            i64::try_from(offset).unwrap_or(i64::MAX),
        ));
        let rows_sql = format!(
            "{select_sql} FROM {from_sql} WHERE {where_sql} {order_sql} LIMIT ? OFFSET ?"
        );
        let rows = self.rows_(&rows_sql, main_params)?;
        let mut results = Vec::new();
        if relation_mode {
            for row in &rows {
                let relation_key = match row.get_value(0usize).map_err(crate::store::db_err_)? {
                    SqlValue::Text(value) => value,
                    _ => continue,
                };
                let Some(relation) = self.load_relation_(version_id, &relation_key)? else {
                    continue;
                };
                let source_key = encode_symbol_key_(&relation.source);
                let Some(source) = self.load_symbol_(version_id, &source_key)? else {
                    continue;
                };
                let target = match &relation.target {
                    RelationTarget::Symbol(id) => {
                        self.load_symbol_(version_id, &encode_symbol_key_(id))?
                    }
                    RelationTarget::External(_) => None,
                };
                results.push(QueryResult::Relation(RelationHit {
                    relation,
                    source,
                    target,
                    revision: revision.clone(),
                }));
            }
        } else {
            for row in &rows {
                let key = match row.get_value(0usize).map_err(crate::store::db_err_)? {
                    SqlValue::Text(value) => value,
                    _ => continue,
                };
                let Some(symbol) = self.load_symbol_(version_id, &key)? else {
                    continue;
                };
                results.push(QueryResult::Symbol(SymbolHit {
                    symbol,
                    revision: revision.clone(),
                }));
            }
        }
        Ok(QueryResponse {
            query: None,
            revision,
            results,
            total,
        })
    }

    /// 执行关系查询。
    pub(crate) fn relations_(&self, query: &RelationQuery) -> Result<QueryResponse, DbError> {
        let (field, exact_kind) = match (query.direction, query.kind) {
            (RelationDirection::Outgoing, None) => (QueryField::References, None),
            (RelationDirection::Incoming, None) => (QueryField::ReferencedBy, None),
            (RelationDirection::Outgoing, Some(RelationKind::Calls)) => {
                (QueryField::Calls, None)
            }
            (RelationDirection::Incoming, Some(RelationKind::Calls)) => {
                (QueryField::CalledBy, None)
            }
            (RelationDirection::Outgoing, Some(RelationKind::Impl)) => {
                (QueryField::ImplementedBy, None)
            }
            (RelationDirection::Incoming, Some(RelationKind::Impl)) => {
                (QueryField::Implements, None)
            }
            (RelationDirection::Outgoing, Some(RelationKind::TypeContains)) => {
                (QueryField::Contains, None)
            }
            (RelationDirection::Incoming, Some(RelationKind::TypeContains)) => {
                (QueryField::ContainedBy, None)
            }
            (RelationDirection::Outgoing, Some(RelationKind::SignatureDepends)) => {
                (QueryField::Depends, Some(RelationKind::SignatureDepends))
            }
            (RelationDirection::Incoming, Some(RelationKind::SignatureDepends)) => {
                (QueryField::DependedBy, Some(RelationKind::SignatureDepends))
            }
            (RelationDirection::Outgoing, Some(RelationKind::TypeDepends)) => {
                (QueryField::Depends, Some(RelationKind::TypeDepends))
            }
            (RelationDirection::Incoming, Some(RelationKind::TypeDepends)) => {
                (QueryField::DependedBy, Some(RelationKind::TypeDepends))
            }
            (RelationDirection::Outgoing, Some(RelationKind::ExternalDepends)) => {
                (QueryField::ExternalDepends, None)
            }
            (RelationDirection::Incoming, Some(RelationKind::ExternalDepends)) => {
                (QueryField::ExternalDependedBy, None)
            }
            (RelationDirection::Outgoing, Some(RelationKind::Contains)) => {
                (QueryField::Nests, None)
            }
            (RelationDirection::Incoming, Some(RelationKind::Contains)) => {
                (QueryField::NestedBy, None)
            }
            (RelationDirection::Outgoing, Some(kind)) => {
                (QueryField::References, Some(kind))
            }
            (RelationDirection::Incoming, Some(kind)) => {
                (QueryField::ReferencedBy, Some(kind))
            }
        };
        let mut nodes = vec![QueryExpr::Field {
            field,
            value: query.symbol.clone(),
            prefix: false,
        }];
        let root = if let Some(kind) = exact_kind {
            nodes.push(QueryExpr::Field {
                field: QueryField::RelationKind,
                value: AbsString::from_str_in(kind.name(), std::alloc::Global),
                prefix: false,
            });
            nodes.push(QueryExpr::And {
                children: vec![0u32, 1u32],
            });
            2u32
        } else {
            0u32
        };
        let spec = QuerySpec {
            nodes,
            root,
            revision: query.revision.clone(),
            limit: query.limit,
            offset: query.offset,
        };
        self.search_(&spec)
    }

    /// 查询符号历史。
    pub(crate) fn history_(&self, request: &HistoryRequest) -> Result<HistoryResponse, DbError> {
        let max_version = self.version_by_revision_(
            request.revision.as_ref().map(|value| value.as_str()),
        )?;
        let versions = self.all_versions_()?;
        let mut entries = Vec::new();
        let mut previous: Option<SymbolSnapshot> = None;
        let mut present = false;
        for version in versions {
            if version.id_ > max_version.id_ {
                break;
            }
            let mut found =
                self.find_symbols_named_(version.id_, request.symbol.as_str())?;
            let current = if found.is_empty() {
                None
            } else {
                Some(found.remove(0usize))
            };
            let info = version.info_();
            match current {
                Some(symbol) => {
                    let change = match &previous {
                        None => HistoryChange::Added,
                        Some(previous) => {
                            if previous.id.eq_id(&symbol.id) {
                                if previous.fingerprint != symbol.fingerprint {
                                    HistoryChange::Updated
                                } else if !span_eq_(&previous.span, &symbol.span) {
                                    HistoryChange::Moved
                                } else {
                                    HistoryChange::Unchanged
                                }
                            } else {
                                HistoryChange::Renamed
                            }
                        }
                    };
                    entries.push(SymbolHistoryEntry {
                        version: info,
                        symbol: Some(symbol.clone()),
                        change,
                    });
                    previous = Some(symbol);
                    present = true;
                }
                None => {
                    if present {
                        entries.push(SymbolHistoryEntry {
                            version: info,
                            symbol: None,
                            change: HistoryChange::Removed,
                        });
                        previous = None;
                        present = false;
                    }
                }
            }
        }
        let revision = Some(AbsString::from_str_in(
            &max_version.revision_(),
            std::alloc::Global,
        ));
        Ok(HistoryResponse {
            symbol: request.symbol.clone(),
            revision,
            total: entries.len() as u64,
            entries,
        })
    }

    /// 计算任意两个版本的差异。
    pub(crate) fn diff_(&self, base: &str, head: &str) -> Result<Delta, DbError> {
        let base_version = self.version_by_revision_(Some(base))?;
        let head_version = self.version_by_revision_(Some(head))?;
        let old = self.load_snapshot_(base_version.id_)?;
        let new = self.load_snapshot_(head_version.id_)?;
        let mut delta = delta_from_snapshots(&old, &new, &std::alloc::Global);
        if delta.base.is_none() {
            delta.base = Some(AbsString::from_str_in(base, std::alloc::Global));
        }
        Ok(delta)
    }
}

/// 比较两个源码位置。
fn span_eq_(left: &SourceSpan, right: &SourceSpan) -> bool {
    left.file.as_str() == right.file.as_str()
        && left.range.start == right.range.start
        && left.range.end == right.range.end
        && left.start.line == right.start.line
        && left.start.column == right.start.column
        && left.end.line == right.end.line
        && left.end.column == right.end.column
}
