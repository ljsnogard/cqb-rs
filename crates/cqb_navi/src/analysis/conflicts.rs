//! cqb_graph 架构分析的标签一致性与漂移证据。

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    algorithms::{conflict_value_, edge_evidence_, induced_components_},
    contract::is_analysis_kind_,
    report::{EdgeEvidence_, LabelConflict_},
};

use super::{context::GraphView_, prepare::Prepared_};

/// 收集 domain 与 ability 标签分组（稠密索引）。
fn collect_label_groups_(
    view_: &GraphView_,
) -> (BTreeMap<String, Vec<usize>>, BTreeMap<String, Vec<usize>>) {
    let nodes_ = view_.nodes_;
    let project_nodes = view_.project_nodes_.as_slice();
    let dense_count = view_.dense_count_();
    let mut domain_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut ability_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for dense in 0..dense_count {
        let node = &nodes_[project_nodes[dense]];
        if let Some(domain) = &node.domain_ {
            domain_groups.entry(domain.clone()).or_default().push(dense);
        }
        if let Some(ability) = &node.ability_ {
            ability_groups.entry(ability.clone()).or_default().push(dense);
        }
    }
    (domain_groups, ability_groups)
}

/// 簇内混合 domain 的标签冲突证据。
fn cluster_domain_conflicts_(
    view_: &GraphView_,
    prepared_: &Prepared_,
    conflicts_: &mut Vec<LabelConflict_>,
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
        let mut domains = BTreeSet::new();
        for &member in cluster {
            if let Some(domain) = &nodes_[project_nodes[member]].domain_ {
                domains.insert(domain.clone());
            }
        }
        if domains.len() <= 1usize {
            continue;
        }
        let mut evidence = Vec::new();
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
                evidence.push(edge_evidence_(edge, nodes_));
            }
        }
        conflicts_.push(conflict_value_(
            "cluster_mixes_domains",
            format!("簇 {} 混合了多个声明 domain", cluster_ids[cluster_index]),
            cluster.iter().map(|&member| view_.node_path_(member)).collect(),
            Vec::new(),
            domains.into_iter().collect(),
            vec![cluster_ids[cluster_index].clone()],
            evidence,
        ));
    }
}

/// 强连通分量跨层冲突，并记录层间冲突证据。
fn scc_layer_conflict_(
    view_: &GraphView_,
    prepared_: &Prepared_,
    scc_index: usize,
    scc: &[usize],
    layers: &BTreeSet<String>,
    conflicts_: &mut Vec<LabelConflict_>,
    layer_evidence_: &mut BTreeMap<(String, String), Vec<EdgeEvidence_>>,
) {
    let nodes_ = view_.nodes_;
    let edges_ = view_.edges_;
    let dense_of = view_.dense_of_.as_slice();
    let project_nodes = view_.project_nodes_.as_slice();
    let scc_of = prepared_.scc_of_.as_slice();
    let scc_id = format!("scc-{}", scc_index + 1usize);
    let mut evidence = Vec::new();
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
            evidence.push(edge_evidence_(edge, nodes_));
        }
    }
    let layers_vec: Vec<String> = layers.iter().cloned().collect();
    for first in layers.iter() {
        for second in layers.iter() {
            if first != second {
                let entry = layer_evidence_
                    .entry((first.clone(), second.clone()))
                    .or_default();
                if entry.len() < 5usize {
                    entry.extend(evidence.iter().take(5usize).cloned());
                }
            }
        }
    }
    conflicts_.push(conflict_value_(
        "cycle_crosses_layers",
        format!("强连通分量 {scc_id} 跨越多个 layer"),
        scc.iter().map(|&member| view_.node_path_(member)).collect(),
        layers_vec,
        Vec::new(),
        vec![scc_id],
        evidence,
    ));
}

/// 强连通分量混合 domain 的标签冲突。
fn scc_domain_conflict_(
    view_: &GraphView_,
    scc_index: usize,
    scc: &[usize],
    domains: &BTreeSet<String>,
    conflicts_: &mut Vec<LabelConflict_>,
) {
    let scc_id = format!("scc-{}", scc_index + 1usize);
    conflicts_.push(conflict_value_(
        "cycle_mixes_domains",
        format!("强连通分量 {scc_id} 混合了多个声明 domain"),
        scc.iter().map(|&member| view_.node_path_(member)).collect(),
        Vec::new(),
        domains.iter().cloned().collect(),
        vec![scc_id],
        Vec::new(),
    ));
}

