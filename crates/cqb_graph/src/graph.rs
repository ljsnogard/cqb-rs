//! cqb_graph 的类型节点模型与符号/关系投影。

use std::{
    alloc::Global,
    collections::{BTreeMap, HashMap, HashSet},
};

use cqb_core::{
    indexing::{
        DeclKind, RelationHit, RelationKind, RelationResolution, RelationTarget, SymbolSnapshot,
        TagKind, Visibility,
    },
    labels::{ArchLabel, MetaLabel},
};

/// 一个类型节点。
///
/// @ability analyze
/// @domain symbol
/// @layer analysis_layer
pub(super) struct TypeNode_ {
    pub(super) full_path_: String,
    pub(super) name_: String,
    pub(super) kind_: DeclKind,
    pub(super) external_: bool,
    pub(super) file_: String,
    pub(super) public_: bool,
    pub(super) layer_: Option<String>,
    pub(super) domain_: Option<String>,
    pub(super) ability_: Option<String>,
    pub(super) abilities_: Vec<String>,
    pub(super) sector_ability_: Option<String>,
    pub(super) x_: f64,
    pub(super) y_: f64,
}

/// 一条聚合后的类型级有向边。
///
/// @ability analyze
/// @domain relation
/// @layer analysis_layer
pub(super) struct EdgeData_ {
    pub(super) src_: usize,
    pub(super) dst_: usize,
    pub(super) kind_: RelationKind,
    pub(super) count_: u64,
    pub(super) sample_file_: String,
    pub(super) sample_line_: u32,
    pub(super) sample_column_: u32,
}

/// 关系抓取与投影统计。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Default)]
pub(super) struct GraphStats_ {
    pub(super) total_symbols_: usize,
    pub(super) type_nodes_: usize,
    pub(super) external_nodes_: usize,
    pub(super) relations_fetched_: usize,
    pub(super) edges_aggregated_: usize,
    pub(super) skipped_unresolved_target_: usize,
    pub(super) skipped_source_owner_: usize,
    pub(super) skipped_target_owner_: usize,
    pub(super) self_edges_: usize,
    pub(super) components_: usize,
    pub(super) isolated_nodes_: usize,
    pub(super) layout_root_: bool,
    pub(super) max_depth_: usize,
    pub(super) mapped_relations_: u64,
    pub(super) source_skip_kinds_: BTreeMap<String, usize>,
    pub(super) target_skip_kinds_: BTreeMap<String, usize>,
    pub(super) layer_internal_: u64,
    pub(super) layer_cross_: u64,
    pub(super) layer_unknown_: u64,
    pub(super) domain_internal_: u64,
    pub(super) domain_cross_: u64,
    pub(super) domain_unknown_: u64,
}

/// 判断声明种类是否作为图中类型节点。
pub(super) fn is_type_kind_(kind_: DeclKind) -> bool {
    matches!(
        kind_,
        DeclKind::Struct | DeclKind::Enum | DeclKind::Union | DeclKind::Trait | DeclKind::TypeAlias
    )
}

/// 读取符号上的第一个 ArchLabel 用户标签值。
pub(super) fn arch_tag_(symbol_: &SymbolSnapshot<Global>, label_: ArchLabel) -> Option<String> {
    symbol_.tags.iter().find_map(|tag| {
        if tag.kind == TagKind::User
            && matches!(tag.meta, MetaLabel::Arch(value) if value == label_)
        {
            tag.label.as_ref().map(|value| value.as_str().to_string())
        } else {
            None
        }
    })
}

/// 提取一个标签类别的全部取值（支持 `@ability report, indexing` 这种多值标签）。
pub(super) fn arch_tags_(symbol_: &SymbolSnapshot<Global>, label_: ArchLabel) -> Vec<String> {
    symbol_
        .tags
        .iter()
        .filter_map(|tag| {
            if tag.kind == TagKind::User
                && matches!(tag.meta, MetaLabel::Arch(value) if value == label_)
            {
                tag.label.as_ref().map(|value| value.as_str().to_string())
            } else {
                None
            }
        })
        .collect()
}

/// 统计每个 domain 中类型与函数的能力标签出现次数。
pub(super) fn domain_ability_counts_(
    symbols_: &[SymbolSnapshot<Global>],
) -> BTreeMap<String, BTreeMap<String, usize>> {
    let mut counts: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for symbol in symbols_ {
        if !(is_type_kind_(symbol.id.kind) || symbol.id.kind == DeclKind::Function) {
            continue;
        }
        let domains = arch_tags_(symbol, ArchLabel::Domain);
        let abilities = arch_tags_(symbol, ArchLabel::Ability);
        if domains.is_empty() || abilities.is_empty() {
            continue;
        }
        for domain in domains {
            let entry = counts.entry(domain).or_default();
            for ability in &abilities {
                *entry.entry(ability.clone()).or_insert(0usize) += 1usize;
            }
        }
    }
    counts
}

