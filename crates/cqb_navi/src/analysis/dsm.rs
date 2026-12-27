//! cqb_graph 架构分析的 DSM、fan-in/out 与外部依赖聚合。

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet},
};

use abs_str::String as AbsString;

use crate::{
    alloc_util::vec_resized_in_,
    contract::{ExternalDepsAgg_, is_analysis_kind_},
    report::{DsmEdge_, ExternalDependency_, FanInOut_},
};

use super::{
    context::{GraphView_, collect_in_, map_global_},
    prepare::Prepared_,
};

/// DSM 与外部依赖分析结果。
pub(super) struct DsmSection_<A: AllocatorClone = Global> {
    pub(super) dsm_edge_values_: Vec<DsmEdge_<A>, A>,
    pub(super) sorted_paths_: Vec<AbsString<A>, A>,
    pub(super) matrix_: Vec<Vec<u64, A>, A>,
    pub(super) cluster_edge_values_: Vec<DsmEdge_<A>, A>,
    pub(super) fan_in_out_values_: Vec<FanInOut_<A>, A>,
    pub(super) external_dependency_values_: Vec<ExternalDependency_<A>, A>,
}

/// 生成类型级/簇级 DSM、fan-in/out 与外部依赖聚合。
pub(super) fn build_dsm_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    prepared_: &Prepared_<A>,
) -> DsmSection_<A> {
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
    let mut dsm_edges: BTreeMap<
        (AbsString<A>, AbsString<A>),
        BTreeMap<AbsString<A>, u64, A>,
        A,
    > = BTreeMap::new_in(A::clone(&view_.alloc_));
    let mut cluster_matrix_counts: BTreeMap<
        (usize, usize),
        BTreeMap<AbsString<A>, u64, A>,
        A,
    > = BTreeMap::new_in(A::clone(&view_.alloc_));
    let mut fan_in: Vec<u64, A> = vec_resized_in_(&view_.alloc_, dense_count, 0u64);
    let mut fan_out: Vec<u64, A> = vec_resized_in_(&view_.alloc_, dense_count, 0u64);
    let mut external_out: Vec<BTreeMap<AbsString<A>, u64, A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for _ in 0..dense_count {
        external_out.push(BTreeMap::new_in(A::clone(&view_.alloc_)));
    }
    let mut external_dependencies: ExternalDepsAgg_<A> =
        BTreeMap::new_in(A::clone(&view_.alloc_));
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
                .or_insert_with(|| BTreeMap::new_in(A::clone(&view_.alloc_)))
                .entry(view_.text_(edge.kind_.name()))
                .or_insert(0u64) += edge.count_;
            *cluster_matrix_counts
                .entry((cluster_of[src_dense], cluster_of[dst_dense]))
                .or_insert_with(|| BTreeMap::new_in(A::clone(&view_.alloc_)))
                .entry(view_.text_(edge.kind_.name()))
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
                .or_insert_with(|| {
                    (
                        0u64,
                        BTreeSet::new_in(A::clone(&view_.alloc_)),
                        BTreeMap::new_in(A::clone(&view_.alloc_)),
                    )
                });
            entry.0 += edge.count_;
            entry.1.insert(node_path(src_dense));
            *entry
                .2
                .entry(view_.text_(edge.kind_.name()))
                .or_insert(0u64) += edge.count_;
        }
    }
    let mut project_paths: Vec<AbsString<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for dense in 0..dense_count {
        project_paths.push(node_path(dense));
    }
    let mut sorted_paths = project_paths.clone();
    sorted_paths.sort();
    let mut dsm_edge_values: Vec<DsmEdge_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for ((source, target), counts) in dsm_edges {
        let total: u64 = counts.values().copied().sum();
        dsm_edge_values.push(DsmEdge_ {
            source_: source,
            target_: target,
            total_: total,
            counts_: map_global_(&counts),
        });
    }
    let cluster_count = clusters.len();
    let mut matrix: Vec<Vec<u64, A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for _ in 0..cluster_count {
        let mut row: Vec<u64, A> = Vec::new_in(A::clone(&view_.alloc_));
        row.resize(cluster_count, 0u64);
        matrix.push(row);
    }
    let mut cluster_edge_values: Vec<DsmEdge_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for ((from, to), counts) in &cluster_matrix_counts {
        let total: u64 = counts.values().copied().sum();
        matrix[*from][*to] = total;
        cluster_edge_values.push(DsmEdge_ {
            source_: cluster_ids[*from].clone(),
            target_: cluster_ids[*to].clone(),
            total_: total,
            counts_: map_global_(counts),
        });
    }
    let mut fan_in_out_values: Vec<FanInOut_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for dense in 0..dense_count {
        let node = &nodes_[project_nodes[dense]];
        fan_in_out_values.push(FanInOut_ {
            type_: node.full_path_.clone(),
            layer_: node.layer_.clone(),
            domain_: node.domain_.clone(),
            ability_: node.ability_.clone(),
            fan_in_: fan_in[dense],
            fan_out_: fan_out[dense],
            external_out_: map_global_(&external_out[dense]),
        });
    }
    let mut external_dependency_values: Vec<ExternalDependency_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for (crate_name, (count, sources, kinds)) in external_dependencies {
        external_dependency_values.push(ExternalDependency_ {
            crate_: crate_name,
            count_: count,
            sources_: collect_in_(&view_.alloc_, sources),
            kinds_: map_global_(&kinds),
        });
    }
    DsmSection_ {
        dsm_edge_values_: dsm_edge_values,
        sorted_paths_: sorted_paths,
        matrix_: matrix,
        cluster_edge_values_: cluster_edge_values,
        fan_in_out_values_: fan_in_out_values,
        external_dependency_values_: external_dependency_values,
    }
}
