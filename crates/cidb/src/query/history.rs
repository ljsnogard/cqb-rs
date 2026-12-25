//! cidb 的符号历史与版本差异查询。

use abs_str::String as AbsString;
use cqb_core::indexing::{
    Delta, HistoryChange, HistoryRequest, HistoryResponse, SourceSpan, SymbolHistoryEntry,
    SymbolSnapshot, delta_from_snapshots,
};

use crate::{error::DbError, store::WorkerState_};

impl WorkerState_ {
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
