//! cqb_graph 的图算法：SCC、社区发现、模块度、边介数、路径与共变收集。

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
};

use crate::{
    graph::{EdgeData_, TypeNode_},
    report::{EdgeEvidence_, LabelConflict_},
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

/// 边证据。
pub(super) fn edge_evidence_(edge_: &EdgeData_, nodes_: &[TypeNode_]) -> EdgeEvidence_ {
    EdgeEvidence_ {
        source_: nodes_[edge_.src_].full_path_.clone(),
        target_: nodes_[edge_.dst_].full_path_.clone(),
        kind_: edge_.kind_.name().to_string(),
        file_: edge_.sample_file_.clone(),
        line_: edge_.sample_line_,
        column_: edge_.sample_column_,
    }
}

/// 构造标签冲突条目。
pub(super) fn conflict_value_(
    kind_: &str,
    message_: String,
    types_: Vec<String>,
    layers_: Vec<String>,
    domains_: Vec<String>,
    clusters_: Vec<String>,
    evidence_: Vec<EdgeEvidence_>,
) -> LabelConflict_ {
    LabelConflict_ {
        kind_: kind_.to_string(),
        message_,
        types_,
        layers_,
        domains_,
        clusters_,
        evidence_,
    }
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
