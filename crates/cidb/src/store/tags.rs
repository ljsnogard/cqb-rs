//! 用户标签词汇表、有效标签合并与缺失标签查询。

use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet},
    str::FromStr,
};

use abs_str::String as AbsString;
use cqb_core::{
    indexing::{
        DeclKind, TagAction, TagGapEntry, TagGapRequest, TagGapResponse, TagKind, TagListRequest,
        TagListResponse, TagOccurrence, TagOccurrenceEntry, TagOccurrenceRequest,
        TagOccurrenceResponse, TagReviewRequest, TagReviewResponse, TagStatus,
        TagVocabularyEntry, TagVocabularyLockRequest, TagVocabularyLockResponse,
        default_tag_gap_kinds, default_tag_gap_required,
    },
    labels::MetaLabel,
};
use turso::Value as SqlValue;

use crate::error::DbError;

use super::{
    keys::tags_text_of_,
    rows::{int_, row_int_, row_text_, tag_from_row_, text_},
    state::WorkerState_,
};

/// 列表/缺失标签查询的默认返回上限。
const K_DEFAULT_LIMIT: u64 = 100u64;

/// 列表/缺失标签查询的最大返回上限。
const K_MAX_LIMIT: u64 = 1000u64;

/// 解析元标签线上名。
fn parse_meta_(text: &str) -> Result<MetaLabel, DbError> {
    MetaLabel::from_str(text).map_err(|_| DbError::database(format!("未知元标签：{text}")))
}

/// 规范化请求上限。
fn request_limit_(limit: Option<u64>) -> u64 {
    limit.unwrap_or(K_DEFAULT_LIMIT).min(K_MAX_LIMIT)
}

/// 规范化请求偏移。
fn request_offset_(offset: Option<u64>) -> u64 {
    offset.unwrap_or(0u64)
}

/// 把原始标签出现与已批准词汇表合并为有效标签。
///
/// 元标签是引擎内置枚举，始终有效；用户标签只有在词汇表中已批准时才有效。
pub(super) fn effective_tags_with_vocabulary_(
    raw_: &[TagOccurrence],
    approved_: &BTreeSet<(MetaLabel, String)>,
) -> Vec<TagOccurrence> {
    raw_
        .iter()
        .filter(|tag| match tag.kind {
            TagKind::Meta => true,
            TagKind::User => tag.label.as_ref().is_some_and(|label| {
                approved_.contains(&(tag.meta, label.as_str().to_string()))
            }),
        })
        .cloned()
        .collect()
}

impl WorkerState_ {
    /// 读取某版本中某符号的原始扫描标签。
    pub(super) fn load_raw_tags_(
        &self,
        version_id: i64,
        symbol_key: &str,
    ) -> Result<Vec<TagOccurrence>, DbError> {
        let rows = self.rows_(
            "SELECT kind, meta, label, file, start_byte, end_byte, start_line, start_col, end_line, end_col FROM tags WHERE version_id = ? AND symbol_key = ? ORDER BY tag_index ASC",
            vec![int_(version_id), text_(symbol_key)],
        )?;
        let mut tags = Vec::new();
        for row in &rows {
            tags.push(tag_from_row_(row, 0usize)?);
        }
        Ok(tags)
    }

    /// 读取某版本中全部符号的原始标签，按符号键分组。
    pub(super) fn load_all_raw_tags_(
        &self,
        version_id: i64,
    ) -> Result<BTreeMap<String, Vec<TagOccurrence>>, DbError> {
        let rows = self.rows_(
            "SELECT symbol_key, kind, meta, label, file, start_byte, end_byte, start_line, start_col, end_line, end_col FROM tags WHERE version_id = ? ORDER BY symbol_key ASC, tag_index ASC",
            vec![int_(version_id)],
        )?;
        let mut out: BTreeMap<String, Vec<TagOccurrence>> = BTreeMap::new();
        for row in &rows {
            let key = row_text_(row, 0usize)?;
            out.entry(key)
                .or_default()
                .push(tag_from_row_(row, 1usize)?);
        }
        Ok(out)
    }

