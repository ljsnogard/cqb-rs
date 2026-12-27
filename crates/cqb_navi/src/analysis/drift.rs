//! cqb_graph 架构分析的标签漂移与只读建议。

use std::collections::BTreeMap;

use crate::report::{ClusterDrift_, NeighborItem_, SuggestedDomain_};

use super::{context::GraphView_, prepare::Prepared_};

/// 生成簇/层漂移与未标注类型的 domain 建议。
pub(super) fn build_cluster_drift_(
    view_: &GraphView_,
    prepared_: &Prepared_,
) -> (Vec<ClusterDrift_>, Vec<SuggestedDomain_>) {
    let nodes_ = view_.nodes_;
    let dense_count = view_.dense_count_();
    let project_nodes = view_.project_nodes_.as_slice();
    let node_path = |dense: usize| view_.node_path_(dense);
    let weighted_adj = prepared_.weighted_adj_.as_slice();
    let clusters = &prepared_.clusters_;
    let cluster_of = prepared_.cluster_of_.as_slice();
    let cluster_ids = &prepared_.cluster_ids_;
    // 标签漂移与只读建议。
    let mut cluster_domain_counts: Vec<BTreeMap<String, usize>> =
        vec![BTreeMap::new(); clusters.len()];
    let mut cluster_layer_counts: Vec<BTreeMap<String, usize>> =
        vec![BTreeMap::new(); clusters.len()];
    for dense in 0..dense_count {
        let node = &nodes_[project_nodes[dense]];
        if let Some(domain) = &node.domain_ {
            *cluster_domain_counts[cluster_of[dense]]
                .entry(domain.clone())
                .or_insert(0usize) += 1usize;
        }
        if let Some(layer) = &node.layer_ {
            *cluster_layer_counts[cluster_of[dense]]
                .entry(layer.clone())
                .or_insert(0usize) += 1usize;
        }
    }
    let majority_domain: Vec<Option<String>> = cluster_domain_counts
        .iter()
        .map(|counts| {
            counts
                .iter()
                .max_by(|left, right| {
                    left.1
                        .cmp(right.1)
                        .then_with(|| right.0.cmp(left.0))
                })
                .map(|(domain, _)| domain.clone())
        })
        .collect();
    let majority_layer: Vec<Option<String>> = cluster_layer_counts
        .iter()
        .map(|counts| {
            counts
                .iter()
                .max_by(|left, right| {
                    left.1
                        .cmp(right.1)
                        .then_with(|| right.0.cmp(left.0))
                })
                .map(|(layer, _)| layer.clone())
        })
        .collect();
    let mut cluster_drift = Vec::new();
    let mut suggested_domain = Vec::new();
    for dense in 0..dense_count {
        let node = &nodes_[project_nodes[dense]];
        let own_cluster = cluster_of[dense];
        let mut neighbor_cluster_weights: BTreeMap<usize, f64> = BTreeMap::new();
        for (&neighbor, &weight) in &weighted_adj[dense] {
            *neighbor_cluster_weights
                .entry(cluster_of[neighbor])
                .or_insert(0.0) += weight;
        }
        let mut top_neighbors: Vec<(f64, usize)> = weighted_adj[dense]
            .iter()
            .map(|(&neighbor, &weight)| (weight, neighbor))
            .collect();
        top_neighbors.sort_by(|left, right| {
            right
                .0
                .partial_cmp(&left.0)
                .unwrap_or(core::cmp::Ordering::Equal)
                .then_with(|| node_path(left.1).cmp(&node_path(right.1)))
        });
        top_neighbors.truncate(3usize);
        let top_neighbor_values: Vec<NeighborItem_> = top_neighbors
            .iter()
            .map(|(weight, neighbor)| NeighborItem_ {
                type_: node_path(*neighbor),
                weight_: *weight,
                cluster_: cluster_ids[cluster_of[*neighbor]].clone(),
            })
            .collect();
        let best_neighbor = neighbor_cluster_weights
            .iter()
            .max_by(|left, right| {
                left.1
                    .partial_cmp(right.1)
                    .unwrap_or(core::cmp::Ordering::Equal)
                    .then_with(|| right.0.cmp(left.0))
            })
            .map(|(&cluster, &weight)| (cluster, weight));
        if let Some(domain) = &node.domain_ {
            let mut reasons: Vec<&'static str> = Vec::new();
            if let Some(cluster_domain) = &majority_domain[own_cluster]
                && cluster_domain != domain
            {
                reasons.push("cluster_domain_mismatch");
            }
            if let Some(layer) = &node.layer_
                && let Some(cluster_layer) = &majority_layer[own_cluster]
                && cluster_layer != layer
            {
                reasons.push("cluster_layer_mismatch");
            }
            if let Some((best_cluster, best_weight)) = best_neighbor
                && best_cluster != own_cluster
                && best_weight
                    > neighbor_cluster_weights
                        .get(&own_cluster)
                        .copied()
                        .unwrap_or(0.0)
            {
                reasons.push("neighbor_cluster_drift");
            }
            if !reasons.is_empty() {
                cluster_drift.push(ClusterDrift_ {
                    type_: node.full_path_.clone(),
                    declared_domain_: domain.clone(),
                    declared_layer_: node.layer_.clone(),
                    own_cluster_: cluster_ids[own_cluster].clone(),
                    cluster_domain_: majority_domain[own_cluster].clone(),
                    cluster_layer_: majority_layer[own_cluster].clone(),
                    neighbor_cluster_: best_neighbor
                        .map(|(cluster, _)| cluster_ids[cluster].clone()),
                    reasons_: reasons.into_iter().map(str::to_string).collect(),
                    top_neighbors_: top_neighbor_values,
                });
            }
        } else {
            suggested_domain.push(SuggestedDomain_ {
                type_: node.full_path_.clone(),
                suggested_cluster_: cluster_ids[own_cluster].clone(),
                cluster_domain_: majority_domain[own_cluster].clone(),
                cluster_layer_: majority_layer[own_cluster].clone(),
                top_neighbors_: top_neighbor_values,
            });
        }
    }
    (cluster_drift, suggested_domain)
}
