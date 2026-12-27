//! cqb_graph 的符号/关系投影与类型图构建。

use core::alloc::AllocatorClone;
use std::collections::{BTreeMap, BTreeSet};

use abs_str::String as AbsString;
use cqb_core::{
    indexing::{
        DeclKind, RelationHit, RelationKind, RelationResolution, RelationTarget, SymbolSnapshot,
        TagKind, Visibility,
    },
    labels::{ArchLabel, MetaLabel},
};

use crate::{
    alloc_util::{collect_in_, map_in_},
    graph::{EdgeData_, GraphStats_, TypeNode_},
};

/// 判断声明种类是否作为图中类型节点。
pub(super) fn is_type_kind_(kind_: DeclKind) -> bool {
    matches!(
        kind_,
        DeclKind::Struct | DeclKind::Enum | DeclKind::Union | DeclKind::Trait | DeclKind::TypeAlias
    )
}

/// 读取符号上的第一个 ArchLabel 用户标签值。
pub(super) fn arch_tag_<A: AllocatorClone>(
    symbol_: &SymbolSnapshot<A>,
    label_: ArchLabel,
    alloc_: &A,
) -> Option<AbsString<A>> {
    symbol_.tags.iter().find_map(|tag| {
        if tag.kind == TagKind::User
            && matches!(tag.meta, MetaLabel::Arch(value) if value == label_)
        {
            tag.label
                .as_ref()
                .map(|value| AbsString::from_str_in(value.as_str(), A::clone(alloc_)))
        } else {
            None
        }
    })
}

/// 提取一个标签类别的全部取值（支持 `@ability report, indexing` 这种多值标签）。
pub(super) fn arch_tags_<A: AllocatorClone>(
    symbol_: &SymbolSnapshot<A>,
    label_: ArchLabel,
    alloc_: &A,
) -> Vec<AbsString<A>, A> {
    let mut out = Vec::new_in(A::clone(alloc_));
    for tag in &symbol_.tags {
        if tag.kind == TagKind::User
            && matches!(tag.meta, MetaLabel::Arch(value) if value == label_)
            && let Some(value) = tag.label.as_ref()
        {
            out.push(AbsString::from_str_in(value.as_str(), A::clone(alloc_)));
        }
    }
    out
}

/// 统计每个 domain 中类型与函数的能力标签出现次数。
pub(super) fn domain_ability_counts_<A: AllocatorClone>(
    symbols_: &[SymbolSnapshot<A>],
    alloc_: &A,
) -> BTreeMap<AbsString<A>, BTreeMap<AbsString<A>, usize, A>, A> {
    let mut counts: BTreeMap<AbsString<A>, BTreeMap<AbsString<A>, usize, A>, A> =
        BTreeMap::new_in(A::clone(alloc_));
    for symbol in symbols_ {
        if !(is_type_kind_(symbol.id.kind) || symbol.id.kind == DeclKind::Function) {
            continue;
        }
        let domains = arch_tags_(symbol, ArchLabel::Domain, alloc_);
        let abilities = arch_tags_(symbol, ArchLabel::Ability, alloc_);
        if domains.is_empty() || abilities.is_empty() {
            continue;
        }
        for domain in domains {
            let entry = counts
                .entry(domain)
                .or_insert_with(|| BTreeMap::new_in(A::clone(alloc_)));
            for ability in &abilities {
                *entry.entry(ability.clone()).or_insert(0usize) += 1usize;
            }
        }
    }
    counts
}

/// 按“所在 domain 的类型/函数中出现次数最多的 ability”选择主 ability；
/// 并列时优先类型自身的标签顺序，否则按 ability 名称稳定排序。
pub(super) fn choose_primary_ability_<A: AllocatorClone>(
    counts_: &BTreeMap<AbsString<A>, BTreeMap<AbsString<A>, usize, A>, A>,
    domain_: Option<&str>,
    own_: &[AbsString<A>],
    alloc_: &A,
) -> Option<AbsString<A>> {
    if let Some(domain) = domain_
        && let Some(abilities) = counts_.get(domain)
        && !abilities.is_empty()
    {
        let max = abilities.values().copied().max().unwrap_or(0usize);
        let mut best: Vec<&AbsString<A>, A> = collect_in_(
            alloc_,
            abilities
                .iter()
                .filter(|(_, count)| **count == max)
                .map(|(ability, _)| ability),
        );
        best.sort();
        if let Some(own) = own_.iter().find(|ability| best.contains(ability))
        {
            return Some(own.clone());
        }
        return best.first().map(|ability| (*ability).clone());
    }
    own_.first().cloned()
}

