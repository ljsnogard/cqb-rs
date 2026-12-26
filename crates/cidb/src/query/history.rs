//! cidb 的符号历史与版本差异查询。

use abs_str::String as AbsString;
use cqb_core::indexing::{
    Delta, HistoryChange, HistoryRequest, HistoryResponse, SourceSpan, SymbolHistoryEntry,
    SymbolSnapshot, VersionInfo, delta_from_snapshots,
};

use crate::{error::DbError, store::WorkerState_};

/// 计算当前版本相对上一版本的符号变化类型。
fn history_change_(previous_: Option<&SymbolSnapshot>, symbol_: &SymbolSnapshot) -> HistoryChange {
    let Some(previous) = previous_ else {
        return HistoryChange::Added;
    };
    if !previous.id.eq_id(&symbol_.id) {
        return HistoryChange::Renamed;
    }
    if previous.fingerprint != symbol_.fingerprint {
        return HistoryChange::Updated;
    }
    if !span_eq_(&previous.span, &symbol_.span) {
        return HistoryChange::Moved;
    }
    HistoryChange::Unchanged
}

/// 追加一个版本的符号历史条目。
fn history_push_(
    entries_: &mut Vec<SymbolHistoryEntry>,
    previous_: &mut Option<SymbolSnapshot>,
    present_: &mut bool,
    info_: VersionInfo,
    current_: Option<SymbolSnapshot>,
) {
    let Some(symbol) = current_ else {
        if *present_ {
            entries_.push(SymbolHistoryEntry {
                version: info_,
                symbol: None,
                change: HistoryChange::Removed,
            });
            *previous_ = None;
            *present_ = false;
        }
        return;
    };
    let change = history_change_(previous_.as_ref(), &symbol);
    entries_.push(SymbolHistoryEntry {
        version: info_,
        symbol: Some(symbol.clone()),
        change,
    });
    *previous_ = Some(symbol);
    *present_ = true;
}

impl WorkerState_ {
    /// 在指定版本中按名称查找第一个符号。
    fn history_symbol_(
        &self,
        version_id_: i64,
        symbol_: &str,
    ) -> Result<Option<SymbolSnapshot>, DbError> {
        let mut found = self.find_symbols_named_(version_id_, symbol_)?;
        if found.is_empty() {
            return Ok(None);
        }
        Ok(Some(found.remove(0usize)))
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
            let current = self.history_symbol_(version.id_, request.symbol.as_str())?;
            history_push_(
                &mut entries,
                &mut previous,
                &mut present,
                version.info_(),
                current,
            );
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
