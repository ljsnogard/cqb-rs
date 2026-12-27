//! cqb_graph 的图算法：SCC、社区发现、模块度、边介数、路径与共变收集。

use core::alloc::AllocatorClone;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
};

use abs_str::String as AbsString;

use crate::alloc_util::{deque_in_, map_in_, set_in_, vec_in_, vec_resized_in_};

/// 第一遍 DFS 后序列。
pub(super) fn dfs_postorder_<A: AllocatorClone>(
    node_: usize,
    adjacency_: &[Vec<usize, A>],
    visited_: &mut [bool],
    order_: &mut Vec<usize, A>,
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
pub(super) fn dfs_reverse_<A: AllocatorClone>(
    node_: usize,
    reverse_: &[Vec<usize, A>],
    assigned_: &mut [bool],
    component_: &mut Vec<usize, A>,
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
pub(super) fn strongly_connected_<A: AllocatorClone>(
    adjacency_: &[Vec<usize, A>],
    alloc_: &A,
) -> Vec<Vec<usize, A>, A> {
    let n = adjacency_.len();
    let mut reverse: Vec<Vec<usize, A>, A> = vec_in_(alloc_);
    for _ in 0..n {
        reverse.push(Vec::new_in(A::clone(alloc_)));
    }
    for (node, nexts) in adjacency_.iter().enumerate() {
        for &next in nexts {
            reverse[next].push(node);
        }
    }
    let mut visited: Vec<bool, A> = vec_resized_in_(alloc_, n, false);
    let mut order: Vec<usize, A> = vec_in_(alloc_);
    for node in 0..n {
        dfs_postorder_(node, adjacency_, &mut visited, &mut order);
    }
    let mut assigned: Vec<bool, A> = vec_resized_in_(alloc_, n, false);
    let mut components: Vec<Vec<usize, A>, A> = vec_in_(alloc_);
    for node in order.into_iter().rev() {
        if assigned[node] {
            continue;
        }
        let mut component: Vec<usize, A> = vec_in_(alloc_);
        dfs_reverse_(node, &reverse, &mut assigned, &mut component);
        component.sort_unstable();
        components.push(component);
    }
    components
}

/// 计算无向连通分量。
pub(super) fn connected_components_<A: AllocatorClone>(
    adjacency_: &[Vec<usize, A>],
    alloc_: &A,
) -> Vec<Vec<usize, A>, A> {
    let n = adjacency_.len();
    let mut visited: Vec<bool, A> = vec_resized_in_(alloc_, n, false);
    let mut components: Vec<Vec<usize, A>, A> = vec_in_(alloc_);
    for start in 0..n {
        if visited[start] {
            continue;
        }
        let mut stack: Vec<usize, A> = vec_in_(alloc_);
        stack.push(start);
        visited[start] = true;
        let mut component: Vec<usize, A> = vec_in_(alloc_);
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
pub(super) fn induced_components_<A: AllocatorClone>(
    members_: &[usize],
    undirected_: &[Vec<usize, A>],
    member_flags_: &[bool],
    alloc_: &A,
) -> Vec<Vec<usize, A>, A> {
    let mut remaining: BTreeSet<usize, A> = set_in_(alloc_);
    for &member in members_ {
        remaining.insert(member);
    }
    let mut components: Vec<Vec<usize, A>, A> = vec_in_(alloc_);
    while let Some(&start) = remaining.iter().next() {
        let mut stack: Vec<usize, A> = vec_in_(alloc_);
        stack.push(start);
        remaining.remove(&start);
        let mut component: Vec<usize, A> = vec_in_(alloc_);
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

/// 枚举层图中的简单路径。
pub(super) fn dfs_layer_paths_<A: AllocatorClone>(
    current_: &str,
    adjacency_: &BTreeMap<AbsString<A>, BTreeSet<AbsString<A>, A>, A>,
    path_: &mut Vec<AbsString<A>, A>,
    out_: &mut Vec<Vec<AbsString<A>, A>, A>,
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
        dfs_layer_paths_(next.as_str(), adjacency_, path_, out_);
        path_.pop();
        if out_.len() >= 512usize {
            return;
        }
    }
}

/// 有向图边介数（Brandes 算法）。
pub(super) fn edge_betweenness_<A: AllocatorClone>(
    adjacency_: &[Vec<usize, A>],
    alloc_: &A,
) -> BTreeMap<(usize, usize), f64, A> {
    let n = adjacency_.len();
    let mut betweenness: BTreeMap<(usize, usize), f64, A> = map_in_(alloc_);
    for source in 0..n {
        let mut stack: Vec<usize, A> = vec_in_(alloc_);
        let mut predecessors: Vec<Vec<usize, A>, A> = vec_in_(alloc_);
        for _ in 0..n {
            predecessors.push(Vec::new_in(A::clone(alloc_)));
        }
        let mut sigma: Vec<f64, A> = vec_resized_in_(alloc_, n, 0.0_f64);
        sigma[source] = 1.0;
        let mut distance: Vec<i64, A> = vec_resized_in_(alloc_, n, -1i64);
        distance[source] = 0;
        let mut queue: VecDeque<usize, A> = deque_in_(alloc_);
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
        let mut delta: Vec<f64, A> = vec_resized_in_(alloc_, n, 0.0_f64);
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
pub(super) fn dfs_entry_paths_<A: AllocatorClone>(
    current_: usize,
    adjacency_: &[Vec<usize, A>],
    exits_: &[bool],
    max_length_: usize,
    max_paths_: usize,
    visited_: &mut [bool],
    path_: &mut Vec<usize, A>,
    out_: &mut Vec<Vec<usize, A>, A>,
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
///
/// 返回标准 `String` 集合：这是 `git` 子进程输出边界，调用方在构建共变集合时
/// 再转换为泛型结果使用的 `abs_str::String<A>`。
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
