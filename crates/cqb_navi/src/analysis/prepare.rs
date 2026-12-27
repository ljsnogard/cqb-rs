//! cqb_graph 架构分析的图投影、加权、共变、相似度与聚类准备。

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet},
};

use abs_str::String as AbsString;

use crate::{
    algorithms::{connected_components_, strongly_connected_},
    community::{
        community_groups_, kind_weight_, leiden_communities_, louvain_communities_, modularity_,
    },
    contract::is_analysis_kind_,
    params::{AnalysisParams_, ClusterBy_},
    report::{CochangePair_, SccItem_, SimilarityItem_},
};

use super::{
    context::GraphView_,
    similarity::{apply_cochange_, similarity_top_},
};

/// 聚类与强连通分量结果。
struct Clustering_<A: AllocatorClone = Global> {
    sccs_: Vec<Vec<usize>>,
    clusters_: Vec<Vec<usize>>,
    cluster_of_: Vec<usize>,
    cluster_ids_: Vec<AbsString<A>, A>,
    modularity_: f64,
    scc_of_: Vec<usize>,
    scc_values_: Vec<SccItem_<A>, A>,
}

/// 分析前的图准备结果。
pub(super) struct Prepared_<A: AllocatorClone = Global> {
    pub(super) directed_: Vec<Vec<usize>>,
    pub(super) undirected_: Vec<Vec<usize>>,
    pub(super) weighted_pair_count_: usize,
    pub(super) weighted_adj_: Vec<BTreeMap<usize, f64>>,
    pub(super) cochange_pairs_: Vec<CochangePair_<A>, A>,
    pub(super) similarity_values_: Vec<SimilarityItem_<A>, A>,
    pub(super) sccs_: Vec<Vec<usize>>,
    pub(super) clusters_: Vec<Vec<usize>>,
    pub(super) cluster_of_: Vec<usize>,
    pub(super) cluster_ids_: Vec<AbsString<A>, A>,
    pub(super) modularity_: f64,
    pub(super) scc_of_: Vec<usize>,
    pub(super) scc_values_: Vec<SccItem_<A>, A>,
}

/// 执行分析前的图准备。
pub(super) fn prepare_graph_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    params_: &AnalysisParams_<A>,
    cochange_commits_: &[BTreeSet<AbsString<A>, A>],
) -> Prepared_<A> {
    let (directed_, undirected_) = project_graph_(view_);
    let (weighted_pair_count_, mut weighted_adj_) = weighted_adjacency_(view_, params_);
    let cochange_pairs_ = apply_cochange_(view_, params_, cochange_commits_, &mut weighted_adj_);
    let similarity_values_ = similarity_top_(view_, params_, &weighted_adj_);
    let clustering = clustering_(view_, params_, &directed_, &undirected_, &weighted_adj_);
    Prepared_ {
        directed_,
        undirected_,
        weighted_pair_count_,
        weighted_adj_,
        cochange_pairs_,
        similarity_values_,
        sccs_: clustering.sccs_,
        clusters_: clustering.clusters_,
        cluster_of_: clustering.cluster_of_,
        cluster_ids_: clustering.cluster_ids_,
        modularity_: clustering.modularity_,
        scc_of_: clustering.scc_of_,
        scc_values_: clustering.scc_values_,
    }
}

/// 项目内类型的有向/无向邻接表。
fn project_graph_<A: AllocatorClone>(
    view_: &GraphView_<A>,
) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
    let dense_count = view_.dense_count_();
    let edges_ = view_.edges_;
    let dense_of = view_.dense_of_.as_slice();
    let mut directed = vec![Vec::new(); dense_count];
    let mut undirected = vec![Vec::new(); dense_count];
    for edge in edges_ {
        if !is_analysis_kind_(edge.kind_) {
            continue;
        }
        let Some(src) = dense_of.get(edge.src_).copied() else {
            continue;
        };
        let Some(dst) = dense_of.get(edge.dst_).copied() else {
            continue;
        };
        if src == usize::MAX || dst == usize::MAX {
            continue;
        }
        directed[src].push(dst);
        undirected[src].push(dst);
        undirected[dst].push(src);
    }
    for list in &mut directed {
        list.sort_unstable();
        list.dedup();
    }
    for list in &mut undirected {
        list.sort_unstable();
        list.dedup();
    }
    (directed, undirected)
}

