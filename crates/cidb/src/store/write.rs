//! cidb 存储层的快照与增量写入。

use std::collections::BTreeSet;

use cqb_core::{
    indexing::{
        Delta, RelationChange, RelationSnapshot, Snapshot, SymbolChange, SymbolSnapshot,
        VersionInfo,
    },
    labels::MetaLabel,
};

use crate::error::DbError;

use super::rows::encode_cfg_conditions_;
use super::{
    keys::{
        encode_module_path_, encode_path_, encode_relation_key_,
        encode_symbol_key_, relation_target_parts_, tag_kind_name_, tags_text_of_,
        visibility_to_string_,
    },
    rows::{int_, opt_text_, text_, u64_to_i64_},
    state::WorkerState_,
    tags::effective_tags_with_vocabulary_,
};

impl WorkerState_ {
    /// 写入一个符号及其标签。
    fn insert_symbol_(
        &self,
        version_id: i64,
        symbol: &SymbolSnapshot,
        approved_: &BTreeSet<(MetaLabel, String)>,
    ) -> Result<(), DbError> {
        let key = encode_symbol_key_(&symbol.id);
        let path = encode_path_(&symbol.id.path);
        let module_path = encode_module_path_(&symbol.module_path);
        let effective_tags = effective_tags_with_vocabulary_(&symbol.tags, approved_);
        let tags_text = tags_text_of_(&effective_tags);
        self.exec_(
            "INSERT INTO symbols (version_id, key, file, kind, path, name, full_path, crate_name, module_path, visibility, signature, doc, tags_text, fingerprint, span_start_byte, span_end_byte, start_line, start_col, end_line, end_col) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            vec![
                int_(version_id),
                text_(key.as_str()),
                text_(symbol.id.file.as_str()),
                text_(symbol.id.kind.name()),
                text_(path),
                text_(symbol.name.as_str()),
                text_(symbol.full_path.as_str()),
                opt_text_(symbol.crate_name.as_ref().map(|value| value.as_str())),
                text_(module_path),
                text_(visibility_to_string_(&symbol.visibility)),
                text_(symbol.signature.as_str()),
                text_(symbol.doc.as_str()),
                text_(tags_text),
                text_(symbol.fingerprint.to_string()),
                int_(u64_to_i64_(symbol.span.range.start)),
                int_(u64_to_i64_(symbol.span.range.end)),
                int_(i64::from(symbol.span.start.line)),
                int_(i64::from(symbol.span.start.column)),
                int_(i64::from(symbol.span.end.line)),
                int_(i64::from(symbol.span.end.column)),
            ],
        )?;
        if let Some(cfg) = &symbol.cfg {
            self.exec_(
                "INSERT INTO symbol_cfg (version_id, symbol_key, conditions, test_entry) VALUES (?, ?, ?, ?)",
                vec![
                    int_(version_id),
                    text_(key.as_str()),
                    text_(encode_cfg_conditions_(&cfg.conditions)),
                    int_(if cfg.test_entry { 1i64 } else { 0i64 }),
                ],
            )?;
        }
        for (index, tag) in symbol.tags.iter().enumerate() {
            self.exec_(
                "INSERT INTO tags (version_id, symbol_key, tag_index, kind, meta, label, file, start_byte, end_byte, start_line, start_col, end_line, end_col) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                vec![
                    int_(version_id),
                    text_(key.as_str()),
                    int_(u64_to_i64_(index as u64)),
                    text_(tag_kind_name_(tag.kind)),
                    text_(tag.meta.meta_tag_name()),
                    opt_text_(tag.label.as_ref().map(|value| value.as_str())),
                    text_(tag.span.file.as_str()),
                    int_(u64_to_i64_(tag.span.range.start)),
                    int_(u64_to_i64_(tag.span.range.end)),
                    int_(i64::from(tag.span.start.line)),
                    int_(i64::from(tag.span.start.column)),
                    int_(i64::from(tag.span.end.line)),
                    int_(i64::from(tag.span.end.column)),
                ],
            )?;
        }
        Ok(())
    }

    /// 删除符号及其标签。
    fn delete_symbol_(&self, version_id: i64, key: &str) -> Result<(), DbError> {
        self.exec_(
            "DELETE FROM tags WHERE version_id = ? AND symbol_key = ?",
            vec![int_(version_id), text_(key)],
        )?;
        self.exec_(
            "DELETE FROM symbol_cfg WHERE version_id = ? AND symbol_key = ?",
            vec![int_(version_id), text_(key)],
        )?;
        self.exec_(
            "DELETE FROM symbols WHERE version_id = ? AND key = ?",
            vec![int_(version_id), text_(key)],
        )?;
        Ok(())
    }

    /// 写入一条关系。
    fn insert_relation_(&self, version_id: i64, relation: &RelationSnapshot) -> Result<(), DbError> {
        let relation_key = encode_relation_key_(relation);
        let (target_kind, target_ref) = relation_target_parts_(&relation.target);
        self.exec_(
            "INSERT INTO relations (version_id, relation_key, source_key, kind, target_kind, target_ref, resolution, span_file, start_byte, end_byte, start_line, start_col, end_line, end_col) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            vec![
                int_(version_id),
                text_(relation_key),
                text_(encode_symbol_key_(&relation.source)),
                text_(relation.kind.name()),
                text_(target_kind),
                text_(target_ref),
                text_(relation.resolution.name()),
                text_(relation.span.file.as_str()),
                int_(u64_to_i64_(relation.span.range.start)),
                int_(u64_to_i64_(relation.span.range.end)),
                int_(i64::from(relation.span.start.line)),
                int_(i64::from(relation.span.start.column)),
                int_(i64::from(relation.span.end.line)),
                int_(i64::from(relation.span.end.column)),
            ],
        )?;
        Ok(())
    }

    /// 删除一条关系。
    fn delete_relation_(&self, version_id: i64, relation_key: &str) -> Result<(), DbError> {
        self.exec_(
            "DELETE FROM relations WHERE version_id = ? AND relation_key = ?",
            vec![int_(version_id), text_(relation_key)],
        )?;
        Ok(())
    }

    /// 应用一条符号变化。
    fn apply_symbol_change_(
        &self,
        version_id: i64,
        change: &SymbolChange,
        approved_: &BTreeSet<(MetaLabel, String)>,
    ) -> Result<(), DbError> {
        match change {
            SymbolChange::Added(symbol) => {
                // 增量基线可能是同一提交下的早期工作区版本；先删除同键行，
                // 让增量在键级幂等。
                self.delete_symbol_(version_id, &encode_symbol_key_(&symbol.id))?;
                self.insert_symbol_(version_id, symbol, approved_)
            }
            SymbolChange::Removed(symbol) => {
                self.delete_symbol_(version_id, &encode_symbol_key_(&symbol.id))
            }
            SymbolChange::Updated {
                old,
                new,
            }
            | SymbolChange::Moved {
                old,
                new,
            }
            | SymbolChange::Renamed {
                old,
                new,
            } => {
                self.delete_symbol_(version_id, &encode_symbol_key_(&old.id))?;
                self.delete_symbol_(version_id, &encode_symbol_key_(&new.id))?;
                self.insert_symbol_(version_id, new, approved_)
            }
        }
    }

    /// 应用一条关系变化。
    fn apply_relation_change_(
        &self,
        version_id: i64,
        change: &RelationChange,
    ) -> Result<(), DbError> {
        match change {
            RelationChange::Added(relation) => {
                self.delete_relation_(version_id, &encode_relation_key_(relation))?;
                self.insert_relation_(version_id, relation)
            }
            RelationChange::Removed(relation) => {
                self.delete_relation_(version_id, &encode_relation_key_(relation))
            }
            RelationChange::Updated {
                old,
                new,
            }
            | RelationChange::Moved {
                old,
                new,
            }
            | RelationChange::Renamed {
                old,
                new,
            } => {
                self.delete_relation_(version_id, &encode_relation_key_(old))?;
                self.delete_relation_(version_id, &encode_relation_key_(new))?;
                self.insert_relation_(version_id, new)
            }
        }
    }

    /// 应用一个完整快照并原子切换当前版本。
    pub(crate) fn apply_snapshot_(
        &self,
        snapshot: &Snapshot,
    ) -> Result<(VersionInfo, u64), DbError> {
        let applied = snapshot.symbols.len() as u64 + snapshot.relations.len() as u64;
        let version = self.with_transaction_(|state| {
            let version_id = state.insert_version_(&snapshot.meta)?;
            let approved = state.load_approved_vocabulary_()?;
            for symbol in &snapshot.symbols {
                state.insert_symbol_(version_id, symbol, &approved)?;
            }
            for relation in &snapshot.relations {
                state.insert_relation_(version_id, relation)?;
            }
            state.sync_vocabulary_from_version_(version_id)?;
            state.set_current_(version_id)?;
            Ok(state.version_by_id_(version_id)?.info_())
        })?;
        Ok((version, applied))
    }

    /// 应用一个增量并原子切换当前版本。
    pub(crate) fn apply_delta_(&self, delta: &Delta) -> Result<(VersionInfo, u64), DbError> {
        let applied = (delta.symbol_changes.len() + delta.relation_changes.len()) as u64;
        let version = self.with_transaction_(|state| {
            let current = state
                .current_version_()?
                .ok_or(DbError::NotIndexed)?;
            if let Some(base) = &delta.base {
                let commit_matches = current
                    .meta_
                    .commit
                    .as_ref()
                    .map(|commit| commit.as_str() == base.as_str())
                    .unwrap_or(false);
                let version_matches = base
                    .as_str()
                    .strip_prefix('v')
                    .and_then(|number| number.parse::<i64>().ok())
                    .map(|id| id == current.id_)
                    .unwrap_or(false);
                if !commit_matches && !version_matches {
                    return Err(DbError::BaseMismatch {
                        expected: base.as_str().to_string(),
                        actual: current
                            .meta_
                            .commit
                            .as_ref()
                            .map(|commit| commit.as_str().to_string()),
                    });
                }
            }
            let new_id = state.insert_version_(&delta.head)?;
            state.clone_version_rows_(current.id_, new_id)?;
            let approved = state.load_approved_vocabulary_()?;
            for change in &delta.symbol_changes {
                state.apply_symbol_change_(new_id, change, &approved)?;
            }
            for change in &delta.relation_changes {
                state.apply_relation_change_(new_id, change)?;
            }
            state.sync_vocabulary_from_version_(new_id)?;
            state.set_current_(new_id)?;
            Ok(state.version_by_id_(new_id)?.info_())
        })?;
        Ok((version, applied))
    }
}
