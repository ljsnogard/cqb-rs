//! cqb_graph 架构分析的标签一致性与漂移证据。

use core::alloc::AllocatorClone;
use std::collections::{BTreeMap, BTreeSet};

use abs_str::String as AbsString;

use crate::{
    alloc_util::vec_resized_in_,
    algorithms::induced_components_,
    contract::is_analysis_kind_,
    report::{EdgeEvidence_, LabelConflict_},
};

use super::{
    context::{GraphView_, collect_in_},
    prepare::Prepared_,
};

/// 收集 domain 与 ability 标签分组（稠密索引）。
fn collect_label_groups_<A: AllocatorClone>(
    view_: &GraphView_<A>,
) -> (
    BTreeMap<AbsString<A>, Vec<usize, A>, A>,
    BTreeMap<AbsString<A>, Vec<usize, A>, A>,
) {
    let nodes_ = view_.nodes_;
    let project_nodes = view_.project_nodes_.as_slice();
    let dense_count = view_.dense_count_();
    let mut domain_groups: BTreeMap<AbsString<A>, Vec<usize, A>, A> =
        BTreeMap::new_in(A::clone(&view_.alloc_));
    let mut ability_groups: BTreeMap<AbsString<A>, Vec<usize, A>, A> =
        BTreeMap::new_in(A::clone(&view_.alloc_));
    for dense in 0..dense_count {
        let node = &nodes_[project_nodes[dense]];
        if let Some(domain) = &node.domain_ {
            domain_groups
                .entry(domain.clone())
                .or_insert_with(|| Vec::new_in(A::clone(&view_.alloc_)))
                .push(dense);
        }
        if let Some(ability) = &node.ability_ {
            ability_groups
                .entry(ability.clone())
                .or_insert_with(|| Vec::new_in(A::clone(&view_.alloc_)))
                .push(dense);
        }
    }
    (domain_groups, ability_groups)
}

/// 簇内混合 domain 的标签冲突证据。
fn cluster_domain_conflicts_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    prepared_: &Prepared_<A>,
    conflicts_: &mut Vec<LabelConflict_<A>, A>,
) {
    let nodes_ = view_.nodes_;
    let edges_ = view_.edges_;
    let dense_of = view_.dense_of_.as_slice();
    let project_nodes = view_.project_nodes_.as_slice();
    let cluster_of = prepared_.cluster_of_.as_slice();
    let cluster_ids = &prepared_.cluster_ids_;
    for (cluster_index, cluster) in prepared_.clusters_.iter().enumerate() {
        if cluster.len() < 2usize {
            continue;
        }
        let mut domains: BTreeSet<AbsString<A>, A> =
            BTreeSet::new_in(A::clone(&view_.alloc_));
        for &member in cluster {
            if let Some(domain) = &nodes_[project_nodes[member]].domain_ {
                domains.insert(domain.clone());
            }
        }
        if domains.len() <= 1usize {
            continue;
        }
        let mut evidence: Vec<EdgeEvidence_<A>, A> =
            Vec::new_in(A::clone(&view_.alloc_));
        for edge in edges_ {
            if !is_analysis_kind_(edge.kind_) || evidence.len() >= 5usize {
                continue;
            }
            let Some(src) = dense_of.get(edge.src_).copied() else {
                continue;
            };
            let Some(dst) = dense_of.get(edge.dst_).copied() else {
                continue;
            };
            if src != usize::MAX
                && dst != usize::MAX
                && cluster_of[src] == cluster_index
                && cluster_of[dst] == cluster_index
                && nodes_[project_nodes[src]].domain_ != nodes_[project_nodes[dst]].domain_
            {
                evidence.push(view_.edge_evidence_(edge));
            }
        }
        conflicts_.push(view_.conflict_(
            "cluster_mixes_domains",
            format_in_!(
                &view_.alloc_,
                "簇 {} 混合了多个声明 domain",
                cluster_ids[cluster_index]
            ),
            collect_in_(
                &view_.alloc_,
                cluster.iter().map(|&member| view_.node_path_(member)),
            ),
            Vec::new_in(A::clone(&view_.alloc_)),
            collect_in_(&view_.alloc_, domains),
            collect_in_(&view_.alloc_, [cluster_ids[cluster_index].clone()]),
            evidence,
        ));
    }
}

