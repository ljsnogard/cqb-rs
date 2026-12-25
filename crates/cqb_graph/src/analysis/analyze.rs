//! cqb_graph 的架构分析主流程。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::{
    contract::{Analysis_, ArchContract_},
    graph::{EdgeData_, TypeNode_},
    params::{AnalysisParams_, cluster_name_},
};

use super::{
    clusters::build_cluster_values_,
    condensation::{CondensationSection_, build_betweenness_, build_condensation_},
    conflicts::build_label_conflicts_,
    context::GraphView_,
    contract_check::check_contract_,
    dsm::{DsmSection_, build_dsm_},
    flows::build_entry_flows_,
    layers::{LayerSection_, build_layer_section_},
    prepare::prepare_graph_,
};

/// 执行架构分析并生成 JSON 报告（不含顶层 schema/summary/contract）。
pub(crate) fn analyze_graph_(
    nodes_: &[TypeNode_],
    edges_: &[EdgeData_],
    params_: &AnalysisParams_,
    contract_: &ArchContract_,
    cochange_commits_: &[BTreeSet<String>],
) -> Analysis_ {
    let view = GraphView_::new_(nodes_, edges_);
    let dense_count = view.dense_count_();
    let project_nodes = view.project_nodes_.as_slice();
    let node_path = |dense: usize| view.node_path_(dense);
    let prepared = prepare_graph_(&view, params_, cochange_commits_);
    let weighted_pair_count = prepared.weighted_pair_count_;
    let weighted_adj = prepared.weighted_adj_.as_slice();
    let cochange_pairs = &prepared.cochange_pairs_;
    let similarity_values = &prepared.similarity_values_;
    let sccs = &prepared.sccs_;
    let clusters = &prepared.clusters_;
    let cluster_of = prepared.cluster_of_.as_slice();
    let cluster_ids = &prepared.cluster_ids_;
    let modularity = prepared.modularity_;
    let scc_values = &prepared.scc_values_;

    let (cluster_values, domain_candidates) = build_cluster_values_(&view, &prepared);

    let DsmSection_ {
        dsm_edge_values_: dsm_edge_values,
        sorted_paths_: sorted_paths,
        matrix_: matrix,
        cluster_edge_values_: cluster_edge_values,
        fan_in_out_values_: fan_in_out_values,
        external_dependency_values_: external_dependency_values,
    } = build_dsm_(&view, &prepared);

    let LayerSection_ {
        layer_direction_conflicts_,
        layer_direction_edges_: layer_direction_edges,
        inferred_directions_: inferred_directions,
        vertical_flows_: vertical_flows,
        ability_candidates_: ability_candidates,
    } = build_layer_section_(&view);

    let label_conflicts = build_label_conflicts_(&view, &prepared, layer_direction_conflicts_);

    let (violations, violation_values) = check_contract_(&view, contract_);

    let CondensationSection_ {
        condensation_edge_values_: condensation_edge_values,
        condensation_ranks_: condensation_ranks,
        layer_hints_: layer_hints,
        feedback_edges_: feedback_edges,
    } = build_condensation_(&view, &prepared);

    let edge_betweenness_values = build_betweenness_(&view, &prepared);

    let (entry_flow_values, entry_ability_values) = build_entry_flows_(&view, &prepared, params_);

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
        let top_neighbor_values: Vec<Value> = top_neighbors
            .iter()
            .map(|(weight, neighbor)| {
                json!({
                    "type": node_path(*neighbor),
                    "weight": weight,
                    "cluster": cluster_ids[cluster_of[*neighbor]],
                })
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
                cluster_drift.push(json!({
                    "type": node.full_path_,
                    "declared_domain": domain,
                    "declared_layer": node.layer_,
                    "own_cluster": cluster_ids[own_cluster],
                    "cluster_domain": majority_domain[own_cluster],
                    "cluster_layer": majority_layer[own_cluster],
                    "neighbor_cluster": best_neighbor.map(|(cluster, _)| cluster_ids[cluster].clone()),
                    "reasons": reasons,
                    "top_neighbors": top_neighbor_values,
                }));
            }
        } else {
            suggested_domain.push(json!({
                "type": node.full_path_,
                "suggested_cluster": cluster_ids[own_cluster],
                "cluster_domain": majority_domain[own_cluster],
                "cluster_layer": majority_layer[own_cluster],
                "top_neighbors": top_neighbor_values,
            }));
        }
    }
    let report = json!({
        "clusters": cluster_values,
        "domain_candidates": domain_candidates,
        "sccs": scc_values,
        "community": {
            "algorithm": cluster_name_(params_.cluster_),
            "modularity": modularity,
            "seed": params_.seed_,
            "resolution": params_.resolution_,
            "min_cluster_size": params_.min_cluster_size_,
            "hub_threshold": params_.hub_threshold_,
            "weights": params_.weights_,
            "weighted_edges": weighted_pair_count,
        },
        "similarity": {
            "metric": "jaccard+adamic_adar",
            "top": similarity_values,
        },
        "condensation": {
            "scc_count": sccs.len(),
            "edges": condensation_edge_values,
            "ranks": condensation_ranks,
            "layer_hints": layer_hints,
            "feedback_edges": feedback_edges,
        },
        "edge_betweenness": edge_betweenness_values,
        "entry_exit_flows": entry_flow_values,
        "entry_exit_ability_candidates": entry_ability_values,
        "cochange": {
            "commits": cochange_commits_.len(),
            "pairs": cochange_pairs,
        },
        "cluster_drift": cluster_drift,
        "suggested_domain": suggested_domain,
        "dsm": {
            "unit": "type",
            "nodes": sorted_paths,
            "edges": dsm_edge_values,
        },
        "dsm_clusters": {
            "unit": "cluster",
            "nodes": cluster_ids,
            "matrix": matrix,
            "edges": cluster_edge_values,
        },
        "fan_in_out": fan_in_out_values,
        "external_dependencies": external_dependency_values,
        "layer_directions": {
            "edges": layer_direction_edges,
            "inferred": inferred_directions,
        },
        "vertical_flows": vertical_flows,
        "ability_candidates": ability_candidates,
        "label_conflicts": label_conflicts,
        "violations": violation_values,
    });
    Analysis_ {
        report_: report,
        violations_: violations,
    }
}
