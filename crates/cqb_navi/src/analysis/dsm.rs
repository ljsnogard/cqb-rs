//! cqb_graph 架构分析的 DSM、fan-in/out 与外部依赖聚合。

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    contract::{ExternalDepsAgg_, is_analysis_kind_},
    report::{DsmEdge_, ExternalDependency_, FanInOut_},
};

use super::{context::GraphView_, prepare::Prepared_};

/// DSM 与外部依赖分析结果。
pub(super) struct DsmSection_ {
    pub(super) dsm_edge_values_: Vec<DsmEdge_>,
    pub(super) sorted_paths_: Vec<String>,
    pub(super) matrix_: Vec<Vec<u64>>,
    pub(super) cluster_edge_values_: Vec<DsmEdge_>,
    pub(super) fan_in_out_values_: Vec<FanInOut_>,
    pub(super) external_dependency_values_: Vec<ExternalDependency_>,
}

/// 生成类型级/簇级 DSM、fan-in/out 与外部依赖聚合。
pub(super) fn build_dsm_(view_: &GraphView_, prepared_: &Prepared_) -> DsmSection_ {
    let nodes_ = view_.nodes_;
    let edges_ = view_.edges_;
    let dense_of = view_.dense_of_.as_slice();
    let dense_count = view_.dense_count_();
    let project_nodes = view_.project_nodes_.as_slice();
    let node_path = |dense: usize| view_.node_path_(dense);
    let clusters = &prepared_.clusters_;
    let cluster_of = &prepared_.cluster_of_;
    let cluster_ids = &prepared_.cluster_ids_;
    // 类型级稀疏 DSM 与簇级 DSM。
    let mut dsm_edges: BTreeMap<(String, String), BTreeMap<String, u64>> = BTreeMap::new();
    let mut cluster_matrix_counts: BTreeMap<(usize, usize), BTreeMap<String, u64>> =
        BTreeMap::new();
    let mut fan_in = vec![0u64; dense_count];
    let mut fan_out = vec![0u64; dense_count];
    let mut external_out: Vec<BTreeMap<String, u64>> = vec![BTreeMap::new(); dense_count];
    let mut external_dependencies: ExternalDepsAgg_ = BTreeMap::new();
    for edge in edges_ {
        let src_dense = dense_of.get(edge.src_).copied().unwrap_or(usize::MAX);
        let dst_dense = dense_of.get(edge.dst_).copied().unwrap_or(usize::MAX);
        if src_dense != usize::MAX && dst_dense != usize::MAX {
            if !is_analysis_kind_(edge.kind_) {
                continue;
            }
            if src_dense != dst_dense {
                fan_out[src_dense] += edge.count_;
                fan_in[dst_dense] += edge.count_;
            }
            *dsm_edges
                .entry((node_path(src_dense), node_path(dst_dense)))
                .or_default()
                .entry(edge.kind_.name().to_string())
                .or_insert(0u64) += edge.count_;
            *cluster_matrix_counts
                .entry((cluster_of[src_dense], cluster_of[dst_dense]))
                .or_default()
                .entry(edge.kind_.name().to_string())
                .or_insert(0u64) += edge.count_;
        } else if src_dense != usize::MAX
            && dst_dense == usize::MAX
            && !nodes_[edge.src_].external_
            && nodes_[edge.dst_].external_
        {
            let crate_name = nodes_[edge.dst_].name_.clone();
            *external_out[src_dense].entry(crate_name.clone()).or_insert(0u64) +=
                edge.count_;
            let entry = external_dependencies
                .entry(crate_name)
                .or_insert_with(|| (0u64, BTreeSet::new(), BTreeMap::new()));
            entry.0 += edge.count_;
            entry.1.insert(node_path(src_dense));
            *entry
                .2
                .entry(edge.kind_.name().to_string())
                .or_insert(0u64) += edge.count_;
        }
    }
    let project_paths: Vec<String> = (0..dense_count).map(node_path).collect();
    let mut sorted_paths = project_paths.clone();
    sorted_paths.sort();
    let dsm_edge_values: Vec<DsmEdge_> = dsm_edges
        .into_iter()
        .map(|((source, target), counts)| {
            let total: u64 = counts.values().copied().sum();
            DsmEdge_ {
                source_: source,
                target_: target,
                total_: total,
                counts_: counts,
            }
        })
        .collect();
    let cluster_count = clusters.len();
    let mut matrix = vec![vec![0u64; cluster_count]; cluster_count];
    let mut cluster_edge_values = Vec::new();
    for ((from, to), counts) in &cluster_matrix_counts {
        let total: u64 = counts.values().copied().sum();
        matrix[*from][*to] = total;
        cluster_edge_values.push(DsmEdge_ {
            source_: cluster_ids[*from].clone(),
            target_: cluster_ids[*to].clone(),
            total_: total,
            counts_: counts.clone(),
        });
    }
    let fan_in_out_values: Vec<FanInOut_> = (0..dense_count)
        .map(|dense| {
            let node = &nodes_[project_nodes[dense]];
            FanInOut_ {
                type_: node.full_path_.clone(),
                layer_: node.layer_.clone(),
                domain_: node.domain_.clone(),
                ability_: node.ability_.clone(),
                fan_in_: fan_in[dense],
                fan_out_: fan_out[dense],
                external_out_: external_out[dense].clone(),
            }
        })
        .collect();
    let external_dependency_values: Vec<ExternalDependency_> = external_dependencies
        .into_iter()
        .map(|(crate_name, (count, sources, kinds))| {
            ExternalDependency_ {
                crate_: crate_name,
                count_: count,
                sources_: sources.into_iter().collect::<Vec<_>>(),
                kinds_: kinds,
            }
        })
        .collect();
    DsmSection_ {
        dsm_edge_values_: dsm_edge_values,
        sorted_paths_: sorted_paths,
        matrix_: matrix,
        cluster_edge_values_: cluster_edge_values,
        fan_in_out_values_: fan_in_out_values,
        external_dependency_values_: external_dependency_values,
    }
}
