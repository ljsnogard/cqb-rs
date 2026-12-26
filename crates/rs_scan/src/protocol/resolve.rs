//! 快照内的符号/关系解析与派生关系。

use alloc::vec::Vec;
use core::alloc::Allocator;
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

/// 符号索引：全路径/名称到符号身份的映射与本地根名集合。
struct SymbolIndex_<A: Allocator> {
    by_full_path_: BTreeMap<String, Vec<SymbolId<A>>>,
    by_name_: BTreeMap<String, Vec<SymbolId<A>>>,
    local_roots_: BTreeSet<String>,
}

/// 建立符号全路径/名称索引与本地根名集合。
fn build_symbol_index_<A: Allocator + Clone>(
    symbols_: &[SymbolSnapshot<A>],
) -> SymbolIndex_<A> {
    let mut by_full_path_: BTreeMap<String, Vec<SymbolId<A>>> = BTreeMap::new();
    let mut by_name_: BTreeMap<String, Vec<SymbolId<A>>> = BTreeMap::new();
    let mut local_roots_: BTreeSet<String> = BTreeSet::new();
    for symbol in symbols_ {
        by_full_path_
            .entry(symbol.full_path.as_str().to_string())
            .or_default()
            .push(symbol.id.clone());
        by_name_
            .entry(symbol.name.as_str().to_string())
            .or_default()
            .push(symbol.id.clone());
        if symbol.id.kind != DeclKind::Impl {
            local_roots_.insert(symbol.name.as_str().to_string());
        }
        if let Some(crate_name) = &symbol.crate_name {
            local_roots_.insert(crate_name.as_str().to_string());
        }
        for part in &symbol.module_path {
            local_roots_.insert(part.as_str().to_string());
        }
    }
    SymbolIndex_ {
        by_full_path_,
        by_name_,
        local_roots_,
    }
}