    /// 读取词汇表中已批准的用户标签。
    pub(super) fn load_approved_vocabulary_(
        &self,
    ) -> Result<BTreeSet<(MetaLabel, String)>, DbError> {
        let rows = self.rows_(
            "SELECT meta, label FROM tag_vocabulary WHERE approved = 1",
            Vec::new(),
        )?;
        let mut out = BTreeSet::new();
        for row in &rows {
            let meta = parse_meta_(&row_text_(row, 0usize)?)?;
            out.insert((meta, row_text_(row, 1usize)?));
        }
        Ok(out)
    }

    /// 用户标签词汇表当前是否锁定。
    fn vocabulary_locked_(&self) -> Result<bool, DbError> {
        let rows = self.rows_(
            "SELECT locked FROM tag_vocabulary_state WHERE id = 1",
            Vec::new(),
        )?;
        let Some(row) = rows.first() else {
            return Ok(false);
        };
        Ok(row_int_(row, 0usize)? != 0)
    }

    /// 设置词汇表锁定状态。
    fn set_vocabulary_locked_(&self, locked: bool) -> Result<(), DbError> {
        self.exec_("DELETE FROM tag_vocabulary_state WHERE id = 1", Vec::new())?;
        self.exec_(
            "INSERT INTO tag_vocabulary_state (id, locked) VALUES (1, ?)",
            vec![int_(if locked { 1 } else { 0 })],
        )?;
        Ok(())
    }

    /// 把某个版本中出现的用户标签收录进词汇表（未批准）；锁定期间不新增。
    pub(super) fn sync_vocabulary_from_version_(&self, version_id: i64) -> Result<(), DbError> {
        if self.vocabulary_locked_()? {
            return Ok(());
        }
        self.exec_(
            "INSERT OR IGNORE INTO tag_vocabulary (meta, label, approved) SELECT DISTINCT meta, label, 0 FROM tags WHERE version_id = ? AND kind = 'user' AND label IS NOT NULL AND label <> ''",
            vec![int_(version_id)],
        )?;
        Ok(())
    }

    /// 把已记录的全部用户标签收录进词汇表（未批准）；锁定期间不新增。
    pub(super) fn sync_vocabulary_from_all_tags_(&self) -> Result<(), DbError> {
        if self.vocabulary_locked_()? {
            return Ok(());
        }
        self.exec_(
            "INSERT OR IGNORE INTO tag_vocabulary (meta, label, approved) SELECT DISTINCT meta, label, 0 FROM tags WHERE kind = 'user' AND label IS NOT NULL AND label <> ''",
            Vec::new(),
        )?;
        Ok(())
    }

    /// 读取某版本中某符号的有效标签。
    pub(super) fn load_effective_tags_(
        &self,
        version_id: i64,
        symbol_key: &str,
    ) -> Result<Vec<TagOccurrence>, DbError> {
        let raw = self.load_raw_tags_(version_id, symbol_key)?;
        let approved = self.load_approved_vocabulary_()?;
        Ok(effective_tags_with_vocabulary_(&raw, &approved))
    }

    /// 刷新所有包含某个用户标签出现的符号的 `tags_text`。
    fn refresh_tags_text_for_tag_(
        &self,
        meta: MetaLabel,
        label: &str,
    ) -> Result<(), DbError> {
        let rows = self.rows_(
            "SELECT DISTINCT version_id, symbol_key FROM tags WHERE kind = 'user' AND meta = ? AND label = ? ORDER BY version_id ASC, symbol_key ASC",
            vec![text_(meta.meta_tag_name()), text_(label)],
        )?;
        let approved = self.load_approved_vocabulary_()?;
        for row in &rows {
            let version_id = row_int_(row, 0usize)?;
            let symbol_key = row_text_(row, 1usize)?;
            let raw = self.load_raw_tags_(version_id, &symbol_key)?;
            let effective = effective_tags_with_vocabulary_(&raw, &approved);
            let tags_text = tags_text_of_(&effective);
            self.exec_(
                "UPDATE symbols SET tags_text = ? WHERE version_id = ? AND key = ?",
                vec![text_(tags_text), int_(version_id), text_(symbol_key)],
            )?;
        }
        Ok(())
    }

