//! 扫描范围过滤与索引操作计算。

use alloc::vec::Vec;
use core::alloc::Allocator;

use cqb_core::indexing::{
    DeclChange, DeclSnapshot, IndexOp, ScanRange, SourceSpan as WireSpan, changes_to_ops,
    diff_declarations,
};

/// 判断协议位置是否与扫描范围相交。
fn span_in_range_<A: Allocator>(span: &WireSpan<A>, range: ScanRange) -> bool {
    match range {
        ScanRange::Whole => true,
        ScanRange::Lines { start, end } => span.start.line <= end && start <= span.end.line,
        ScanRange::Bytes { start, end } => span.range.start < end && start < span.range.end,
    }
}

/// 判断声明快照是否与扫描范围相交（定义位置或任一标签位置）。
fn snapshot_in_range_<A: Allocator>(snapshot: &DeclSnapshot<A>, range: ScanRange) -> bool {
    span_in_range_(&snapshot.span, range)
        || snapshot
            .tags
            .iter()
            .any(|tag| span_in_range_(&tag.span, range))
}

/// 保留与扫描范围相交的声明快照。
///
/// 声明的定义位置或任一标签位置与范围相交即保留；用于文件内行/字节范围扫描。
pub fn snapshots_in_range<A: Allocator + Clone>(
    snapshots: &[DeclSnapshot<A>],
    range: ScanRange,
    alloc: &A,
) -> Vec<DeclSnapshot<A>, A> {
    let mut out = Vec::new_in(A::clone(alloc));
    for snapshot in snapshots {
        if snapshot_in_range_(snapshot, range) {
            out.push(snapshot.clone());
        }
    }
    out
}

/// 判断一条声明变化是否与扫描范围相交。
fn change_in_range_<A: Allocator>(change: &DeclChange<A>, range: ScanRange) -> bool {
    match change {
        DeclChange::Added(new) => snapshot_in_range_(new, range),
        DeclChange::Removed(old) => snapshot_in_range_(old, range),
        DeclChange::Updated { old, new }
        | DeclChange::Moved { old, new }
        | DeclChange::Renamed { old, new } => {
            snapshot_in_range_(old, range) || snapshot_in_range_(new, range)
        }
    }
}

/// 由旧、新快照计算要发给 cqb_svr 的幂等索引操作。
///
/// 旧快照为空时即初次全量索引（全部为 `Upsert`）；否则输出声明级的
/// `Upsert` / `Remove` 变化。
pub fn index_ops_between<A: Allocator + Clone>(
    old: &[DeclSnapshot<A>],
    new: &[DeclSnapshot<A>],
    alloc: &A,
) -> Vec<IndexOp<A>, A> {
    index_ops_between_in_range(old, new, None, alloc)
}

/// 由旧、新快照计算限定在某个扫描范围内的索引操作。
///
/// `range` 为 `None` 时等价于全文件；`Some` 时只保留旧或新声明（定义位置、标签位置）
/// 与范围相交的变化，避免范围扫描误删范围外的索引项。
pub fn index_ops_between_in_range<A: Allocator + Clone>(
    old: &[DeclSnapshot<A>],
    new: &[DeclSnapshot<A>],
    range: Option<ScanRange>,
    alloc: &A,
) -> Vec<IndexOp<A>, A> {
    let changes = diff_declarations(old, new, A::clone(alloc));
    let Some(range) = range else {
        return changes_to_ops(&changes, A::clone(alloc));
    };
    let mut kept = Vec::new_in(A::clone(alloc));
    for change in &changes {
        if change_in_range_(change, range) {
            kept.push(change.clone());
        }
    }
    changes_to_ops(&kept, A::clone(alloc))
}
