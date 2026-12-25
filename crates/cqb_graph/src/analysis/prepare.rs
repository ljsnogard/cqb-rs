//! cqb_graph 架构分析的图投影、加权、共变、相似度与聚类准备。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::{
    algorithms::{connected_components_, strongly_connected_},
    community::{
        community_groups_, kind_weight_, leiden_communities_, louvain_communities_, modularity_,
    },
    contract::is_analysis_kind_,
    params::{AnalysisParams_, ClusterBy_},
};

use super::context::GraphView_;

/// 聚类与强连通分量结果。
struct Clustering_ {
    sccs_: Vec<Vec<usize>>,
    clusters_: Vec<Vec<usize>>,
    cluster_of_: Vec<usize>,
    cluster_ids_: Vec<String>,
    modularity_: f64,
    scc_of_: Vec<usize>,
    scc_values_: Vec<Value>,
}

/// 分析前的图准备结果。
pub(super) struct Prepared_ {
    pub(super) directed_: Vec<Vec<usize>>,
    pub(super) undirected_: Vec<Vec<usize>>,
    pub(super) weighted_pair_count_: usize,
    pub(super) weighted_adj_: Vec<BTreeMap<usize, f64>>,
    pub(super) cochange_pairs_: Vec<Value>,
    pub(super) similarity_values_: Vec<Value>,
    pub(super) sccs_: Vec<Vec<usize>>,
    pub(super) clusters_: Vec<Vec<usize>>,
    pub(super) cluster_of_: Vec<usize>,
    pub(super) cluster_ids_: Vec<String>,
    pub(super) modularity_: f64,
    pub(super) scc_of_: Vec<usize>,
    pub(super) scc_values_: Vec<Value>,
}

