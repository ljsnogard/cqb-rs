//! cqb_graph 的架构分析主流程。

use std::collections::BTreeSet;

use serde_json::json;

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
    drift::build_cluster_drift_,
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
    let prepared = prepare_graph_(&view, params_, cochange_commits_);
    let weighted_pair_count = prepared.weighted_pair_count_;
    let cochange_pairs = &prepared.cochange_pairs_;
    let similarity_values = &prepared.similarity_values_;
    let sccs = &prepared.sccs_;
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

    let (cluster_drift, suggested_domain) = build_cluster_drift_(&view, &prepared);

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