/// 按“所在 domain 的类型/函数中出现次数最多的 ability”选择主 ability；
/// 并列时优先类型自身的标签顺序，否则按 ability 名称稳定排序。
pub(super) fn choose_primary_ability_(
    counts_: &BTreeMap<String, BTreeMap<String, usize>>,
    domain_: Option<&str>,
    own_: &[String],
) -> Option<String> {
    if let Some(domain) = domain_
        && let Some(abilities) = counts_.get(domain)
        && !abilities.is_empty()
    {
        let max = abilities.values().copied().max().unwrap_or(0usize);
        let mut best: Vec<&String> = abilities
            .iter()
            .filter(|(_, count)| **count == max)
            .map(|(ability, _)| ability)
            .collect();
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
pub(super) fn owner_of_(
    symbol_: &SymbolSnapshot<Global>,
    type_paths_: &[(String, usize)],
    type_names_: &HashMap<String, Option<usize>>,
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
    let segments: Vec<&str> = full.split("::").collect();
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
pub(super) fn build_graph_(
    symbols_: &[SymbolSnapshot<Global>],
    relations_: &[RelationHit<Global>],
) -> (Vec<TypeNode_>, Vec<EdgeData_>, GraphStats_) {
    let mut nodes = Vec::new();
    let domain_abilities = domain_ability_counts_(symbols_);
    for symbol in symbols_
        .iter()
        .filter(|symbol| is_type_kind_(symbol.id.kind))
    {
        let own_abilities = arch_tags_(symbol, ArchLabel::Ability);
        let domain = arch_tag_(symbol, ArchLabel::Domain);
        let sector_ability =
            choose_primary_ability_(&domain_abilities, domain.as_deref(), &own_abilities);
        nodes.push(TypeNode_ {
            full_path_: symbol.full_path.as_str().to_string(),
            name_: symbol.name.as_str().to_string(),
            kind_: symbol.id.kind,
            external_: false,
            file_: symbol.span.file.as_str().to_string(),
            public_: matches!(symbol.visibility, Visibility::Public),
            layer_: arch_tag_(symbol, ArchLabel::Layer),
            domain_: domain,
            ability_: own_abilities.first().cloned(),
            abilities_: own_abilities,
            sector_ability_: sector_ability,
            x_: 0.0,
            y_: 0.0,
        });
    }
    nodes.sort_by(|left, right| left.full_path_.cmp(&right.full_path_));
    let mut type_paths: Vec<(String, usize)> = nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.full_path_.clone(), index))
        .collect();
    type_paths.sort_by(|left, right| {
        right
            .0
            .len()
            .cmp(&left.0.len())
            .then_with(|| left.0.cmp(&right.0))
    });
    let mut name_counts: HashMap<&str, usize> = HashMap::new();
    for node in &nodes {
        *name_counts.entry(node.name_.as_str()).or_insert(0usize) += 1;
    }
    let mut type_names: HashMap<String, Option<usize>> = HashMap::new();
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
    let mut edge_counts: BTreeMap<(usize, usize, RelationKind), (u64, String, u32)> =
        BTreeMap::new();
    let mut stats = GraphStats_ {
        total_symbols_: symbols_.len(),
        type_nodes_: nodes.len(),
        relations_fetched_: relations_.len(),
        ..GraphStats_::default()
    };
    let mut external_nodes: BTreeMap<String, usize> = BTreeMap::new();
    let mut seen_external_hits: HashSet<(usize, usize, String, u64, u64)> = HashSet::new();
    for hit in relations_ {
        let Some(src) = owner_of_(&hit.source, &type_paths, &type_names) else {
            stats.skipped_source_owner_ += 1;
            *stats
                .source_skip_kinds_
                .entry(format!("{:?}", hit.source.id.kind))
                .or_insert(0usize) += 1;
            continue;
        };
        let (dst, edge_kind) = match &hit.relation.target {
            RelationTarget::External(crate_name)
                if hit.relation.resolution == RelationResolution::External =>
            {
                let name = crate_name.as_str().to_string();
                let index = if let Some(&index) = external_nodes.get(&name) {
                    index
                } else {
                    let index = nodes.len();
                    nodes.push(TypeNode_ {
                        full_path_: name.clone(),
                        name_: name.clone(),
                        kind_: DeclKind::Module,
                        external_: true,
                        file_: String::new(),
                        public_: false,
                        layer_: None,
                        domain_: None,
                        ability_: None,
                        abilities_: Vec::new(),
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
                let Some(dst) = owner_of_(target, &type_paths, &type_names) else {
                    stats.skipped_target_owner_ += 1;
                    *stats
                        .target_skip_kinds_
                        .entry(format!("{:?}", target.id.kind))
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
                hit.relation.span.file.as_str().to_string(),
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
            .or_insert_with(|| (0u64, String::new(), 0u32));
        if entry.0 == 0u64 {
            entry.1 = hit.relation.span.file.as_str().to_string();
            entry.2 = hit.relation.span.start.line;
        }
        entry.0 += 1u64;
    }
    stats.external_nodes_ = external_nodes.len();
    let edges: Vec<EdgeData_> = edge_counts
        .into_iter()
        .map(|((src, dst, kind), (count, file, line))| EdgeData_ {
            src_: src,
            dst_: dst,
            kind_: kind,
            count_: count,
            sample_file_: file,
            sample_line_: line,
            sample_column_: 1u32,
        })
        .collect();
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
