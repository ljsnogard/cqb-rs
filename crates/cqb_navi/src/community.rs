//! cqb_graph 的社区发现算法：权重、Louvain、Leiden 与模块度。

use core::alloc::AllocatorClone;
use std::collections::{BTreeMap, BTreeSet};

use cqb_core::indexing::RelationKind;

use crate::params::AnalysisParams_;

/// 返回关系种类的分析权重。
pub(super) fn kind_weight_<A: AllocatorClone>(
    params_: &AnalysisParams_<A>,
    kind_: RelationKind,
) -> f64 {
    params_
        .weights_
        .get(kind_.name())
        .copied()
        .unwrap_or(0.0)
}

/// 使用 LCG 生成确定性的洗牌顺序。
pub(super) fn shuffle_order_(n_: usize, state_: &mut u64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..n_).collect();
    for index in (1..n_).rev() {
        *state_ = state_
            .wrapping_mul(6364136223846793005u64)
            .wrapping_add(1442695040888963407u64);
        let next = ((*state_ >> 33) as usize) % (index + 1usize);
        order.swap(index, next);
    }
    order
}

/// 把社区 id 规范化为连续编号。
pub(super) fn normalize_communities_(membership_: &[usize]) -> (Vec<usize>, usize) {
    let ids: Vec<usize> = membership_
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut mapping: BTreeMap<usize, usize> = BTreeMap::new();
    for (new_id, old_id) in ids.into_iter().enumerate() {
        mapping.insert(old_id, new_id);
    }
    let normalized: Vec<usize> = membership_
        .iter()
        .map(|old_id| mapping.get(old_id).copied().unwrap_or(0usize))
        .collect();
    (normalized, mapping.len())
}

/// 把社区成员向量转换为按节点编号排序的簇列表。
pub(super) fn community_groups_(membership_: &[usize]) -> Vec<Vec<usize>> {
    let (normalized, count) = normalize_communities_(membership_);
    let mut groups: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (node, community) in normalized.into_iter().enumerate() {
        groups
            .get_mut(community)
            .expect("社区编号应在范围内")
            .push(node);
    }
    groups.retain(|group| !group.is_empty());
    groups
}

/// Louvain 局部移动阶段：返回每个节点的社区编号与社区数量。
pub(super) fn louvain_local_moving_(
    graph_: &[BTreeMap<usize, f64>],
    resolution_: f64,
    seed_: u64,
) -> (Vec<usize>, usize) {
    let n = graph_.len();
    if n == 0usize {
        return (Vec::new(), 0usize);
    }
    let mut community: Vec<usize> = (0..n).collect();
    let mut community_degree: Vec<f64> = graph_
        .iter()
        .map(|neighbors| neighbors.values().sum())
        .collect();
    let total_degree: f64 = community_degree.iter().sum();
    if total_degree <= 0.0 {
        return (community, n);
    }
    let mut state = seed_ ^ 0x9e37_79b9_7f4a_7c15u64;
    for _ in 0..64usize {
        let order = shuffle_order_(n, &mut state);
        let mut improved = false;
        for &node in &order {
            let current = community[node];
            let ki = community_degree[node];
            let mut neighbor_weights: BTreeMap<usize, f64> = BTreeMap::new();
            for (&neighbor, &weight) in &graph_[node] {
                if neighbor == node {
                    continue;
                }
                *neighbor_weights
                    .entry(community[neighbor])
                    .or_insert(0.0) += weight;
            }
            community_degree[current] -= ki;
            let mut best = current;
            let mut best_gain = neighbor_weights.get(&current).copied().unwrap_or(0.0)
                - resolution_ * ki * community_degree[current] / total_degree;
            for (&candidate, &weight) in &neighbor_weights {
                if candidate == current {
                    continue;
                }
                let gain = weight
                    - resolution_ * ki * community_degree[candidate] / total_degree;
                if gain > best_gain + 1e-12 {
                    best = candidate;
                    best_gain = gain;
                }
            }
            community_degree[best] += ki;
            if best != current {
                community[node] = best;
                improved = true;
            }
        }
        if !improved {
            break;
        }
    }
    normalize_communities_(&community)
}

/// 按社区划分聚合加权无向图（忽略社区内部边）。
pub(super) fn aggregate_graph_(
    graph_: &[BTreeMap<usize, f64>],
    assign_: &[usize],
    count_: usize,
) -> Vec<BTreeMap<usize, f64>> {
    let mut new_graph: Vec<BTreeMap<usize, f64>> = vec![BTreeMap::new(); count_];
    for (left, neighbors) in graph_.iter().enumerate() {
        for (&right, &weight) in neighbors {
            if left >= right {
                continue;
            }
            let left_community = assign_.get(left).copied().unwrap_or(0usize);
            let right_community = assign_.get(right).copied().unwrap_or(0usize);
            if left_community == right_community {
                continue;
            }
            *new_graph[left_community]
                .entry(right_community)
                .or_insert(0.0) += weight;
            *new_graph[right_community]
                .entry(left_community)
                .or_insert(0.0) += weight;
        }
    }
    new_graph
}

