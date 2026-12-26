//! 标签决策、有效标签合并与缺失标签查询。

use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet},
};

use abs_str::String as AbsString;
use cqb_core::{
    indexing::{
        DeclKind, TagGapEntry, TagGapRequest, TagGapResponse, TagListRequest,
        TagListResponse, TagOccurrence, TagReviewEntry, TagReviewRequest, TagReviewResponse,
        TagStatus, default_tag_gap_kinds, default_tag_gap_required,
    },
    labels::MetaLabel,
};
use turso::Row;

use crate::error::DbError;

use super::{
    keys::{encode_symbol_key_, tag_identity_key_, tag_kind_name_, tags_text_of_},
    rows::{int_, row_int_, row_text_, tag_from_row_, text_},
    state::WorkerState_,
};

/// 一条标签决策及其最近一次标签出现。
pub(super) struct TagDecision_ {
    /// 标签出现与位置。
    pub(super) tag_: TagOccurrence,
    /// 决策状态。
    pub(super) status_: TagStatus,
}

/// 决策表的查询列（不含 symbol_key）。
const DECISION_COLUMNS_: &str = "kind, meta, label, file, start_byte, end_byte, start_line, start_col, end_line, end_col, status";

/// 带表别名 `d` 的决策表查询列（用于与符号表连接）。
const DECISION_COLUMNS_ALIASED_: &str = "d.kind, d.meta, d.label, d.file, d.start_byte, d.end_byte, d.start_line, d.start_col, d.end_line, d.end_col, d.status";

/// 从一行决策记录解析标签与状态；`offset` 指向 `kind` 列。
fn decision_from_row_(row: &Row, offset: usize) -> Result<TagDecision_, DbError> {
    let tag = tag_from_row_(row, offset)?;
    let status_text = row_text_(row, offset + 10usize)?;
    let status = TagStatus::parse_name(&status_text)
        .ok_or_else(|| DbError::database(format!("未知标签状态：{status_text}")))?;
    Ok(TagDecision_ {
        tag_: tag,
        status_: status,
    })
}