/// 执行分析前的图准备。
pub(super) fn prepare_graph_(
    view_: &GraphView_,
    params_: &AnalysisParams_,
    cochange_commits_: &[BTreeSet<String>],
) -> Prepared_ {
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
fn project_graph_(view_: &GraphView_) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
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
fn weighted_adjacency_(
    view_: &GraphView_,
    params_: &AnalysisParams_,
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

/// 计算共变并把它作为弱权重叠加到加权邻接表；返回共变对列表。
fn apply_cochange_(
    view_: &GraphView_,
    params_: &AnalysisParams_,
    cochange_commits_: &[BTreeSet<String>],
    weighted_adj: &mut [BTreeMap<usize, f64>],
) -> Vec<Value> {
    let dense_count = view_.dense_count_();
    let node_path = |dense: usize| view_.node_path_(dense);
    let path_to_dense: BTreeMap<String, usize> = (0..dense_count)
        .map(|dense| (node_path(dense), dense))
        .collect();
    let mut node_commit_counts = vec![0usize; dense_count];
    let mut pair_commit_counts: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for commit in cochange_commits_ {
        let changed: Vec<usize> = commit
            .iter()
            .filter_map(|path| path_to_dense.get(path).copied())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        for &node in &changed {
            node_commit_counts[node] += 1usize;
        }
        for left_index in 0..changed.len() {
            for right_index in left_index + 1usize..changed.len() {
                let pair = (changed[left_index], changed[right_index]);
                *pair_commit_counts.entry(pair).or_insert(0usize) += 1usize;
            }
        }
    }
    let mut cochange_entries: Vec<(f64, usize, usize, usize)> = Vec::new();
    for (&(left, right), &count) in &pair_commit_counts {
        let union = node_commit_counts[left] + node_commit_counts[right] - count;
        let jaccard = if union > 0usize {
            count as f64 / union as f64
        } else {
            0.0
        };
        cochange_entries.push((jaccard, count, left, right));
        if params_.cochange_weight_ > 0.0 && jaccard > 0.0 {
            let weight = params_.cochange_weight_ * jaccard;
            *weighted_adj[left].entry(right).or_insert(0.0) += weight;
            *weighted_adj[right].entry(left).or_insert(0.0) += weight;
        }
    }
    cochange_entries.sort_by(|left, right| {
        right
            .0
            .partial_cmp(&left.0)
            .unwrap_or(core::cmp::Ordering::Equal)
            .then_with(|| right.1.cmp(&left.1))
            .then_with(|| node_path(left.2).cmp(&node_path(right.2)))
            .then_with(|| node_path(left.3).cmp(&node_path(right.3)))
    });
    let cochange_pairs: Vec<Value> = cochange_entries
        .iter()
        .take(50usize)
        .map(|(jaccard, count, left, right)| {
            json!({
                "left": node_path(*left),
                "right": node_path(*right),
                "count": count,
                "jaccard": jaccard,
            })
        })
        .collect();
    cochange_pairs
}

/// 计算 Jaccard 与 Adamic-Adar 相似度 Top-N。
fn similarity_top_(
    view_: &GraphView_,
    params_: &AnalysisParams_,
    weighted_adj: &[BTreeMap<usize, f64>],
) -> Vec<Value> {
    let dense_count = view_.dense_count_();
    let node_path = |dense: usize| view_.node_path_(dense);
    let mut similarity_entries: Vec<(f64, f64, usize, usize)> = Vec::new();
    if dense_count <= 2000usize {
        for left in 0..dense_count {
            let left_neighbors: BTreeSet<usize> = weighted_adj[left]
                .keys()
                .copied()
                .filter(|&neighbor| neighbor != left)
                .collect();
            for right in left + 1usize..dense_count {
                let right_neighbors: BTreeSet<usize> = weighted_adj[right]
                    .keys()
                    .copied()
                    .filter(|&neighbor| neighbor != right)
                    .collect();
                if left_neighbors.is_empty() && right_neighbors.is_empty() {
                    continue;
                }
                let common: Vec<usize> = left_neighbors
                    .intersection(&right_neighbors)
                    .copied()
                    .collect();
                let union = left_neighbors.union(&right_neighbors).count();
                let jaccard = if union > 0usize {
                    common.len() as f64 / union as f64
                } else {
                    0.0
                };
                let adamic_adar: f64 = common
                    .iter()
                    .map(|&neighbor| {
                        let degree = weighted_adj[neighbor].len();
                        if degree > 1usize {
                            1.0 / (degree as f64).ln()
                        } else {
                            0.0
                        }
                    })
                    .sum();
                if jaccard > 0.0 || adamic_adar > 0.0 {
                    similarity_entries.push((jaccard, adamic_adar, left, right));
                }
            }
        }
        similarity_entries.sort_by(|left, right| {
            right
                .0
                .partial_cmp(&left.0)
                .unwrap_or(core::cmp::Ordering::Equal)
                .then_with(|| {
                    right
                        .1
                        .partial_cmp(&left.1)
                        .unwrap_or(core::cmp::Ordering::Equal)
                })
                .then_with(|| node_path(left.2).cmp(&node_path(right.2)))
                .then_with(|| node_path(left.3).cmp(&node_path(right.3)))
        });
        similarity_entries.truncate(params_.similarity_top_n_);
    }
    let similarity_values: Vec<Value> = similarity_entries
        .iter()
        .map(|(jaccard, adamic_adar, left, right)| {
            json!({
                "left": node_path(*left),
                "right": node_path(*right),
                "jaccard": jaccard,
                "adamic_adar": adamic_adar,
            })
        })
        .collect();
    similarity_values
}

/// 计算 SCC 与聚类结果。
fn clustering_(
    view_: &GraphView_,
    params_: &AnalysisParams_,
    directed_: &[Vec<usize>],
    undirected_: &[Vec<usize>],
    weighted_adj_: &[BTreeMap<usize, f64>],
) -> Clustering_ {
    let dense_count = view_.dense_count_();
    let node_path = |dense: usize| view_.node_path_(dense);
    let directed = directed_;
    let undirected = undirected_;
    let weighted_adj = weighted_adj_;
    let mut sccs = strongly_connected_(&directed);
    sccs.sort_by(|left, right| {
        right
            .len()
            .cmp(&left.len())
            .then_with(|| node_path(left[0]).cmp(&node_path(right[0])))
    });
    let mut clusters = match params_.cluster_ {
        ClusterBy_::Scc => sccs.clone(),
        ClusterBy_::Component => connected_components_(&undirected),
        ClusterBy_::Louvain => community_groups_(&louvain_communities_(
            &weighted_adj,
            params_.resolution_,
            params_.seed_,
            params_.min_cluster_size_,
        )),
        ClusterBy_::Leiden => community_groups_(&leiden_communities_(
            &weighted_adj,
            params_.resolution_,
            params_.seed_,
            params_.min_cluster_size_,
        )),
    };
    clusters.sort_by(|left, right| node_path(left[0]).cmp(&node_path(right[0])));
    let cluster_ids: Vec<String> = (0..clusters.len())
        .map(|index| format!("cluster-{}", index + 1usize))
        .collect();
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
        modularity_(&weighted_adj, &cluster_of, params_.resolution_)
    } else {
        0.0
    };
    let mut scc_of = vec![0usize; dense_count];
    for (scc_index, scc) in sccs.iter().enumerate() {
        for &member in scc {
            scc_of[member] = scc_index;
        }
    }
    let mut scc_values = Vec::new();
    for (scc_index, scc) in sccs.iter().enumerate() {
        let cyclic = scc.len() > 1usize
            || scc.iter().any(|&member| directed[member].contains(&member));
        scc_values.push(json!({
            "id": format!("scc-{}", scc_index + 1usize),
            "size": scc.len(),
            "cyclic": cyclic,
            "members": scc.iter().map(|&member| node_path(member)).collect::<Vec<_>>(),
        }));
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
