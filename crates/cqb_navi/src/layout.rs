//! cqb_graph 的径向布局与声明架构布局。

use core::alloc::AllocatorClone;
use std::{alloc::Global, f64::consts::PI};

use crate::{
    alloc_util::{
        collect_in_, deque_in_, hash_set_in_, vec_in_, vec_resized_in_,
    },
    graph::{EdgeData_, GraphStats_, TypeNode_},
};

/// 径向布局结果。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub(super) struct Layout_<A: AllocatorClone = Global> {
    pub(super) positions_: Vec<(f64, f64), A>,
    pub(super) virtual_root_: bool,
    pub(super) component_roots_: Vec<usize, A>,
    pub(super) max_radius_: f64,
}

/// 递归给 BFS 树节点分配角度区间。
pub(super) fn assign_angles_<A: AllocatorClone>(
    node_: usize,
    start_: f64,
    end_: f64,
    children_: &[Vec<usize, A>],
    subtree_: &[usize],
    angles_: &mut [f64],
) {
    angles_[node_] = (start_ + end_) / 2.0;
    let children = &children_[node_];
    if children.is_empty() {
        return;
    }
    let total: usize = children.iter().map(|child| subtree_[*child]).sum();
    let mut cursor = start_;
    for child in children {
        let span = if total == 0 {
            0.0
        } else {
            (end_ - start_) * subtree_[*child] as f64 / total as f64
        };
        assign_angles_(*child, cursor, cursor + span, children_, subtree_, angles_);
        cursor += span;
    }
}

