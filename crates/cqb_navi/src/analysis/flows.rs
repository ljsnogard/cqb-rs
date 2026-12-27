//! cqb_graph 架构分析的入口到出口路径与 ability 候选。

use core::alloc::AllocatorClone;
use std::collections::{BTreeMap, BTreeSet};

use abs_str::String as AbsString;

use crate::{
    alloc_util::{map_in_, vec_resized_in_},
    algorithms::dfs_entry_paths_,
    contract::is_analysis_kind_,
    params::AnalysisParams_,
    report::{EntryAbility_, EntryFlow_},
};

use super::{
    context::{GraphView_, collect_in_},
    prepare::Prepared_,
};

/// 生成入口到出口路径与 ability 候选。
pub(super) fn build_entry_flows_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    prepared_: &Prepared_<A>,
    params_: &AnalysisParams_<A>,
) -> (Vec<EntryFlow_<A>, A>, Vec<EntryAbility_<A>, A>) {
    let nodes_ = view_.nodes_;
    let edges_ = view_.edges_;
    let dense_of = view_.dense_of_.as_slice();
    let dense_count = view_.dense_count_();
    let project_nodes = view_.project_nodes_.as_slice();
    let node_path = |dense: usize| view_.node_path_(dense);
    let directed = prepared_.directed_.as_slice();
    // 入口到出口的路径与 ability 候选。
    let mut in_degree: Vec<usize, A> =
        vec_resized_in_(&view_.alloc_, dense_count, 0usize);
    for nexts in directed {
        for &dst in nexts {
            in_degree[dst] += 1usize;
        }
    }
    let entry_nodes: Vec<usize, A> = if params_.entry_symbols_.is_empty() {
        let mut public_sources: Vec<usize, A> =
            Vec::new_in(A::clone(&view_.alloc_));
        for dense in 0..dense_count {
            if in_degree[dense] == 0usize && nodes_[project_nodes[dense]].public_ {
                public_sources.push(dense);
            }
        }
        if public_sources.is_empty() {
            collect_in_(
                &view_.alloc_,
                (0..dense_count).filter(|&dense| in_degree[dense] == 0usize),
            )
        } else {
            public_sources
        }
    } else {
        collect_in_(
            &view_.alloc_,
            (0..dense_count).filter(|&dense| {
                let node = &nodes_[project_nodes[dense]];
                params_.entry_symbols_.iter().any(|symbol| {
                    symbol.as_str() == node.full_path_.as_str()
                        || symbol.as_str() == node.name_.as_str()
                })
            }),
        )
    };
    let exits: Vec<bool, A> = collect_in_(
        &view_.alloc_,
        (0..dense_count).map(|dense| directed[dense].is_empty()),
    );
    let mut entry_paths: Vec<Vec<usize, A>, A> = Vec::new_in(A::clone(&view_.alloc_));
    let mut visited: Vec<bool, A> = vec_resized_in_(&view_.alloc_, dense_count, false);
    for &entry in &entry_nodes {
        if entry_paths.len() >= params_.max_paths_ {
            break;
        }
        visited[entry] = true;
        let mut path: Vec<usize, A> = Vec::new_in(A::clone(&view_.alloc_));
        path.push(entry);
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
    let mut pair_edge_counts: BTreeMap<(usize, usize), u64, A> =
        map_in_(&view_.alloc_);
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
    let mut entry_flow_values: Vec<EntryFlow_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for (index, path) in entry_paths.iter().enumerate() {
        let entry = *path.first().unwrap_or(&0usize);
        let exit = *path.last().unwrap_or(&0usize);
        let mut layers: Vec<AbsString<A>, A> =
            Vec::new_in(A::clone(&view_.alloc_));
        for &dense in path {
            if let Some(layer) = &nodes_[project_nodes[dense]].layer_ {
                layers.push(layer.clone());
            }
        }
        let mut path_: Vec<AbsString<A>, A> =
            Vec::new_in(A::clone(&view_.alloc_));
        for &dense in path {
            path_.push(node_path(dense));
        }
        entry_flow_values.push(EntryFlow_ {
            id_: format_in_!(&view_.alloc_, "entry-flow-{}", index + 1usize),
            entry_: node_path(entry),
            exit_: node_path(exit),
            length_: path.len().saturating_sub(1usize) as u64,
            weight_: path_weight(path),
            path_,
            layers_: layers,
        });
    }
    let mut entry_groups: BTreeMap<
        (AbsString<A>, AbsString<A>),
        Vec<&Vec<usize, A>, A>,
        A,
    > = BTreeMap::new_in(A::clone(&view_.alloc_));
    for path in &entry_paths {
        let entry = *path.first().unwrap_or(&0usize);
        let exit = *path.last().unwrap_or(&0usize);
        entry_groups
            .entry((node_path(entry), node_path(exit)))
            .or_insert_with(|| Vec::new_in(A::clone(&view_.alloc_)))
            .push(path);
    }
    let mut entry_ability_values: Vec<EntryAbility_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for (index, ((entry, exit), paths)) in entry_groups.iter().enumerate() {
        let mut layers: BTreeSet<AbsString<A>, A> =
            BTreeSet::new_in(A::clone(&view_.alloc_));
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
        let mut sample_paths: Vec<Vec<AbsString<A>, A>, A> =
            Vec::new_in(A::clone(&view_.alloc_));
        for path in paths.iter().take(10usize) {
            let mut one: Vec<AbsString<A>, A> =
                Vec::new_in(A::clone(&view_.alloc_));
            for &dense in *path {
                one.push(node_path(dense));
            }
            sample_paths.push(one);
        }
        let layers_: Vec<AbsString<A>, A> = collect_in_(&view_.alloc_, layers);
        entry_ability_values.push(EntryAbility_ {
            id_: format_in_!(&view_.alloc_, "entry-ability-{}", index + 1usize),
            entry_: entry.clone(),
            exit_: exit.clone(),
            path_count_: paths.len() as u64,
            weight_: weight,
            layers_,
            paths_: sample_paths,
        });
    }
    (entry_flow_values, entry_ability_values)
}
