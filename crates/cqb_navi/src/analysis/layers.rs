//! cqb_graph 架构分析的层方向、层路径与垂直流。

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    algorithms::{conflict_value_, dfs_layer_paths_, edge_evidence_},
    contract::is_signature_kind_,
    report::{
        AbilityCandidate_, EdgeEvidence_, FlowStep_, InferredDirection_, LabelConflict_,
        LayerEdge_, VerticalFlow_,
    },
};

use super::context::GraphView_;

/// 层方向与垂直流分析结果。
pub(super) struct LayerSection_ {
    pub(super) layer_direction_conflicts_: Vec<LabelConflict_>,
    pub(super) layer_direction_edges_: Vec<LayerEdge_>,
    pub(super) inferred_directions_: Vec<InferredDirection_>,
    pub(super) vertical_flows_: Vec<VerticalFlow_>,
    pub(super) ability_candidates_: Vec<AbilityCandidate_>,
}

/// 基于签名依赖生成层方向、层路径与垂直流。
pub(super) fn build_layer_section_(view_: &GraphView_) -> LayerSection_ {
    let nodes_ = view_.nodes_;
    let edges_ = view_.edges_;
    // 层方向与垂直流：基于签名依赖。
    let mut layer_edge_counts: BTreeMap<(String, String), (u64, BTreeMap<String, u64>)> =
        BTreeMap::new();
    let mut layer_transition_samples: BTreeMap<(String, String), EdgeEvidence_> =
        BTreeMap::new();
    let mut layer_direction_conflicts = Vec::new();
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
            .or_insert_with(|| (0u64, BTreeMap::new()));
        entry.0 += edge.count_;
        *entry
            .1
            .entry(edge.kind_.name().to_string())
            .or_insert(0u64) += edge.count_;
        layer_transition_samples
            .entry((src_layer, dst_layer))
            .or_insert_with(|| edge_evidence_(edge, nodes_));
    }
    let layer_direction_edges: Vec<LayerEdge_> = layer_edge_counts
        .iter()
        .map(|((from, to), (count, kinds))| LayerEdge_ {
            from_: from.clone(),
            to_: to.clone(),
            count_: *count,
            kinds_: kinds.clone(),
        })
        .collect();
    let mut inferred_directions = Vec::new();
    let mut seen_pairs: BTreeSet<(String, String)> = BTreeSet::new();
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
            let mut evidence = Vec::new();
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
                    evidence.push(edge_evidence_(edge, nodes_));
                }
            }
            layer_direction_conflicts.push(conflict_value_(
                "layer_direction_conflict",
                format!(
                    "层 {} 与 {} 的签名依赖同时存在双向边（{} 与 {}）",
                    key.0, key.1, forward, reverse
                ),
                Vec::new(),
                vec![minority.0.clone(), minority.1.clone()],
                Vec::new(),
                Vec::new(),
                evidence,
            ));
        }
    }
    inferred_directions.sort_by(|left, right| {
        (&left.from_, &left.to_).cmp(&(&right.from_, &right.to_))
    });
    let mut layer_adjacency: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (from, to) in layer_edge_counts.keys() {
        layer_adjacency
            .entry(from.clone())
            .or_default()
            .insert(to.clone());
        layer_adjacency.entry(to.clone()).or_default();
    }
    let mut layer_paths = Vec::new();
    for start in layer_adjacency.keys() {
        let mut path = vec![start.clone()];
        dfs_layer_paths_(start, &layer_adjacency, &mut path, &mut layer_paths);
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
    let flow_weight = |path: &[String]| -> u64 {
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
    let mut vertical_flows = Vec::new();
    let mut ability_candidates = Vec::new();
    for (index, path) in layer_paths.iter().enumerate() {
        let weight = flow_weight(path);
        let steps: Vec<FlowStep_> = path
            .windows(2usize)
            .map(|pair| {
                let key = (pair[0].clone(), pair[1].clone());
                let count = layer_edge_counts
                    .get(&key)
                    .map(|entry| entry.0)
                    .unwrap_or(0u64);
                FlowStep_ {
                    from_layer_: pair[0].clone(),
                    to_layer_: pair[1].clone(),
                    count_: count,
                    evidence_: layer_transition_samples.get(&key).cloned(),
                }
            })
            .collect();
        let flow = VerticalFlow_ {
            id_: format!("flow-{}", index + 1usize),
            layers_: path.clone(),
            length_: path.len().saturating_sub(1usize) as u64,
            weight_: weight,
            steps_: steps,
        };
        if index < 32usize {
            ability_candidates.push(AbilityCandidate_ {
                id_: format!("ability-{}", index + 1usize),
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
