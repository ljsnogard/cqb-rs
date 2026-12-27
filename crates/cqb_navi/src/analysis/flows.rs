//! cqb_graph 架构分析的入口到出口路径与 ability 候选。

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    algorithms::dfs_entry_paths_,
    contract::is_analysis_kind_,
    params::AnalysisParams_,
    report::{EntryAbility_, EntryFlow_},
};

use super::{context::GraphView_, prepare::Prepared_};

/// 生成入口到出口路径与 ability 候选。
pub(super) fn build_entry_flows_(
    view_: &GraphView_,
    prepared_: &Prepared_,
    params_: &AnalysisParams_,
) -> (Vec<EntryFlow_>, Vec<EntryAbility_>) {
    let nodes_ = view_.nodes_;
    let edges_ = view_.edges_;
    let dense_of = view_.dense_of_.as_slice();
    let dense_count = view_.dense_count_();
    let project_nodes = view_.project_nodes_.as_slice();
    let node_path = |dense: usize| view_.node_path_(dense);
    let directed = prepared_.directed_.as_slice();
    // 入口到出口的路径与 ability 候选。
    let mut in_degree = vec![0usize; dense_count];
    for nexts in directed {
        for &dst in nexts {
            in_degree[dst] += 1usize;
        }
    }
    let entry_nodes: Vec<usize> = if params_.entry_symbols_.is_empty() {
        let public_sources: Vec<usize> = (0..dense_count)
            .filter(|&dense| {
                in_degree[dense] == 0usize && nodes_[project_nodes[dense]].public_
            })
            .collect();
        if public_sources.is_empty() {
            (0..dense_count)
                .filter(|&dense| in_degree[dense] == 0usize)
                .collect()
        } else {
            public_sources
        }
    } else {
        (0..dense_count)
            .filter(|&dense| {
                let node = &nodes_[project_nodes[dense]];
                params_.entry_symbols_.iter().any(|symbol| {
                    symbol == node.full_path_.as_str() || symbol == node.name_.as_str()
                })
            })
            .collect()
    };
    let exits: Vec<bool> = (0..dense_count)
        .map(|dense| directed[dense].is_empty())
        .collect();
    let mut entry_paths: Vec<Vec<usize>> = Vec::new();
    let mut visited = vec![false; dense_count];
    for &entry in &entry_nodes {
        if entry_paths.len() >= params_.max_paths_ {
            break;
        }
        visited[entry] = true;
        let mut path = vec![entry];
        dfs_entry_paths_(
            entry,
            directed,
            &exits,
            params_.max_path_length_,
            params_.max_paths_,
            &mut visited,
            &mut path,
            &mut entry_paths,
        );
        visited[entry] = false;
    }
    let mut pair_edge_counts: BTreeMap<(usize, usize), u64> = BTreeMap::new();
    for edge in edges_ {
        if !is_analysis_kind_(edge.kind_) {
            continue;
        }
        let src_dense = dense_of.get(edge.src_).copied().unwrap_or(usize::MAX);
        let dst_dense = dense_of.get(edge.dst_).copied().unwrap_or(usize::MAX);
        if src_dense == usize::MAX || dst_dense == usize::MAX {
            continue;
        }
        *pair_edge_counts
            .entry((src_dense, dst_dense))
            .or_insert(0u64) += edge.count_;
    }
    let path_weight = |path: &[usize]| -> u64 {
        path.windows(2usize)
            .map(|pair| {
                pair_edge_counts
                    .get(&(pair[0], pair[1]))
                    .copied()
                    .unwrap_or(0u64)
            })
            .min()
            .unwrap_or(0u64)
    };
    let entry_flow_values: Vec<EntryFlow_> = entry_paths
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let entry = *path.first().unwrap_or(&0usize);
            let exit = *path.last().unwrap_or(&0usize);
            let layers: Vec<String> = path
                .iter()
                .filter_map(|&dense| nodes_[project_nodes[dense]].layer_.clone())
                .collect();
            EntryFlow_ {
                id_: format!("entry-flow-{}", index + 1usize),
                entry_: node_path(entry),
                exit_: node_path(exit),
                length_: path.len().saturating_sub(1usize) as u64,
                weight_: path_weight(path),
                path_: path.iter().map(|&dense| node_path(dense)).collect::<Vec<_>>(),
                layers_: layers,
            }
        })
        .collect();
    let mut entry_groups: BTreeMap<(String, String), Vec<&Vec<usize>>> = BTreeMap::new();
    for path in &entry_paths {
        let entry = *path.first().unwrap_or(&0usize);
        let exit = *path.last().unwrap_or(&0usize);
        entry_groups
            .entry((node_path(entry), node_path(exit)))
            .or_default()
            .push(path);
    }
    let entry_ability_values: Vec<EntryAbility_> = entry_groups
        .iter()
        .enumerate()
        .map(|(index, ((entry, exit), paths))| {
            let mut layers = BTreeSet::new();
            for path in paths {
                for &dense in *path {
                    if let Some(layer) = &nodes_[project_nodes[dense]].layer_ {
                        layers.insert(layer.clone());
                    }
                }
            }
            let weight = paths
                .iter()
                .map(|path| path_weight(path))
                .max()
                .unwrap_or(0u64);
            let sample_paths: Vec<Vec<String>> = paths
                .iter()
                .take(10usize)
                .map(|path| path.iter().map(|&dense| node_path(dense)).collect())
                .collect();
            EntryAbility_ {
                id_: format!("entry-ability-{}", index + 1usize),
                entry_: entry.clone(),
                exit_: exit.clone(),
                path_count_: paths.len() as u64,
                weight_: weight,
                layers_: layers.into_iter().collect::<Vec<_>>(),
                paths_: sample_paths,
            }
        })
        .collect();
    (entry_flow_values, entry_ability_values)
}