/// 强连通分量跨层冲突，并记录层间冲突证据。
fn scc_layer_conflict_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    prepared_: &Prepared_<A>,
    scc_index: usize,
    scc: &[usize],
    layers: &BTreeSet<AbsString<A>, A>,
    conflicts_: &mut Vec<LabelConflict_<A>, A>,
    layer_evidence_: &mut BTreeMap<
        (AbsString<A>, AbsString<A>),
        Vec<EdgeEvidence_<A>, A>,
        A,
    >,
) {
    let nodes_ = view_.nodes_;
    let edges_ = view_.edges_;
    let dense_of = view_.dense_of_.as_slice();
    let project_nodes = view_.project_nodes_.as_slice();
    let scc_of = prepared_.scc_of_.as_slice();
    let scc_id = format_in_!(&view_.alloc_, "scc-{}", scc_index + 1usize);
    let mut evidence: Vec<EdgeEvidence_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for edge in edges_ {
        if !is_analysis_kind_(edge.kind_) || evidence.len() >= 5usize {
            continue;
        }
        let Some(src) = dense_of.get(edge.src_).copied() else {
            continue;
        };
        let Some(dst) = dense_of.get(edge.dst_).copied() else {
            continue;
        };
        if src != usize::MAX
            && dst != usize::MAX
            && scc_of[src] == scc_index
            && scc_of[dst] == scc_index
            && nodes_[project_nodes[src]].layer_ != nodes_[project_nodes[dst]].layer_
        {
            evidence.push(view_.edge_evidence_(edge));
        }
    }
    let layers_vec: Vec<AbsString<A>, A> =
        collect_in_(&view_.alloc_, layers.iter().cloned());
    for first in layers.iter() {
        for second in layers.iter() {
            if first != second {
                let entry = layer_evidence_
                    .entry((first.clone(), second.clone()))
                    .or_insert_with(|| Vec::new_in(A::clone(&view_.alloc_)));
                if entry.len() < 5usize {
                    for item in evidence.iter().take(5usize) {
                        entry.push(item.clone());
                    }
                }
            }
        }
    }
    conflicts_.push(view_.conflict_(
        "cycle_crosses_layers",
        format_in_!(&view_.alloc_, "强连通分量 {scc_id} 跨越多个 layer"),
        collect_in_(
            &view_.alloc_,
            scc.iter().map(|&member| view_.node_path_(member)),
        ),
        layers_vec,
        Vec::new_in(A::clone(&view_.alloc_)),
        collect_in_(&view_.alloc_, [scc_id]),
        evidence,
    ));
}

/// 强连通分量混合 domain 的标签冲突。
fn scc_domain_conflict_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    scc_index: usize,
    scc: &[usize],
    domains: &BTreeSet<AbsString<A>, A>,
    conflicts_: &mut Vec<LabelConflict_<A>, A>,
) {
    let scc_id = format_in_!(&view_.alloc_, "scc-{}", scc_index + 1usize);
    conflicts_.push(view_.conflict_(
        "cycle_mixes_domains",
        format_in_!(&view_.alloc_, "强连通分量 {scc_id} 混合了多个声明 domain"),
        collect_in_(
            &view_.alloc_,
            scc.iter().map(|&member| view_.node_path_(member)),
        ),
        Vec::new_in(A::clone(&view_.alloc_)),
        collect_in_(&view_.alloc_, domains.iter().cloned()),
        collect_in_(&view_.alloc_, [scc_id]),
        Vec::new_in(A::clone(&view_.alloc_)),
    ));
}

