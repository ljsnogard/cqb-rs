//! cqb_graph 的径向布局与声明架构布局。

use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    f64::consts::PI,
};

use crate::{
    contract::ArchContract_,
    graph::{EdgeData_, GraphStats_, TypeNode_},
};

/// 径向布局结果。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub(super) struct Layout_ {
    pub(super) positions_: Vec<(f64, f64)>,
    pub(super) virtual_root_: bool,
    pub(super) component_roots_: Vec<usize>,
    pub(super) max_radius_: f64,
}

/// 声明架构布局中的一个层环。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub(super) struct ArchRing_ {
    /// 环半径。
    pub(super) radius_: f64,
    /// 该深度包含的 layer 标签列表的可读说明。
    pub(super) label_: String,
}

/// 声明架构布局中的一个 ability 扇区。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub(super) struct ArchSector_ {
    /// ability 名称。
    pub(super) label_: String,
    /// 起始角度（弧度，标准 SVG 坐标系）。
    pub(super) start_: f64,
    /// 结束角度（弧度）。
    pub(super) end_: f64,
    /// 扇区内节点数。
    pub(super) count_: usize,
}

/// 声明架构布局结果。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub(super) struct ArchitectureLayout_ {
    /// 每个节点相对图心的坐标。
    pub(super) positions_: Vec<(f64, f64)>,
    /// 由内到外的 layer 环。
    pub(super) rings_: Vec<ArchRing_>,
    /// ability 扇区。
    pub(super) sectors_: Vec<ArchSector_>,
    /// 无标签/测试/关联类型环半径。
    pub(super) unclassified_radius_: Option<f64>,
    /// 外部 crate 最外环半径。
    pub(super) external_radius_: Option<f64>,
    /// 最大半径（用于计算画布尺寸）。
    pub(super) max_radius_: f64,
}


/// 递归给 BFS 树节点分配角度区间。
pub(super) fn assign_angles_(
    node_: usize,
    start_: f64,
    end_: f64,
    children_: &[Vec<usize>],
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
pub(super) fn layout_radial_(nodes_: &[TypeNode_], edges_: &[EdgeData_], stats_: &mut GraphStats_) -> Layout_ {
    let n = nodes_.len();
    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); n];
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
    let mut components: Vec<Vec<usize>> = Vec::new();
    let mut comp_id = vec![usize::MAX; n];
    for start in 0..n {
        if comp_id[start] != usize::MAX {
            continue;
        }
        let id = components.len();
        let mut stack = vec![start];
        comp_id[start] = id;
        let mut component = Vec::new();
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
    let isolated: Vec<usize> = (0..n).filter(|&node| adjacency[node].is_empty()).collect();
    let is_isolated: Vec<bool> = {
        let mut flags = vec![false; n];
        for &node in &isolated {
            flags[node] = true;
        }
        flags
    };
    let mut components: Vec<Vec<usize>> = components
        .into_iter()
        .filter(|component| !is_isolated[component[0]])
        .collect();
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
    let mut parent = vec![usize::MAX; n];
    let mut depth = vec![0usize; n];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut component_roots = Vec::new();
    let mut angles = vec![0.0_f64; n];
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
        let mut queue = VecDeque::new();
        let mut seen = HashSet::new();
        queue.push_back(root);
        seen.insert(root);
        let mut order = Vec::new();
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
        let mut subtree = vec![0usize; n];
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
    let mut counts = vec![0usize; max_depth + 1];
    for &node in &depth {
        counts[node] += 1;
    }
    let mut radii = vec![0.0_f64; max_depth + 1];
    let mut previous = 0.0_f64;
    for (level, count) in counts.iter().enumerate().skip(1) {
        let needed = *count as f64 * 40.0 / (2.0 * PI) + 60.0;
        let radius = (previous + 145.0).max(needed).max(120.0);
        radii[level] = radius;
        previous = radius;
    }
    let mut positions: Vec<(f64, f64)> = (0..n).map(|_| (0.0, 0.0)).collect();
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
    stats_.layout_root_ = virtual_root;
    stats_.max_depth_ = max_depth;
    Layout_ {
        positions_: positions,
        virtual_root_: virtual_root,
        component_roots_: component_roots,
        max_radius_: max_radius,
    }
}

