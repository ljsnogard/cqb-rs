//! cqb_graph 架构分析的层方向、层路径与垂直流。

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet},
};

use abs_str::String as AbsString;

use crate::{
    algorithms::dfs_layer_paths_,
    contract::is_signature_kind_,
    report::{
        AbilityCandidate_, EdgeEvidence_, FlowStep_, InferredDirection_, LabelConflict_,
        LayerEdge_, VerticalFlow_,
    },
};

use super::context::{GraphView_, collect_in_, map_global_};

/// 层方向与垂直流分析结果。
pub(super) struct LayerSection_<A: AllocatorClone = Global> {
    pub(super) layer_direction_conflicts_: Vec<LabelConflict_<A>, A>,
    pub(super) layer_direction_edges_: Vec<LayerEdge_<A>, A>,
    pub(super) inferred_directions_: Vec<InferredDirection_<A>, A>,
    pub(super) vertical_flows_: Vec<VerticalFlow_<A>, A>,
    pub(super) ability_candidates_: Vec<AbilityCandidate_<A>, A>,
}

/// 基于签名依赖生成层方向、层路径与垂直流。
pub(super) fn build_layer_section_<A: AllocatorClone>(
    view_: &GraphView_<A>,
) -> LayerSection_<A> {
    let nodes_ = view_.nodes_;
    let edges_ = view_.edges_;
    // 层方向与垂直流：基于签名依赖。
    let mut layer_edge_counts: BTreeMap<
        (AbsString<A>, AbsString<A>),
        (u64, BTreeMap<AbsString<A>, u64, A>),
        A,
    > = BTreeMap::new_in(A::clone(&view_.alloc_));
    let mut layer_transition_samples: BTreeMap<
        (AbsString<A>, AbsString<A>),
        EdgeEvidence_<A>,
        A,
    > = BTreeMap::new_in(A::clone(&view_.alloc_));
    let mut layer_direction_conflicts: Vec<LabelConflict_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for edge in edges_ {
        if !is_signature_kind_(edge.kind_) {
            continue;
        }
        if nodes_[edge.src_].external_ || nodes_[edge.dst_].external_ {
            continue;
        }
        let src_layer = nodes_[edge.src_].layer_.clone();
        let dst_layer = nodes_[edge.dst_].layer_.clone();
        let (Some(src_layer), Some(dst_layer)) = (src_layer, dst_layer) else {
            continue;
        };
        if src_layer == dst_layer {
            continue;
        }
        let entry = layer_edge_counts
            .entry((src_layer.clone(), dst_layer.clone()))
            .or_insert_with(|| {
                (0u64, BTreeMap::new_in(A::clone(&view_.alloc_)))
            });
        entry.0 += edge.count_;
        *entry
            .1
            .entry(view_.text_(edge.kind_.name()))
            .or_insert(0u64) += edge.count_;
        layer_transition_samples
            .entry((src_layer, dst_layer))
            .or_insert_with(|| view_.edge_evidence_(edge));
    }
    let mut layer_direction_edges: Vec<LayerEdge_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for ((from, to), (count, kinds)) in &layer_edge_counts {
        layer_direction_edges.push(LayerEdge_ {
            from_: from.clone(),
            to_: to.clone(),
            count_: *count,
            kinds_: map_global_(kinds),
        });
    }
    let mut inferred_directions: Vec<InferredDirection_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    let mut seen_pairs: BTreeSet<(AbsString<A>, AbsString<A>), A> =
        BTreeSet::new_in(A::clone(&view_.alloc_));
    for (from, to) in layer_edge_counts.keys() {
        let key = if from <= to {
            (from.clone(), to.clone())
        } else {
            (to.clone(), from.clone())
        };
        if !seen_pairs.insert(key.clone()) {
            continue;
        }
        let forward = layer_edge_counts
            .get(&key)
            .map(|entry| entry.0)
            .unwrap_or(0u64);
        let reverse_key = (key.1.clone(), key.0.clone());
        let reverse = layer_edge_counts
            .get(&reverse_key)
            .map(|entry| entry.0)
            .unwrap_or(0u64);
        let (dominant_from, dominant_to, dominant_count, reverse_count) =
            if forward >= reverse {
                (key.0.clone(), key.1.clone(), forward, reverse)
            } else {
                (key.1.clone(), key.0.clone(), reverse, forward)
            };
        inferred_directions.push(InferredDirection_ {
            from_: dominant_from,
            to_: dominant_to,
            count_: dominant_count,
            reverse_: reverse_count,
            conflict_: forward > 0u64 && reverse > 0u64,
        });
        if forward > 0u64 && reverse > 0u64 {
            let minority = if forward >= reverse {
                reverse_key.clone()
            } else {
                key.clone()
            };
            let mut evidence: Vec<EdgeEvidence_<A>, A> =
                Vec::new_in(A::clone(&view_.alloc_));
            for edge in edges_ {
                if !is_signature_kind_(edge.kind_) || evidence.len() >= 5usize {
                    continue;
                }
                let layers = (
                    nodes_[edge.src_].layer_.as_deref(),
                    nodes_[edge.dst_].layer_.as_deref(),
                );
                if layers
                    == (
                        Some(minority.0.as_str()),
                        Some(minority.1.as_str()),
                    )
                {
                    evidence.push(view_.edge_evidence_(edge));
                }
            }
            layer_direction_conflicts.push(view_.conflict_(
                "layer_direction_conflict",
                format_in_!(
                    &view_.alloc_,
                    "层 {} 与 {} 的签名依赖同时存在双向边（{} 与 {}）",
                    key.0,
                    key.1,
                    forward,
                    reverse
                ),
                Vec::new_in(A::clone(&view_.alloc_)),
                collect_in_(
                    &view_.alloc_,
                    [minority.0.clone(), minority.1.clone()],
                ),
                Vec::new_in(A::clone(&view_.alloc_)),
                Vec::new_in(A::clone(&view_.alloc_)),
                evidence,
            ));
        }
    }
    inferred_directions.sort_by(|left, right| {
        (&left.from_, &left.to_).cmp(&(&right.from_, &right.to_))
    });
    let mut layer_adjacency: BTreeMap<AbsString<A>, BTreeSet<AbsString<A>, A>, A> =
        BTreeMap::new_in(A::clone(&view_.alloc_));
    for (from, to) in layer_edge_counts.keys() {
        layer_adjacency
            .entry(from.clone())
            .or_insert_with(|| BTreeSet::new_in(A::clone(&view_.alloc_)))
            .insert(to.clone());
        layer_adjacency
            .entry(to.clone())
            .or_insert_with(|| BTreeSet::new_in(A::clone(&view_.alloc_)));
    }
    let mut layer_paths: Vec<Vec<AbsString<A>, A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for start in layer_adjacency.keys() {
        let mut path: Vec<AbsString<A>, A> =
            Vec::new_in(A::clone(&view_.alloc_));
        path.push(start.clone());
        dfs_layer_paths_(start.as_str(), &layer_adjacency, &mut path, &mut layer_paths);
        if layer_paths.len() >= 512usize {
            break;
        }
    }
    layer_paths.sort_by(|left, right| {
        right
            .len()
            .cmp(&left.len())
            .then_with(|| left.cmp(right))
    });
    layer_paths.truncate(64usize);
    let flow_weight = |path: &[AbsString<A>]| -> u64 {
        path.windows(2usize)
            .map(|pair| {
                layer_edge_counts
                    .get(&(pair[0].clone(), pair[1].clone()))
                    .map(|entry| entry.0)
                    .unwrap_or(0u64)
            })
            .min()
            .unwrap_or(0u64)
    };
    let mut vertical_flows: Vec<VerticalFlow_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    let mut ability_candidates: Vec<AbilityCandidate_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for (index, path) in layer_paths.iter().enumerate() {
        let weight = flow_weight(path);
        let mut steps: Vec<FlowStep_<A>, A> =
            Vec::new_in(A::clone(&view_.alloc_));
        for pair in path.windows(2usize) {
            let key = (pair[0].clone(), pair[1].clone());
            let count = layer_edge_counts
                .get(&key)
                .map(|entry| entry.0)
                .unwrap_or(0u64);
            steps.push(FlowStep_ {
                from_layer_: pair[0].clone(),
                to_layer_: pair[1].clone(),
                count_: count,
                evidence_: layer_transition_samples.get(&key).cloned(),
            });
        }
        let flow = VerticalFlow_ {
            id_: format_in_!(&view_.alloc_, "flow-{}", index + 1usize),
            layers_: path.clone(),
            length_: path.len().saturating_sub(1usize) as u64,
            weight_: weight,
            steps_: steps,
        };
        if index < 32usize {
            ability_candidates.push(AbilityCandidate_ {
                id_: format_in_!(
                    &view_.alloc_,
                    "ability-{}",
                    index + 1usize
                ),
                layers_: path.clone(),
                length_: path.len().saturating_sub(1usize) as u64,
                weight_: weight,
            });
        }
        vertical_flows.push(flow);
    }
    LayerSection_ {
        layer_direction_conflicts_: layer_direction_conflicts,
        layer_direction_edges_: layer_direction_edges,
        inferred_directions_: inferred_directions,
        vertical_flows_: vertical_flows,
        ability_candidates_: ability_candidates,
    }
}
