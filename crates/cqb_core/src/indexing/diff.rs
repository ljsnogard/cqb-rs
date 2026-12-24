//! 声明级变化追踪与索引操作转换。

use alloc::vec::Vec;
use core::alloc::Allocator;

use super::model::{DeclChange, DeclId, DeclSnapshot, IndexOp};

/// 判断两个声明身份是否相同。
fn decl_id_eq_<A: Allocator>(left: &DeclId<A>, right: &DeclId<A>) -> bool {
    if left.file.as_str() != right.file.as_str() || left.kind != right.kind {
        return false;
    }
    left.path.len() == right.path.len()
        && left
            .path
            .iter()
            .zip(right.path.iter())
            .all(|(a, b)| a.as_str() == b.as_str())
}

/// 判断两个源码位置是否相同。
fn span_eq_<A: Allocator>(
    left: &super::model::SourceSpan<A>,
    right: &super::model::SourceSpan<A>,
) -> bool {
    left.file.as_str() == right.file.as_str()
        && left.range == right.range
        && left.start == right.start
        && left.end == right.end
}

/// 对比两份声明快照，产出声明级变化。
///
/// 匹配顺序：
/// 1. 身份（`DeclId`）相同：内容指纹变化为 [`DeclChange::Updated`]，仅位置变化为
///    [`DeclChange::Moved`]，完全不变则跳过；
/// 2. 剩余项按“同声明种类 + 同内容指纹”唯一配对，识别改名/移动
///    [`DeclChange::Renamed`]；
/// 3. 仍未匹配的旧项为 [`DeclChange::Removed`]，新项为 [`DeclChange::Added`]。
///
/// 该算法保证旧集合与新集合被完整划分：每个旧项要么不变，要么出现在某条变化里；
/// 每个新项同样如此，避免索引漏删或漏增。
pub fn diff_declarations<A: Allocator + Clone>(
    old: &[DeclSnapshot<A>],
    new: &[DeclSnapshot<A>],
    alloc: A,
) -> Vec<DeclChange<A>, A> {
    let mut old_matched = Vec::with_capacity_in(old.len(), A::clone(&alloc));
    old_matched.resize(old.len(), false);
    let mut new_matched = Vec::with_capacity_in(new.len(), A::clone(&alloc));
    new_matched.resize(new.len(), false);
    let mut changes = Vec::new_in(A::clone(&alloc));

    // 第一轮：按 DeclId 精确匹配。
    for old_index in 0..old.len() {
        for new_index in 0..new.len() {
            if new_matched[new_index] || !decl_id_eq_(&old[old_index].id, &new[new_index].id) {
                continue;
            }
            old_matched[old_index] = true;
            new_matched[new_index] = true;
            let old_snapshot = &old[old_index];
            let new_snapshot = &new[new_index];
            if old_snapshot.fingerprint == new_snapshot.fingerprint {
                if !span_eq_(&old_snapshot.span, &new_snapshot.span) {
                    changes.push(DeclChange::Moved {
                        old: old_snapshot.clone(),
                        new: new_snapshot.clone(),
                    });
                }
            } else {
                changes.push(DeclChange::Updated {
                    old: old_snapshot.clone(),
                    new: new_snapshot.clone(),
                });
            }
            break;
        }
    }

    // 第二轮：按同类 + 同指纹唯一配对，识别改名或跨文件移动。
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
                count += 1;
                candidate = Some(new_index);
            }
        }
        if count == 1usize
            && let Some(new_index) = candidate
        {
            old_matched[old_index] = true;
            new_matched[new_index] = true;
            changes.push(DeclChange::Renamed {
                old: old_snapshot.clone(),
                new: new[new_index].clone(),
            });
        }
    }

    // 剩余旧项为删除，剩余新项为新增。
    for old_index in 0..old.len() {
        if !old_matched[old_index] {
            changes.push(DeclChange::Removed(old[old_index].clone()));
        }
    }
    for new_index in 0..new.len() {
        if !new_matched[new_index] {
            changes.push(DeclChange::Added(new[new_index].clone()));
        }
    }
    changes
}

/// 把声明变化转换成幂等 [`IndexOp`]。
///
/// `Updated` / `Moved` 通过 `Upsert` 覆盖同身份声明；`Renamed` 先删除旧身份再
/// 插入新身份；`Added` 为 `Upsert`，`Removed` 为 `Remove`。
pub fn changes_to_ops<A: Allocator + Clone>(
    changes: &[DeclChange<A>],
    alloc: A,
) -> Vec<IndexOp<A>, A> {
    let mut ops = Vec::new_in(alloc);
    for change in changes {
        match change {
            DeclChange::Added(new) => ops.push(IndexOp::Upsert(new.clone())),
            DeclChange::Removed(old) => ops.push(IndexOp::Remove(old.id.clone())),
            DeclChange::Updated { new, .. } | DeclChange::Moved { new, .. } => {
                ops.push(IndexOp::Upsert(new.clone()))
            }
            DeclChange::Renamed { old, new } => {
                ops.push(IndexOp::Remove(old.id.clone()));
                ops.push(IndexOp::Upsert(new.clone()));
            }
        }
    }
    ops
}