/// 异构边加权与 hub 降权后的无向加权邻接表。
fn weighted_adjacency_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    params_: &AnalysisParams_<A>,
) -> (usize, Vec<BTreeMap<usize, f64>>) {
    let dense_count = view_.dense_count_();
    let edges_ = view_.edges_;
    let dense_of = view_.dense_of_.as_slice();
    let mut weighted_pair: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for edge in edges_ {
        if !is_analysis_kind_(edge.kind_) {
            continue;
        }
        let Some(src) = dense_of.get(edge.src_).copied() else {
            continue;
        };
        let Some(dst) = dense_of.get(edge.dst_).copied() else {
            continue;
        };
        if src == usize::MAX || dst == usize::MAX || src == dst {
            continue;
        }
        let weight = edge.count_ as f64 * kind_weight_(params_, edge.kind_);
        if weight <= 0.0 {
            continue;
        }
        let pair = if src < dst {
            (src, dst)
        } else {
            (dst, src)
        };
        *weighted_pair.entry(pair).or_insert(0.0) += weight;
    }
    let mut raw_degree = vec![0.0_f64; dense_count];
    for (&(left, right), &weight) in &weighted_pair {
        raw_degree[left] += weight;
        raw_degree[right] += weight;
    }
    let hub_factor = |dense: usize| -> f64 {
        let degree = raw_degree[dense];
        if params_.hub_threshold_ > 0.0 && degree > params_.hub_threshold_ {
            params_.hub_threshold_ / degree
        } else {
            1.0
        }
    };
    let mut weighted_adj: Vec<BTreeMap<usize, f64>> = vec![BTreeMap::new(); dense_count];
    for (&(left, right), &weight) in &weighted_pair {
        let factor = (hub_factor(left) * hub_factor(right)).sqrt();
        let weight = weight * factor;
        if weight <= 0.0 {
            continue;
        }
        *weighted_adj[left].entry(right).or_insert(0.0) += weight;
        *weighted_adj[right].entry(left).or_insert(0.0) += weight;
    }
    let weighted_pair_count = weighted_pair.len();
    (weighted_pair_count, weighted_adj)
}

/// 计算 SCC 与聚类结果。
fn clustering_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    params_: &AnalysisParams_<A>,
    directed_: &[Vec<usize>],
    undirected_: &[Vec<usize>],
    weighted_adj_: &[BTreeMap<usize, f64>],
) -> Clustering_<A> {
    let dense_count = view_.dense_count_();
    let node_path = |dense: usize| view_.node_path_(dense);
    let directed = directed_;
    let undirected = undirected_;
    let weighted_adj = weighted_adj_;
    let mut sccs = strongly_connected_(directed);
    sccs.sort_by(|left, right| {
        right
            .len()
            .cmp(&left.len())
            .then_with(|| node_path(left[0]).cmp(&node_path(right[0])))
    });
    let mut clusters = match params_.cluster_ {
        ClusterBy_::Scc => sccs.clone(),
        ClusterBy_::Component => connected_components_(undirected),
        ClusterBy_::Louvain => community_groups_(&louvain_communities_(
            weighted_adj,
            params_.resolution_,
            params_.seed_,
            params_.min_cluster_size_,
        )),
        ClusterBy_::Leiden => community_groups_(&leiden_communities_(
            weighted_adj,
            params_.resolution_,
            params_.seed_,
            params_.min_cluster_size_,
        )),
    };
    clusters.sort_by(|left, right| node_path(left[0]).cmp(&node_path(right[0])));
    let mut cluster_ids: Vec<AbsString<A>, A> = Vec::new_in(A::clone(&view_.alloc_));
    for index in 0..clusters.len() {
        cluster_ids.push(format_in_!(&view_.alloc_, "cluster-{}", index + 1usize));
    }
    let mut cluster_of = vec![0usize; dense_count];
    for (cluster_index, cluster) in clusters.iter().enumerate() {
        for &member in cluster {
            cluster_of[member] = cluster_index;
        }
    }
    let modularity = if matches!(
        params_.cluster_,
        ClusterBy_::Louvain | ClusterBy_::Leiden
    ) {
        modularity_(weighted_adj, &cluster_of, params_.resolution_)
    } else {
        0.0
    };
    let mut scc_of = vec![0usize; dense_count];
    for (scc_index, scc) in sccs.iter().enumerate() {
        for &member in scc {
            scc_of[member] = scc_index;
        }
    }
    let mut scc_values: Vec<SccItem_<A>, A> = Vec::new_in(A::clone(&view_.alloc_));
    for (scc_index, scc) in sccs.iter().enumerate() {
        let cyclic = scc.len() > 1usize
            || scc.iter().any(|&member| directed[member].contains(&member));
        let mut members_: Vec<AbsString<A>, A> = Vec::new_in(A::clone(&view_.alloc_));
        for &member in scc {
            members_.push(node_path(member));
        }
        scc_values.push(SccItem_ {
            id_: format_in_!(&view_.alloc_, "scc-{}", scc_index + 1usize),
            size_: scc.len() as u64,
            cyclic_: cyclic,
            members_,
        });
    }
    Clustering_ {
        sccs_: sccs,
        clusters_: clusters,
        cluster_of_: cluster_of,
        cluster_ids_: cluster_ids,
        modularity_: modularity,
        scc_of_: scc_of,
        scc_values_: scc_values,
    }
}
