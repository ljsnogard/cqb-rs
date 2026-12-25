//! cqb_graph 架构分析的共变弱修正与相似度 Top-N。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::params::AnalysisParams_;

use super::context::GraphView_;

/// 计算共变并把它作为弱权重叠加到加权邻接表；返回共变对列表。
pub(super) fn apply_cochange_(
    view_: &GraphView_,
    params_: &AnalysisParams_,
    cochange_commits_: &[BTreeSet<String>],
    weighted_adj: &mut [BTreeMap<usize, f64>],
) -> Vec<Value> {
    let dense_count = view_.dense_count_();
    let node_path = |dense: usize| view_.node_path_(dense);
    let path_to_dense: BTreeMap<String, usize> = (0..dense_count)
        .map(|dense| (node_path(dense), dense))
        .collect();
    let mut node_commit_counts = vec![0usize; dense_count];
    let mut pair_commit_counts: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for commit in cochange_commits_ {
        let changed: Vec<usize> = commit
            .iter()
            .filter_map(|path| path_to_dense.get(path).copied())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        for &node in &changed {
            node_commit_counts[node] += 1usize;
        }
        for left_index in 0..changed.len() {
            for right_index in left_index + 1usize..changed.len() {
                let pair = (changed[left_index], changed[right_index]);
                *pair_commit_counts.entry(pair).or_insert(0usize) += 1usize;
            }
        }
    }
    let mut cochange_entries: Vec<(f64, usize, usize, usize)> = Vec::new();
    for (&(left, right), &count) in &pair_commit_counts {
        let union = node_commit_counts[left] + node_commit_counts[right] - count;
        let jaccard = if union > 0usize {
            count as f64 / union as f64
        } else {
            0.0
        };
        cochange_entries.push((jaccard, count, left, right));
        if params_.cochange_weight_ > 0.0 && jaccard > 0.0 {
            let weight = params_.cochange_weight_ * jaccard;
            *weighted_adj[left].entry(right).or_insert(0.0) += weight;
            *weighted_adj[right].entry(left).or_insert(0.0) += weight;
        }
    }
    cochange_entries.sort_by(|left, right| {
        right
            .0
            .partial_cmp(&left.0)
            .unwrap_or(core::cmp::Ordering::Equal)
            .then_with(|| right.1.cmp(&left.1))
            .then_with(|| node_path(left.2).cmp(&node_path(right.2)))
            .then_with(|| node_path(left.3).cmp(&node_path(right.3)))
    });
    let cochange_pairs: Vec<Value> = cochange_entries
        .iter()
        .take(50usize)
        .map(|(jaccard, count, left, right)| {
            json!({
                "left": node_path(*left),
                "right": node_path(*right),
                "count": count,
                "jaccard": jaccard,
            })
        })
        .collect();
    cochange_pairs
}

/// 计算 Jaccard 与 Adamic-Adar 相似度 Top-N。
pub(super) fn similarity_top_(
    view_: &GraphView_,
    params_: &AnalysisParams_,
    weighted_adj: &[BTreeMap<usize, f64>],
) -> Vec<Value> {
    let dense_count = view_.dense_count_();
    let node_path = |dense: usize| view_.node_path_(dense);
    let mut similarity_entries: Vec<(f64, f64, usize, usize)> = Vec::new();
    if dense_count <= 2000usize {
        for left in 0..dense_count {
            let left_neighbors: BTreeSet<usize> = weighted_adj[left]
                .keys()
                .copied()
                .filter(|&neighbor| neighbor != left)
                .collect();
            for right in left + 1usize..dense_count {
                let right_neighbors: BTreeSet<usize> = weighted_adj[right]
                    .keys()
                    .copied()
                    .filter(|&neighbor| neighbor != right)
                    .collect();
                if left_neighbors.is_empty() && right_neighbors.is_empty() {
                    continue;
                }
                let common: Vec<usize> = left_neighbors
                    .intersection(&right_neighbors)
                    .copied()
                    .collect();
                let union = left_neighbors.union(&right_neighbors).count();
                let jaccard = if union > 0usize {
                    common.len() as f64 / union as f64
                } else {
                    0.0
                };
                let adamic_adar: f64 = common
                    .iter()
                    .map(|&neighbor| {
                        let degree = weighted_adj[neighbor].len();
                        if degree > 1usize {
                            1.0 / (degree as f64).ln()
                        } else {
                            0.0
                        }
                    })
                    .sum();
                if jaccard > 0.0 || adamic_adar > 0.0 {
                    similarity_entries.push((jaccard, adamic_adar, left, right));
                }
            }
        }
        similarity_entries.sort_by(|left, right| {
            right
                .0
                .partial_cmp(&left.0)
                .unwrap_or(core::cmp::Ordering::Equal)
                .then_with(|| {
                    right
                        .1
                        .partial_cmp(&left.1)
                        .unwrap_or(core::cmp::Ordering::Equal)
                })
                .then_with(|| node_path(left.2).cmp(&node_path(right.2)))
                .then_with(|| node_path(left.3).cmp(&node_path(right.3)))
        });
        similarity_entries.truncate(params_.similarity_top_n_);
    }
    let similarity_values: Vec<Value> = similarity_entries
        .iter()
        .map(|(jaccard, adamic_adar, left, right)| {
            json!({
                "left": node_path(*left),
                "right": node_path(*right),
                "jaccard": jaccard,
                "adamic_adar": adamic_adar,
            })
        })
        .collect();
    similarity_values
}