#[cfg(test)]
mod tests_ {
    use alloc::alloc::Global;
    use alloc::vec::Vec;

    use super::*;
    use crate::indexing::model::{
        DeclId, DeclKind, DeclSnapshot, SourcePos, SourceSpan, TextRange,
    };

    /// 构造一条测试用声明快照。
    fn snapshot_(
        file: &str,
        kind: DeclKind,
        path: &[&str],
        line: u32,
        fingerprint: u64,
    ) -> DeclSnapshot<Global> {
        let mut path_ = Vec::new();
        for part in path {
            path_.push(abs_str::String::from_str_in(part, Global));
        }
        DeclSnapshot {
            id: DeclId {
                file: abs_str::String::from_str_in(file, Global),
                kind,
                path: path_,
            },
            name: path
                .last()
                .map(|name| abs_str::String::from_str_in(name, Global)),
            span: SourceSpan {
                file: abs_str::String::from_str_in(file, Global),
                range: TextRange { start: 0, end: 1 },
                start: SourcePos { line, column: 1 },
                end: SourcePos { line, column: 2 },
            },
            tags: Vec::new(),
            fingerprint,
        }
    }

    /// 测试目标：声明级 diff 能识别新增、删除、位置移动、内容更新与改名。
    /// Test goal: declaration-level diff detects additions, removals, moves, updates and
    /// renames.
    ///
    /// - 手段：构造旧、新两份快照，分别覆盖不变、移动、更新、改名、删除、新增六种情况，
    ///   调用 `diff_declarations` 与 `changes_to_ops`。
    /// - 判定：变化集合包含五条变化（不变项不出现），并转换成对应的 Upsert/Remove 操作。
    /// - Method: build old and new snapshots covering unchanged, moved, updated, renamed,
    ///   removed and added cases, then call `diff_declarations` and `changes_to_ops`.
    /// - Verdict: the change set has five entries (the unchanged item is absent) and maps
    ///   to the expected Upsert/Remove operations.
    #[test]
    fn diff_detects_declaration_changes_() {
        let old = vec![
            snapshot_("a.rs", DeclKind::Struct, &["A"], 10, 1),
            snapshot_("a.rs", DeclKind::Struct, &["B"], 20, 2),
            snapshot_("a.rs", DeclKind::Struct, &["C"], 30, 3),
            snapshot_("a.rs", DeclKind::Struct, &["D"], 40, 4),
            snapshot_("a.rs", DeclKind::Struct, &["E"], 50, 5),
        ];
        let new = vec![
            snapshot_("a.rs", DeclKind::Struct, &["A"], 10, 1),
            snapshot_("a.rs", DeclKind::Struct, &["B"], 21, 2),
            snapshot_("a.rs", DeclKind::Struct, &["C"], 30, 33),
            snapshot_("a.rs", DeclKind::Struct, &["D2"], 40, 4),
            snapshot_("a.rs", DeclKind::Struct, &["F"], 60, 6),
        ];
        let changes = diff_declarations(&old, &new, Global);
        assert_eq!(changes.len(), 5usize, "应产生 5 条变化");
        assert!(changes.iter().any(|change| matches!(
            change,
            DeclChange::Moved { old, new }
                if old.id.path[0].as_str() == "B" && new.span.start.line == 21
        )));
        assert!(changes.iter().any(|change| matches!(
            change,
            DeclChange::Updated { old, new }
                if old.id.path[0].as_str() == "C" && new.fingerprint == 33
        )));
        assert!(changes.iter().any(|change| matches!(
            change,
            DeclChange::Renamed { old, new }
                if old.id.path[0].as_str() == "D" && new.id.path[0].as_str() == "D2"
        )));
        assert!(changes.iter().any(|change| matches!(
            change,
            DeclChange::Removed(old) if old.id.path[0].as_str() == "E"
        )));
        assert!(changes.iter().any(|change| matches!(
            change,
            DeclChange::Added(new) if new.id.path[0].as_str() == "F"
        )));

        let ops = changes_to_ops(&changes, Global);
        let upserts = ops
            .iter()
            .filter(|op| matches!(op, IndexOp::Upsert(_)))
            .count();
        let removes = ops
            .iter()
            .filter(|op| matches!(op, IndexOp::Remove(_)))
            .count();
        assert_eq!(upserts, 4usize, "B/C/F 与改名后的 D2 应被 Upsert");
        assert_eq!(removes, 2usize, "被删除的 E 与改名前的 D 应被 Remove");
    }

    /// 测试目标：相同旧新快照不产生任何变化与索引操作。
    /// Test goal: identical old and new snapshots produce no changes or index operations.
    ///
    /// - 手段：用同一份快照分别作为旧、新输入调用 diff 与转换。
    /// - 判定：变化集合与操作集合均为空。
    /// - Method: pass the same snapshot list as both old and new input.
    /// - Verdict: both the change list and the operation list are empty.
    #[test]
    fn diff_unchanged_is_empty_() {
        let old = vec![snapshot_("a.rs", DeclKind::Function, &["run"], 1, 7)];
        let changes = diff_declarations(&old, &old, Global);
        assert!(changes.is_empty());
        let ops = changes_to_ops(&changes, Global);
        assert!(ops.is_empty());
    }
}
