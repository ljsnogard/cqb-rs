//! cidb 查询表达式的 SQL 翻译。

use cqb_core::indexing::{QueryExpr, QueryField, QuerySpec};
use crate::{error::DbError, store::WorkerState_};

use super::{
    fields::{FieldScope_, field_expr_, relation_field_expr_, text_expr_},
    sql::Params_,
};

/// 查询表达式的递归翻译上下文。
struct ExprContext_ {
    /// 当前查询的版本 id。
    version_id_: i64,
    /// 是否允许关系字段。
    relation_mode_: bool,
}

impl ExprContext_ {
    /// 递归翻译一个查询节点。
    fn build_(
        &self,
        spec_: &QuerySpec,
        index_: u32,
        params_: &mut Params_,
    ) -> Result<String, DbError> {
        let node = spec_
            .node(index_)
            .ok_or_else(|| DbError::InvalidQuery("查询节点越界".to_string()))?;
        match node {
            QueryExpr::Text {
                value,
                phrase,
                prefix,
            } => {
                let raw = text_expr_(
                    self.version_id_,
                    params_,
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
            } => self.build_field_(*field, value.as_str(), *prefix, params_),
            QueryExpr::And {
                children,
            } => self.join_(spec_, children, params_, " AND "),
            QueryExpr::Or {
                children,
            } => self.join_(spec_, children, params_, " OR "),
            QueryExpr::Not {
                child,
            } => {
                let inner = self.build_(spec_, *child, params_)?;
                Ok(format!("NOT (COALESCE(({inner}), 0))"))
            }
        }
    }

    /// 翻译一个字段过滤节点。
    fn build_field_(
        &self,
        field_: QueryField,
        value_: &str,
        prefix_: bool,
        params_: &mut Params_,
    ) -> Result<String, DbError> {
        if field_.is_relation() {
            if !self.relation_mode_ {
                return Err(DbError::InvalidQuery(format!(
                    "关系字段 {} 需要关系查询模式",
                    field_.name()
                )));
            }
            return relation_field_expr_(field_, value_, prefix_, params_);
        }
        let scope = FieldScope_ {
            version_id_: self.version_id_,
            alias_: "s",
        };
        field_expr_(&scope, field_, value_, prefix_, params_)
    }

    /// 用指定连接词组合子查询。
    fn join_(
        &self,
        spec_: &QuerySpec,
        children_: &[u32],
        params_: &mut Params_,
        joiner_: &str,
    ) -> Result<String, DbError> {
        let mut parts = Vec::new();
        for child in children_ {
            parts.push(self.build_(spec_, *child, params_)?);
        }
        Ok(format!("({})", parts.join(joiner_)))
    }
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
        ExprContext_ {
            version_id_: version_id,
            relation_mode_: relation_mode,
        }
        .build_(spec, index, params)
    }
}
