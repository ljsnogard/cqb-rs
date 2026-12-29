//! cidb 存储层的符号、关系与快照读取。

use std::collections::BTreeMap;
use cqb_core::indexing::{
    CfgCondition, CheckStatus, RelationSnapshot, Snapshot, SymbolSnapshot,
};

use crate::error::DbError;

use super::{
    rows::{
        RELATION_COLUMNS_, SYMBOL_COLUMNS_, decode_cfg_conditions_, int_, relation_from_row_,
        row_int_, row_text_, symbol_from_row_, text_,
    },
    state::WorkerState_,
    tags::effective_tags_with_vocabulary_,
};

impl WorkerState_ {
    /// 加载指定版本中的一个符号。
    pub(crate) fn load_symbol_(
        &self,
        version_id: i64,
        key: &str,
    ) -> Result<Option<SymbolSnapshot>, DbError> {
        let rows = self.rows_(
            &format!(
                "SELECT {SYMBOL_COLUMNS_} FROM symbols WHERE version_id = ? AND key = ?"
            ),
            vec![int_(version_id), text_(key)],
        )?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let tags = self.load_effective_tags_(version_id, key)?;
        let cfg = self.load_cfg_(version_id, key)?;
        Ok(Some(symbol_from_row_(row, tags, cfg)?))
    }

    /// 加载指定版本中的一条关系。
    pub(crate) fn load_relation_(
        &self,
        version_id: i64,
        relation_key: &str,
    ) -> Result<Option<RelationSnapshot>, DbError> {
        let rows = self.rows_(
            &format!(
                "SELECT {RELATION_COLUMNS_} FROM relations WHERE version_id = ? AND relation_key = ?"
            ),
            vec![int_(version_id), text_(relation_key)],
        )?;
        rows.first().map(relation_from_row_).transpose()
    }

    /// 加载指定符号的 cfg 归属。
    fn load_cfg_(
        &self,
        version_id: i64,
        key: &str,
    ) -> Result<Option<CfgCondition>, DbError> {
        let rows = self.rows_(
            "SELECT conditions, test_entry FROM symbol_cfg WHERE version_id = ? AND symbol_key = ?",
            vec![int_(version_id), text_(key)],
        )?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        Ok(Some(CfgCondition {
            conditions: decode_cfg_conditions_(&row_text_(row, 0usize)?)?,
            test_entry: row_int_(row, 1usize)? != 0,
        }))
    }

    /// 加载指定版本的全部 cfg 归属。
    fn load_all_cfg_(
        &self,
        version_id: i64,
    ) -> Result<BTreeMap<String, CfgCondition>, DbError> {
        let rows = self.rows_(
            "SELECT symbol_key, conditions, test_entry FROM symbol_cfg WHERE version_id = ?",
            vec![int_(version_id)],
        )?;
        let mut out = BTreeMap::new();
        for row in &rows {
            out.insert(
                row_text_(row, 0usize)?,
                CfgCondition {
                    conditions: decode_cfg_conditions_(&row_text_(row, 1usize)?)?,
                    test_entry: row_int_(row, 2usize)? != 0,
                },
            );
        }
        Ok(out)
    }

    /// 加载指定版本的完整快照。
    pub(crate) fn load_snapshot_(&self, version_id: i64) -> Result<Snapshot, DbError> {
        let version = self.version_by_id_(version_id)?;
        let symbol_rows = self.rows_(
            &format!(
                "SELECT {SYMBOL_COLUMNS_} FROM symbols WHERE version_id = ? ORDER BY file ASC, start_line ASC, start_col ASC, kind ASC, path ASC, key ASC"
            ),
            vec![int_(version_id)],
        )?;
        let mut tags_by_key = self.load_all_raw_tags_(version_id)?;
        let mut cfg_by_key = self.load_all_cfg_(version_id)?;
        let approved = self.load_approved_vocabulary_()?;
        let mut symbols = Vec::new();
        for row in &symbol_rows {
            let key = row_text_(row, 0usize)?;
            let raw_tags = tags_by_key.remove(&key).unwrap_or_default();
            let tags = effective_tags_with_vocabulary_(&raw_tags, &approved);
            symbols.push(symbol_from_row_(row, tags, cfg_by_key.remove(&key))?);
        }
        let relation_rows = self.rows_(
            &format!(
                "SELECT {RELATION_COLUMNS_} FROM relations WHERE version_id = ? ORDER BY span_file ASC, start_line ASC, start_col ASC, kind ASC, source_key ASC, relation_key ASC"
            ),
            vec![int_(version_id)],
        )?;
        let mut relations = Vec::new();
        for row in &relation_rows {
            relations.push(relation_from_row_(row)?);
        }
        Ok(Snapshot {
            meta: version.meta_,
            symbols,
            relations,
            diagnostics: Vec::new(),
        })
    }

    /// 按名称或全路径查找符号，按位置排序。
    pub(crate) fn find_symbols_named_(
        &self,
        version_id: i64,
        symbol: &str,
    ) -> Result<Vec<SymbolSnapshot>, DbError> {
        let key = symbol.to_string();
        let rows = self.rows_(
            &format!(
                "SELECT {SYMBOL_COLUMNS_} FROM symbols WHERE version_id = ? AND (full_path = ? OR name = ? OR key = ?) ORDER BY file ASC, start_line ASC, start_col ASC, kind ASC, path ASC"
            ),
            vec![
                int_(version_id),
                text_(symbol),
                text_(symbol),
                text_(key.as_str()),
            ],
        )?;
        let mut out = Vec::new();
        for row in &rows {
            let key = row_text_(row, 0usize)?;
            let tags = self.load_effective_tags_(version_id, &key)?;
            let cfg = self.load_cfg_(version_id, &key)?;
            out.push(symbol_from_row_(row, tags, cfg)?);
        }
        Ok(out)
    }

    /// 当前索引健康信息。
    pub(crate) fn health_(&self) -> Result<cqb_core::indexing::HealthResponse, DbError> {
        let current = self.current_version_()?;
        let versions = self.count_versions_()?;
        match current {
            Some(row) => {
                let symbols = self.count_symbols_(row.id_)?;
                let relations = self.count_relations_(row.id_)?;
                let check = row.meta_.check;
                Ok(cqb_core::indexing::HealthResponse {
                    indexed: true,
                    version: Some(row.info_()),
                    symbols,
                    relations,
                    versions,
                    check,
                })
            }
            None => Ok(cqb_core::indexing::HealthResponse {
                indexed: false,
                version: None,
                symbols: 0,
                relations: 0,
                versions,
                check: CheckStatus::Skipped,
            }),
        }
    }
}
