//! cqb_graph 的声明架构布局：layer 环、ability 扇区与 domain 着色坐标。

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    collections::BTreeMap,
    f64::consts::PI,
};

use abs_str::String as AbsString;

use crate::{
    alloc_util::{collect_in_, vec_resized_in_},
    contract::ArchContract_,
    graph::TypeNode_,
};

/// 声明架构布局中的一个层环。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub(super) struct ArchRing_<A: AllocatorClone = Global> {
    /// 环半径。
    pub(super) radius_: f64,
    /// 该深度包含的 layer 标签列表的可读说明。
    pub(super) label_: AbsString<A>,
}

/// 声明架构布局中的一个 ability 扇区。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub(super) struct ArchSector_<A: AllocatorClone = Global> {
    /// ability 名称。
    pub(super) label_: AbsString<A>,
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
pub(super) struct ArchitectureLayout_<A: AllocatorClone = Global> {
    /// 每个节点相对图心的坐标。
    pub(super) positions_: Vec<(f64, f64), A>,
    /// 由内到外的 layer 环。
    pub(super) rings_: Vec<ArchRing_<A>, A>,
    /// ability 扇区。
    pub(super) sectors_: Vec<ArchSector_<A>, A>,
    /// 无标签/测试/关联类型环半径。
    pub(super) unclassified_radius_: Option<f64>,
    /// 外部 crate 最外环半径。
    pub(super) external_radius_: Option<f64>,
    /// 最大半径（用于计算画布尺寸）。
    pub(super) max_radius_: f64,
}

/// 由契约层依赖 DAG 计算每层的最长路径深度（内层 = 0）。
pub(super) fn layer_depths_<A: AllocatorClone>(
    contract_: &ArchContract_<A>,
    alloc_: &A,
) -> BTreeMap<AbsString<A>, usize, A> {
    let mut depths: BTreeMap<AbsString<A>, usize, A> =
        BTreeMap::new_in(A::clone(alloc_));
    for layer in contract_.layer_dependencies_.keys() {
        depths.insert(layer.clone(), 0usize);
    }
    let rounds = depths.len().max(1usize);
    for _ in 0..rounds {
        for (layer, dependencies) in &contract_.layer_dependencies_ {
            let mut depth = 0usize;
            for dependency in dependencies {
                if let Some(dependency_depth) = depths
                    .get(dependency.as_str())
                    .copied()
                {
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
pub(super) fn layout_architecture_<A: AllocatorClone>(
    nodes_: &[TypeNode_<A>],
    contract_: &ArchContract_<A>,
    alloc_: &A,
) -> ArchitectureLayout_<A> {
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
    let layer_depths = layer_depths_(contract_, alloc_);
    let max_depth = layer_depths.values().copied().max().unwrap_or(0usize);
    let mut sector_of_node: Vec<Option<AbsString<A>>, A> =
        vec_resized_in_(alloc_, nodes_.len(), None);
    let mut node_depth: Vec<Option<usize>, A> =
        vec_resized_in_(alloc_, nodes_.len(), None);
    let mut ability_counts: BTreeMap<AbsString<A>, usize, A> =
        BTreeMap::new_in(A::clone(alloc_));
    for (index, node) in nodes_.iter().enumerate() {
        if node.external_ {
            continue;
        }
        let Some(layer) = node.layer_.as_ref() else {
            continue;
        };
        let Some(&depth) = layer_depths.get(layer.as_str()) else {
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
    let mut ability_order: Vec<AbsString<A>, A> = Vec::new_in(A::clone(alloc_));
    for ability in FIXED_ABILITIES {
        if ability_counts.contains_key(ability) {
            ability_order.push(AbsString::from_str_in(ability, A::clone(alloc_)));
        }
    }
    for ability in ability_counts.keys() {
        if !ability_order.contains(ability) {
            ability_order.push(ability.clone());
        }
    }
    let total_weight: f64 = ability_order
        .iter()
        .map(|ability| ability_counts.get(ability).copied().unwrap_or(0usize) as f64 + 2.0)
        .sum();
    let mut sectors: Vec<ArchSector_<A>, A> = Vec::new_in(A::clone(alloc_));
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
    let mut ring_radii: Vec<f64, A> =
        vec_resized_in_(alloc_, max_depth + 1usize, 0.0_f64);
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
    let mut rings: Vec<ArchRing_<A>, A> = Vec::new_in(A::clone(alloc_));
    for (depth, ring_radius) in ring_radii.iter().enumerate() {
        let mut layers: Vec<AbsString<A>, A> = Vec::new_in(A::clone(alloc_));
        for (layer, value) in layer_depths.iter() {
            if *value == depth {
                layers.push(layer.clone());
            }
        }
        let mut label_ = format_in_!(alloc_, "L{depth}: ");
        for (index, layer) in layers.iter().enumerate() {
            if index > 0usize {
                label_.push_str(", ");
            }
            label_.push_str(layer.as_str());
        }
        rings.push(ArchRing_ {
            radius_: *ring_radius,
            label_,
        });
    }
    let mut positions: Vec<(f64, f64), A> =
        vec_resized_in_(alloc_, nodes_.len(), (0.0, 0.0));
    for sector in &sectors {
        let span = sector.end_ - sector.start_;
        for (depth, ring_radius) in ring_radii.iter().enumerate() {
            let mut group: Vec<usize, A> = collect_in_(
                alloc_,
                (0..nodes_.len()).filter(|&index| {
                    node_depth[index] == Some(depth)
                        && sector_of_node[index].as_deref() == Some(sector.label_.as_str())
                }),
            );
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
    let mut unclassified: Vec<usize, A> = collect_in_(
        alloc_,
        (0..nodes_.len())
            .filter(|&index| !nodes_[index].external_ && sector_of_node[index].is_none()),
    );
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
    let mut external: Vec<usize, A> = collect_in_(
        alloc_,
        (0..nodes_.len()).filter(|&index| nodes_[index].external_),
    );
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
