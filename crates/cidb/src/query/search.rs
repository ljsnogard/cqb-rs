//! cidb 的类型化查询与关系查询执行。

use abs_str::String as AbsString;
use cqb_core::indexing::{
    QueryExpr, QueryField, QueryResponse, QueryResult, QuerySpec, RelationDirection, RelationHit,
    RelationKind, RelationQuery, RelationTarget, SymbolHit,
};
use turso::{Row, Value as SqlValue};

use crate::{
    error::DbError,
    store::{SqlParams_, WorkerState_, encode_symbol_key_},
};

use super::sql::{Params_, push_int_};

/// 默认返回结果数。
const K_DEFAULT_LIMIT: u64 = 100u64;

/// 最大返回结果数。
const K_MAX_LIMIT: u64 = 1000u64;

/// 返回查询的 from/select 片段与版本过滤条件。
fn search_source_(relation_mode_: bool, version_ph_: &str) -> (&'static str, &'static str, String) {
    if relation_mode_ {
        (
            "relations r JOIN symbols s ON s.version_id = r.version_id AND s.key = r.source_key",
            "SELECT r.relation_key",
            format!("r.version_id = {version_ph_}"),
        )
    } else {
        (
            "symbols s",
            "SELECT s.key",
            format!("s.version_id = {version_ph_}"),
        )
    }
}

/// 返回实际使用的 limit。
fn search_limit_(spec_: &QuerySpec) -> u64 {
    spec_.limit.unwrap_or(K_DEFAULT_LIMIT).min(K_MAX_LIMIT)
}

/// 返回结果排序片段。
fn search_order_(relation_mode_: bool) -> &'static str {
    if relation_mode_ {
        "ORDER BY r.span_file ASC, r.start_line ASC, r.start_col ASC, r.kind ASC, r.source_key ASC, r.relation_key ASC"
    } else {
        "ORDER BY s.file ASC, s.start_line ASC, s.start_col ASC, s.kind ASC, s.path ASC, s.key ASC"
    }
}

impl WorkerState_ {
    /// 执行 COUNT 查询并读取总数。
    fn search_total_(&self, sql_: &str, params_: SqlParams_) -> Result<u64, DbError> {
        let rows = self.rows_(sql_, params_)?;
        let Some(row) = rows.first() else {
            return Ok(0u64);
        };
        match row.get_value(0usize).map_err(crate::store::db_err_)? {
            SqlValue::Integer(value) => Ok(u64::try_from(value.max(0)).unwrap_or(0)),
            _ => Ok(0u64),
        }
    }

    /// 把一行主键转换成一个关系查询结果。
    fn query_relation_result_(
        &self,
        version_id_: i64,
        relation_key_: &str,
        revision_: &Option<AbsString>,
    ) -> Result<Option<QueryResult>, DbError> {
        let Some(relation) = self.load_relation_(version_id_, relation_key_)? else {
            return Ok(None);
        };
        let source_key = encode_symbol_key_(&relation.source);
        let Some(source) = self.load_symbol_(version_id_, &source_key)? else {
            return Ok(None);
        };
        let target = match &relation.target {
            RelationTarget::Symbol(id) => {
                self.load_symbol_(version_id_, &encode_symbol_key_(id))?
            }
            RelationTarget::External(_) => None,
        };
        Ok(Some(QueryResult::Relation(RelationHit {
            relation,
            source,
            target,
            revision: revision_.clone(),
        })))
    }

    /// 把一行主键转换成一个符号查询结果。
    fn query_symbol_result_(
        &self,
        version_id_: i64,
        key_: &str,
        revision_: &Option<AbsString>,
    ) -> Result<Option<QueryResult>, DbError> {
        let Some(symbol) = self.load_symbol_(version_id_, key_)? else {
            return Ok(None);
        };
        Ok(Some(QueryResult::Symbol(SymbolHit {
            symbol,
            revision: revision_.clone(),
        })))
    }

    /// 把主键行集转换为查询结果。
    fn query_results_(
        &self,
        version_id_: i64,
        relation_mode_: bool,
        rows_: &[Row],
        revision_: &Option<AbsString>,
    ) -> Result<Vec<QueryResult>, DbError> {
        let mut results = Vec::new();
        for row in rows_ {
            let key = match row.get_value(0usize).map_err(crate::store::db_err_)? {
                SqlValue::Text(value) => value,
                _ => continue,
            };
            let result = if relation_mode_ {
                self.query_relation_result_(version_id_, &key, revision_)?
            } else {
                self.query_symbol_result_(version_id_, &key, revision_)?
            };
            if let Some(result) = result {
                results.push(result);
            }
        }
        Ok(results)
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
        let (from_sql, select_sql, where_version) = search_source_(relation_mode, version_ph);
        let where_sql = format!("{where_version} AND ({expr_sql})");
        let count_sql = format!("SELECT COUNT(*) FROM {from_sql} WHERE {where_sql}");
        let total = self.search_total_(&count_sql, params.values_.clone())?;
        let limit = search_limit_(spec);
        let offset = spec.offset.unwrap_or(0u64);
        let mut main_params = params.values_.clone();
        main_params.push(SqlValue::Integer(
            i64::try_from(limit).unwrap_or(i64::MAX),
        ));
        main_params.push(SqlValue::Integer(
            i64::try_from(offset).unwrap_or(i64::MAX),
        ));
        let rows_sql = format!(
            "{select_sql} FROM {from_sql} WHERE {where_sql} {} LIMIT ? OFFSET ?",
            search_order_(relation_mode)
        );
        let rows = self.rows_(&rows_sql, main_params)?;
        let results = self.query_results_(version_id, relation_mode, &rows, &revision)?;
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
}