    /// 按有效标签重算所有版本、所有符号的 `tags_text`（迁移使用）。
    pub(super) fn refresh_all_tags_text_(&self) -> Result<(), DbError> {
        let rows = self.rows_(
            "SELECT version_id, key FROM symbols ORDER BY version_id ASC, key ASC",
            Vec::new(),
        )?;
        let approved = self.load_approved_vocabulary_()?;
        for row in &rows {
            let version_id = row_int_(row, 0usize)?;
            let symbol_key = row_text_(row, 1usize)?;
            let raw = self.load_raw_tags_(version_id, &symbol_key)?;
            let effective = effective_tags_with_vocabulary_(&raw, &approved);
            let tags_text = tags_text_of_(&effective);
            self.exec_(
                "UPDATE symbols SET tags_text = ? WHERE version_id = ? AND key = ?",
                vec![text_(tags_text), int_(version_id), text_(symbol_key)],
            )?;
        }
        Ok(())
    }

    /// 读取一个用户标签在词汇表中的批准状态；不在词汇表中视为待审。
    fn tag_status_(&self, meta: MetaLabel, label: &str) -> Result<TagStatus, DbError> {
        let rows = self.rows_(
            "SELECT approved FROM tag_vocabulary WHERE meta = ? AND label = ?",
            vec![text_(meta.meta_tag_name()), text_(label)],
        )?;
        let Some(row) = rows.first() else {
            return Ok(TagStatus::Pending);
        };
        Ok(if row_int_(row, 0usize)? != 0 {
            TagStatus::Approved
        } else {
            TagStatus::Pending
        })
    }

    /// 列出用户标签词汇表与未收录的当前版本标签，每个 `(meta, label)` 只出现一次。
    pub(crate) fn tag_list_(
        &self,
        request: &TagListRequest,
    ) -> Result<TagListResponse, DbError> {
        let version = self.version_by_revision_(
            request.revision.as_ref().map(|value| value.as_str()),
        )?;
        let revision = Some(AbsString::from_str_in(&version.revision_(), Global));
        let locked = self.vocabulary_locked_()?;
        let count_rows = self.rows_(
            "SELECT meta, label, COUNT(*) FROM tags WHERE version_id = ? AND kind = 'user' AND label IS NOT NULL AND label <> '' GROUP BY meta, label",
            vec![int_(version.id_)],
        )?;
        let mut counts: BTreeMap<(MetaLabel, String), u64> = BTreeMap::new();
        for row in &count_rows {
            let meta = parse_meta_(&row_text_(row, 0usize)?)?;
            let label = row_text_(row, 1usize)?;
            let count = row_int_(row, 2usize)?;
            counts.insert(
                (meta, label),
                u64::try_from(count.max(0)).unwrap_or(0),
            );
        }
        let vocab_rows = self.rows_(
            "SELECT meta, label, approved FROM tag_vocabulary ORDER BY meta ASC, label ASC",
            Vec::new(),
        )?;
        let mut entries: Vec<TagVocabularyEntry<Global>> = Vec::new();
        let mut in_vocabulary: BTreeSet<(MetaLabel, String)> = BTreeSet::new();
        for row in &vocab_rows {
            let meta = parse_meta_(&row_text_(row, 0usize)?)?;
            let label = row_text_(row, 1usize)?;
            let approved = row_int_(row, 2usize)? != 0;
            in_vocabulary.insert((meta, label.clone()));
            let occurrences = counts
                .get(&(meta, label.clone()))
                .copied()
                .unwrap_or(0);
            entries.push(TagVocabularyEntry {
                meta,
                label: AbsString::from_str_in(&label, Global),
                status: if approved {
                    TagStatus::Approved
                } else {
                    TagStatus::Pending
                },
                occurrences,
                in_vocabulary: true,
            });
        }
        for ((meta, label), occurrences) in &counts {
            if in_vocabulary.contains(&(*meta, label.clone())) {
                continue;
            }
            entries.push(TagVocabularyEntry {
                meta: *meta,
                label: AbsString::from_str_in(label, Global),
                status: TagStatus::Pending,
                occurrences: *occurrences,
                in_vocabulary: false,
            });
        }
        entries.sort_by(|left, right| {
            (left.meta, left.label.as_str()).cmp(&(right.meta, right.label.as_str()))
        });
        if let Some(status) = request.status {
            entries.retain(|entry| entry.status == status);
        }
        let total = entries.len() as u64;
        let skip = usize::try_from(request_offset_(request.offset)).unwrap_or(usize::MAX);
        let take = usize::try_from(request_limit_(request.limit)).unwrap_or(usize::MAX);
        let entries = entries.into_iter().skip(skip).take(take).collect();
        Ok(TagListResponse {
            revision,
            locked,
            entries,
            total,
        })
    }