/// 合并小于最小规模的社区到连接权重最大的相邻社区。
pub(super) fn merge_small_communities_(
    graph_: &[BTreeMap<usize, f64>],
    membership_: Vec<usize>,
    min_size_: usize,
) -> Vec<usize> {
    if min_size_ <= 1usize || membership_.is_empty() {
        return membership_;
    }
    let mut membership = membership_;
    loop {
        let mut sizes: BTreeMap<usize, usize> = BTreeMap::new();
        for &community in &membership {
            *sizes.entry(community).or_insert(0usize) += 1usize;
        }
        let candidates: Vec<usize> = sizes
            .iter()
            .filter(|(_, size)| **size < min_size_)
            .map(|(&community, _)| community)
            .collect();
        if candidates.is_empty() {
            break;
        }
        let mut merged = false;
        for small in candidates {
            let members: Vec<usize> = membership
                .iter()
                .enumerate()
                .filter(|(_, community)| **community == small)
                .map(|(node, _)| node)
                .collect();
            if members.is_empty() {
                continue;
            }
            let mut weights: BTreeMap<usize, f64> = BTreeMap::new();
            for &node in &members {
                for (&neighbor, &weight) in &graph_[node] {
                    let community = membership[neighbor];
                    if community != small {
                        *weights.entry(community).or_insert(0.0) += weight;
                    }
                }
            }
            let target = weights
                .iter()
                .max_by(|left, right| {
                    left.1
                        .partial_cmp(right.1)
                        .unwrap_or(core::cmp::Ordering::Equal)
                        .then_with(|| right.0.cmp(left.0))
                })
                .map(|(&community, _)| community);
            let Some(target) = target else {
                continue;
            };
            for &node in &members {
                membership[node] = target;
            }
            merged = true;
        }
        if !merged {
            break;
        }
    }
    normalize_communities_(&membership).0
}

/// Louvain 社区发现，返回每个节点的社区编号。
pub(super) fn louvain_communities_(
    graph_: &[BTreeMap<usize, f64>],
    resolution_: f64,
    seed_: u64,
    min_size_: usize,
) -> Vec<usize> {
    let n = graph_.len();
    if n == 0usize {
        return Vec::new();
    }
    let mut membership: Vec<usize> = (0..n).collect();
    let mut current_graph = graph_.to_vec();
    for level in 0..=n {
        let (assign, count) = louvain_local_moving_(
            &current_graph,
            resolution_,
            seed_.wrapping_add(level as u64),
        );
        for item in &mut membership {
            *item = assign[*item];
        }
        if count == 0usize || count == current_graph.len() {
            break;
        }
        current_graph = aggregate_graph_(&current_graph, &assign, count);
    }
    let membership = merge_small_communities_(graph_, membership, min_size_);
    normalize_communities_(&membership).0
}

/// Leiden 连通细化：把每个粗社区拆成连通分量。
pub(super) fn connected_refine_(
    graph_: &[BTreeMap<usize, f64>],
    assign_: &[usize],
    count_: usize,
) -> (Vec<usize>, usize) {
    let n = graph_.len();
    let mut refined = vec![usize::MAX; n];
    let mut refined_count = 0usize;
    for coarse in 0..count_ {
        for start in 0..n {
            if assign_[start] != coarse || refined[start] != usize::MAX {
                continue;
            }
            let id = refined_count;
            refined_count += 1usize;
            let mut stack = vec![start];
            while let Some(node) = stack.pop() {
                if refined[node] != usize::MAX {
                    continue;
                }
                refined[node] = id;
                for &neighbor in graph_[node].keys() {
                    if assign_[neighbor] == coarse && refined[neighbor] == usize::MAX {
                        stack.push(neighbor);
                    }
                }
            }
        }
    }
    (refined, refined_count)
}

/// 加权 Leiden（局部移动 + 连通细化 + 聚合），返回每个节点的社区编号。
pub(super) fn leiden_communities_(
    graph_: &[BTreeMap<usize, f64>],
    resolution_: f64,
    seed_: u64,
    min_size_: usize,
) -> Vec<usize> {
    let n = graph_.len();
    if n == 0usize {
        return Vec::new();
    }
    let mut membership: Vec<usize> = (0..n).collect();
    let mut current_graph = graph_.to_vec();
    for level in 0..=n {
        let (coarse, coarse_count) = louvain_local_moving_(
            &current_graph,
            resolution_,
            seed_.wrapping_add(level as u64),
        );
        let (refined, refined_count) =
            connected_refine_(&current_graph, &coarse, coarse_count);
        for item in &mut membership {
            *item = refined[*item];
        }
        if refined_count == 0usize || refined_count == current_graph.len() {
            break;
        }
        current_graph = aggregate_graph_(&current_graph, &refined, refined_count);
    }
    let membership = merge_small_communities_(graph_, membership, min_size_);
    normalize_communities_(&membership).0
}

/// 计算加权无向图的模块度。
pub(super) fn modularity_(
    graph_: &[BTreeMap<usize, f64>],
    membership_: &[usize],
    resolution_: f64,
) -> f64 {
    let mut total_weight = 0.0_f64;
    let mut community_internal: BTreeMap<usize, f64> = BTreeMap::new();
    let mut community_degree: BTreeMap<usize, f64> = BTreeMap::new();
    for (node, neighbors) in graph_.iter().enumerate() {
        let community = membership_.get(node).copied().unwrap_or(0usize);
        let degree: f64 = neighbors.values().sum();
        *community_degree.entry(community).or_insert(0.0) += degree;
        for (&neighbor, &weight) in neighbors {
            if node < neighbor {
                total_weight += weight;
                if community == membership_.get(neighbor).copied().unwrap_or(0usize) {
                    *community_internal.entry(community).or_insert(0.0) += weight;
                }
            }
        }
    }
    if total_weight <= 0.0 {
        return 0.0;
    }
    let mut score = 0.0_f64;
    for (community, degree) in &community_degree {
        let internal = community_internal.get(community).copied().unwrap_or(0.0);
        let term = degree / (2.0 * total_weight);
        score += internal / total_weight - resolution_ * term * term;
    }
    score
}