/// 把原始扫描标签与决策合并为有效标签。
///
/// - `approved` 仅在原始标签仍存在时生效；
/// - `locked` 不受原始标签是否存在影响，缺失时使用决策记录的位置；
/// - `pending` 与 `deleted` 不生效。
pub(super) fn effective_tags_with_decisions_(
    raw_: &[TagOccurrence],
    decisions_: &[TagDecision_],
) -> Vec<TagOccurrence> {
    let mut by_key: BTreeMap<String, &TagDecision_> = BTreeMap::new();
    for decision in decisions_ {
        let key = tag_identity_key_(
            decision.tag_.kind,
            decision.tag_.meta,
            decision.tag_.label.as_ref().map(|label| label.as_str()),
        );
        by_key.insert(key, decision);
    }
    let mut raw_keys = BTreeSet::new();
    let mut out = Vec::new();
    for tag in raw_ {
        let key = tag_identity_key_(
            tag.kind,
            tag.meta,
            tag.label.as_ref().map(|label| label.as_str()),
        );
        raw_keys.insert(key.clone());
        let Some(decision) = by_key.get(key.as_str()) else {
            continue;
        };
        if decision.status_.is_effective() {
            out.push(tag.clone());
        }
    }
    for (key, decision) in &by_key {
        if decision.status_ == TagStatus::Locked && !raw_keys.contains(key) {
            out.push(decision.tag_.clone());
        }
    }
    out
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

    /// 读取某个符号的全部标签决策。
    pub(super) fn load_decisions_for_symbol_(
        &self,
        symbol_key: &str,
    ) -> Result<Vec<TagDecision_>, DbError> {
        let rows = self.rows_(
            &format!(
                "SELECT {DECISION_COLUMNS_} FROM tag_decisions WHERE symbol_key = ? ORDER BY kind ASC, meta ASC, label_key ASC"
            ),
            vec![text_(symbol_key)],
        )?;
        let mut decisions = Vec::new();
        for row in &rows {
            decisions.push(decision_from_row_(row, 0usize)?);
        }
        Ok(decisions)
    }

    /// 读取全部符号的标签决策，按符号键分组。
    pub(super) fn load_all_decisions_(
        &self,
    ) -> Result<BTreeMap<String, Vec<TagDecision_>>, DbError> {
        let rows = self.rows_(
            &format!(
                "SELECT symbol_key, {DECISION_COLUMNS_} FROM tag_decisions ORDER BY symbol_key ASC, kind ASC, meta ASC, label_key ASC"
            ),
            Vec::new(),
        )?;
        let mut out: BTreeMap<String, Vec<TagDecision_>> = BTreeMap::new();
        for row in &rows {
            let key = row_text_(row, 0usize)?;
            out.entry(key)
                .or_default()
                .push(decision_from_row_(row, 1usize)?);
        }
        Ok(out)
    }

    /// 读取某版本中某符号的有效标签。
    pub(super) fn load_effective_tags_(
        &self,
        version_id: i64,
        symbol_key: &str,
    ) -> Result<Vec<TagOccurrence>, DbError> {
        let raw = self.load_raw_tags_(version_id, symbol_key)?;
        let decisions = self.load_decisions_for_symbol_(symbol_key)?;
        Ok(effective_tags_with_decisions_(&raw, &decisions))
    }

    /// 写入一条标签决策；先删除同身份旧行以保证幂等。
    fn upsert_decision_(
        &self,
        symbol_key: &str,
        tag: &TagOccurrence,
        status: TagStatus,
    ) -> Result<(), DbError> {
        let label = tag.label.as_ref().map(|label| label.as_str());
        let label_key = label.unwrap_or("");
        self.exec_(
            "DELETE FROM tag_decisions WHERE symbol_key = ? AND kind = ? AND meta = ? AND label_key = ?",
            vec![
                text_(symbol_key),
                text_(tag_kind_name_(tag.kind)),
                text_(tag.meta.meta_tag_name()),
                text_(label_key),
            ],
        )?;
        self.exec_(
            "INSERT INTO tag_decisions (symbol_key, kind, meta, label, label_key, status, file, start_byte, end_byte, start_line, start_col, end_line, end_col) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            vec![
                text_(symbol_key),
                text_(tag_kind_name_(tag.kind)),
                text_(tag.meta.meta_tag_name()),
                match label {
                    Some(label) => text_(label),
                    None => turso::Value::Null,
                },
                text_(label_key),
                text_(status.name()),
                text_(tag.span.file.as_str()),
                int_(i64::try_from(tag.span.range.start).unwrap_or(i64::MAX)),
                int_(i64::try_from(tag.span.range.end).unwrap_or(i64::MAX)),
                int_(i64::from(tag.span.start.line)),
                int_(i64::from(tag.span.start.column)),
                int_(i64::from(tag.span.end.line)),
                int_(i64::from(tag.span.end.column)),
            ],
        )?;
        Ok(())
    }

    /// 刷新一个符号在所有版本中的 `tags_text`，使 FTS 与有效标签保持一致。
    fn refresh_tags_text_for_symbol_(&self, symbol_key: &str) -> Result<(), DbError> {
        let decisions = self.load_decisions_for_symbol_(symbol_key)?;
        let rows = self.rows_(
            "SELECT DISTINCT version_id FROM symbols WHERE key = ? ORDER BY version_id ASC",
            vec![text_(symbol_key)],
        )?;
        for row in &rows {
            let version_id = row_int_(row, 0usize)?;
            let raw = self.load_raw_tags_(version_id, symbol_key)?;
            let effective = effective_tags_with_decisions_(&raw, &decisions);
            let tags_text = tags_text_of_(&effective);
            self.exec_(
                "UPDATE symbols SET tags_text = ? WHERE version_id = ? AND key = ?",
                vec![text_(tags_text), int_(version_id), text_(symbol_key)],
            )?;
        }
        Ok(())
    }

    /// 列出某版本的标签及其审核状态。
    pub(crate) fn tag_list_(
        &self,
        request: &TagListRequest,
    ) -> Result<TagListResponse, DbError> {
        let version = self.version_by_revision_(
            request.revision.as_ref().map(|value| value.as_str()),
        )?;
        let version_id = version.id_;
        let revision = Some(AbsString::from_str_in(&version.revision_(), Global));
        let mut merged: BTreeMap<(String, String), (TagOccurrence, TagStatus)> =
            BTreeMap::new();
        let raw_rows = self.rows_(
            "SELECT symbol_key, kind, meta, label, file, start_byte, end_byte, start_line, start_col, end_line, end_col FROM tags WHERE version_id = ? ORDER BY symbol_key ASC, tag_index ASC",
            vec![int_(version_id)],
        )?;
        for row in &raw_rows {
            let symbol_key = row_text_(row, 0usize)?;
            let tag = tag_from_row_(row, 1usize)?;
            let identity = tag_identity_key_(
                tag.kind,
                tag.meta,
                tag.label.as_ref().map(|label| label.as_str()),
            );
            merged.insert((symbol_key, identity), (tag, TagStatus::Pending));
        }
        let decision_rows = self.rows_(
            &format!(
                "SELECT d.symbol_key, {DECISION_COLUMNS_ALIASED_} FROM tag_decisions d JOIN symbols s ON s.key = d.symbol_key WHERE s.version_id = ? ORDER BY d.symbol_key ASC, d.kind ASC, d.meta ASC, d.label_key ASC"
            ),
            vec![int_(version_id)],
        )?;
        for row in &decision_rows {
            let symbol_key = row_text_(row, 0usize)?;
            let decision = decision_from_row_(row, 1usize)?;
            let identity = tag_identity_key_(
                decision.tag_.kind,
                decision.tag_.meta,
                decision.tag_.label.as_ref().map(|label| label.as_str()),
            );
            let entry = merged
                .entry((symbol_key, identity))
                .or_insert_with(|| (decision.tag_.clone(), TagStatus::Pending));
            entry.1 = decision.status_;
        }
        let mut all: Vec<(String, TagOccurrence, TagStatus)> = merged
            .into_iter()
            .filter(|(_, (_, status))| request.status.is_none_or(|wanted| wanted == *status))
            .map(|((symbol_key, _), (tag, status))| (symbol_key, tag, status))
            .collect();
        let total = all.len() as u64;
        let limit = request_limit_(request.limit);
        let offset = request_offset_(request.offset);
        let skip = usize::try_from(offset).unwrap_or(usize::MAX);
        let take = usize::try_from(limit).unwrap_or(usize::MAX);
        all = all.into_iter().skip(skip).take(take).collect();
        let mut entries = Vec::new();
        for (symbol_key, tag, status) in all {
            let Some(symbol) = self.load_symbol_(version_id, &symbol_key)? else {
                continue;
            };
            entries.push(TagReviewEntry {
                symbol,
                tag,
                status,
            });
        }
        Ok(TagListResponse {
            revision,
            entries,
            total,
        })
    }

    /// 执行标签审核动作并刷新有效标签文本。
    pub(crate) fn tag_review_(
        &self,
        request: &TagReviewRequest,
    ) -> Result<TagReviewResponse, DbError> {
        let version = self.version_by_revision_(
            request.revision.as_ref().map(|value| value.as_str()),
        )?;
        let symbol_key = encode_symbol_key_(&request.symbol);
        let rows = self.rows_(
            "SELECT key FROM symbols WHERE version_id = ? AND key = ?",
            vec![int_(version.id_), text_(symbol_key.as_str())],
        )?;
        if rows.is_empty() {
            return Err(DbError::InvalidQuery(
                "目标版本中不存在请求的符号".to_string(),
            ));
        }
        let status = request.action.resulting_status();
        self.with_transaction_(|state| {
            state.upsert_decision_(&symbol_key, &request.tag, status)?;
            state.refresh_tags_text_for_symbol_(&symbol_key)?;
            Ok(())
        })?;
        Ok(TagReviewResponse {
            revision: Some(AbsString::from_str_in(&version.revision_(), Global)),
            status,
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
        let decisions = self.load_all_decisions_()?;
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
            let decision_slice = decisions
                .get(&symbol_key)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let effective = effective_tags_with_decisions_(raw, decision_slice);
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

/// 列表/缺失标签查询的默认返回上限。
const K_DEFAULT_LIMIT: u64 = 100u64;

/// 列表/缺失标签查询的最大返回上限。
const K_MAX_LIMIT: u64 = 1000u64;

/// 规范化请求上限。
fn request_limit_(limit: Option<u64>) -> u64 {
    limit.unwrap_or(K_DEFAULT_LIMIT).min(K_MAX_LIMIT)
}

/// 规范化请求偏移。
fn request_offset_(offset: Option<u64>) -> u64 {
    offset.unwrap_or(0u64)
}

impl WorkerState_ {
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
}