/// 通过最长类型全路径前缀把函数/impl/类型映射为所属类型节点。
pub(super) fn owner_of_<A: AllocatorClone>(
    symbol_: &SymbolSnapshot<A>,
    type_paths_: &[(AbsString<A>, usize)],
    type_names_: &BTreeMap<AbsString<A>, Option<usize>, A>,
    alloc_: &A,
) -> Option<usize> {
    let full = symbol_.full_path.as_str();
    for (path, index) in type_paths_ {
        if full == path.as_str()
            || full
                .strip_prefix(path.as_str())
                .is_some_and(|rest| rest.starts_with("::"))
        {
            return Some(*index);
        }
    }
    // Some impl blocks live in a different module than their type definition, so
    // `Type::method` may not share the type's module prefix. Match a type-name
    // segment before the final function segment when the name is unambiguous.
    let segments: Vec<&str, A> = collect_in_(alloc_, full.split("::"));
    if segments.len() < 2 {
        return None;
    }
    for segment in &segments[..segments.len() - 1] {
        if let Some(Some(index)) = type_names_.get(*segment) {
            return Some(*index);
        }
    }
    None
}

/// 构建类型节点与聚合后的类型级边。
pub(super) fn build_graph_<A: AllocatorClone>(
    symbols_: &[SymbolSnapshot<A>],
    relations_: &[RelationHit<A>],
    alloc_: &A,
) -> (Vec<TypeNode_<A>, A>, Vec<EdgeData_<A>, A>, GraphStats_<A>) {
    let mut nodes: Vec<TypeNode_<A>, A> = Vec::new_in(A::clone(alloc_));
    let domain_abilities = domain_ability_counts_(symbols_, alloc_);
    for symbol in symbols_
        .iter()
        .filter(|symbol| is_type_kind_(symbol.id.kind))
    {
        let own_abilities = arch_tags_(symbol, ArchLabel::Ability, alloc_);
        let domain = arch_tag_(symbol, ArchLabel::Domain, alloc_);
        let sector_ability = choose_primary_ability_(
            &domain_abilities,
            domain.as_deref(),
            &own_abilities,
            alloc_,
        );
        nodes.push(TypeNode_ {
            full_path_: AbsString::from_str_in(
                symbol.full_path.as_str(),
                A::clone(alloc_),
            ),
            name_: AbsString::from_str_in(symbol.name.as_str(), A::clone(alloc_)),
            kind_: symbol.id.kind,
            external_: false,
            file_: AbsString::from_str_in(symbol.span.file.as_str(), A::clone(alloc_)),
            public_: matches!(symbol.visibility, Visibility::Public),
            layer_: arch_tag_(symbol, ArchLabel::Layer, alloc_),
            domain_: domain,
            ability_: own_abilities.first().cloned(),
            abilities_: own_abilities,
            sector_ability_: sector_ability,
            x_: 0.0,
            y_: 0.0,
        });
    }
    nodes.sort_by(|left, right| left.full_path_.cmp(&right.full_path_));
    let mut type_paths: Vec<(AbsString<A>, usize), A> =
        Vec::with_capacity_in(nodes.len(), A::clone(alloc_));
    for (index, node) in nodes.iter().enumerate() {
        type_paths.push((node.full_path_.clone(), index));
    }
    type_paths.sort_by(|left, right| {
        right
            .0
            .len()
            .cmp(&left.0.len())
            .then_with(|| left.0.cmp(&right.0))
    });
    let mut name_counts: BTreeMap<&str, usize, A> = map_in_(alloc_);
    for node in &nodes {
        *name_counts.entry(node.name_.as_str()).or_insert(0usize) += 1;
    }
    let mut type_names: BTreeMap<AbsString<A>, Option<usize>, A> =
        BTreeMap::new_in(A::clone(alloc_));
    for (index, node) in nodes.iter().enumerate() {
        type_names.insert(
            node.name_.clone(),
            if name_counts
                .get(node.name_.as_str())
                .copied()
                .unwrap_or(0usize)
                == 1
            {
                Some(index)
            } else {
                None
            },
        );
    }
    let mut edge_counts: BTreeMap<
        (usize, usize, RelationKind),
        (u64, AbsString<A>, u32),
        A,
    > = BTreeMap::new_in(A::clone(alloc_));
    let mut stats = GraphStats_ {
        total_symbols_: symbols_.len(),
        type_nodes_: nodes.len(),
        relations_fetched_: relations_.len(),
        ..GraphStats_::new_in_(A::clone(alloc_))
    };
    let mut external_nodes: BTreeMap<AbsString<A>, usize, A> =
        BTreeMap::new_in(A::clone(alloc_));
    let mut seen_external_hits: BTreeSet<(usize, usize, AbsString<A>, u64, u64), A> =
        BTreeSet::new_in(A::clone(alloc_));
    for hit in relations_ {
        let Some(src) = owner_of_(&hit.source, &type_paths, &type_names, alloc_) else {
            stats.skipped_source_owner_ += 1;
            *stats
                .source_skip_kinds_
                .entry(format_in_!(alloc_, "{:?}", hit.source.id.kind))
                .or_insert(0usize) += 1;
            continue;
        };
        let (dst, edge_kind) = match &hit.relation.target {
            RelationTarget::External(crate_name)
                if hit.relation.resolution == RelationResolution::External =>
            {
                let name = AbsString::from_str_in(crate_name.as_str(), A::clone(alloc_));
                let index = if let Some(&index) = external_nodes.get(name.as_str()) {
                    index
                } else {
                    let index = nodes.len();
                    nodes.push(TypeNode_ {
                        full_path_: name.clone(),
                        name_: name.clone(),
                        kind_: DeclKind::Module,
                        external_: true,
                        file_: AbsString::new_in(A::clone(alloc_)),
                        public_: false,
                        layer_: None,
                        domain_: None,
                        ability_: None,
                        abilities_: Vec::new_in(A::clone(alloc_)),
                        sector_ability_: None,
                        x_: 0.0,
                        y_: 0.0,
                    });
                    external_nodes.insert(name, index);
                    index
                };
                (index, RelationKind::ExternalDepends)
            }
            RelationTarget::External(_) => {
                stats.skipped_unresolved_target_ += 1;
                continue;
            }
            RelationTarget::Symbol(_) => {
                let Some(target) = hit.target.as_ref() else {
                    stats.skipped_unresolved_target_ += 1;
                    continue;
                };
                let Some(dst) = owner_of_(target, &type_paths, &type_names, alloc_) else {
                    stats.skipped_target_owner_ += 1;
                    *stats
                        .target_skip_kinds_
                        .entry(format_in_!(alloc_, "{:?}", target.id.kind))
                        .or_insert(0usize) += 1;
                    continue;
                };
                (dst, hit.relation.kind)
            }
        };
        if edge_kind == RelationKind::ExternalDepends {
            let key = (
                src,
                dst,
                AbsString::from_str_in(
                    hit.relation.span.file.as_str(),
                    A::clone(alloc_),
                ),
                hit.relation.span.range.start,
                hit.relation.span.range.end,
            );
            if !seen_external_hits.insert(key) {
                continue;
            }
        }
        if src == dst {
            stats.self_edges_ += 1;
        }
        let entry = edge_counts
            .entry((src, dst, edge_kind))
            .or_insert_with(|| {
                (0u64, AbsString::new_in(A::clone(alloc_)), 0u32)
            });
        if entry.0 == 0u64 {
            entry.1 = AbsString::from_str_in(
                hit.relation.span.file.as_str(),
                A::clone(alloc_),
            );
            entry.2 = hit.relation.span.start.line;
        }
        entry.0 += 1u64;
    }
    stats.external_nodes_ = external_nodes.len();
    let mut edges: Vec<EdgeData_<A>, A> = Vec::new_in(A::clone(alloc_));
    for ((src, dst, kind), (count, file, line)) in edge_counts {
        edges.push(EdgeData_ {
            src_: src,
            dst_: dst,
            kind_: kind,
            count_: count,
            sample_file_: file,
            sample_line_: line,
            sample_column_: 1u32,
        });
    }
    stats.edges_aggregated_ = edges.len();
    for edge in &edges {
        stats.mapped_relations_ += edge.count_;
        let src_layer = nodes[edge.src_].layer_.as_deref();
        let dst_layer = nodes[edge.dst_].layer_.as_deref();
        match (src_layer, dst_layer) {
            (Some(left), Some(right)) if left == right => stats.layer_internal_ += edge.count_,
            (Some(_), Some(_)) => stats.layer_cross_ += edge.count_,
            _ => stats.layer_unknown_ += edge.count_,
        }
        let src_domain = nodes[edge.src_].domain_.as_deref();
        let dst_domain = nodes[edge.dst_].domain_.as_deref();
        match (src_domain, dst_domain) {
            (Some(left), Some(right)) if left == right => stats.domain_internal_ += edge.count_,
            (Some(_), Some(_)) => stats.domain_cross_ += edge.count_,
            _ => stats.domain_unknown_ += edge.count_,
        }
    }
    (nodes, edges, stats)
}