/// 由契约层依赖 DAG 计算每层的最长路径深度（内层 = 0）。
pub(super) fn layer_depths_(contract_: &ArchContract_) -> BTreeMap<String, usize> {
    let mut depths: BTreeMap<String, usize> = contract_
        .layer_dependencies_
        .keys()
        .cloned()
        .map(|layer| (layer, 0usize))
        .collect();
    let rounds = depths.len().max(1usize);
    for _ in 0..rounds {
        for (layer, dependencies) in &contract_.layer_dependencies_ {
            let mut depth = 0usize;
            for dependency in dependencies {
                if let Some(dependency_depth) = depths.get(dependency).copied() {
                    depth = depth.max(dependency_depth + 1usize);
                }
            }
            depths.insert(layer.clone(), depth);
        }
    }
    depths
}

/// 声明架构布局：半径按 layer 深度分环、角度按 ability 分扇区、节点颜色由 domain 决定。
///
/// 主 ability 来自 `sector_ability_`（由 domain 内类型/函数多数 ability 计算）；
/// 无标签测试/关联类型放在独立外环，外部 crate 放在最外环。
pub(super) fn layout_architecture_(
    nodes_: &[TypeNode_],
    contract_: &ArchContract_,
) -> ArchitectureLayout_ {
    const BASE_RADIUS: f64 = 120.0_f64;
    const RING_STEP: f64 = 160.0_f64;
    const MIN_ARC: f64 = 24.0_f64;
    const FIXED_ABILITIES: [&str; 7] = [
        "model",
        "scan",
        "analyze",
        "report",
        "indexing",
        "search",
        "serve",
    ];
    let layer_depths = layer_depths_(contract_);
    let max_depth = layer_depths.values().copied().max().unwrap_or(0usize);
    let mut sector_of_node: Vec<Option<String>> = vec![None; nodes_.len()];
    let mut node_depth: Vec<Option<usize>> = vec![None; nodes_.len()];
    let mut ability_counts: BTreeMap<String, usize> = BTreeMap::new();
    for (index, node) in nodes_.iter().enumerate() {
        if node.external_ {
            continue;
        }
        let Some(layer) = node.layer_.as_ref() else {
            continue;
        };
        let Some(&depth) = layer_depths.get(layer) else {
            continue;
        };
        let ability = node
            .sector_ability_
            .clone()
            .or_else(|| node.ability_.clone());
        let Some(ability) = ability else {
            continue;
        };
        node_depth[index] = Some(depth);
        sector_of_node[index] = Some(ability.clone());
        *ability_counts.entry(ability).or_insert(0usize) += 1usize;
    }
    let mut ability_order: Vec<String> = FIXED_ABILITIES
        .iter()
        .filter(|ability| ability_counts.contains_key(**ability))
        .map(|ability| (*ability).to_string())
        .collect();
    for ability in ability_counts.keys() {
        if !ability_order.contains(ability) {
            ability_order.push(ability.clone());
        }
    }
    let total_weight: f64 = ability_order
        .iter()
        .map(|ability| ability_counts.get(ability).copied().unwrap_or(0usize) as f64 + 2.0)
        .sum();
    let mut sectors = Vec::new();
    let mut cursor = -std::f64::consts::PI / 2.0;
    if total_weight > 0.0 {
        for ability in &ability_order {
            let count = ability_counts.get(ability).copied().unwrap_or(0usize);
            let span = (count as f64 + 2.0) / total_weight * 2.0 * PI;
            sectors.push(ArchSector_ {
                label_: ability.clone(),
                start_: cursor,
                end_: cursor + span,
                count_: count,
            });
            cursor += span;
        }
    }
    let mut ring_radii = vec![0.0_f64; max_depth + 1usize];
    let mut previous = 0.0_f64;
    for (depth, ring_radius) in ring_radii.iter_mut().enumerate() {
        let mut required = BASE_RADIUS + depth as f64 * RING_STEP;
        for sector in &sectors {
            let count = (0..nodes_.len())
                .filter(|&index| {
                    node_depth[index] == Some(depth)
                        && sector_of_node[index].as_deref() == Some(sector.label_.as_str())
                })
                .count();
            if count > 0usize {
                let span = (sector.end_ - sector.start_).max(1e-6);
                required = required.max(count as f64 * MIN_ARC / span);
            }
        }
        let radius = if depth == 0usize {
            required
        } else {
            required.max(previous + RING_STEP)
        };
        *ring_radius = radius;
        previous = radius;
    }
    let mut rings = Vec::new();
    for (depth, ring_radius) in ring_radii.iter().enumerate() {
        let layers: Vec<String> = layer_depths
            .iter()
            .filter(|(_, value)| **value == depth)
            .map(|(layer, _)| layer.clone())
            .collect();
        rings.push(ArchRing_ {
            radius_: *ring_radius,
            label_: format!("L{depth}: {}", layers.join(", ")),
        });
    }
    let mut positions: Vec<(f64, f64)> = vec![(0.0, 0.0); nodes_.len()];
    for sector in &sectors {
        let span = sector.end_ - sector.start_;
        for (depth, ring_radius) in ring_radii.iter().enumerate() {
            let mut group: Vec<usize> = (0..nodes_.len())
                .filter(|&index| {
                    node_depth[index] == Some(depth)
                        && sector_of_node[index].as_deref() == Some(sector.label_.as_str())
                })
                .collect();
            group.sort_by(|&left, &right| {
                nodes_[left]
                    .domain_
                    .cmp(&nodes_[right].domain_)
                    .then_with(|| nodes_[left].full_path_.cmp(&nodes_[right].full_path_))
            });
            let count = group.len();
            if count == 0usize {
                continue;
            }
            for (position, &node_index) in group.iter().enumerate() {
                let angle = sector.start_
                    + span * (position as f64 + 0.5) / count as f64;
                positions[node_index] = (
                    *ring_radius * angle.cos(),
                    *ring_radius * angle.sin(),
                );
            }
        }
    }
    let mut unclassified: Vec<usize> = (0..nodes_.len())
        .filter(|&index| !nodes_[index].external_ && sector_of_node[index].is_none())
        .collect();
    unclassified.sort_by(|&left, &right| {
        nodes_[left].full_path_.cmp(&nodes_[right].full_path_)
    });
    let unclassified_radius = if unclassified.is_empty() {
        None
    } else {
        let radius = (previous + RING_STEP).max(BASE_RADIUS);
        for (position, &node_index) in unclassified.iter().enumerate() {
            let angle = -std::f64::consts::PI / 2.0
                + 2.0 * PI * (position as f64 + 0.5) / unclassified.len() as f64;
            positions[node_index] = (radius * angle.cos(), radius * angle.sin());
        }
        previous = radius;
        Some(radius)
    };
    let mut external: Vec<usize> = (0..nodes_.len())
        .filter(|&index| nodes_[index].external_)
        .collect();
    external.sort_by(|&left, &right| {
        nodes_[left].full_path_.cmp(&nodes_[right].full_path_)
    });
    let external_radius = if external.is_empty() {
        None
    } else {
        let radius = previous + RING_STEP;
        for (position, &node_index) in external.iter().enumerate() {
            let angle = -std::f64::consts::PI / 2.0
                + 2.0 * PI * (position as f64 + 0.5) / external.len() as f64;
            positions[node_index] = (radius * angle.cos(), radius * angle.sin());
        }
        previous = radius;
        Some(radius)
    };
    let max_radius = previous.max(BASE_RADIUS);
    ArchitectureLayout_ {
        positions_: positions,
        rings_: rings,
        sectors_: sectors,
        unclassified_radius_: unclassified_radius,
        external_radius_: external_radius,
        max_radius_: max_radius,
    }
}
