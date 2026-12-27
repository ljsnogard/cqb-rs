//! cqb_graph 的架构分析主流程。

use core::alloc::AllocatorClone;
use std::collections::BTreeSet;

use abs_str::String as AbsString;

use crate::{
    contract::{Analysis_, ArchContract_},
    graph::{EdgeData_, TypeNode_},
    params::{AnalysisParams_, cluster_name_},
    report::{
        AnalysisSections_, CochangeReport_, CommunityReport_, CondensationReport_,
        DsmClustersReport_, DsmReport_, LayerDirectionsReport_, SimilarityReport_,
    },
};

use super::{
    clusters::build_cluster_values_,
    condensation::{CondensationSection_, build_betweenness_, build_condensation_},
    conflicts::build_label_conflicts_,
    context::{GraphView_, map_global_},
    contract_check::check_contract_,
    drift::build_cluster_drift_,
    dsm::{DsmSection_, build_dsm_},
    flows::build_entry_flows_,
    layers::{LayerSection_, build_layer_section_},
    prepare::prepare_graph_,
};

/// 执行架构分析并生成 JSON 报告（不含顶层 schema/summary/contract）。
pub(crate) fn analyze_graph_<A: AllocatorClone>(
    nodes_: &[TypeNode_<A>],
    edges_: &[EdgeData_<A>],
    params_: &AnalysisParams_<A>,
    contract_: &ArchContract_<A>,
    cochange_commits_: &[BTreeSet<AbsString<A>, A>],
    alloc_: &A,
) -> Analysis_<A> {
    let view = GraphView_::new_(nodes_, edges_, A::clone(alloc_));
    let prepared = prepare_graph_(&view, params_, cochange_commits_);
    let weighted_pair_count = prepared.weighted_pair_count_;
    let cochange_pairs = prepared.cochange_pairs_.clone();
    let similarity_values = prepared.similarity_values_.clone();
    let sccs = &prepared.sccs_;
    let cluster_ids = &prepared.cluster_ids_;
    let modularity = prepared.modularity_;
    let scc_values = prepared.scc_values_.clone();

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

    let (entry_flow_values, entry_ability_values) =
        build_entry_flows_(&view, &prepared, params_);

    let (cluster_drift, suggested_domain) = build_cluster_drift_(&view, &prepared);

    let report = AnalysisSections_ {
        clusters_: cluster_values,
        domain_candidates_: domain_candidates,
        sccs_: scc_values,
        community_: CommunityReport_ {
            algorithm_: view.text_(cluster_name_(params_.cluster_)),
            modularity_: modularity,
            seed_: params_.seed_,
            resolution_: params_.resolution_,
            min_cluster_size_: params_.min_cluster_size_ as u64,
            hub_threshold_: params_.hub_threshold_,
            weights_: map_global_(&params_.weights_),
            weighted_edges_: weighted_pair_count as u64,
        },
        similarity_: SimilarityReport_ {
            metric_: view.text_("jaccard+adamic_adar"),
            top_: similarity_values,
        },
        condensation_: CondensationReport_ {
            scc_count_: sccs.len() as u64,
            edges_: condensation_edge_values,
            ranks_: condensation_ranks,
            layer_hints_: layer_hints,
            feedback_edges_: feedback_edges,
        },
        edge_betweenness_: edge_betweenness_values,
        entry_exit_flows_: entry_flow_values,
        entry_exit_ability_candidates_: entry_ability_values,
        cochange_: CochangeReport_ {
            commits_: cochange_commits_.len() as u64,
            pairs_: cochange_pairs,
        },
        cluster_drift_: cluster_drift,
        suggested_domain_: suggested_domain,
        dsm_: DsmReport_ {
            unit_: view.text_("type"),
            nodes_: sorted_paths,
            edges_: dsm_edge_values,
        },
        dsm_clusters_: DsmClustersReport_ {
            unit_: view.text_("cluster"),
            nodes_: cluster_ids.clone(),
            matrix_: matrix,
            edges_: cluster_edge_values,
        },
        fan_in_out_: fan_in_out_values,
        external_dependencies_: external_dependency_values,
        layer_directions_: LayerDirectionsReport_ {
            edges_: layer_direction_edges,
            inferred_: inferred_directions,
        },
        vertical_flows_: vertical_flows,
        ability_candidates_: ability_candidates,
        label_conflicts_: label_conflicts,
        violations_: violation_values,
    };
    Analysis_ {
        report_: report,
        violations_: violations,
    }
}