    /// 批准或删除一个用户标签词汇表条目。
    pub(crate) fn tag_review_(
        &self,
        request: &TagReviewRequest,
    ) -> Result<TagReviewResponse, DbError> {
        let meta_text = request.meta.meta_tag_name();
        let label = request.label.as_str();
        self.with_transaction_(|state| {
            match request.action {
                TagAction::Approve => {
                    let rows = state.rows_(
                        "SELECT approved FROM tag_vocabulary WHERE meta = ? AND label = ?",
                        vec![text_(meta_text), text_(label)],
                    )?;
                    if rows.is_empty() {
                        return Err(DbError::InvalidQuery(
                            "标签不在用户标签词汇表中".to_string(),
                        ));
                    }
                    state.exec_(
                        "UPDATE tag_vocabulary SET approved = 1 WHERE meta = ? AND label = ?",
                        vec![text_(meta_text), text_(label)],
                    )?;
                }
                TagAction::Delete => {
                    state.exec_(
                        "DELETE FROM tag_vocabulary WHERE meta = ? AND label = ?",
                        vec![text_(meta_text), text_(label)],
                    )?;
                }
            }
            state.refresh_tags_text_for_tag_(request.meta, label)?;
            Ok(())
        })?;
        let status = match request.action {
            TagAction::Approve => Some(TagStatus::Approved),
            TagAction::Delete => None,
        };
        let locked = self.vocabulary_locked_()?;
        Ok(TagReviewResponse {
            meta: request.meta,
            label: request.label.clone(),
            status,
            locked,
        })
    }

    /// 锁定或解锁用户标签词汇表；解锁时补收已记录的用户标签。
    pub(crate) fn tag_vocabulary_lock_(
        &self,
        request: &TagVocabularyLockRequest,
    ) -> Result<TagVocabularyLockResponse, DbError> {
        self.with_transaction_(|state| {
            state.set_vocabulary_locked_(request.locked)?;
            if !request.locked {
                state.sync_vocabulary_from_all_tags_()?;
            }
            Ok(())
        })?;
        Ok(TagVocabularyLockResponse {
            locked: request.locked,
        })
    }