/// 解析关系中的外部目标：先尝试本地符号，再归类为外部 crate 或未解析。
fn resolve_external_targets_<A: Allocator + Clone>(
    relations_: &mut [RelationSnapshot<A>],
    index_: &SymbolIndex_<A>,
    alloc_: &A,
) {
    for relation in relations_ {
        let RelationTarget::External(path) = &relation.target else {
            continue;
        };
        let path_text = path.as_str().to_string();
        let mut candidate: Option<SymbolId<A>> = None;
        let mut count = 0usize;
        for id in index_.by_full_path_.get(&path_text).into_iter().flatten() {
            if kind_allows_relation_(relation.kind, id.kind) {
                candidate = Some(id.clone());
                count += 1usize;
            }
        }
        if count == 0usize {
            let last = path_text.rsplit("::").next().unwrap_or(path_text.as_str());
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
        match classify_unresolved_target_(&path_text, &index_.local_roots_) {
            TargetClass_::External(crate_name) => {
                relation.target = RelationTarget::External(
                    AbsString::from_str_in(&crate_name, A::clone(alloc_)),
                );
                relation.resolution = RelationResolution::External;
            }
            TargetClass_::Unresolved => {
                relation.resolution = RelationResolution::Unresolved;
            }
        }
    }
}

/// 类型与关联项索引，用于把方法签名依赖提升到 owner 类型。
struct TypeIndex_<A: Allocator> {
    kind_by_key_: BTreeMap<String, DeclKind>,
    id_by_key_: BTreeMap<String, SymbolId<A>>,
    impl_name_: BTreeMap<String, String>,
    impl_full_path_: BTreeMap<String, String>,
    impl_last_segment_: BTreeMap<String, String>,
    parent_of_child_: BTreeMap<String, String>,
}

/// 建立符号种类/身份与 impl/trait 子项归属索引。
fn build_type_index_<A: Allocator + Clone>(
    symbols_: &[SymbolSnapshot<A>],
    relations_: &[RelationSnapshot<A>],
) -> TypeIndex_<A> {
    let mut kind_by_key_: BTreeMap<String, DeclKind> = BTreeMap::new();
    let mut id_by_key_: BTreeMap<String, SymbolId<A>> = BTreeMap::new();
    let mut impl_name_: BTreeMap<String, String> = BTreeMap::new();
    let mut impl_full_path_: BTreeMap<String, String> = BTreeMap::new();
    let mut impl_last_segment_: BTreeMap<String, String> = BTreeMap::new();
    for symbol in symbols_ {
        let key = symbol_key_(&symbol.id);
        kind_by_key_.insert(key.clone(), symbol.id.kind);
        id_by_key_.insert(key.clone(), symbol.id.clone());
        if symbol.id.kind == DeclKind::Impl {
            impl_name_.insert(key.clone(), symbol.name.as_str().to_string());
            impl_full_path_.insert(key.clone(), symbol.full_path.as_str().to_string());
            impl_last_segment_.insert(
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
    let mut parent_of_child_: BTreeMap<String, String> = BTreeMap::new();
    for relation in relations_ {
        if relation.kind != RelationKind::Contains {
            continue;
        }
        let RelationTarget::Symbol(target) = &relation.target else {
            continue;
        };
        let parent_key = symbol_key_(&relation.source);
        if kind_by_key_.get(&parent_key).is_some_and(|kind| {
            matches!(kind, DeclKind::Impl | DeclKind::Trait)
        }) {
            parent_of_child_.insert(symbol_key_(target), parent_key);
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
fn derive_owner_depends_<A: Allocator + Clone>(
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
        let source_key = symbol_key_(&relation.source);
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
fn derive_external_depends_<A: Allocator + Clone>(
    relations_: &[RelationSnapshot<A>],
    alloc_: &A,
) -> Vec<RelationSnapshot<A>, A> {
    let mut seen_external: BTreeSet<String> = BTreeSet::new();
    for relation in relations_ {
        if relation.kind == RelationKind::ExternalDepends {
            seen_external.insert(relation_dedup_key_(relation));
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
        if seen_external.insert(relation_dedup_key_(&derived)) {
            external_derived.push(derived);
        }
    }
    external_derived
}

/// 补充 `mod foo;` 到 `foo.rs` 根模块的跨文件 contains 关系。
fn derive_cross_file_contains_<A: Allocator + Clone>(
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
            combined.push(part.as_str().to_string());
        }
        for part in &module_symbol.id.path {
            combined.push(part.as_str().to_string());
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
fn dedup_relations_<A: Allocator + Clone>(
    relations_: &mut Vec<RelationSnapshot<A>, A>,
    alloc_: &A,
) {
    let mut seen_keys = BTreeSet::new();
    let old_relations = core::mem::replace(relations_, Vec::new_in(A::clone(alloc_)));
    for relation in old_relations {
        let key = relation_dedup_key_(&relation);
        if seen_keys.insert(key) {
            relations_.push(relation);
        }
    }
}

/// 解析快照中的外部目标并补充跨文件模块包含关系。
pub(super) fn resolve_snapshot_<A: Allocator + Clone>(
    snapshot: &mut Snapshot<A>,
    alloc: &A,
) {
    let index_ = build_symbol_index_(&snapshot.symbols);
    resolve_external_targets_(&mut snapshot.relations, &index_, alloc);
    let type_index_ = build_type_index_(&snapshot.symbols, &snapshot.relations);
    let derived = derive_owner_depends_(&snapshot.relations, &index_, &type_index_, alloc);
    snapshot.relations.extend(derived);
    let external_derived = derive_external_depends_(&snapshot.relations, alloc);
    snapshot.relations.extend(external_derived);
    let extra = derive_cross_file_contains_(&snapshot.symbols, &snapshot.relations, alloc);
    snapshot.relations.extend(extra);
    dedup_relations_(&mut snapshot.relations, alloc);
}
