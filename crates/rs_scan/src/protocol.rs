//! 把 rs_scan 的扫描结果转换为 `cqb_core::indexing` 共享协议。

use alloc::vec::Vec;
use core::{alloc::Allocator, hash::Hash};
use std::hash::{DefaultHasher, Hasher};

use abs_str::String as AbsString;
use cqb_core::indexing::{
    DeclChange, DeclId, DeclSnapshot, IndexOp, ScanRange, SourcePos as WirePos,
    SourceSpan as WireSpan, TagOccurrence as WireTag, TextRange as WireRange, changes_to_ops,
    diff_declarations,
};

use crate::{
    model::{FileOutline, OutlineItem, Tag},
    span::SourceSpan as LocalSpan,
};

/// 把本地位置转换为协议位置。
fn wire_span_<A: Allocator + Clone>(span: &LocalSpan<A>, alloc: &A) -> WireSpan<A> {
    WireSpan {
        file: AbsString::from_str_in(span.file.as_str(), A::clone(alloc)),
        range: WireRange {
            start: u64::try_from(span.range.start).unwrap_or(u64::MAX),
            end: u64::try_from(span.range.end).unwrap_or(u64::MAX),
        },
        start: WirePos {
            line: span.start.line,
            column: span.start.column,
        },
        end: WirePos {
            line: span.end.line,
            column: span.end.column,
        },
    }
}

/// 把本地标签转换为协议标签。
fn wire_tag_<A: Allocator + Clone>(tag: &Tag<A>, alloc: &A) -> WireTag<A> {
    WireTag {
        kind: tag.kind,
        meta: tag.meta,
        label: tag.label.clone(),
        span: wire_span_(&tag.span, alloc),
    }
}

/// 计算声明的索引指纹：只看声明种类与文档内容，不含名字、路径和位置。
///
/// 这样改名或移动位置时指纹保持不变，可用于识别
/// [`cqb_core::indexing::DeclChange::Renamed`] / `Moved`。
fn fingerprint_of_<A: Allocator>(item: &OutlineItem<A>) -> u64 {
    let mut hasher = DefaultHasher::new();
    item.decl.kind.hash(&mut hasher);
    0xffu8.hash(&mut hasher);
    for doc in &item.docs {
        for line in &doc.lines {
            line.as_str().hash(&mut hasher);
            0xfeu8.hash(&mut hasher);
        }
        for tag in &doc.tags {
            tag.kind.hash(&mut hasher);
            tag.meta.meta_tag_name().hash(&mut hasher);
            tag.label
                .as_ref()
                .map(|label| label.as_str())
                .hash(&mut hasher);
            0xfdu8.hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// 递归把轮廓条目展开成协议声明快照。
fn push_snapshots_<A: Allocator + Clone>(
    item: &OutlineItem<A>,
    file: &str,
    alloc: &A,
    out: &mut Vec<DeclSnapshot<A>, A>,
) {
    let mut tags = Vec::new_in(A::clone(alloc));
    for doc in &item.docs {
        for tag in &doc.tags {
            tags.push(wire_tag_(tag, alloc));
        }
    }
    // impl 块本身没有稳定的名字（同一类型可以有多个 impl 块），不进入共享协议；
    // 其内部方法/关联项仍然递归进入协议。
    if item.decl.kind != crate::model::DeclKind::Impl {
        out.push(DeclSnapshot {
            id: DeclId {
                file: AbsString::from_str_in(file, A::clone(alloc)),
                kind: item.decl.kind,
                path: item.decl.path.clone(),
            },
            name: item.decl.name.clone(),
            span: wire_span_(&item.decl.span, alloc),
            tags,
            fingerprint: fingerprint_of_(item),
        });
    }
    for child in &item.children {
        push_snapshots_(child, file, alloc, out);
    }
}

/// 把一份文件轮廓展开为协议声明快照（含嵌套声明）。
pub fn snapshots_of_outline<A: Allocator + Clone>(
    outline: &FileOutline<A>,
    alloc: &A,
) -> Vec<DeclSnapshot<A>, A> {
    let mut out = Vec::new_in(A::clone(alloc));
    for item in &outline.items {
        push_snapshots_(item, outline.path.as_str(), alloc, &mut out);
    }
    out
}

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
