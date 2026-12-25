//! cqb_graph 的图算法：SCC、社区发现、模块度、边介数、路径与共变收集。

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
};

use cqb_core::indexing::RelationKind;
use serde_json::{Value, json};

use crate::{
    graph::{EdgeData_, TypeNode_},
    params::AnalysisParams_,
};

/// 第一遍 DFS 后序列。
pub(super) fn dfs_postorder_(
    node_: usize,
    adjacency_: &[Vec<usize>],
    visited_: &mut [bool],
    order_: &mut Vec<usize>,
) {
    if visited_[node_] {
        return;
    }
    visited_[node_] = true;
    for &next in &adjacency_[node_] {
        dfs_postorder_(next, adjacency_, visited_, order_);
    }
    order_.push(node_);
}

/// 第二遍 DFS 收集一个强连通分量。
pub(super) fn dfs_reverse_(
    node_: usize,
    reverse_: &[Vec<usize>],
    assigned_: &mut [bool],
    component_: &mut Vec<usize>,
) {
    if assigned_[node_] {
        return;
    }
    assigned_[node_] = true;
    component_.push(node_);
    for &next in &reverse_[node_] {
        dfs_reverse_(next, reverse_, assigned_, component_);
    }
}

/// 计算有向图的强连通分量（Kosaraju）。
pub(super) fn strongly_connected_(adjacency_: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let n = adjacency_.len();
    let mut reverse = vec![Vec::new(); n];
    for (node, nexts) in adjacency_.iter().enumerate() {
        for &next in nexts {
            reverse[next].push(node);
        }
    }
    let mut visited = vec![false; n];
    let mut order = Vec::new();
    for node in 0..n {
        dfs_postorder_(node, adjacency_, &mut visited, &mut order);
    }
    let mut assigned = vec![false; n];
    let mut components = Vec::new();
    for node in order.into_iter().rev() {
        if assigned[node] {
            continue;
        }
        let mut component = Vec::new();
        dfs_reverse_(node, &reverse, &mut assigned, &mut component);
        component.sort_unstable();
        components.push(component);
    }
    components
}

/// 计算无向连通分量。
pub(super) fn connected_components_(adjacency_: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let n = adjacency_.len();
    let mut visited = vec![false; n];
    let mut components = Vec::new();
    for start in 0..n {
        if visited[start] {
            continue;
        }
        let mut stack = vec![start];
        visited[start] = true;
        let mut component = Vec::new();
        while let Some(node) = stack.pop() {
            component.push(node);
            for &next in &adjacency_[node] {
                if !visited[next] {
                    visited[next] = true;
                    stack.push(next);
                }
            }
        }
        component.sort_unstable();
        components.push(component);
    }
    components
}

/// 在给定成员集合内按无向边计算连通分量。
pub(super) fn induced_components_(
    members_: &[usize],
    undirected_: &[Vec<usize>],
    member_flags_: &[bool],
) -> Vec<Vec<usize>> {
    let mut remaining: BTreeSet<usize> = members_.iter().copied().collect();
    let mut components = Vec::new();
    while let Some(&start) = remaining.iter().next() {
        let mut stack = vec![start];
        remaining.remove(&start);
        let mut component = Vec::new();
        while let Some(node) = stack.pop() {
            component.push(node);
            for &next in &undirected_[node] {
                if member_flags_[next] && remaining.remove(&next) {
                    stack.push(next);
                }
            }
        }
        component.sort_unstable();
        components.push(component);
    }
    components
}

/// 边证据 JSON。
pub(super) fn edge_evidence_(edge_: &EdgeData_, nodes_: &[TypeNode_]) -> Value {
    json!({
        "source": nodes_[edge_.src_].full_path_,
        "target": nodes_[edge_.dst_].full_path_,
        "kind": edge_.kind_.name(),
        "file": edge_.sample_file_,
        "line": edge_.sample_line_,
        "column": edge_.sample_column_,
    })
}

/// 构造标签冲突条目。
pub(super) fn conflict_value_(
    kind_: &str,
    message_: String,
    types_: Vec<String>,
    layers_: Vec<String>,
    domains_: Vec<String>,
    clusters_: Vec<String>,
    evidence_: Vec<Value>,
) -> Value {
    json!({
        "kind": kind_,
        "message": message_,
        "types": types_,
        "layers": layers_,
        "domains": domains_,
        "clusters": clusters_,
        "evidence": evidence_,
    })
}

