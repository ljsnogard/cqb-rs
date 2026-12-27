//! 文件轮廓到协议快照的转换。

use core::alloc::{Allocator, AllocatorClone};
use std::hash::{DefaultHasher, Hash, Hasher};

use abs_str::String as AbsString;
use cqb_core::indexing::{
    CheckDiagnostic, DeclId, DeclSnapshot, RelationSnapshot, Snapshot, SourcePos as WirePos,
    SourceSpan as WireSpan, SymbolSnapshot, TagOccurrence as WireTag, TextRange as WireRange,
    VersionMeta,
};

use crate::{
    model::{FileOutline, OutlineItem, Tag},
    span::SourceSpan as LocalSpan,
};

use super::resolve::resolve_snapshot_;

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

/// 复制一份文件轮廓中的符号。
pub fn symbols_of_outline<A: Allocator + Clone>(
    outline: &FileOutline<A>,
    alloc: &A,
) -> Vec<SymbolSnapshot<A>, A> {
    let mut out = Vec::new_in(A::clone(alloc));
    for symbol in &outline.symbols {
        out.push(symbol.clone());
    }
    out
}

/// 复制一份文件轮廓中的关系。
pub fn relations_of_outline<A: Allocator + Clone>(
    outline: &FileOutline<A>,
    alloc: &A,
) -> Vec<RelationSnapshot<A>, A> {
    let mut out = Vec::new_in(A::clone(alloc));
    for relation in &outline.relations {
        out.push(relation.clone());
    }
    out
}

/// 由文件轮廓集合构建当前版本的完整快照。
///
/// 会解析跨文件的符号路径目标，并补充 `mod foo;` 到 `foo.rs` 根模块的跨文件
/// `contains` 关系。
pub fn snapshot_of_outlines<A: AllocatorClone>(
    outlines: impl Iterator<Item = FileOutline<A>>,
    meta: VersionMeta<A>,
    diagnostics: Vec<CheckDiagnostic<A>, A>,
    alloc: &A,
) -> Snapshot<A> {
    let mut symbols = Vec::new_in(A::clone(alloc));
    let mut relations = Vec::new_in(A::clone(alloc));
    for outline in outlines {
        for symbol in outline.symbols {
            symbols.push(symbol);
        }
        for relation in outline.relations {
            relations.push(relation);
        }
    }
    let mut snapshot = Snapshot {
        meta,
        symbols,
        relations,
        diagnostics,
    };
    resolve_snapshot_(&mut snapshot, alloc);
    snapshot
}

/// 由文件轮廓引用集合构建当前版本的完整快照。
///
/// 与 [`snapshot_of_outlines`] 相同，但只复制符号与关系，不移动整个轮廓。
pub fn snapshot_of_outlines_ref<'o, A: AllocatorClone + 'o>(
    outlines: impl Iterator<Item = &'o FileOutline<A>>,
    meta: VersionMeta<A>,
    diagnostics: Vec<CheckDiagnostic<A>, A>,
    alloc: &A,
) -> Snapshot<A> {
    let mut symbols = Vec::new_in(A::clone(alloc));
    let mut relations = Vec::new_in(A::clone(alloc));
    for outline in outlines {
        for symbol in &outline.symbols {
            symbols.push(symbol.clone());
        }
        for relation in &outline.relations {
            relations.push(relation.clone());
        }
    }
    let mut snapshot = Snapshot {
        meta,
        symbols,
        relations,
        diagnostics,
    };
    resolve_snapshot_(&mut snapshot, alloc);
    snapshot
}