/// 强连通分量相关的标签冲突。
fn scc_conflicts_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    prepared_: &Prepared_<A>,
    conflicts_: &mut Vec<LabelConflict_<A>, A>,
    layer_evidence_: &mut BTreeMap<
        (AbsString<A>, AbsString<A>),
        Vec<EdgeEvidence_<A>, A>,
        A,
    >,
) {
    let nodes_ = view_.nodes_;
    let project_nodes = view_.project_nodes_.as_slice();
    for (scc_index, scc) in prepared_.sccs_.iter().enumerate() {
        if scc.len() < 2usize {
            continue;
        }
        let mut layers: BTreeSet<AbsString<A>, A> =
            BTreeSet::new_in(A::clone(&view_.alloc_));
        let mut domains: BTreeSet<AbsString<A>, A> =
            BTreeSet::new_in(A::clone(&view_.alloc_));
        for &member in scc {
            let node = &nodes_[project_nodes[member]];
            if let Some(layer) = &node.layer_ {
                layers.insert(layer.clone());
            }
            if let Some(domain) = &node.domain_ {
                domains.insert(domain.clone());
            }
        }
        if layers.len() > 1usize {
            scc_layer_conflict_(
                view_,
                prepared_,
                scc_index,
                scc,
                &layers,
                conflicts_,
                layer_evidence_,
            );
        }
        if domains.len() > 1usize {
            scc_domain_conflict_(view_, scc_index, scc, &domains, conflicts_);
        }
    }
}

/// domain 分组跨簇与不连通的冲突。
fn domain_group_conflicts_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    prepared_: &Prepared_<A>,
    domain_groups_: &BTreeMap<AbsString<A>, Vec<usize, A>, A>,
    conflicts_: &mut Vec<LabelConflict_<A>, A>,
) {
    let dense_count = view_.dense_count_();
    let undirected = prepared_.undirected_.as_slice();
    let cluster_of = prepared_.cluster_of_.as_slice();
    let cluster_ids = &prepared_.cluster_ids_;
    for (domain, members) in domain_groups_ {
        let mut clusters_for_domain: BTreeSet<AbsString<A>, A> =
            BTreeSet::new_in(A::clone(&view_.alloc_));
        for &member in members {
            clusters_for_domain.insert(cluster_ids[cluster_of[member]].clone());
        }
        if clusters_for_domain.len() > 1usize {
            conflicts_.push(view_.conflict_(
                "domain_split_across_clusters",
                format_in_!(
                    &view_.alloc_,
                    "domain {domain} 的成员分布在多个簇中"
                ),
                collect_in_(
                    &view_.alloc_,
                    members.iter().map(|&member| view_.node_path_(member)),
                ),
                Vec::new_in(A::clone(&view_.alloc_)),
                collect_in_(&view_.alloc_, [domain.clone()]),
                collect_in_(&view_.alloc_, clusters_for_domain),
                Vec::new_in(A::clone(&view_.alloc_)),
            ));
        }
        if members.len() < 2usize {
            continue;
        }
        let mut flags: Vec<bool, A> =
            vec_resized_in_(&view_.alloc_, dense_count, false);
        for &member in members {
            flags[member] = true;
        }
        let components =
            induced_components_(members, undirected, &flags, &view_.alloc_);
        if components.len() > 1usize {
            conflicts_.push(view_.conflict_(
                "domain_disconnected",
                format_in_!(
                    &view_.alloc_,
                    "domain {domain} 的成员在关系图中不连通"
                ),
                collect_in_(
                    &view_.alloc_,
                    members.iter().map(|&member| view_.node_path_(member)),
                ),
                Vec::new_in(A::clone(&view_.alloc_)),
                collect_in_(&view_.alloc_, [domain.clone()]),
                collect_in_(
                    &view_.alloc_,
                    components
                        .iter()
                        .map(|component| component_label_(component, view_)),
                ),
                Vec::new_in(A::clone(&view_.alloc_)),
            ));
        }
    }
}

/// 把连通分量格式化为 `component(...)` 文本。
fn component_label_<A: AllocatorClone>(
    component_: &[usize],
    view_: &GraphView_<A>,
) -> AbsString<A> {
    let mut out = AbsString::new_in(A::clone(&view_.alloc_));
    out.push_str("component(");
    for (index, &member) in component_.iter().enumerate() {
        if index > 0usize {
            out.push(',');
        }
        let path = view_.node_path_(member);
        out.push_str(path.as_str());
    }
    out.push(')');
    out
}

