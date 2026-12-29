//! 符号/关系快照差异与增量计算。

use alloc::vec::Vec;
use core::alloc::Allocator;

use abs_str::String;

use crate::indexing::model::{DeclSnapshot, SourceSpan};

use super::model::{
    Delta, RelationChange, RelationSnapshot, RelationTarget, Snapshot, SymbolChange, SymbolId,
    SymbolSnapshot, Visibility,
};

/// 把旧的声明快照迁移为符号快照。
///
/// 旧协议不包含 crate/module 路径、可见性与签名，因此这些字段使用保守的默认值：
/// `full_path` 由语法路径以 `::` 连接，可见性为私有，签名为空，文档为空。
pub fn symbol_from_decl<A: Allocator + Clone>(
    decl: DeclSnapshot<A>,
    alloc: &A,
) -> SymbolSnapshot<A> {
    let mut full_path = String::new_in(A::clone(alloc));
    for (index, part) in decl.id.path.iter().enumerate() {
        if index > 0usize {
            full_path.push_str("::");
        }
        full_path.push_str(part.as_str());
    }
    SymbolSnapshot {
        id: decl.id.into(),
        name: decl
            .name
            .unwrap_or_else(|| String::from_str_in("", A::clone(alloc))),
        full_path,
        crate_name: None,
        module_path: Vec::new_in(A::clone(alloc)),
        cfg: None,
        visibility: Visibility::Private,
        signature: String::from_str_in("", A::clone(alloc)),
        doc: String::from_str_in("", A::clone(alloc)),
        span: decl.span,
        tags: decl.tags,
        fingerprint: decl.fingerprint,
    }
}

/// 判断两个符号位置是否相同。
fn span_eq_<A: Allocator>(left: &SourceSpan<A>, right: &SourceSpan<A>) -> bool {
    left.file.as_str() == right.file.as_str()
        && left.range.start == right.range.start
        && left.range.end == right.range.end
        && left.start.line == right.start.line
        && left.start.column == right.start.column
        && left.end.line == right.end.line
        && left.end.column == right.end.column
}

/// 对比两份符号快照，产出符号级变化。
///
/// 匹配顺序：
/// 1. 身份（[`SymbolId`]）相同：指纹不同为 [`SymbolChange::Updated`]，只有位置
///    变化为 [`SymbolChange::Moved`]，否则不变；
/// 2. 剩余项按“同符号种类 + 同内容指纹”唯一配对为 [`SymbolChange::Renamed`]；
/// 3. 仍未匹配的旧项为 [`SymbolChange::Removed`]，新项为 [`SymbolChange::Added`]。
pub fn diff_symbols<A: Allocator + Clone>(
    old: &[SymbolSnapshot<A>],
    new: &[SymbolSnapshot<A>],
    alloc: &A,
) -> Vec<SymbolChange<A>, A> {
    let mut old_matched = Vec::new_in(A::clone(alloc));
    old_matched.resize(old.len(), false);
    let mut new_matched = Vec::new_in(A::clone(alloc));
    new_matched.resize(new.len(), false);
    let mut changes = Vec::new_in(A::clone(alloc));

    for old_index in 0..old.len() {
        for new_index in 0..new.len() {
            if new_matched[new_index]
                || !old[old_index].id.eq_id(&new[new_index].id)
            {
                continue;
            }
            old_matched[old_index] = true;
            new_matched[new_index] = true;
            let old_snapshot = &old[old_index];
            let new_snapshot = &new[new_index];
            if old_snapshot.fingerprint == new_snapshot.fingerprint {
                if !span_eq_(&old_snapshot.span, &new_snapshot.span) {
                    changes.push(SymbolChange::Moved {
                        old: old_snapshot.clone(),
                        new: new_snapshot.clone(),
                    });
                }
            } else {
                changes.push(SymbolChange::Updated {
                    old: old_snapshot.clone(),
                    new: new_snapshot.clone(),
                });
            }
            break;
        }
    }

    for old_index in 0..old.len() {
        if old_matched[old_index] {
            continue;
        }
        let old_snapshot = &old[old_index];
        let mut candidate = None;
        let mut count = 0usize;
        for new_index in 0..new.len() {
            if new_matched[new_index] {
                continue;
            }
            let new_snapshot = &new[new_index];
            if new_snapshot.id.kind == old_snapshot.id.kind
                && new_snapshot.fingerprint == old_snapshot.fingerprint
            {
                count += 1usize;
                candidate = Some(new_index);
            }
        }
        if count == 1usize
            && let Some(new_index) = candidate
        {
            old_matched[old_index] = true;
            new_matched[new_index] = true;
            changes.push(SymbolChange::Renamed {
                old: old_snapshot.clone(),
                new: new[new_index].clone(),
            });
        }
    }

    for old_index in 0..old.len() {
        if !old_matched[old_index] {
            changes.push(SymbolChange::Removed(old[old_index].clone()));
        }
    }
    for new_index in 0..new.len() {
        if !new_matched[new_index] {
            changes.push(SymbolChange::Added(new[new_index].clone()));
        }
    }
    changes
}