/// 强连通分量相关的标签冲突。
fn scc_conflicts_(
    view_: &GraphView_,
    prepared_: &Prepared_,
    conflicts_: &mut Vec<LabelConflict_>,
    layer_evidence_: &mut BTreeMap<(String, String), Vec<EdgeEvidence_>>,
) {
    let nodes_ = view_.nodes_;
    let project_nodes = view_.project_nodes_.as_slice();
    for (scc_index, scc) in prepared_.sccs_.iter().enumerate() {
        if scc.len() < 2usize {
            continue;
        }
        let mut layers = BTreeSet::new();
        let mut domains = BTreeSet::new();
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
fn domain_group_conflicts_(
    view_: &GraphView_,
    prepared_: &Prepared_,
    domain_groups_: &BTreeMap<String, Vec<usize>>,
    conflicts_: &mut Vec<LabelConflict_>,
) {
    let dense_count = view_.dense_count_();
    let undirected = prepared_.undirected_.as_slice();
    let cluster_of = prepared_.cluster_of_.as_slice();
    let cluster_ids = &prepared_.cluster_ids_;
    for (domain, members) in domain_groups_ {
        let clusters_for_domain: BTreeSet<String> = members
            .iter()
            .map(|&member| cluster_ids[cluster_of[member]].clone())
            .collect();
        if clusters_for_domain.len() > 1usize {
            conflicts_.push(conflict_value_(
                "domain_split_across_clusters",
                format!("domain {domain} 的成员分布在多个簇中"),
                members
                    .iter()
                    .map(|&member| view_.node_path_(member))
                    .collect(),
                Vec::new(),
                vec![domain.clone()],
                clusters_for_domain.into_iter().collect(),
                Vec::new(),
            ));
        }
        if members.len() < 2usize {
            continue;
        }
        let mut flags = vec![false; dense_count];
        for &member in members {
            flags[member] = true;
        }
        let components = induced_components_(members, undirected, &flags);
        if components.len() > 1usize {
            conflicts_.push(conflict_value_(
                "domain_disconnected",
                format!("domain {domain} 的成员在关系图中不连通"),
                members
                    .iter()
                    .map(|&member| view_.node_path_(member))
                    .collect(),
                Vec::new(),
                vec![domain.clone()],
                components
                    .iter()
                    .map(|component| component_label_(component, view_))
                    .collect(),
                Vec::new(),
            ));
        }
    }
}

/// 把连通分量格式化为 `component(...)` 文本。
fn component_label_(component_: &[usize], view_: &GraphView_) -> String {
    format!(
        "component({})",
        component_
            .iter()
            .map(|&member| view_.node_path_(member))
            .collect::<Vec<_>>()
            .join(",")
    )
}

/// ability 分组不连通的冲突。
fn ability_group_conflicts_(
    view_: &GraphView_,
    prepared_: &Prepared_,
    ability_groups_: &BTreeMap<String, Vec<usize>>,
    conflicts_: &mut Vec<LabelConflict_>,
) {
    let dense_count = view_.dense_count_();
    let undirected = prepared_.undirected_.as_slice();
    for (ability, members) in ability_groups_ {
        if members.len() < 2usize {
            continue;
        }
        let mut flags = vec![false; dense_count];
        for &member in members {
            flags[member] = true;
        }
        let components = induced_components_(members, undirected, &flags);
        if components.len() > 1usize {
            conflicts_.push(conflict_value_(
                "ability_disconnected",
                format!("ability {ability} 的成员在关系图中不连通"),
                members
                    .iter()
                    .map(|&member| view_.node_path_(member))
                    .collect(),
                Vec::new(),
                Vec::new(),
                components
                    .iter()
                    .map(|component| component_label_(component, view_))
                    .collect(),
                Vec::new(),
            ));
        }
    }
}

/// 把层间强连通证据补充为 layer_direction_conflict。
fn append_layer_direction_conflicts_(
    layer_evidence_: &BTreeMap<(String, String), Vec<EdgeEvidence_>>,
    conflicts_: &mut Vec<LabelConflict_>,
) {
    for (layer_from, layer_to) in layer_evidence_.keys() {
        let evidence = layer_evidence_
            .get(&(layer_from.clone(), layer_to.clone()))
            .cloned()
            .unwrap_or_default();
        if !conflicts_.iter().any(|conflict| {
            conflict.kind_ == "layer_direction_conflict"
                && conflict.layers_.first().map(String::as_str) == Some(layer_from.as_str())
                && conflict.layers_.get(1usize).map(String::as_str) == Some(layer_to.as_str())
        }) {
            conflicts_.push(conflict_value_(
                "layer_direction_conflict",
                format!(
                    "层 {} 与 {} 在强连通分量中互相依赖",
                    layer_from, layer_to
                ),
                Vec::new(),
                vec![layer_from.clone(), layer_to.clone()],
                Vec::new(),
                Vec::new(),
                evidence,
            ));
        }
    }
}

/// 生成簇/层/domain/ability 的只读标签冲突证据。
pub(super) fn build_label_conflicts_(
    view_: &GraphView_,
    prepared_: &Prepared_,
    mut layer_direction_conflicts: Vec<LabelConflict_>,
) -> Vec<LabelConflict_> {
    let (domain_groups, ability_groups) = collect_label_groups_(view_);
    let mut label_conflicts: Vec<LabelConflict_> = Vec::new();
    let mut layer_conflict_evidence: BTreeMap<(String, String), Vec<EdgeEvidence_>> = BTreeMap::new();
    cluster_domain_conflicts_(view_, prepared_, &mut label_conflicts);
    scc_conflicts_(
        view_,
        prepared_,
        &mut label_conflicts,
        &mut layer_conflict_evidence,
    );
    domain_group_conflicts_(view_, prepared_, &domain_groups, &mut label_conflicts);
    ability_group_conflicts_(view_, prepared_, &ability_groups, &mut label_conflicts);
    append_layer_direction_conflicts_(&layer_conflict_evidence, &mut layer_direction_conflicts);
    label_conflicts.extend(layer_direction_conflicts);
    label_conflicts
}