/// ability 分组不连通的冲突。
fn ability_group_conflicts_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    prepared_: &Prepared_<A>,
    ability_groups_: &BTreeMap<AbsString<A>, Vec<usize, A>, A>,
    conflicts_: &mut Vec<LabelConflict_<A>, A>,
) {
    let dense_count = view_.dense_count_();
    let undirected = prepared_.undirected_.as_slice();
    for (ability, members) in ability_groups_ {
        if members.len() < 2usize {
            continue;
        }
        let mut flags: Vec<bool, A> =
            vec_resized_in_(&view_.alloc_, dense_count, false);
        for &member in members {
            flags[member] = true;
        }
        let components =
            induced_components_(members, undirected, &flags, &view_.alloc_);
        if components.len() > 1usize {
            conflicts_.push(view_.conflict_(
                "ability_disconnected",
                format_in_!(
                    &view_.alloc_,
                    "ability {ability} 的成员在关系图中不连通"
                ),
                collect_in_(
                    &view_.alloc_,
                    members.iter().map(|&member| view_.node_path_(member)),
                ),
                Vec::new_in(A::clone(&view_.alloc_)),
                Vec::new_in(A::clone(&view_.alloc_)),
                collect_in_(
                    &view_.alloc_,
                    components
                        .iter()
                        .map(|component| component_label_(component, view_)),
                ),
                Vec::new_in(A::clone(&view_.alloc_)),
            ));
        }
    }
}

/// 把层间强连通证据补充为 layer_direction_conflict。
fn append_layer_direction_conflicts_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    layer_evidence_: &BTreeMap<
        (AbsString<A>, AbsString<A>),
        Vec<EdgeEvidence_<A>, A>,
        A,
    >,
    conflicts_: &mut Vec<LabelConflict_<A>, A>,
) {
    for ((layer_from, layer_to), evidence) in layer_evidence_ {
        if !conflicts_.iter().any(|conflict| {
            conflict.kind_.as_str() == "layer_direction_conflict"
                && conflict.layers_.first().map(|layer| layer.as_str())
                    == Some(layer_from.as_str())
                && conflict.layers_.get(1usize).map(|layer| layer.as_str())
                    == Some(layer_to.as_str())
        }) {
            conflicts_.push(view_.conflict_(
                "layer_direction_conflict",
                format_in_!(
                    &view_.alloc_,
                    "层 {} 与 {} 在强连通分量中互相依赖",
                    layer_from,
                    layer_to
                ),
                Vec::new_in(A::clone(&view_.alloc_)),
                collect_in_(
                    &view_.alloc_,
                    [layer_from.clone(), layer_to.clone()],
                ),
                Vec::new_in(A::clone(&view_.alloc_)),
                Vec::new_in(A::clone(&view_.alloc_)),
                evidence.clone(),
            ));
        }
    }
}

/// 生成簇/层/domain/ability 的只读标签冲突证据。
pub(super) fn build_label_conflicts_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    prepared_: &Prepared_<A>,
    mut layer_direction_conflicts: Vec<LabelConflict_<A>, A>,
) -> Vec<LabelConflict_<A>, A> {
    let (domain_groups, ability_groups) = collect_label_groups_(view_);
    let mut label_conflicts: Vec<LabelConflict_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    let mut layer_conflict_evidence: BTreeMap<
        (AbsString<A>, AbsString<A>),
        Vec<EdgeEvidence_<A>, A>,
        A,
    > = BTreeMap::new_in(A::clone(&view_.alloc_));
    cluster_domain_conflicts_(view_, prepared_, &mut label_conflicts);
    scc_conflicts_(
        view_,
        prepared_,
        &mut label_conflicts,
        &mut layer_conflict_evidence,
    );
    domain_group_conflicts_(view_, prepared_, &domain_groups, &mut label_conflicts);
    ability_group_conflicts_(view_, prepared_, &ability_groups, &mut label_conflicts);
    append_layer_direction_conflicts_(
        view_,
        &layer_conflict_evidence,
        &mut layer_direction_conflicts,
    );
    label_conflicts.extend(layer_direction_conflicts);
    label_conflicts
}
