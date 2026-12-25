//! cqb_graph 架构分析的层方向、层路径与垂直流。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::{
    algorithms::{conflict_value_, dfs_layer_paths_, edge_evidence_},
    contract::is_signature_kind_,
};

use super::context::GraphView_;

/// 层方向与垂直流分析结果。
pub(super) struct LayerSection_ {
    pub(super) layer_direction_conflicts_: Vec<Value>,
    pub(super) layer_direction_edges_: Vec<Value>,
    pub(super) inferred_directions_: Vec<Value>,
    pub(super) vertical_flows_: Vec<Value>,
    pub(super) ability_candidates_: Vec<Value>,
}

/// 基于签名依赖生成层方向、层路径与垂直流。
pub(super) fn build_layer_section_(view_: &GraphView_) -> LayerSection_ {
    let nodes_ = view_.nodes_;
    let edges_ = view_.edges_;
    // 层方向与垂直流：基于签名依赖。
    let mut layer_edge_counts: BTreeMap<(String, String), (u64, BTreeMap<String, u64>)> =
        BTreeMap::new();
    let mut layer_transition_samples: BTreeMap<(String, String), Value> = BTreeMap::new();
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
    let layer_direction_edges: Vec<Value> = layer_edge_counts
        .iter()
        .map(|((from, to), (count, kinds))| {
            json!({
                "from": from,
                "to": to,
                "count": count,
                "kinds": kinds,
            })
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
        inferred_directions.push(json!({
            "from": dominant_from,
            "to": dominant_to,
            "count": dominant_count,
            "reverse": reverse_count,
            "conflict": forward > 0u64 && reverse > 0u64,
        }));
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
        let left_key = (
            left["from"].as_str().unwrap_or("").to_string(),
            left["to"].as_str().unwrap_or("").to_string(),
        );
        let right_key = (
            right["from"].as_str().unwrap_or("").to_string(),
            right["to"].as_str().unwrap_or("").to_string(),
        );
        left_key.cmp(&right_key)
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
        let steps: Vec<Value> = path
            .windows(2usize)
            .map(|pair| {
                let key = (pair[0].clone(), pair[1].clone());
                let count = layer_edge_counts
                    .get(&key)
                    .map(|entry| entry.0)
                    .unwrap_or(0u64);
                let sample = layer_transition_samples
                    .get(&key)
                    .cloned()
                    .unwrap_or(Value::Null);
                json!({
                    "from_layer": pair[0],
                    "to_layer": pair[1],
                    "count": count,
                    "evidence": sample,
                })
            })
            .collect();
        let flow = json!({
            "id": format!("flow-{}", index + 1usize),
            "layers": path,
            "length": path.len().saturating_sub(1usize),
            "weight": weight,
            "steps": steps,
        });
        if index < 32usize {
            ability_candidates.push(json!({
                "id": format!("ability-{}", index + 1usize),
                "layers": path,
                "length": path.len().saturating_sub(1usize),
                "weight": weight,
            }));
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
