//! 快照内的符号/关系解析与派生关系。

use alloc::vec::Vec;
use core::alloc::AllocatorClone;
use std::collections::{BTreeMap, BTreeSet};

use abs_str::String as AbsString;
use cqb_core::indexing::{
    RelationKind, RelationResolution, RelationSnapshot, RelationTarget, Snapshot, SymbolId,
    SymbolSnapshot,
};

use crate::{
    model::DeclKind,
    semantics::{
        classify_unresolved_target_, is_type_kind_, kind_allows_relation_, TargetClass_,
    },
};

/// 比较两个符号身份是否相同。
fn symbol_id_eq_<A: AllocatorClone>(left: &SymbolId<A>, right: &SymbolId<A>) -> bool {
    left.eq_id(right)
}

/// 构造符号身份的字符串键。
fn symbol_key_<A: AllocatorClone>(id: &SymbolId<A>, alloc: &A) -> AbsString<A> {
    let mut key = AbsString::new_in(A::clone(alloc));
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
fn owner_type_of_impl_<A: AllocatorClone>(
    impl_key: &AbsString<A>,
    impl_name: &BTreeMap<AbsString<A>, AbsString<A>, A>,
    impl_full_path: &BTreeMap<AbsString<A>, AbsString<A>, A>,
    impl_last_segment: &BTreeMap<AbsString<A>, AbsString<A>, A>,
    by_full_path: &BTreeMap<AbsString<A>, Vec<SymbolId<A>, A>, A>,
    by_name: &BTreeMap<AbsString<A>, Vec<SymbolId<A>, A>, A>,
    alloc: &A,
) -> Option<SymbolId<A>> {
    let name = impl_name.get(impl_key)?;
    let full_path = impl_full_path.get(impl_key)?;
    let last = impl_last_segment.get(impl_key)?;
    let candidate_path = if last == name {
        full_path.as_str()
    } else {
        let mut suffix = AbsString::new_in(A::clone(alloc));
        suffix.push_str("::");
        suffix.push_str(last.as_str());
        full_path.as_str().strip_suffix(suffix.as_str())?
    };
    let mut candidate: Option<SymbolId<A>> = None;
    let mut count = 0usize;
    for id in by_full_path.get(candidate_path).into_iter().flatten() {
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
    for id in by_name.get(name.as_str()).into_iter().flatten() {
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
fn relation_dedup_key_<A: AllocatorClone>(
    relation: &RelationSnapshot<A>,
    alloc: &A,
) -> AbsString<A> {
    let mut key = AbsString::new_in(A::clone(alloc));
    key.push_str(symbol_key_(&relation.source, alloc).as_str());
    key.push('\u{1d}');
    key.push_str(relation.kind.name());
    key.push('\u{1d}');
    match &relation.target {
        RelationTarget::Symbol(id) => {
            key.push_str("symbol");
            key.push('\u{1d}');
            key.push_str(symbol_key_(id, alloc).as_str());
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

/// 符号索引：全路径/名称到符号身份的映射与本地根名集合。
struct SymbolIndex_<A: AllocatorClone> {
    by_full_path_: BTreeMap<AbsString<A>, Vec<SymbolId<A>, A>, A>,
    by_name_: BTreeMap<AbsString<A>, Vec<SymbolId<A>, A>, A>,
    local_roots_: BTreeSet<AbsString<A>, A>,
}

/// 建立符号全路径/名称索引与本地根名集合。
fn build_symbol_index_<A: AllocatorClone>(
    symbols_: &[SymbolSnapshot<A>],
    alloc_: &A,
) -> SymbolIndex_<A> {
    let mut by_full_path_: BTreeMap<AbsString<A>, Vec<SymbolId<A>, A>, A> =
        BTreeMap::new_in(A::clone(alloc_));
    let mut by_name_: BTreeMap<AbsString<A>, Vec<SymbolId<A>, A>, A> =
        BTreeMap::new_in(A::clone(alloc_));
    let mut local_roots_: BTreeSet<AbsString<A>, A> = BTreeSet::new_in(A::clone(alloc_));
    for symbol in symbols_ {
        by_full_path_
            .entry(symbol.full_path.clone())
            .or_insert_with(|| Vec::new_in(A::clone(alloc_)))
            .push(symbol.id.clone());
        by_name_
            .entry(symbol.name.clone())
            .or_insert_with(|| Vec::new_in(A::clone(alloc_)))
            .push(symbol.id.clone());
        if symbol.id.kind != DeclKind::Impl {
            local_roots_.insert(symbol.name.clone());
        }
        if let Some(crate_name) = &symbol.crate_name {
            local_roots_.insert(crate_name.clone());
        }
        for part in &symbol.module_path {
            local_roots_.insert(part.clone());
        }
    }
    SymbolIndex_ {
        by_full_path_,
        by_name_,
        local_roots_,
    }
}

/// 解析关系中的外部目标：先尝试本地符号，再归类为外部 crate 或未解析。
fn resolve_external_targets_<A: AllocatorClone>(
    relations_: &mut [RelationSnapshot<A>],
    index_: &SymbolIndex_<A>,
    alloc_: &A,
) {
    for relation in relations_ {
        let RelationTarget::External(path) = &relation.target else {
            continue;
        };
        let path_text = AbsString::from_str_in(path.as_str(), A::clone(alloc_));
        let mut candidate: Option<SymbolId<A>> = None;
        let mut count = 0usize;
        for id in index_
            .by_full_path_
            .get(path_text.as_str())
            .into_iter()
            .flatten()
        {
            if kind_allows_relation_(relation.kind, id.kind) {
                candidate = Some(id.clone());
                count += 1usize;
            }
        }
        if count == 0usize {
            let last = path_text
                .as_str()
                .rsplit("::")
                .next()
                .unwrap_or(path_text.as_str());
            if let Some(found) = index_.by_name_.get(last) {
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
        match classify_unresolved_target_(
            path_text.as_str(),
            &index_.local_roots_,
            alloc_,
        ) {
            TargetClass_::External(crate_name) => {
                relation.target = RelationTarget::External(crate_name);
                relation.resolution = RelationResolution::External;
            }
            TargetClass_::Unresolved => {
                relation.resolution = RelationResolution::Unresolved;
            }
        }
    }
}

/// 类型与关联项索引，用于把方法签名依赖提升到 owner 类型。
struct TypeIndex_<A: AllocatorClone> {
    kind_by_key_: BTreeMap<AbsString<A>, DeclKind, A>,
    id_by_key_: BTreeMap<AbsString<A>, SymbolId<A>, A>,
    impl_name_: BTreeMap<AbsString<A>, AbsString<A>, A>,
    impl_full_path_: BTreeMap<AbsString<A>, AbsString<A>, A>,
    impl_last_segment_: BTreeMap<AbsString<A>, AbsString<A>, A>,
    parent_of_child_: BTreeMap<AbsString<A>, AbsString<A>, A>,
}

/// 建立符号种类/身份与 impl/trait 子项归属索引。
fn build_type_index_<A: AllocatorClone>(
    symbols_: &[SymbolSnapshot<A>],
    relations_: &[RelationSnapshot<A>],
    alloc_: &A,
) -> TypeIndex_<A> {
    let mut kind_by_key_: BTreeMap<AbsString<A>, DeclKind, A> =
        BTreeMap::new_in(A::clone(alloc_));
    let mut id_by_key_: BTreeMap<AbsString<A>, SymbolId<A>, A> =
        BTreeMap::new_in(A::clone(alloc_));
    let mut impl_name_: BTreeMap<AbsString<A>, AbsString<A>, A> =
        BTreeMap::new_in(A::clone(alloc_));
    let mut impl_full_path_: BTreeMap<AbsString<A>, AbsString<A>, A> =
        BTreeMap::new_in(A::clone(alloc_));
    let mut impl_last_segment_: BTreeMap<AbsString<A>, AbsString<A>, A> =
        BTreeMap::new_in(A::clone(alloc_));
    for symbol in symbols_ {
        let key = symbol_key_(&symbol.id, alloc_);
        kind_by_key_.insert(key.clone(), symbol.id.kind);
        id_by_key_.insert(key.clone(), symbol.id.clone());
        if symbol.id.kind == DeclKind::Impl {
            impl_name_.insert(key.clone(), symbol.name.clone());
            impl_full_path_.insert(key.clone(), symbol.full_path.clone());
            impl_last_segment_.insert(
                key,
                symbol
                    .id
                    .path
                    .last()
                    .cloned()
                    .unwrap_or_else(|| AbsString::from_str_in("", A::clone(alloc_))),
            );
        }
    }
    let mut parent_of_child_: BTreeMap<AbsString<A>, AbsString<A>, A> =
        BTreeMap::new_in(A::clone(alloc_));
    for relation in relations_ {
        if relation.kind != RelationKind::Contains {
            continue;
        }
        let RelationTarget::Symbol(target) = &relation.target else {
            continue;
        };
        let parent_key = symbol_key_(&relation.source, alloc_);
        if kind_by_key_.get(&parent_key).is_some_and(|kind| {
            matches!(kind, DeclKind::Impl | DeclKind::Trait)
        }) {
            parent_of_child_.insert(symbol_key_(target, alloc_), parent_key);
        }
    }
    TypeIndex_ {
        kind_by_key_,
        id_by_key_,
        impl_name_,
        impl_full_path_,
        impl_last_segment_,
        parent_of_child_,
    }
}

/// 把函数签名依赖提升为 owner 类型的 TypeDepends 关系。
fn derive_owner_depends_<A: AllocatorClone>(
    relations_: &[RelationSnapshot<A>],
    index_: &SymbolIndex_<A>,
    type_index_: &TypeIndex_<A>,
    alloc_: &A,
) -> Vec<RelationSnapshot<A>, A> {
    let mut derived = Vec::new_in(A::clone(alloc_));
    for relation in relations_ {
        if relation.kind != RelationKind::SignatureDepends
            || relation.resolution == RelationResolution::Unresolved
        {
            continue;
        }
        let source_key = symbol_key_(&relation.source, alloc_);
        if type_index_.kind_by_key_.get(&source_key).copied() != Some(DeclKind::Function) {
            continue;
        }
        let Some(parent_key) = type_index_.parent_of_child_.get(&source_key) else {
            continue;
        };
        let owner = match type_index_.kind_by_key_.get(parent_key).copied() {
            Some(DeclKind::Trait) => type_index_.id_by_key_.get(parent_key).cloned(),
            Some(DeclKind::Impl) => owner_type_of_impl_(
                parent_key,
                &type_index_.impl_name_,
                &type_index_.impl_full_path_,
                &type_index_.impl_last_segment_,
                &index_.by_full_path_,
                &index_.by_name_,
                alloc_,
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
    derived
}

/// 为所有指向项目外目标的关系派生 ExternalDepends（同一源/crate/span 只保留一条）。
fn derive_external_depends_<A: AllocatorClone>(
    relations_: &[RelationSnapshot<A>],
    alloc_: &A,
) -> Vec<RelationSnapshot<A>, A> {
    let mut seen_external: BTreeSet<AbsString<A>, A> = BTreeSet::new_in(A::clone(alloc_));
    for relation in relations_ {
        if relation.kind == RelationKind::ExternalDepends {
            seen_external.insert(relation_dedup_key_(relation, alloc_));
        }
    }
    let mut external_derived = Vec::new_in(A::clone(alloc_));
    for relation in relations_ {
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
        if seen_external.insert(relation_dedup_key_(&derived, alloc_)) {
            external_derived.push(derived);
        }
    }
    external_derived
}

/// 补充 `mod foo;` 到 `foo.rs` 根模块的跨文件 contains 关系。
fn derive_cross_file_contains_<A: AllocatorClone>(
    symbols_: &[SymbolSnapshot<A>],
    relations_: &[RelationSnapshot<A>],
    alloc_: &A,
) -> Vec<RelationSnapshot<A>, A> {
    let mut extra = Vec::new_in(A::clone(alloc_));
    for module_symbol in symbols_ {
        if module_symbol.id.kind != DeclKind::Module || module_symbol.id.path.is_empty() {
            continue;
        }
        let mut combined = Vec::new_in(A::clone(alloc_));
        for part in &module_symbol.module_path {
            combined.push(part.clone());
        }
        for part in &module_symbol.id.path {
            combined.push(part.clone());
        }
        for target in symbols_ {
            if target.id.kind != DeclKind::Module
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
            let exists = relations_.iter().any(|relation| {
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
    extra
}

/// 按存储唯一键去重关系，避免 cidb 插入时触发唯一约束。
fn dedup_relations_<A: AllocatorClone>(
    relations_: &mut Vec<RelationSnapshot<A>, A>,
    alloc_: &A,
) {
    let mut seen_keys = BTreeSet::new_in(A::clone(alloc_));
    let old_relations = core::mem::replace(relations_, Vec::new_in(A::clone(alloc_)));
    for relation in old_relations {
        let key = relation_dedup_key_(&relation, alloc_);
        if seen_keys.insert(key) {
            relations_.push(relation);
        }
    }
}

/// 解析快照中的外部目标并补充跨文件模块包含关系。
pub(super) fn resolve_snapshot_<A: AllocatorClone>(
    snapshot: &mut Snapshot<A>,
    alloc: &A,
) {
    let index_ = build_symbol_index_(&snapshot.symbols, alloc);
    resolve_external_targets_(&mut snapshot.relations, &index_, alloc);
    let type_index_ = build_type_index_(&snapshot.symbols, &snapshot.relations, alloc);
    let derived = derive_owner_depends_(&snapshot.relations, &index_, &type_index_, alloc);
    snapshot.relations.extend(derived);
    let external_derived = derive_external_depends_(&snapshot.relations, alloc);
    snapshot.relations.extend(external_derived);
    let extra = derive_cross_file_contains_(&snapshot.symbols, &snapshot.relations, alloc);
    snapshot.relations.extend(extra);
    dedup_relations_(&mut snapshot.relations, alloc);
}