/// 计算径向树布局：根/组件角区间、深度、半径与节点位置。
pub(super) fn layout_radial_<A: AllocatorClone>(
    nodes_: &[TypeNode_<A>],
    edges_: &[EdgeData_<A>],
    stats_: &mut GraphStats_<A>,
    alloc_: &A,
) -> Layout_<A> {
    let n = nodes_.len();
    let mut adjacency: Vec<Vec<usize, A>, A> = vec_in_(alloc_);
    for _ in 0..n {
        adjacency.push(Vec::new_in(A::clone(alloc_)));
    }
    for edge in edges_ {
        if edge.src_ != edge.dst_ {
            adjacency[edge.src_].push(edge.dst_);
            adjacency[edge.dst_].push(edge.src_);
        }
    }
    for list in &mut adjacency {
        list.sort_unstable();
        list.dedup();
    }
    let mut components: Vec<Vec<usize, A>, A> = vec_in_(alloc_);
    let mut comp_id: Vec<usize, A> = vec_resized_in_(alloc_, n, usize::MAX);
    for start in 0..n {
        if comp_id[start] != usize::MAX {
            continue;
        }
        let id = components.len();
        let mut stack: Vec<usize, A> = vec_in_(alloc_);
        stack.push(start);
        comp_id[start] = id;
        let mut component: Vec<usize, A> = vec_in_(alloc_);
        while let Some(node) = stack.pop() {
            component.push(node);
            for &next in &adjacency[node] {
                if comp_id[next] == usize::MAX {
                    comp_id[next] = id;
                    stack.push(next);
                }
            }
        }
        component.sort_unstable();
        components.push(component);
    }
    stats_.components_ = components.len();
    stats_.isolated_nodes_ = (0..n).filter(|&node| adjacency[node].is_empty()).count();
    let isolated: Vec<usize, A> =
        collect_in_(alloc_, (0..n).filter(|&node| adjacency[node].is_empty()));
    let is_isolated: Vec<bool, A> = {
        let mut flags: Vec<bool, A> = vec_resized_in_(alloc_, n, false);
        for &node in &isolated {
            flags[node] = true;
        }
        flags
    };
    let mut components: Vec<Vec<usize, A>, A> = collect_in_(
        alloc_,
        components
            .into_iter()
            .filter(|component| !is_isolated[component[0]]),
    );
    components.sort_by(|left, right| {
        right
            .len()
            .cmp(&left.len())
            .then_with(|| nodes_[left[0]].full_path_.cmp(&nodes_[right[0]].full_path_))
    });
    let virtual_root = components.len() > 1;
    let root_offset = usize::from(virtual_root);
    let count_components = components.len().max(1);
    let gap = if components.len() > 1 {
        4.0_f64
    } else {
        0.0_f64
    };
    let usable = (360.0 - gap * count_components as f64).max(1.0);
    let total_weight: f64 = components
        .iter()
        .map(|component| component.len().max(1) as f64)
        .sum();
    let mut cursor = -90.0_f64;
    let mut parent: Vec<usize, A> = vec_resized_in_(alloc_, n, usize::MAX);
    let mut depth: Vec<usize, A> = vec_resized_in_(alloc_, n, 0usize);
    let mut children: Vec<Vec<usize, A>, A> = vec_in_(alloc_);
    for _ in 0..n {
        children.push(Vec::new_in(A::clone(alloc_)));
    }
    let mut component_roots: Vec<usize, A> = vec_in_(alloc_);
    let mut angles: Vec<f64, A> = vec_resized_in_(alloc_, n, 0.0_f64);
    let mut max_depth = 0usize;
    for component in &components {
        let root = *component
            .iter()
            .max_by(|left, right| {
                adjacency[**left]
                    .len()
                    .cmp(&adjacency[**right].len())
                    .then_with(|| nodes_[**right].full_path_.cmp(&nodes_[**left].full_path_))
            })
            .expect("component is nonempty");
        component_roots.push(root);
        let span = usable * component.len().max(1) as f64 / total_weight;
        let start = cursor;
        let end = cursor + span;
        cursor = end + gap;
        // BFS tree for this component.
        let mut queue = deque_in_(alloc_);
        let mut seen = hash_set_in_(alloc_);
        queue.push_back(root);
        seen.insert(root);
        let mut order: Vec<usize, A> = vec_in_(alloc_);
        while let Some(node) = queue.pop_front() {
            order.push(node);
            for &next in &adjacency[node] {
                if seen.insert(next) {
                    parent[next] = node;
                    depth[next] = depth[node] + 1;
                    children[node].push(next);
                    queue.push_back(next);
                }
            }
        }
        for list in &mut children {
            list.clear();
        }
        // Rebuild children for this component in BFS order to keep deterministic order.
        for &node in &order {
            if node != root {
                children[parent[node]].push(node);
            }
        }
        let mut subtree: Vec<usize, A> = vec_resized_in_(alloc_, n, 0usize);
        for &node in order.iter().rev() {
            subtree[node] = 1 + children[node]
                .iter()
                .map(|child| subtree[*child])
                .sum::<usize>();
        }
        assign_angles_(root, start, end, &children, &subtree, &mut angles);
        for &node in &order {
            depth[node] += root_offset;
            max_depth = max_depth.max(depth[node]);
        }
    }
    // Reset children/parent arrays for nodes in later components? BFS above cleared children for all,
    // which would wipe previous components; recompute tree is not needed after angles/subtree.
    let mut counts: Vec<usize, A> = vec_resized_in_(alloc_, max_depth + 1, 0usize);
    for &node in &depth {
        counts[node] += 1;
    }
    let mut radii: Vec<f64, A> = vec_resized_in_(alloc_, max_depth + 1, 0.0_f64);
    let mut previous = 0.0_f64;
    for (level, count) in counts.iter().enumerate().skip(1) {
        let needed = *count as f64 * 40.0 / (2.0 * PI) + 60.0;
        let radius = (previous + 145.0).max(needed).max(120.0);
        radii[level] = radius;
        previous = radius;
    }
    let mut positions: Vec<(f64, f64), A> = vec_resized_in_(alloc_, n, (0.0, 0.0));
    for node in 0..n {
        if !is_isolated[node] {
            let radius = radii[depth[node]];
            let angle = angles[node].to_radians();
            positions[node] = (radius * angle.cos(), radius * angle.sin());
        }
    }
    let isolated_radius = if isolated.is_empty() {
        0.0
    } else {
        let needed = isolated.len() as f64 * 48.0 / (2.0 * PI) + 70.0;
        if components.is_empty() {
            needed.max(140.0)
        } else {
            previous + 150.0
        }
    };
    if !isolated.is_empty() {
        for (index, &node) in isolated.iter().enumerate() {
            let angle = -PI / 2.0 + 2.0 * PI * index as f64 / isolated.len() as f64;
            positions[node] = (isolated_radius * angle.cos(), isolated_radius * angle.sin());
        }
    }
    let max_radius = previous.max(isolated_radius);
    stats_.max_depth_ = max_depth;
    Layout_ {
        positions_: positions,
        virtual_root_: virtual_root,
        component_roots_: component_roots,
        max_radius_: max_radius,
    }
}
