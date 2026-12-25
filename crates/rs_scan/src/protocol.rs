//! 把 rs_scan 的扫描结果转换为 `cqb_core::indexing` 共享协议。

use alloc::vec::Vec;
use core::{alloc::Allocator, hash::Hash};
use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hasher},
};

use abs_str::String as AbsString;
use cqb_core::indexing::{
    CheckDiagnostic, DeclChange, DeclId, DeclSnapshot, IndexOp, RelationKind, RelationResolution,
    RelationSnapshot, RelationTarget, ScanRange, Snapshot, SourcePos as WirePos,
    SourceSpan as WireSpan, SymbolId, SymbolSnapshot, TagOccurrence as WireTag,
    TextRange as WireRange, VersionMeta, changes_to_ops, diff_declarations,
};

use crate::{
    model::{FileOutline, OutlineItem, Tag},
    semantics::{
        classify_unresolved_target_, is_type_kind_, kind_allows_relation_, TargetClass_,
    },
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

/// 比较两个符号身份是否相同。
fn symbol_id_eq_<A: Allocator>(left: &SymbolId<A>, right: &SymbolId<A>) -> bool {
    left.eq_id(right)
}

/// 构造符号身份的字符串键。
fn symbol_key_<A: Allocator>(id: &SymbolId<A>) -> String {
    let mut key = String::new();
    key.push_str(id.file.as_str());
    key.push('\u{1e}');
    key.push_str(id.kind.name());
    key.push('\u{1e}');
    for part in &id.path {
        key.push_str(part.as_str());
        key.push('\u{1f}');
    }
    key
}

/// 解析 impl 块所归属的实现类型符号。
fn owner_type_of_impl_<A: Allocator + Clone>(
    impl_key: &str,
    impl_name: &BTreeMap<String, String>,
    impl_full_path: &BTreeMap<String, String>,
    impl_last_segment: &BTreeMap<String, String>,
    by_full_path: &BTreeMap<String, Vec<SymbolId<A>>>,
    by_name: &BTreeMap<String, Vec<SymbolId<A>>>,
) -> Option<SymbolId<A>> {
    let name = impl_name.get(impl_key)?;
    let full_path = impl_full_path.get(impl_key)?;
    let last = impl_last_segment.get(impl_key)?;
    let candidate_path = if last == name {
        full_path.clone()
    } else {
        full_path.strip_suffix(&format!("::{last}"))?.to_string()
    };
    let mut candidate: Option<SymbolId<A>> = None;
    let mut count = 0usize;
    for id in by_full_path.get(&candidate_path).into_iter().flatten() {
        if is_type_kind_(id.kind) {
            candidate = Some(id.clone());
            count += 1usize;
        }
    }
    if count == 1usize {
        return candidate;
    }
    let mut candidate: Option<SymbolId<A>> = None;
    let mut count = 0usize;
    for id in by_name.get(name).into_iter().flatten() {
        if is_type_kind_(id.kind) {
            candidate = Some(id.clone());
            count += 1usize;
        }
    }
    if count == 1usize {
        return candidate;
    }
    None
}

/// 构造关系在存储层的唯一键（与 cidb 的 `relation_key` 语义一致）。
fn relation_dedup_key_<A: Allocator>(relation: &RelationSnapshot<A>) -> String {
    let mut key = String::new();
    key.push_str(&symbol_key_(&relation.source));
    key.push('\u{1d}');
    key.push_str(relation.kind.name());
    key.push('\u{1d}');
    match &relation.target {
        RelationTarget::Symbol(id) => {
            key.push_str("symbol");
            key.push('\u{1d}');
            key.push_str(&symbol_key_(id));
        }
        RelationTarget::External(path) => {
            key.push_str("external");
            key.push('\u{1d}');
            key.push_str(path.as_str());
        }
    }
    key.push('\u{1d}');
    key.push_str(relation.span.file.as_str());
    key.push('\u{1e}');
    key.push_str(&relation.span.range.start.to_string());
    key.push('\u{1e}');
    key.push_str(&relation.span.range.end.to_string());
    key.push('\u{1e}');
    key.push_str(&relation.span.start.line.to_string());
    key.push('\u{1e}');
    key.push_str(&relation.span.start.column.to_string());
    key.push('\u{1e}');
    key.push_str(&relation.span.end.line.to_string());
    key.push('\u{1e}');
    key.push_str(&relation.span.end.column.to_string());
    key
}

/// 解析快照中的外部目标并补充跨文件模块包含关系。
fn resolve_snapshot_<A: Allocator + Clone>(snapshot: &mut Snapshot<A>, alloc: &A) {
    let mut by_full_path: BTreeMap<String, Vec<SymbolId<A>>> = BTreeMap::new();
    let mut by_name: BTreeMap<String, Vec<SymbolId<A>>> = BTreeMap::new();
    let mut local_roots: BTreeSet<String> = BTreeSet::new();
    for symbol in &snapshot.symbols {
        by_full_path
            .entry(symbol.full_path.as_str().to_string())
            .or_default()
            .push(symbol.id.clone());
        by_name
            .entry(symbol.name.as_str().to_string())
            .or_default()
            .push(symbol.id.clone());
        if symbol.id.kind != crate::model::DeclKind::Impl {
            local_roots.insert(symbol.name.as_str().to_string());
        }
        if let Some(crate_name) = &symbol.crate_name {
            local_roots.insert(crate_name.as_str().to_string());
        }
        for part in &symbol.module_path {
            local_roots.insert(part.as_str().to_string());
        }
    }
    for relation in &mut snapshot.relations {
        let RelationTarget::External(path) = &relation.target else {
            continue;
        };
        let path_text = path.as_str().to_string();
        let mut candidate: Option<SymbolId<A>> = None;
        let mut count = 0usize;
        for id in by_full_path.get(&path_text).into_iter().flatten() {
            if kind_allows_relation_(relation.kind, id.kind) {
                candidate = Some(id.clone());
                count += 1usize;
            }
        }
        if count == 0usize {
            let last = path_text.rsplit("::").next().unwrap_or(path_text.as_str());
            if let Some(found) = by_name.get(last) {
                for id in found {
                    if kind_allows_relation_(relation.kind, id.kind) {
                        candidate = Some(id.clone());
                        count += 1usize;
                    }
                }
            }
        }
        if count == 1usize
            && let Some(id) = candidate
        {
            relation.target = RelationTarget::Symbol(id);
            relation.resolution = RelationResolution::Resolved;
            continue;
        }
        match classify_unresolved_target_(&path_text, &local_roots) {
            TargetClass_::External(crate_name) => {
                relation.target = RelationTarget::External(
                    AbsString::from_str_in(&crate_name, A::clone(alloc)),
                );
                relation.resolution = RelationResolution::External;
            }
            TargetClass_::Unresolved => {
                relation.resolution = RelationResolution::Unresolved;
            }
        }
    }
    // 关联函数签名依赖提升到 owner 类型：impl 方法归到实现类型，trait 声明方法归到 trait。
    let mut kind_by_key: BTreeMap<String, crate::model::DeclKind> = BTreeMap::new();
    let mut id_by_key: BTreeMap<String, SymbolId<A>> = BTreeMap::new();
    let mut impl_name: BTreeMap<String, String> = BTreeMap::new();
    let mut impl_full_path: BTreeMap<String, String> = BTreeMap::new();
    let mut impl_last_segment: BTreeMap<String, String> = BTreeMap::new();
    for symbol in &snapshot.symbols {
        let key = symbol_key_(&symbol.id);
        kind_by_key.insert(key.clone(), symbol.id.kind);
        id_by_key.insert(key.clone(), symbol.id.clone());
        if symbol.id.kind == crate::model::DeclKind::Impl {
            impl_name.insert(key.clone(), symbol.name.as_str().to_string());
            impl_full_path.insert(key.clone(), symbol.full_path.as_str().to_string());
            impl_last_segment.insert(
                key,
                symbol
                    .id
                    .path
                    .last()
                    .map(|part| part.as_str().to_string())
                    .unwrap_or_default(),
            );
        }
    }
    let mut parent_of_child: BTreeMap<String, String> = BTreeMap::new();
    for relation in &snapshot.relations {
        if relation.kind != RelationKind::Contains {
            continue;
        }
        let RelationTarget::Symbol(target) = &relation.target else {
            continue;
        };
        let parent_key = symbol_key_(&relation.source);
        if kind_by_key.get(&parent_key).is_some_and(|kind| {
            matches!(
                kind,
                crate::model::DeclKind::Impl | crate::model::DeclKind::Trait
            )
        }) {
            parent_of_child.insert(symbol_key_(target), parent_key);
        }
    }
    let mut derived = Vec::new_in(A::clone(alloc));
    for relation in &snapshot.relations {
        if relation.kind != RelationKind::SignatureDepends
            || relation.resolution == RelationResolution::Unresolved
        {
            continue;
        }
        let source_key = symbol_key_(&relation.source);
        if kind_by_key.get(&source_key).copied() != Some(crate::model::DeclKind::Function) {
            continue;
        }
        let Some(parent_key) = parent_of_child.get(&source_key) else {
            continue;
        };
        let owner = match kind_by_key.get(parent_key).copied() {
            Some(crate::model::DeclKind::Trait) => id_by_key.get(parent_key).cloned(),
            Some(crate::model::DeclKind::Impl) => owner_type_of_impl_(
                parent_key,
                &impl_name,
                &impl_full_path,
                &impl_last_segment,
                &by_full_path,
                &by_name,
            ),
            _ => None,
        };
        let Some(owner) = owner else {
            continue;
        };
        derived.push(RelationSnapshot {
            source: owner,
            target: relation.target.clone(),
            kind: RelationKind::TypeDepends,
            resolution: relation.resolution,
            span: relation.span.clone(),
        });
    }
    snapshot.relations.extend(derived);

    // 任意指向项目外目标的关系都派生出统一的 ExternalDepends（同一源/crate/span 只保留一条）。
    let mut seen_external: BTreeSet<String> = BTreeSet::new();
    for relation in &snapshot.relations {
        if relation.kind == RelationKind::ExternalDepends {
            seen_external.insert(relation_dedup_key_(relation));
        }
    }
    let mut external_derived = Vec::new_in(A::clone(alloc));
    for relation in &snapshot.relations {
        if relation.kind == RelationKind::ExternalDepends
            || relation.resolution != RelationResolution::External
            || !matches!(&relation.target, RelationTarget::External(_))
        {
            continue;
        }
        let derived = RelationSnapshot {
            source: relation.source.clone(),
            target: relation.target.clone(),
            kind: RelationKind::ExternalDepends,
            resolution: RelationResolution::External,
            span: relation.span.clone(),
        };
        if seen_external.insert(relation_dedup_key_(&derived)) {
            external_derived.push(derived);
        }
    }
    snapshot.relations.extend(external_derived);

    let mut extra = Vec::new_in(A::clone(alloc));
    for module_symbol in &snapshot.symbols {
        if module_symbol.id.kind != crate::model::DeclKind::Module
            || module_symbol.id.path.is_empty()
        {
            continue;
        }
        let mut combined = Vec::new_in(A::clone(alloc));
        for part in &module_symbol.module_path {
            combined.push(part.as_str().to_string());
        }
        for part in &module_symbol.id.path {
            combined.push(part.as_str().to_string());
        }
        for target in &snapshot.symbols {
            if target.id.kind != crate::model::DeclKind::Module
                || !target.id.path.is_empty()
                || target.id.file.as_str() == module_symbol.id.file.as_str()
            {
                continue;
            }
            if target.module_path.len() != combined.len()
                || !target
                    .module_path
                    .iter()
                    .zip(combined.iter())
                    .all(|(left, right)| left.as_str() == right.as_str())
            {
                continue;
            }
            let exists = snapshot.relations.iter().any(|relation| {
                relation.kind == RelationKind::Contains
                    && symbol_id_eq_(&relation.source, &module_symbol.id)
                    && matches!(
                        &relation.target,
                        RelationTarget::Symbol(id) if symbol_id_eq_(id, &target.id)
                    )
            });
            if exists {
                continue;
            }
            extra.push(RelationSnapshot {
                source: module_symbol.id.clone(),
                target: RelationTarget::Symbol(target.id.clone()),
                kind: RelationKind::Contains,
                resolution: RelationResolution::Resolved,
                span: target.span.clone(),
            });
        }
    }
    for relation in extra {
        snapshot.relations.push(relation);
    }
    // 外部路径归一化后，同一 span 上的多条关系可能收敛到同一 crate 目标；
    // 以存储唯一键去重，避免 cidb 插入时触发唯一约束。
    let mut seen_keys = BTreeSet::new();
    let old_relations = core::mem::replace(
        &mut snapshot.relations,
        Vec::new_in(A::clone(alloc)),
    );
    for relation in old_relations {
        let key = relation_dedup_key_(&relation);
        if seen_keys.insert(key) {
            snapshot.relations.push(relation);
        }
    }
}

/// 由文件轮廓集合构建当前版本的完整快照。
///
/// 会解析跨文件的符号路径目标，并补充 `mod foo;` 到 `foo.rs` 根模块的跨文件
/// `contains` 关系。
pub fn snapshot_of_outlines<A: Allocator + Clone>(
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
pub fn snapshot_of_outlines_ref<'o, A: Allocator + Clone + 'o>(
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