/// 查找符号在符号变化表中的新身份映射。
fn remap_symbol_id_<A: Allocator + Clone>(
    id: &SymbolId<A>,
    changes: &[SymbolChange<A>],
) -> Option<SymbolId<A>> {
    for change in changes {
        if let SymbolChange::Renamed { old, new } = change
            && old.id.eq_id(id)
        {
            return Some(new.id.clone());
        }
    }
    None
}

/// 用符号改名映射改写关系端点。
fn remap_relation_<A: Allocator + Clone>(
    relation: &RelationSnapshot<A>,
    changes: &[SymbolChange<A>],
    alloc: &A,
) -> RelationSnapshot<A> {
    let source = remap_symbol_id_(&relation.source, changes).unwrap_or_else(|| relation.source.clone());
    let target = match &relation.target {
        RelationTarget::Symbol(id) => RelationTarget::Symbol(
            remap_symbol_id_(id, changes).unwrap_or_else(|| id.clone()),
        ),
        RelationTarget::External(path) => {
            RelationTarget::External(String::from_str_in(path.as_str(), A::clone(alloc)))
        }
    };
    RelationSnapshot {
        source,
        target,
        kind: relation.kind,
        resolution: relation.resolution,
        span: relation.span.clone(),
    }
}

/// 判断两条关系的端点与类型是否相同（忽略解析状态与位置）。
fn relation_endpoints_eq_<A: Allocator>(
    left: &RelationSnapshot<A>,
    right: &RelationSnapshot<A>,
) -> bool {
    left.kind == right.kind && left.source == right.source && left.target == right.target
}

/// 对比两份关系快照，产出关系级变化。
///
/// 关系的身份由 `(kind, source, target)` 决定；符号改名会先把旧关系的端点映射到
/// 新符号身份，再与新的关系匹配。匹配后按位置、解析状态与端点变化区分
/// [`RelationChange::Moved`]、[`RelationChange::Updated`] 与
/// [`RelationChange::Renamed`]。
pub fn diff_relations<A: Allocator + Clone>(
    old: &[RelationSnapshot<A>],
    new: &[RelationSnapshot<A>],
    symbol_changes: &[SymbolChange<A>],
    alloc: &A,
) -> Vec<RelationChange<A>, A> {
    let mut new_matched = Vec::new_in(A::clone(alloc));
    new_matched.resize(new.len(), false);
    let mut old_matched = Vec::new_in(A::clone(alloc));
    old_matched.resize(old.len(), false);
    let mut changes = Vec::new_in(A::clone(alloc));

    for old_index in 0..old.len() {
        let old_relation = &old[old_index];
        let mapped = remap_relation_(old_relation, symbol_changes, alloc);
        let mut candidate = None;
        for new_index in 0..new.len() {
            if new_matched[new_index] {
                continue;
            }
            let new_relation = &new[new_index];
            if relation_endpoints_eq_(&mapped, new_relation) {
                candidate = Some(new_index);
                break;
            }
        }
        let Some(new_index) = candidate else {
            continue;
        };
        old_matched[old_index] = true;
        new_matched[new_index] = true;
        let new_relation = &new[new_index];
        let renamed = mapped.source != old_relation.source
            || mapped.target != old_relation.target;
        if renamed {
            changes.push(RelationChange::Renamed {
                old: old_relation.clone(),
                new: new_relation.clone(),
            });
        } else if old_relation.resolution != new_relation.resolution {
            changes.push(RelationChange::Updated {
                old: old_relation.clone(),
                new: new_relation.clone(),
            });
        } else if !span_eq_(&old_relation.span, &new_relation.span) {
            changes.push(RelationChange::Moved {
                old: old_relation.clone(),
                new: new_relation.clone(),
            });
        }
    }

    for old_index in 0..old.len() {
        if !old_matched[old_index] {
            changes.push(RelationChange::Removed(old[old_index].clone()));
        }
    }
    for new_index in 0..new.len() {
        if !new_matched[new_index] {
            changes.push(RelationChange::Added(new[new_index].clone()));
        }
    }
    changes
}

/// 由新旧完整快照计算增量。
///
/// 增量的 `base` 取旧快照的提交号；`head`、诊断取新快照。父版本定位失败时由
/// cidb 在应用增量时报告。
pub fn delta_from_snapshots<A: Allocator + Clone>(
    old: &Snapshot<A>,
    new: &Snapshot<A>,
    alloc: &A,
) -> Delta<A> {
    let symbol_changes = diff_symbols(&old.symbols, &new.symbols, alloc);
    let relation_changes =
        diff_relations(&old.relations, &new.relations, &symbol_changes, alloc);
    Delta {
        base: old.meta.commit.clone(),
        head: new.meta.clone(),
        symbol_changes,
        relation_changes,
        diagnostics: new.diagnostics.clone(),
    }
}

