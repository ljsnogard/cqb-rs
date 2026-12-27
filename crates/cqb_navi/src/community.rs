//! cqb_graph 的社区发现算法：权重、Louvain、Leiden 与模块度。

use core::alloc::AllocatorClone;
use std::collections::{BTreeMap, BTreeSet};

use cqb_core::indexing::RelationKind;

use crate::{
    alloc_util::{
        collect_in_, map_in_, set_in_, vec_in_, vec_resized_in_, vec_with_capacity_in_,
    },
    params::AnalysisParams_,
};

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
pub(super) fn shuffle_order_<A: AllocatorClone>(
    n_: usize,
    state_: &mut u64,
    alloc_: &A,
) -> Vec<usize, A> {
    let mut order: Vec<usize, A> = vec_with_capacity_in_(alloc_, n_);
    order.extend(0..n_);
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
pub(super) fn normalize_communities_<A: AllocatorClone>(
    membership_: &[usize],
    alloc_: &A,
) -> (Vec<usize, A>, usize) {
    let mut ids: BTreeSet<usize, A> = set_in_(alloc_);
    for &id in membership_ {
        ids.insert(id);
    }
    let mut mapping: BTreeMap<usize, usize, A> = map_in_(alloc_);
    for (new_id, old_id) in ids.into_iter().enumerate() {
        mapping.insert(old_id, new_id);
    }
    let mut normalized: Vec<usize, A> =
        vec_with_capacity_in_(alloc_, membership_.len());
    for old_id in membership_ {
        normalized.push(mapping.get(old_id).copied().unwrap_or(0usize));
    }
    (normalized, mapping.len())
}

/// 把社区成员向量转换为按节点编号排序的簇列表。
pub(super) fn community_groups_<A: AllocatorClone>(
    membership_: &[usize],
    alloc_: &A,
) -> Vec<Vec<usize, A>, A> {
    let (normalized, count) = normalize_communities_(membership_, alloc_);
    let mut groups: Vec<Vec<usize, A>, A> = vec_with_capacity_in_(alloc_, count);
    for _ in 0..count {
        groups.push(Vec::new_in(A::clone(alloc_)));
    }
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
pub(super) fn louvain_local_moving_<A: AllocatorClone>(
    graph_: &[BTreeMap<usize, f64, A>],
    resolution_: f64,
    seed_: u64,
    alloc_: &A,
) -> (Vec<usize, A>, usize) {
    let n = graph_.len();
    if n == 0usize {
        return (Vec::new_in(A::clone(alloc_)), 0usize);
    }
    let mut community: Vec<usize, A> = collect_in_(alloc_, 0..n);
    let mut community_degree: Vec<f64, A> = vec_with_capacity_in_(alloc_, n);
    for neighbors in graph_ {
        community_degree.push(neighbors.values().sum());
    }
    let total_degree: f64 = community_degree.iter().sum();
    if total_degree <= 0.0 {
        return (community, n);
    }
    let mut state = seed_ ^ 0x9e37_79b9_7f4a_7c15u64;
    for _ in 0..64usize {
        let order = shuffle_order_(n, &mut state, alloc_);
        let mut improved = false;
        for &node in &order {
            let current = community[node];
            let ki = community_degree[node];
            let mut neighbor_weights: BTreeMap<usize, f64, A> = map_in_(alloc_);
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
    normalize_communities_(&community, alloc_)
}

/// 按社区划分聚合加权无向图（忽略社区内部边）。
pub(super) fn aggregate_graph_<A: AllocatorClone>(
    graph_: &[BTreeMap<usize, f64, A>],
    assign_: &[usize],
    count_: usize,
    alloc_: &A,
) -> Vec<BTreeMap<usize, f64, A>, A> {
    let mut new_graph: Vec<BTreeMap<usize, f64, A>, A> =
        vec_with_capacity_in_(alloc_, count_);
    for _ in 0..count_ {
        new_graph.push(BTreeMap::new_in(A::clone(alloc_)));
    }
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
pub(super) fn merge_small_communities_<A: AllocatorClone>(
    graph_: &[BTreeMap<usize, f64, A>],
    membership_: Vec<usize, A>,
    min_size_: usize,
    alloc_: &A,
) -> Vec<usize, A> {
    if min_size_ <= 1usize || membership_.is_empty() {
        return membership_;
    }
    let mut membership = membership_;
    loop {
        let mut sizes: BTreeMap<usize, usize, A> = map_in_(alloc_);
        for &community in &membership {
            *sizes.entry(community).or_insert(0usize) += 1usize;
        }
        let mut candidates: Vec<usize, A> = vec_in_(alloc_);
        for (&community, &size) in &sizes {
            if size < min_size_ {
                candidates.push(community);
            }
        }
        if candidates.is_empty() {
            break;
        }
        let mut merged = false;
        for small in candidates {
            let mut members: Vec<usize, A> = vec_in_(alloc_);
            for (node, &community) in membership.iter().enumerate() {
                if community == small {
                    members.push(node);
                }
            }
            if members.is_empty() {
                continue;
            }
            let mut weights: BTreeMap<usize, f64, A> = map_in_(alloc_);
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
    normalize_communities_(&membership, alloc_).0
}

/// Louvain 社区发现，返回每个节点的社区编号。
pub(super) fn louvain_communities_<A: AllocatorClone>(
    graph_: &[BTreeMap<usize, f64, A>],
    resolution_: f64,
    seed_: u64,
    min_size_: usize,
    alloc_: &A,
) -> Vec<usize, A> {
    let n = graph_.len();
    if n == 0usize {
        return Vec::new_in(A::clone(alloc_));
    }
    let mut membership: Vec<usize, A> = collect_in_(alloc_, 0..n);
    let mut current_graph: Vec<BTreeMap<usize, f64, A>, A> =
        collect_in_(alloc_, graph_.iter().cloned());
    for level in 0..=n {
        let (assign, count) = louvain_local_moving_(
            &current_graph,
            resolution_,
            seed_.wrapping_add(level as u64),
            alloc_,
        );
        for item in &mut membership {
            *item = assign[*item];
        }
        if count == 0usize || count == current_graph.len() {
            break;
        }
        current_graph = aggregate_graph_(&current_graph, &assign, count, alloc_);
    }
    let membership = merge_small_communities_(graph_, membership, min_size_, alloc_);
    normalize_communities_(&membership, alloc_).0
}

/// Leiden 连通细化：把每个粗社区拆成连通分量。
pub(super) fn connected_refine_<A: AllocatorClone>(
    graph_: &[BTreeMap<usize, f64, A>],
    assign_: &[usize],
    count_: usize,
    alloc_: &A,
) -> (Vec<usize, A>, usize) {
    let n = graph_.len();
    let mut refined: Vec<usize, A> = vec_resized_in_(alloc_, n, usize::MAX);
    let mut refined_count = 0usize;
    for coarse in 0..count_ {
        for start in 0..n {
            if assign_[start] != coarse || refined[start] != usize::MAX {
                continue;
            }
            let id = refined_count;
            refined_count += 1usize;
            let mut stack: Vec<usize, A> = vec_in_(alloc_);
            stack.push(start);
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
pub(super) fn leiden_communities_<A: AllocatorClone>(
    graph_: &[BTreeMap<usize, f64, A>],
    resolution_: f64,
    seed_: u64,
    min_size_: usize,
    alloc_: &A,
) -> Vec<usize, A> {
    let n = graph_.len();
    if n == 0usize {
        return Vec::new_in(A::clone(alloc_));
    }
    let mut membership: Vec<usize, A> = collect_in_(alloc_, 0..n);
    let mut current_graph: Vec<BTreeMap<usize, f64, A>, A> =
        collect_in_(alloc_, graph_.iter().cloned());
    for level in 0..=n {
        let (coarse, coarse_count) = louvain_local_moving_(
            &current_graph,
            resolution_,
            seed_.wrapping_add(level as u64),
            alloc_,
        );
        let (refined, refined_count) =
            connected_refine_(&current_graph, &coarse, coarse_count, alloc_);
        for item in &mut membership {
            *item = refined[*item];
        }
        if refined_count == 0usize || refined_count == current_graph.len() {
            break;
        }
        current_graph = aggregate_graph_(&current_graph, &refined, refined_count, alloc_);
    }
    let membership = merge_small_communities_(graph_, membership, min_size_, alloc_);
    normalize_communities_(&membership, alloc_).0
}

/// 计算加权无向图的模块度。
pub(super) fn modularity_<A: AllocatorClone>(
    graph_: &[BTreeMap<usize, f64, A>],
    membership_: &[usize],
    resolution_: f64,
    alloc_: &A,
) -> f64 {
    let mut total_weight = 0.0_f64;
    let mut community_internal: BTreeMap<usize, f64, A> = map_in_(alloc_);
    let mut community_degree: BTreeMap<usize, f64, A> = map_in_(alloc_);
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