    /// 查询某个用户标签在某版本中的全部出现位置。
    pub(crate) fn tag_occurrences_(
        &self,
        request: &TagOccurrenceRequest,
    ) -> Result<TagOccurrenceResponse, DbError> {
        let version = self.version_by_revision_(
            request.revision.as_ref().map(|value| value.as_str()),
        )?;
        let revision = Some(AbsString::from_str_in(&version.revision_(), Global));
        let meta_text = request.meta.meta_tag_name();
        let label = request.label.as_str();
        let total_rows = self.rows_(
            "SELECT COUNT(*) FROM tags WHERE version_id = ? AND kind = 'user' AND meta = ? AND label = ?",
            vec![int_(version.id_), text_(meta_text), text_(label)],
        )?;
        let total = total_rows
            .first()
            .map(|row| row_int_(row, 0usize))
            .transpose()?
            .map(|value| u64::try_from(value.max(0)).unwrap_or(0))
            .unwrap_or(0);
        let limit = i64::try_from(request_limit_(request.limit)).unwrap_or(i64::MAX);
        let offset = i64::try_from(request_offset_(request.offset)).unwrap_or(i64::MAX);
        let rows = self.rows_(
            "SELECT symbol_key, kind, meta, label, file, start_byte, end_byte, start_line, start_col, end_line, end_col FROM tags WHERE version_id = ? AND kind = 'user' AND meta = ? AND label = ? ORDER BY file ASC, start_line ASC, start_col ASC, symbol_key ASC, tag_index ASC LIMIT ? OFFSET ?",
            vec![
                int_(version.id_),
                text_(meta_text),
                text_(label),
                SqlValue::Integer(limit),
                SqlValue::Integer(offset),
            ],
        )?;
        let status = self.tag_status_(request.meta, label)?;
        let mut entries = Vec::new();
        for row in &rows {
            let symbol_key = row_text_(row, 0usize)?;
            let tag = tag_from_row_(row, 1usize)?;
            let Some(symbol) = self.load_symbol_(version.id_, &symbol_key)? else {
                continue;
            };
            entries.push(TagOccurrenceEntry {
                symbol,
                tag,
                status,
            });
        }
        Ok(TagOccurrenceResponse {
            revision,
            entries,
            total,
        })
    }

    /// 查找缺少要求元标签的符号。
    pub(crate) fn tag_gaps_(
        &self,
        request: &TagGapRequest,
    ) -> Result<TagGapResponse, DbError> {
        let version = self.version_by_revision_(
            request.revision.as_ref().map(|value| value.as_str()),
        )?;
        let version_id = version.id_;
        let revision = Some(AbsString::from_str_in(&version.revision_(), Global));
        let mut kinds = Vec::new();
        if request.kinds.is_empty() {
            kinds.extend(default_tag_gap_kinds());
        } else {
            for kind in &request.kinds {
                if !kinds.contains(kind) {
                    kinds.push(*kind);
                }
            }
        }
        let mut required = Vec::new();
        if request.required.is_empty() {
            required.extend(default_tag_gap_required());
        } else {
            for meta in &request.required {
                if !required.contains(meta) {
                    required.push(*meta);
                }
            }
        }
        let symbol_rows = self.rows_(
            "SELECT key, kind FROM symbols WHERE version_id = ? ORDER BY file ASC, start_line ASC, start_col ASC, kind ASC, path ASC, key ASC",
            vec![int_(version_id)],
        )?;
        let raw_map = self.load_all_raw_tags_(version_id)?;
        let approved = self.load_approved_vocabulary_()?;
        let limit = request_limit_(request.limit);
        let offset = request_offset_(request.offset);
        let mut selected: Vec<(String, Vec<MetaLabel>)> = Vec::new();
        let mut total = 0u64;
        for row in &symbol_rows {
            let symbol_key = row_text_(row, 0usize)?;
            let kind_text = row_text_(row, 1usize)?;
            let Some(kind) = DeclKind::parse_name(&kind_text) else {
                return Err(DbError::database(format!("未知符号种类：{kind_text}")));
            };
            if !kinds.contains(&kind) {
                continue;
            }
            let raw = raw_map.get(&symbol_key).map(Vec::as_slice).unwrap_or(&[]);
            let effective = effective_tags_with_vocabulary_(raw, &approved);
            let missing: Vec<MetaLabel> = required
                .iter()
                .copied()
                .filter(|meta| !effective.iter().any(|tag| tag.meta == *meta))
                .collect();
            if missing.is_empty() {
                continue;
            }
            if total >= offset && (selected.len() as u64) < limit {
                selected.push((symbol_key, missing));
            }
            total += 1u64;
        }
        let mut entries = Vec::new();
        for (symbol_key, missing) in selected {
            let Some(symbol) = self.load_symbol_(version_id, &symbol_key)? else {
                continue;
            };
            entries.push(TagGapEntry {
                symbol,
                missing: missing.into_iter().collect(),
            });
        }
        Ok(TagGapResponse {
            revision,
            entries,
            total,
        })
    }
}

