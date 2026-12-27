//! cqb_graph 架构分析的共变弱修正与相似度 Top-N。

use core::alloc::AllocatorClone;
use std::collections::{BTreeMap, BTreeSet};

use abs_str::String as AbsString;

use crate::{
    alloc_util::{collect_in_, map_in_, set_in_, vec_resized_in_},
    params::AnalysisParams_,
    report::{CochangePair_, SimilarityItem_},
};

use super::context::GraphView_;

/// 计算共变并把它作为弱权重叠加到加权邻接表；返回共变对列表。
pub(super) fn apply_cochange_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    params_: &AnalysisParams_<A>,
    cochange_commits_: &[BTreeSet<AbsString<A>, A>],
    weighted_adj: &mut [BTreeMap<usize, f64, A>],
) -> Vec<CochangePair_<A>, A> {
    let dense_count = view_.dense_count_();
    let node_path = |dense: usize| view_.node_path_(dense);
    let mut path_to_dense: BTreeMap<AbsString<A>, usize, A> =
        BTreeMap::new_in(A::clone(&view_.alloc_));
    for dense in 0..dense_count {
        path_to_dense.insert(node_path(dense), dense);
    }
    let mut node_commit_counts: Vec<usize, A> =
        vec_resized_in_(&view_.alloc_, dense_count, 0usize);
    let mut pair_commit_counts: BTreeMap<(usize, usize), usize, A> =
        map_in_(&view_.alloc_);
    for commit in cochange_commits_ {
        let mut changed_set: BTreeSet<usize, A> = set_in_(&view_.alloc_);
        for path in commit {
            if let Some(dense) = path_to_dense.get(path.as_str()).copied() {
                changed_set.insert(dense);
            }
        }
        let changed: Vec<usize, A> = collect_in_(&view_.alloc_, changed_set);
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
    let mut cochange_entries: Vec<(f64, usize, usize, usize), A> =
        Vec::new_in(A::clone(&view_.alloc_));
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
    let mut cochange_pairs: Vec<CochangePair_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for (jaccard, count, left, right) in cochange_entries.iter().take(50usize) {
        cochange_pairs.push(CochangePair_ {
            left_: node_path(*left),
            right_: node_path(*right),
            count_: *count as u64,
            jaccard_: *jaccard,
        });
    }
    cochange_pairs
}

/// 计算 Jaccard 与 Adamic-Adar 相似度 Top-N。
pub(super) fn similarity_top_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    params_: &AnalysisParams_<A>,
    weighted_adj: &[BTreeMap<usize, f64, A>],
) -> Vec<SimilarityItem_<A>, A> {
    let dense_count = view_.dense_count_();
    let node_path = |dense: usize| view_.node_path_(dense);
    let mut similarity_entries: Vec<(f64, f64, usize, usize), A> =
        Vec::new_in(A::clone(&view_.alloc_));
    if dense_count <= 2000usize {
        for left in 0..dense_count {
            let mut left_neighbors: BTreeSet<usize, A> = set_in_(&view_.alloc_);
            for &neighbor in weighted_adj[left].keys() {
                if neighbor != left {
                    left_neighbors.insert(neighbor);
                }
            }
            for right in left + 1usize..dense_count {
                let mut right_neighbors: BTreeSet<usize, A> = set_in_(&view_.alloc_);
                for &neighbor in weighted_adj[right].keys() {
                    if neighbor != right {
                        right_neighbors.insert(neighbor);
                    }
                }
                if left_neighbors.is_empty() && right_neighbors.is_empty() {
                    continue;
                }
                let common: Vec<usize, A> = collect_in_(
                    &view_.alloc_,
                    left_neighbors
                        .intersection(&right_neighbors)
                        .copied(),
                );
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
    let mut similarity_values: Vec<SimilarityItem_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for (jaccard, adamic_adar, left, right) in &similarity_entries {
        similarity_values.push(SimilarityItem_ {
            left_: node_path(*left),
            right_: node_path(*right),
            jaccard_: *jaccard,
            adamic_adar_: *adamic_adar,
        });
    }
    similarity_values
}
