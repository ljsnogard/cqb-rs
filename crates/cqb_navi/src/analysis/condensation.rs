//! cqb_graph 架构分析的凝聚 DAG、层级提示与边介数。

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet},
};

use abs_str::String as AbsString;

use crate::{
    alloc_util::{collect_in_, map_in_, set_in_, vec_in_, vec_resized_in_},
    algorithms::edge_betweenness_,
    contract::is_analysis_kind_,
    report::{
        BetweennessItem_, CondensationEdge_, CondensationRank_, EdgeEvidence_, LayerHint_,
    },
};

use super::{context::GraphView_, prepare::Prepared_};

/// 凝聚 DAG 与反馈边结果。
pub(super) struct CondensationSection_<A: AllocatorClone = Global> {
    pub(super) condensation_edge_values_: Vec<CondensationEdge_<A>, A>,
    pub(super) condensation_ranks_: Vec<CondensationRank_<A>, A>,
    pub(super) layer_hints_: Vec<LayerHint_<A>, A>,
    pub(super) feedback_edges_: Vec<EdgeEvidence_<A>, A>,
}

/// 生成凝聚 DAG、拓扑层级与环内回边证据。
pub(super) fn build_condensation_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    prepared_: &Prepared_<A>,
) -> CondensationSection_<A> {
    let edges_ = view_.edges_;
    let dense_of = view_.dense_of_.as_slice();
    let dense_count = view_.dense_count_();
    let node_path = |dense: usize| view_.node_path_(dense);
    let sccs = &prepared_.sccs_;
    let scc_of = prepared_.scc_of_.as_slice();
    // 凝聚 DAG、拓扑/最长路径层级与环内回边证据。
    let mut condensation_edges: BTreeMap<(usize, usize), u64, A> =
        map_in_(&view_.alloc_);
    let mut feedback_edges: Vec<EdgeEvidence_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for edge in edges_ {
        if !is_analysis_kind_(edge.kind_) {
            continue;
        }
        let src_dense = dense_of.get(edge.src_).copied().unwrap_or(usize::MAX);
        let dst_dense = dense_of.get(edge.dst_).copied().unwrap_or(usize::MAX);
        if src_dense == usize::MAX || dst_dense == usize::MAX {
            continue;
        }
        let src_scc = scc_of[src_dense];
        let dst_scc = scc_of[dst_dense];
        if src_scc == dst_scc {
            if (sccs[src_scc].len() > 1usize || src_dense == dst_dense)
                && feedback_edges.len() < 100usize
            {
                feedback_edges.push(view_.edge_evidence_(edge));
            }
            continue;
        }
        *condensation_edges
            .entry((src_scc, dst_scc))
            .or_insert(0u64) += edge.count_;
    }
    let mut condensation_adjacency: BTreeMap<usize, BTreeSet<usize, A>, A> =
        map_in_(&view_.alloc_);
    let mut condensation_indegree: Vec<usize, A> =
        vec_resized_in_(&view_.alloc_, sccs.len(), 0usize);
    for &(src_scc, dst_scc) in condensation_edges.keys() {
        if condensation_adjacency
            .entry(src_scc)
            .or_insert_with(|| set_in_(&view_.alloc_))
            .insert(dst_scc)
        {
            condensation_indegree[dst_scc] += 1usize;
        }
    }
    let mut topo_queue: BTreeSet<usize, A> = set_in_(&view_.alloc_);
    for (index, &indegree) in condensation_indegree.iter().enumerate() {
        if indegree == 0usize {
            topo_queue.insert(index);
        }
    }
    let mut topo_order: Vec<usize, A> = vec_in_(&view_.alloc_);
    while let Some(node) = topo_queue.iter().next().copied() {
        topo_queue.remove(&node);
        topo_order.push(node);
        if let Some(nexts) = condensation_adjacency.get(&node) {
            for &next in nexts {
                condensation_indegree[next] =
                    condensation_indegree[next].saturating_sub(1usize);
                if condensation_indegree[next] == 0usize {
                    topo_queue.insert(next);
                }
            }
        }
    }
    let mut condensation_rank: Vec<usize, A> =
        vec_resized_in_(&view_.alloc_, sccs.len(), 0usize);
    for &node in &topo_order {
        if let Some(nexts) = condensation_adjacency.get(&node) {
            for &next in nexts {
                condensation_rank[next] =
                    condensation_rank[next].max(condensation_rank[node] + 1usize);
            }
        }
    }
    let mut condensation_edge_values: Vec<CondensationEdge_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for (&(src_scc, dst_scc), &count) in &condensation_edges {
        condensation_edge_values.push(CondensationEdge_ {
            from_scc_: format_in_!(&view_.alloc_, "scc-{}", src_scc + 1usize),
            to_scc_: format_in_!(&view_.alloc_, "scc-{}", dst_scc + 1usize),
            count_: count,
        });
    }
    let mut condensation_ranks: Vec<CondensationRank_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for scc in 0..sccs.len() {
        let mut members_: Vec<AbsString<A>, A> =
            Vec::new_in(A::clone(&view_.alloc_));
        for &member in &sccs[scc] {
            members_.push(node_path(member));
        }
        condensation_ranks.push(CondensationRank_ {
            scc_: format_in_!(&view_.alloc_, "scc-{}", scc + 1usize),
            rank_: condensation_rank[scc] as u64,
            members_,
        });
    }
    let mut layer_hints: Vec<LayerHint_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for dense in 0..dense_count {
        layer_hints.push(LayerHint_ {
            type_: node_path(dense),
            rank_: condensation_rank[scc_of[dense]] as u64,
        });
    }
    CondensationSection_ {
        condensation_edge_values_: condensation_edge_values,
        condensation_ranks_: condensation_ranks,
        layer_hints_: layer_hints,
        feedback_edges_: feedback_edges,
    }
}

/// 计算有向图的边介数 Top-30。
pub(super) fn build_betweenness_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    prepared_: &Prepared_<A>,
) -> Vec<BetweennessItem_<A>, A> {
    let directed = prepared_.directed_.as_slice();
    let node_path = |dense: usize| view_.node_path_(dense);
    // 边介数。
    let betweenness = edge_betweenness_(directed, &view_.alloc_);
    let mut betweenness_entries: Vec<((usize, usize), f64), A> =
        collect_in_(&view_.alloc_, betweenness);
    betweenness_entries.sort_by(|left, right| {
        right
            .1
            .partial_cmp(&left.1)
            .unwrap_or(core::cmp::Ordering::Equal)
            .then_with(|| node_path(left.0.0).cmp(&node_path(right.0.0)))
            .then_with(|| node_path(left.0.1).cmp(&node_path(right.0.1)))
    });
    let mut edge_betweenness_values: Vec<BetweennessItem_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for ((src, dst), score) in betweenness_entries.iter().take(30usize) {
        edge_betweenness_values.push(BetweennessItem_ {
            source_: node_path(*src),
            target_: node_path(*dst),
            score_: *score,
        });
    }
    edge_betweenness_values
}
