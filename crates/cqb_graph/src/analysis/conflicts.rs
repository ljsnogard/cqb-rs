//! cqb_graph 架构分析的标签一致性与漂移证据。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::{
    algorithms::{conflict_value_, edge_evidence_, induced_components_},
    contract::is_analysis_kind_,
};

use super::{context::GraphView_, prepare::Prepared_};

/// 生成簇/层/domain/ability 的只读标签冲突证据。
pub(super) fn build_label_conflicts_(
    view_: &GraphView_,
    prepared_: &Prepared_,
    mut layer_direction_conflicts: Vec<Value>,
) -> Vec<Value> {
    let nodes_ = view_.nodes_;
    let edges_ = view_.edges_;
    let dense_of = view_.dense_of_.as_slice();
    let dense_count = view_.dense_count_();
    let project_nodes = view_.project_nodes_.as_slice();
    let node_path = |dense: usize| view_.node_path_(dense);
    let undirected = prepared_.undirected_.as_slice();
    let clusters = &prepared_.clusters_;
    let sccs = &prepared_.sccs_;
    let cluster_of = prepared_.cluster_of_.as_slice();
    let cluster_ids = &prepared_.cluster_ids_;
    let scc_of = prepared_.scc_of_.as_slice();
    // 标签一致性证据（只读标签，不覆盖人工标签）。
    let mut label_conflicts: Vec<Value> = Vec::new();
    let mut domain_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut layer_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut ability_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for dense in 0..dense_count {
        let node = &nodes_[project_nodes[dense]];
        if let Some(domain) = &node.domain_ {
            domain_groups.entry(domain.clone()).or_default().push(dense);
        }
        if let Some(layer) = &node.layer_ {
            layer_groups.entry(layer.clone()).or_default().push(dense);
        }
        if let Some(ability) = &node.ability_ {
            ability_groups.entry(ability.clone()).or_default().push(dense);
        }
    }
    for (cluster_index, cluster) in clusters.iter().enumerate() {
        if cluster.len() < 2usize {
            continue;
        }
        let mut domains = BTreeSet::new();
        for &member in cluster {
            if let Some(domain) = &nodes_[project_nodes[member]].domain_ {
                domains.insert(domain.clone());
            }
        }
        if domains.len() > 1usize {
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
            label_conflicts.push(conflict_value_(
                "cluster_mixes_domains",
                format!(
                    "簇 {} 混合了多个声明 domain",
                    cluster_ids[cluster_index]
                ),
                cluster.iter().map(|&member| node_path(member)).collect(),
                Vec::new(),
                domains.into_iter().collect(),
                vec![cluster_ids[cluster_index].clone()],
                evidence,
            ));
        }
    }
    let mut layer_conflict_evidence: BTreeMap<(String, String), Vec<Value>> = BTreeMap::new();
    for (scc_index, scc) in sccs.iter().enumerate() {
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
                        let entry = layer_conflict_evidence
                            .entry((first.clone(), second.clone()))
                            .or_default();
                        if entry.len() < 5usize {
                            entry.extend(evidence.iter().take(5usize).cloned());
                        }
                    }
                }
            }
            label_conflicts.push(conflict_value_(
                "cycle_crosses_layers",
                format!("强连通分量 {scc_id} 跨越多个 layer"),
                scc.iter().map(|&member| node_path(member)).collect(),
                layers_vec,
                Vec::new(),
                vec![scc_id],
                evidence,
            ));
        }
        if domains.len() > 1usize {
            let scc_id = format!("scc-{}", scc_index + 1usize);
            label_conflicts.push(conflict_value_(
                "cycle_mixes_domains",
                format!("强连通分量 {scc_id} 混合了多个声明 domain"),
                scc.iter().map(|&member| node_path(member)).collect(),
                Vec::new(),
                domains.into_iter().collect(),
                vec![scc_id],
                Vec::new(),
            ));
        }
    }
    for (domain, members) in &domain_groups {
        let clusters_for_domain: BTreeSet<String> = members
            .iter()
            .map(|&member| cluster_ids[cluster_of[member]].clone())
            .collect();
        if clusters_for_domain.len() > 1usize {
            label_conflicts.push(conflict_value_(
                "domain_split_across_clusters",
                format!("domain {domain} 的成员分布在多个簇中"),
                members.iter().map(|&member| node_path(member)).collect(),
                Vec::new(),
                vec![domain.clone()],
                clusters_for_domain.into_iter().collect(),
                Vec::new(),
            ));
        }
        if members.len() >= 2usize {
            let mut flags = vec![false; dense_count];
            for &member in members {
                flags[member] = true;
            }
            let components = induced_components_(members, &undirected, &flags);
            if components.len() > 1usize {
                label_conflicts.push(conflict_value_(
                    "domain_disconnected",
                    format!("domain {domain} 的成员在关系图中不连通"),
                    members.iter().map(|&member| node_path(member)).collect(),
                    Vec::new(),
                    vec![domain.clone()],
                    components
                        .iter()
                        .map(|component| {
                            format!(
                                "component({})",
                                component
                                    .iter()
                                    .map(|&member| node_path(member))
                                    .collect::<Vec<_>>()
                                    .join(",")
                            )
                        })
                        .collect(),
                    Vec::new(),
                ));
            }
        }
    }
    for (ability, members) in &ability_groups {
        if members.len() < 2usize {
            continue;
        }
        let mut flags = vec![false; dense_count];
        for &member in members {
            flags[member] = true;
        }
        let components = induced_components_(members, &undirected, &flags);
        if components.len() > 1usize {
            label_conflicts.push(conflict_value_(
                "ability_disconnected",
                format!("ability {ability} 的成员在关系图中不连通"),
                members.iter().map(|&member| node_path(member)).collect(),
                Vec::new(),
                Vec::new(),
                components
                    .iter()
                    .map(|component| {
                        format!(
                            "component({})",
                            component
                                .iter()
                                .map(|&member| node_path(member))
                                .collect::<Vec<_>>()
                                .join(",")
                        )
                    })
                    .collect(),
                Vec::new(),
            ));
        }
    }
    for (layer_from, layer_to) in layer_conflict_evidence.keys() {
        let evidence = layer_conflict_evidence
            .get(&(layer_from.clone(), layer_to.clone()))
            .cloned()
            .unwrap_or_default();
        if !layer_direction_conflicts.iter().any(|conflict| {
            conflict["kind"].as_str() == Some("layer_direction_conflict")
                && conflict["layers"][0].as_str() == Some(layer_from.as_str())
                && conflict["layers"][1].as_str() == Some(layer_to.as_str())
        }) {
            layer_direction_conflicts.push(conflict_value_(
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
    label_conflicts.extend(layer_direction_conflicts);
    label_conflicts
}