/// 枚举层图中的简单路径。
pub(super) fn dfs_layer_paths_(
    current_: &str,
    adjacency_: &BTreeMap<String, BTreeSet<String>>,
    path_: &mut Vec<String>,
    out_: &mut Vec<Vec<String>>,
) {
    if out_.len() >= 512usize {
        return;
    }
    if path_.len() >= 2usize {
        out_.push(path_.clone());
    }
    if path_.len() >= 32usize {
        return;
    }
    let Some(nexts) = adjacency_.get(current_) else {
        return;
    };
    for next in nexts {
        if path_.iter().any(|item| item == next) {
            continue;
        }
        path_.push(next.clone());
        dfs_layer_paths_(next, adjacency_, path_, out_);
        path_.pop();
        if out_.len() >= 512usize {
            return;
        }
    }
}

/// 返回关系种类的分析权重。
pub(super) fn kind_weight_(params_: &AnalysisParams_, kind_: RelationKind) -> f64 {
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

/// 有向图边介数（Brandes 算法）。
pub(super) fn edge_betweenness_(adjacency_: &[Vec<usize>]) -> BTreeMap<(usize, usize), f64> {
    let n = adjacency_.len();
    let mut betweenness: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for source in 0..n {
        let mut stack = Vec::new();
        let mut predecessors: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut sigma = vec![0.0_f64; n];
        sigma[source] = 1.0;
        let mut distance = vec![-1i64; n];
        distance[source] = 0;
        let mut queue = VecDeque::new();
        queue.push_back(source);
        while let Some(node) = queue.pop_front() {
            stack.push(node);
            for &next in &adjacency_[node] {
                if distance[next] < 0 {
                    distance[next] = distance[node] + 1;
                    queue.push_back(next);
                }
                if distance[next] == distance[node] + 1 {
                    sigma[next] += sigma[node];
                    predecessors[next].push(node);
                }
            }
        }
        let mut delta = vec![0.0_f64; n];
        while let Some(node) = stack.pop() {
            for &pred in &predecessors[node] {
                if sigma[node] > 0.0 {
                    let contribution = sigma[pred] / sigma[node] * (1.0 + delta[node]);
                    *betweenness.entry((pred, node)).or_insert(0.0) += contribution;
                    delta[pred] += contribution;
                }
            }
        }
    }
    betweenness
}

/// 从入口到出口枚举简单路径。
// 路径搜索参数较多且均为单次 DFS 上下文，保留显式参数便于审阅。
#[allow(clippy::too_many_arguments)]
pub(super) fn dfs_entry_paths_(
    current_: usize,
    adjacency_: &[Vec<usize>],
    exits_: &[bool],
    max_length_: usize,
    max_paths_: usize,
    visited_: &mut [bool],
    path_: &mut Vec<usize>,
    out_: &mut Vec<Vec<usize>>,
) {
    if out_.len() >= max_paths_ {
        return;
    }
    if exits_[current_] && path_.len() > 1usize {
        out_.push(path_.clone());
        return;
    }
    if path_.len() >= max_length_ {
        return;
    }
    for &next in &adjacency_[current_] {
        if visited_[next] {
            continue;
        }
        visited_[next] = true;
        path_.push(next);
        dfs_entry_paths_(
            next,
            adjacency_,
            exits_,
            max_length_,
            max_paths_,
            visited_,
            path_,
            out_,
        );
        path_.pop();
        visited_[next] = false;
        if out_.len() >= max_paths_ {
            return;
        }
    }
}

/// 从当前仓库 Git 历史收集最近若干提交的改动文件集合。
pub(super) fn collect_git_cochange_commits_(
    root_: &Path,
    max_commits_: usize,
) -> (Vec<BTreeSet<String>>, Option<String>) {
    if max_commits_ == 0usize {
        return (Vec::new(), None);
    }
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root_)
        .arg("log")
        .arg("-n")
        .arg(max_commits_.to_string())
        .arg("--name-only")
        .arg("--pretty=format:\u{1e}CQBCOMMIT")
        .output();
    let output = match output {
        Ok(output) if output.status.success() => output,
        Ok(output) => {
            return (
                Vec::new(),
                Some(format!("git log 退出码 {:?}", output.status.code())),
            );
        }
        Err(error) => return (Vec::new(), Some(format!("无法执行 git log：{error}"))),
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let mut commits = Vec::new();
    let mut current: BTreeSet<String> = BTreeSet::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line == "\u{1e}CQBCOMMIT" {
            if !current.is_empty() {
                commits.push(core::mem::take(&mut current));
            }
        } else {
            current.insert(line.to_string());
        }
    }
    if !current.is_empty() {
        commits.push(current);
    }
    (commits, None)
}
