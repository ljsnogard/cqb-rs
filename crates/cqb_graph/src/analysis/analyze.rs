//! cqb_graph 的架构分析主流程。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::{
    algorithms::{
        community_groups_, conflict_value_, connected_components_,
        dfs_entry_paths_, dfs_layer_paths_, edge_betweenness_, edge_evidence_, induced_components_,
        kind_weight_, leiden_communities_, louvain_communities_, modularity_, strongly_connected_,
    },
    contract::{
        Analysis_, ArchContract_, ExternalDepsAgg_, Violation_, is_analysis_kind_,
        is_contract_kind_, is_signature_kind_,
    },
    graph::{EdgeData_, TypeNode_},
    params::{AnalysisParams_, ClusterBy_, cluster_name_},
};

/// 执行架构分析并生成 JSON 报告（不含顶层 schema/summary/contract）。
pub(crate) fn analyze_graph_(
    nodes_: &[TypeNode_],
    edges_: &[EdgeData_],
    params_: &AnalysisParams_,
    contract_: &ArchContract_,
    cochange_commits_: &[BTreeSet<String>],
) -> Analysis_ {
    let project_nodes: Vec<usize> = (0..nodes_.len())
        .filter(|&index| !nodes_[index].external_)
        .collect();
    let dense_count = project_nodes.len();
    let mut dense_of = vec![usize::MAX; nodes_.len()];
    for (dense, &global) in project_nodes.iter().enumerate() {
        dense_of[global] = dense;
    }
    let node_path = |dense: usize| -> String {
        nodes_[project_nodes[dense]].full_path_.clone()
    };
    let mut directed = vec![Vec::new(); dense_count];
    let mut undirected = vec![Vec::new(); dense_count];
    for edge in edges_ {
        if !is_analysis_kind_(edge.kind_) {
            continue;
        }
        let Some(src) = dense_of.get(edge.src_).copied() else {
            continue;
        };
        let Some(dst) = dense_of.get(edge.dst_).copied() else {
            continue;
        };
        if src == usize::MAX || dst == usize::MAX {
            continue;
        }
        directed[src].push(dst);
        undirected[src].push(dst);
        undirected[dst].push(src);
    }
    for list in &mut directed {
        list.sort_unstable();
        list.dedup();
    }
    for list in &mut undirected {
        list.sort_unstable();
        list.dedup();
    }
    // 异构边加权、hub 降权、相似度与共变弱修正。
    let path_to_dense: BTreeMap<String, usize> = (0..dense_count)
        .map(|dense| (node_path(dense), dense))
        .collect();
    let mut weighted_pair: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for edge in edges_ {
        if !is_analysis_kind_(edge.kind_) {
            continue;
        }
        let Some(src) = dense_of.get(edge.src_).copied() else {
            continue;
        };
        let Some(dst) = dense_of.get(edge.dst_).copied() else {
            continue;
        };
        if src == usize::MAX || dst == usize::MAX || src == dst {
            continue;
        }
        let weight = edge.count_ as f64 * kind_weight_(params_, edge.kind_);
        if weight <= 0.0 {
            continue;
        }
        let pair = if src < dst {
            (src, dst)
        } else {
            (dst, src)
        };
        *weighted_pair.entry(pair).or_insert(0.0) += weight;
    }
    let mut raw_degree = vec![0.0_f64; dense_count];
    for (&(left, right), &weight) in &weighted_pair {
        raw_degree[left] += weight;
        raw_degree[right] += weight;
    }
    let hub_factor = |dense: usize| -> f64 {
        let degree = raw_degree[dense];
        if params_.hub_threshold_ > 0.0 && degree > params_.hub_threshold_ {
            params_.hub_threshold_ / degree
        } else {
            1.0
        }
    };
    let mut weighted_adj: Vec<BTreeMap<usize, f64>> = vec![BTreeMap::new(); dense_count];
    for (&(left, right), &weight) in &weighted_pair {
        let factor = (hub_factor(left) * hub_factor(right)).sqrt();
        let weight = weight * factor;
        if weight <= 0.0 {
            continue;
        }
        *weighted_adj[left].entry(right).or_insert(0.0) += weight;
        *weighted_adj[right].entry(left).or_insert(0.0) += weight;
    }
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
    let mut sccs = strongly_connected_(&directed);
    sccs.sort_by(|left, right| {
        right
            .len()
            .cmp(&left.len())
            .then_with(|| node_path(left[0]).cmp(&node_path(right[0])))
    });
    let mut clusters = match params_.cluster_ {
        ClusterBy_::Scc => sccs.clone(),
        ClusterBy_::Component => connected_components_(&undirected),
        ClusterBy_::Louvain => community_groups_(&louvain_communities_(
            &weighted_adj,
            params_.resolution_,
            params_.seed_,
            params_.min_cluster_size_,
        )),
        ClusterBy_::Leiden => community_groups_(&leiden_communities_(
            &weighted_adj,
            params_.resolution_,
            params_.seed_,
            params_.min_cluster_size_,
        )),
    };
    clusters.sort_by(|left, right| node_path(left[0]).cmp(&node_path(right[0])));
    let cluster_ids: Vec<String> = (0..clusters.len())
        .map(|index| format!("cluster-{}", index + 1usize))
        .collect();
    let mut cluster_of = vec![0usize; dense_count];
    for (cluster_index, cluster) in clusters.iter().enumerate() {
        for &member in cluster {
            cluster_of[member] = cluster_index;
        }
    }
    let modularity = if matches!(
        params_.cluster_,
        ClusterBy_::Louvain | ClusterBy_::Leiden
    ) {
        modularity_(&weighted_adj, &cluster_of, params_.resolution_)
    } else {
        0.0
    };
    let mut scc_of = vec![0usize; dense_count];
    for (scc_index, scc) in sccs.iter().enumerate() {
        for &member in scc {
            scc_of[member] = scc_index;
        }
    }
    let mut scc_values = Vec::new();
    for (scc_index, scc) in sccs.iter().enumerate() {
        let cyclic = scc.len() > 1usize
            || scc.iter().any(|&member| directed[member].contains(&member));
        scc_values.push(json!({
            "id": format!("scc-{}", scc_index + 1usize),
            "size": scc.len(),
            "cyclic": cyclic,
            "members": scc.iter().map(|&member| node_path(member)).collect::<Vec<_>>(),
        }));
    }

    let mut cluster_values = Vec::new();
    let mut domain_candidates = Vec::new();
    for (cluster_index, cluster) in clusters.iter().enumerate() {
        let members: Vec<String> = cluster.iter().map(|&member| node_path(member)).collect();
        let mut layers = BTreeSet::new();
        let mut domains = BTreeSet::new();
        let mut abilities = BTreeSet::new();
        for &member in cluster {
            let node = &nodes_[project_nodes[member]];
            if let Some(layer) = &node.layer_ {
                layers.insert(layer.clone());
            }
            if let Some(domain) = &node.domain_ {
                domains.insert(domain.clone());
            }
            if let Some(ability) = &node.ability_ {
                abilities.insert(ability.clone());
            }
        }
        let mut internal_edges: BTreeMap<String, u64> = BTreeMap::new();
        for edge in edges_ {
            if !is_analysis_kind_(edge.kind_) {
                continue;
            }
            let Some(src) = dense_of.get(edge.src_).copied() else {
                continue;
            };
            let Some(dst) = dense_of.get(edge.dst_).copied() else {
                continue;
            };
            if src != usize::MAX
                && dst != usize::MAX
                && cluster_of[src] == cluster_index
                && cluster_of[dst] == cluster_index
            {
                *internal_edges.entry(edge.kind_.name().to_string()).or_insert(0u64) +=
                    edge.count_;
            }
        }
        let layers: Vec<String> = layers.into_iter().collect();
        let domains: Vec<String> = domains.into_iter().collect();
        let abilities: Vec<String> = abilities.into_iter().collect();
        cluster_values.push(json!({
            "id": cluster_ids[cluster_index],
            "size": cluster.len(),
            "members": members,
            "layers": layers,
            "domains": domains,
            "abilities": abilities,
            "internal_edges": internal_edges,
        }));
        domain_candidates.push(json!({
            "id": format!("domain-candidate-{}", cluster_index + 1usize),
            "cluster": cluster_ids[cluster_index],
            "size": cluster.len(),
            "members": members,
            "layers": layers,
            "domains": domains,
        }));
    }

    // 类型级稀疏 DSM 与簇级 DSM。
    let mut dsm_edges: BTreeMap<(String, String), BTreeMap<String, u64>> = BTreeMap::new();
    let mut cluster_matrix_counts: BTreeMap<(usize, usize), BTreeMap<String, u64>> =
        BTreeMap::new();
    let mut fan_in = vec![0u64; dense_count];
    let mut fan_out = vec![0u64; dense_count];
    let mut external_out: Vec<BTreeMap<String, u64>> = vec![BTreeMap::new(); dense_count];
    let mut external_dependencies: ExternalDepsAgg_ = BTreeMap::new();
    for edge in edges_ {
        let src_dense = dense_of.get(edge.src_).copied().unwrap_or(usize::MAX);
        let dst_dense = dense_of.get(edge.dst_).copied().unwrap_or(usize::MAX);
        if src_dense != usize::MAX && dst_dense != usize::MAX {
            if !is_analysis_kind_(edge.kind_) {
                continue;
            }
            if src_dense != dst_dense {
                fan_out[src_dense] += edge.count_;
                fan_in[dst_dense] += edge.count_;
            }
            *dsm_edges
                .entry((node_path(src_dense), node_path(dst_dense)))
                .or_default()
                .entry(edge.kind_.name().to_string())
                .or_insert(0u64) += edge.count_;
            *cluster_matrix_counts
                .entry((cluster_of[src_dense], cluster_of[dst_dense]))
                .or_default()
                .entry(edge.kind_.name().to_string())
                .or_insert(0u64) += edge.count_;
        } else if src_dense != usize::MAX
            && dst_dense == usize::MAX
            && !nodes_[edge.src_].external_
            && nodes_[edge.dst_].external_
        {
            let crate_name = nodes_[edge.dst_].name_.clone();
            *external_out[src_dense].entry(crate_name.clone()).or_insert(0u64) +=
                edge.count_;
            let entry = external_dependencies
                .entry(crate_name)
                .or_insert_with(|| (0u64, BTreeSet::new(), BTreeMap::new()));
            entry.0 += edge.count_;
            entry.1.insert(node_path(src_dense));
            *entry
                .2
                .entry(edge.kind_.name().to_string())
                .or_insert(0u64) += edge.count_;
        }
    }
    let project_paths: Vec<String> = (0..dense_count).map(node_path).collect();
    let mut sorted_paths = project_paths.clone();
    sorted_paths.sort();
    let dsm_edge_values: Vec<Value> = dsm_edges
        .into_iter()
        .map(|((source, target), counts)| {
            let total: u64 = counts.values().copied().sum();
            json!({
                "source": source,
                "target": target,
                "total": total,
                "counts": counts,
            })
        })
        .collect();
    let cluster_count = clusters.len();
    let mut matrix = vec![vec![0u64; cluster_count]; cluster_count];
    let mut cluster_edge_values = Vec::new();
    for ((from, to), counts) in &cluster_matrix_counts {
        let total: u64 = counts.values().copied().sum();
        matrix[*from][*to] = total;
        cluster_edge_values.push(json!({
            "source": cluster_ids[*from],
            "target": cluster_ids[*to],
            "total": total,
            "counts": counts,
        }));
    }
    let fan_in_out_values: Vec<Value> = (0..dense_count)
        .map(|dense| {
            let node = &nodes_[project_nodes[dense]];
            json!({
                "type": node.full_path_,
                "layer": node.layer_,
                "domain": node.domain_,
                "ability": node.ability_,
                "fan_in": fan_in[dense],
                "fan_out": fan_out[dense],
                "external_out": external_out[dense],
            })
        })
        .collect();
    let external_dependency_values: Vec<Value> = external_dependencies
        .into_iter()
        .map(|(crate_name, (count, sources, kinds))| {
            json!({
                "crate": crate_name,
                "count": count,
                "sources": sources.into_iter().collect::<Vec<_>>(),
                "kinds": kinds,
            })
        })
        .collect();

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

    // 标签一致性证据（只读标签，不覆盖人工标签）。
    let mut label_conflicts: Vec<Value> = Vec::new();
    let mut domain_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut layer_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut ability_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for dense in 0..dense_count {
        let node = &nodes_[project_nodes[dense]];
        if let Some(domain) = &node.domain_ {
            domain_groups.entry(domain.clone()).or_default().push(dense);
        }
        if let Some(layer) = &node.layer_ {
            layer_groups.entry(layer.clone()).or_default().push(dense);
        }
        if let Some(ability) = &node.ability_ {
            ability_groups.entry(ability.clone()).or_default().push(dense);
        }
    }
    for (cluster_index, cluster) in clusters.iter().enumerate() {
        if cluster.len() < 2usize {
            continue;
        }
        let mut domains = BTreeSet::new();
        for &member in cluster {
            if let Some(domain) = &nodes_[project_nodes[member]].domain_ {
                domains.insert(domain.clone());
            }
        }
        if domains.len() > 1usize {
            let mut evidence = Vec::new();
            for edge in edges_ {
                if !is_analysis_kind_(edge.kind_) || evidence.len() >= 5usize {
                    continue;
                }
                let Some(src) = dense_of.get(edge.src_).copied() else {
                    continue;
                };
                let Some(dst) = dense_of.get(edge.dst_).copied() else {
                    continue;
                };
                if src != usize::MAX
                    && dst != usize::MAX
                    && cluster_of[src] == cluster_index
                    && cluster_of[dst] == cluster_index
                    && nodes_[project_nodes[src]].domain_ != nodes_[project_nodes[dst]].domain_
                {
                    evidence.push(edge_evidence_(edge, nodes_));
                }
            }
            label_conflicts.push(conflict_value_(
                "cluster_mixes_domains",
                format!(
                    "簇 {} 混合了多个声明 domain",
                    cluster_ids[cluster_index]
                ),
                cluster.iter().map(|&member| node_path(member)).collect(),
                Vec::new(),
                domains.into_iter().collect(),
                vec![cluster_ids[cluster_index].clone()],
                evidence,
            ));
        }
    }
    let mut layer_conflict_evidence: BTreeMap<(String, String), Vec<Value>> = BTreeMap::new();
    for (scc_index, scc) in sccs.iter().enumerate() {
        if scc.len() < 2usize {
            continue;
        }
        let mut layers = BTreeSet::new();
        let mut domains = BTreeSet::new();
        for &member in scc {
            let node = &nodes_[project_nodes[member]];
            if let Some(layer) = &node.layer_ {
                layers.insert(layer.clone());
            }
            if let Some(domain) = &node.domain_ {
                domains.insert(domain.clone());
            }
        }
        if layers.len() > 1usize {
            let scc_id = format!("scc-{}", scc_index + 1usize);
            let mut evidence = Vec::new();
            for edge in edges_ {
                if !is_analysis_kind_(edge.kind_) || evidence.len() >= 5usize {
                    continue;
                }
                let Some(src) = dense_of.get(edge.src_).copied() else {
                    continue;
                };
                let Some(dst) = dense_of.get(edge.dst_).copied() else {
                    continue;
                };
                if src != usize::MAX
                    && dst != usize::MAX
                    && scc_of[src] == scc_index
                    && scc_of[dst] == scc_index
                    && nodes_[project_nodes[src]].layer_ != nodes_[project_nodes[dst]].layer_
                {
                    evidence.push(edge_evidence_(edge, nodes_));
                }
            }
            let layers_vec: Vec<String> = layers.iter().cloned().collect();
            for first in layers.iter() {
                for second in layers.iter() {
                    if first != second {
                        let entry = layer_conflict_evidence
                            .entry((first.clone(), second.clone()))
                            .or_default();
                        if entry.len() < 5usize {
                            entry.extend(evidence.iter().take(5usize).cloned());
                        }
                    }
                }
            }
            label_conflicts.push(conflict_value_(
                "cycle_crosses_layers",
                format!("强连通分量 {scc_id} 跨越多个 layer"),
                scc.iter().map(|&member| node_path(member)).collect(),
                layers_vec,
                Vec::new(),
                vec![scc_id],
                evidence,
            ));
        }
        if domains.len() > 1usize {
            let scc_id = format!("scc-{}", scc_index + 1usize);
            label_conflicts.push(conflict_value_(
                "cycle_mixes_domains",
                format!("强连通分量 {scc_id} 混合了多个声明 domain"),
                scc.iter().map(|&member| node_path(member)).collect(),
                Vec::new(),
                domains.into_iter().collect(),
                vec![scc_id],
                Vec::new(),
            ));
        }
    }
    for (domain, members) in &domain_groups {
        let clusters_for_domain: BTreeSet<String> = members
            .iter()
            .map(|&member| cluster_ids[cluster_of[member]].clone())
            .collect();
        if clusters_for_domain.len() > 1usize {
            label_conflicts.push(conflict_value_(
                "domain_split_across_clusters",
                format!("domain {domain} 的成员分布在多个簇中"),
                members.iter().map(|&member| node_path(member)).collect(),
                Vec::new(),
                vec![domain.clone()],
                clusters_for_domain.into_iter().collect(),
                Vec::new(),
            ));
        }
        if members.len() >= 2usize {
            let mut flags = vec![false; dense_count];
            for &member in members {
                flags[member] = true;
            }
            let components = induced_components_(members, &undirected, &flags);
            if components.len() > 1usize {
                label_conflicts.push(conflict_value_(
                    "domain_disconnected",
                    format!("domain {domain} 的成员在关系图中不连通"),
                    members.iter().map(|&member| node_path(member)).collect(),
                    Vec::new(),
                    vec![domain.clone()],
                    components
                        .iter()
                        .map(|component| {
                            format!(
                                "component({})",
                                component
                                    .iter()
                                    .map(|&member| node_path(member))
                                    .collect::<Vec<_>>()
                                    .join(",")
                            )
                        })
                        .collect(),
                    Vec::new(),
                ));
            }
        }
    }
    for (ability, members) in &ability_groups {
        if members.len() < 2usize {
            continue;
        }
        let mut flags = vec![false; dense_count];
        for &member in members {
            flags[member] = true;
        }
        let components = induced_components_(members, &undirected, &flags);
        if components.len() > 1usize {
            label_conflicts.push(conflict_value_(
                "ability_disconnected",
                format!("ability {ability} 的成员在关系图中不连通"),
                members.iter().map(|&member| node_path(member)).collect(),
                Vec::new(),
                Vec::new(),
                components
                    .iter()
                    .map(|component| {
                        format!(
                            "component({})",
                            component
                                .iter()
                                .map(|&member| node_path(member))
                                .collect::<Vec<_>>()
                                .join(",")
                        )
                    })
                    .collect(),
                Vec::new(),
            ));
        }
    }
    for (layer_from, layer_to) in layer_conflict_evidence.keys() {
        let evidence = layer_conflict_evidence
            .get(&(layer_from.clone(), layer_to.clone()))
            .cloned()
            .unwrap_or_default();
        if !layer_direction_conflicts.iter().any(|conflict| {
            conflict["kind"].as_str() == Some("layer_direction_conflict")
                && conflict["layers"][0].as_str() == Some(layer_from.as_str())
                && conflict["layers"][1].as_str() == Some(layer_to.as_str())
        }) {
            layer_direction_conflicts.push(conflict_value_(
                "layer_direction_conflict",
                format!(
                    "层 {} 与 {} 在强连通分量中互相依赖",
                    layer_from, layer_to
                ),
                Vec::new(),
                vec![layer_from.clone(), layer_to.clone()],
                Vec::new(),
                Vec::new(),
                evidence,
            ));
        }
    }
    label_conflicts.extend(layer_direction_conflicts);

    // 显式契约检查。
    let mut violations: Vec<Violation_> = Vec::new();
    let mut push_violation_ = |violation: Violation_| {
        violations.push(violation);
    };
    for edge in edges_ {
        if !is_contract_kind_(edge.kind_) {
            continue;
        }
        if nodes_[edge.src_].external_ || nodes_[edge.dst_].external_ {
            continue;
        }
        let src_layer = nodes_[edge.src_].layer_.as_deref();
        let dst_layer = nodes_[edge.dst_].layer_.as_deref();
        if let (Some(src_layer), Some(dst_layer)) = (src_layer, dst_layer)
            && src_layer != dst_layer
            && contract_.layer_dependencies_.contains_key(src_layer)
            && contract_.layer_dependencies_.contains_key(dst_layer)
            && !contract_
                .layer_dependencies_
                .get(src_layer)
                .is_some_and(|allowed| allowed.contains(dst_layer))
        {
            push_violation_(Violation_ {
                rule_id_: "layer-direction".to_string(),
                level_: "error".to_string(),
                message_: format!(
                    "层依赖违规：{} 不允许依赖 {}（{} --{}--> {}）",
                    src_layer,
                    dst_layer,
                    nodes_[edge.src_].full_path_,
                    edge.kind_.name(),
                    nodes_[edge.dst_].full_path_
                ),
                source_: Some(nodes_[edge.src_].full_path_.clone()),
                target_: Some(nodes_[edge.dst_].full_path_.clone()),
                kind_: Some(edge.kind_.name().to_string()),
                file_: Some(edge.sample_file_.clone()),
                line_: Some(edge.sample_line_),
                column_: Some(edge.sample_column_),
            });
        }
        if !contract_.domain_dependencies_.is_empty() {
            let src_domain = nodes_[edge.src_].domain_.as_deref();
            let dst_domain = nodes_[edge.dst_].domain_.as_deref();
            if let (Some(src_domain), Some(dst_domain)) = (src_domain, dst_domain)
                && src_domain != dst_domain
                && contract_.domain_dependencies_.contains_key(src_domain)
                && !contract_
                    .domain_dependencies_
                    .get(src_domain)
                    .is_some_and(|allowed| allowed.contains(dst_domain))
            {
                push_violation_(Violation_ {
                    rule_id_: "domain-direction".to_string(),
                    level_: "error".to_string(),
                    message_: format!(
                        "领域依赖违规：{} 不允许依赖 {}（{} --{}--> {}）",
                        src_domain,
                        dst_domain,
                        nodes_[edge.src_].full_path_,
                        edge.kind_.name(),
                        nodes_[edge.dst_].full_path_
                    ),
                    source_: Some(nodes_[edge.src_].full_path_.clone()),
                    target_: Some(nodes_[edge.dst_].full_path_.clone()),
                    kind_: Some(edge.kind_.name().to_string()),
                    file_: Some(edge.sample_file_.clone()),
                    line_: Some(edge.sample_line_),
                    column_: Some(edge.sample_column_),
                });
            }
        }
    }
    // 层依赖图环检测。
    let mut layer_names: BTreeSet<String> = BTreeSet::new();
    let mut layer_edges_all: Vec<(String, String, &EdgeData_)> = Vec::new();
    for edge in edges_ {
        if !is_contract_kind_(edge.kind_)
            || nodes_[edge.src_].external_
            || nodes_[edge.dst_].external_
        {
            continue;
        }
        let (Some(src_layer), Some(dst_layer)) = (
            nodes_[edge.src_].layer_.clone(),
            nodes_[edge.dst_].layer_.clone(),
        ) else {
            continue;
        };
        if src_layer == dst_layer {
            continue;
        }
        layer_names.insert(src_layer.clone());
        layer_names.insert(dst_layer.clone());
        layer_edges_all.push((src_layer, dst_layer, edge));
    }
    let layer_names: Vec<String> = layer_names.into_iter().collect();
    let layer_index: BTreeMap<String, usize> = layer_names
        .iter()
        .enumerate()
        .map(|(index, name)| (name.clone(), index))
        .collect();
    let mut layer_directed = vec![Vec::new(); layer_names.len()];
    for (src_layer, dst_layer, _) in &layer_edges_all {
        if let (Some(&src), Some(&dst)) =
            (layer_index.get(src_layer), layer_index.get(dst_layer))
        {
            layer_directed[src].push(dst);
        }
    }
    for list in &mut layer_directed {
        list.sort_unstable();
        list.dedup();
    }
    for scc in strongly_connected_(&layer_directed) {
        if scc.len() < 2usize {
            continue;
        }
        let members: Vec<String> = scc
            .iter()
            .map(|&index| layer_names[index].clone())
            .collect();
        let evidence_edge = layer_edges_all
            .iter()
            .find(|(src_layer, dst_layer, _)| {
                members.contains(src_layer) && members.contains(dst_layer)
            })
            .map(|(_, _, edge)| *edge);
        push_violation_(Violation_ {
            rule_id_: "layer-cycle".to_string(),
            level_: "error".to_string(),
            message_: format!("层依赖存在环：{}", members.join(" -> ")),
            source_: None,
            target_: None,
            kind_: None,
            file_: evidence_edge.map(|edge| edge.sample_file_.clone()),
            line_: evidence_edge.map(|edge| edge.sample_line_),
            column_: evidence_edge.map(|edge| edge.sample_column_),
        });
    }
    violations.sort_by(|left, right| {
        left.rule_id_
            .cmp(&right.rule_id_)
            .then_with(|| left.source_.cmp(&right.source_))
            .then_with(|| left.target_.cmp(&right.target_))
            .then_with(|| left.kind_.cmp(&right.kind_))
            .then_with(|| left.file_.cmp(&right.file_))
            .then_with(|| left.line_.cmp(&right.line_))
    });
    let violation_values: Vec<Value> = violations
        .iter()
        .map(|violation| {
            json!({
                "rule": violation.rule_id_,
                "level": violation.level_,
                "message": violation.message_,
                "source": violation.source_,
                "target": violation.target_,
                "kind": violation.kind_,
                "file": violation.file_,
                "line": violation.line_,
                "column": violation.column_,
            })
        })
        .collect();

    // 凝聚 DAG、拓扑/最长路径层级与环内回边证据。
    let mut condensation_edges: BTreeMap<(usize, usize), u64> = BTreeMap::new();
    let mut feedback_edges: Vec<Value> = Vec::new();
    for edge in edges_ {
        if !is_analysis_kind_(edge.kind_) {
            continue;
        }
        let src_dense = dense_of.get(edge.src_).copied().unwrap_or(usize::MAX);
        let dst_dense = dense_of.get(edge.dst_).copied().unwrap_or(usize::MAX);
        if src_dense == usize::MAX || dst_dense == usize::MAX {
            continue;
        }
        let src_scc = scc_of[src_dense];
        let dst_scc = scc_of[dst_dense];
        if src_scc == dst_scc {
            if (sccs[src_scc].len() > 1usize || src_dense == dst_dense)
                && feedback_edges.len() < 100usize
            {
                feedback_edges.push(edge_evidence_(edge, nodes_));
            }
            continue;
        }
        *condensation_edges
            .entry((src_scc, dst_scc))
            .or_insert(0u64) += edge.count_;
    }
    let mut condensation_adjacency: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    let mut condensation_indegree = vec![0usize; sccs.len()];
    for &(src_scc, dst_scc) in condensation_edges.keys() {
        if condensation_adjacency
            .entry(src_scc)
            .or_default()
            .insert(dst_scc)
        {
            condensation_indegree[dst_scc] += 1usize;
        }
    }
    let mut topo_queue: BTreeSet<usize> = (0..sccs.len())
        .filter(|&index| condensation_indegree[index] == 0usize)
        .collect();
    let mut topo_order = Vec::new();
    while let Some(node) = topo_queue.iter().next().copied() {
        topo_queue.remove(&node);
        topo_order.push(node);
        if let Some(nexts) = condensation_adjacency.get(&node) {
            for &next in nexts {
                condensation_indegree[next] =
                    condensation_indegree[next].saturating_sub(1usize);
                if condensation_indegree[next] == 0usize {
                    topo_queue.insert(next);
                }
            }
        }
    }
    let mut condensation_rank = vec![0usize; sccs.len()];
    for &node in &topo_order {
        if let Some(nexts) = condensation_adjacency.get(&node) {
            for &next in nexts {
                condensation_rank[next] =
                    condensation_rank[next].max(condensation_rank[node] + 1usize);
            }
        }
    }
    let condensation_edge_values: Vec<Value> = condensation_edges
        .iter()
        .map(|(&(src_scc, dst_scc), &count)| {
            json!({
                "from_scc": format!("scc-{}", src_scc + 1usize),
                "to_scc": format!("scc-{}", dst_scc + 1usize),
                "count": count,
            })
        })
        .collect();
    let condensation_ranks: Vec<Value> = (0..sccs.len())
        .map(|scc| {
            json!({
                "scc": format!("scc-{}", scc + 1usize),
                "rank": condensation_rank[scc],
                "members": sccs[scc].iter().map(|&member| node_path(member)).collect::<Vec<_>>(),
            })
        })
        .collect();
    let layer_hints: Vec<Value> = (0..dense_count)
        .map(|dense| {
            json!({
                "type": node_path(dense),
                "rank": condensation_rank[scc_of[dense]],
            })
        })
        .collect();

    // 边介数。
    let betweenness = edge_betweenness_(&directed);
    let mut betweenness_entries: Vec<((usize, usize), f64)> =
        betweenness.into_iter().collect();
    betweenness_entries.sort_by(|left, right| {
        right
            .1
            .partial_cmp(&left.1)
            .unwrap_or(core::cmp::Ordering::Equal)
            .then_with(|| node_path(left.0.0).cmp(&node_path(right.0.0)))
            .then_with(|| node_path(left.0.1).cmp(&node_path(right.0.1)))
    });
    let edge_betweenness_values: Vec<Value> = betweenness_entries
        .iter()
        .take(30usize)
        .map(|((src, dst), score)| {
            json!({
                "source": node_path(*src),
                "target": node_path(*dst),
                "score": score,
            })
        })
        .collect();

    // 入口到出口的路径与 ability 候选。
    let mut in_degree = vec![0usize; dense_count];
    for nexts in &directed {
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
            &directed,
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
    let entry_flow_values: Vec<Value> = entry_paths
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let entry = *path.first().unwrap_or(&0usize);
            let exit = *path.last().unwrap_or(&0usize);
            let layers: Vec<String> = path
                .iter()
                .filter_map(|&dense| nodes_[project_nodes[dense]].layer_.clone())
                .collect();
            json!({
                "id": format!("entry-flow-{}", index + 1usize),
                "entry": node_path(entry),
                "exit": node_path(exit),
                "length": path.len().saturating_sub(1usize),
                "weight": path_weight(path),
                "path": path.iter().map(|&dense| node_path(dense)).collect::<Vec<_>>(),
                "layers": layers,
            })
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
    let entry_ability_values: Vec<Value> = entry_groups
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
            json!({
                "id": format!("entry-ability-{}", index + 1usize),
                "entry": entry,
                "exit": exit,
                "path_count": paths.len(),
                "weight": weight,
                "layers": layers.into_iter().collect::<Vec<_>>(),
                "paths": sample_paths,
            })
        })
        .collect();

    // 标签漂移与只读建议。
    let mut cluster_domain_counts: Vec<BTreeMap<String, usize>> =
        vec![BTreeMap::new(); clusters.len()];
    let mut cluster_layer_counts: Vec<BTreeMap<String, usize>> =
        vec![BTreeMap::new(); clusters.len()];
    for dense in 0..dense_count {
        let node = &nodes_[project_nodes[dense]];
        if let Some(domain) = &node.domain_ {
            *cluster_domain_counts[cluster_of[dense]]
                .entry(domain.clone())
                .or_insert(0usize) += 1usize;
        }
        if let Some(layer) = &node.layer_ {
            *cluster_layer_counts[cluster_of[dense]]
                .entry(layer.clone())
                .or_insert(0usize) += 1usize;
        }
    }
    let majority_domain: Vec<Option<String>> = cluster_domain_counts
        .iter()
        .map(|counts| {
            counts
                .iter()
                .max_by(|left, right| {
                    left.1
                        .cmp(right.1)
                        .then_with(|| right.0.cmp(left.0))
                })
                .map(|(domain, _)| domain.clone())
        })
        .collect();
    let majority_layer: Vec<Option<String>> = cluster_layer_counts
        .iter()
        .map(|counts| {
            counts
                .iter()
                .max_by(|left, right| {
                    left.1
                        .cmp(right.1)
                        .then_with(|| right.0.cmp(left.0))
                })
                .map(|(layer, _)| layer.clone())
        })
        .collect();
    let mut cluster_drift = Vec::new();
    let mut suggested_domain = Vec::new();
    for dense in 0..dense_count {
        let node = &nodes_[project_nodes[dense]];
        let own_cluster = cluster_of[dense];
        let mut neighbor_cluster_weights: BTreeMap<usize, f64> = BTreeMap::new();
        for (&neighbor, &weight) in &weighted_adj[dense] {
            *neighbor_cluster_weights
                .entry(cluster_of[neighbor])
                .or_insert(0.0) += weight;
        }
        let mut top_neighbors: Vec<(f64, usize)> = weighted_adj[dense]
            .iter()
            .map(|(&neighbor, &weight)| (weight, neighbor))
            .collect();
        top_neighbors.sort_by(|left, right| {
            right
                .0
                .partial_cmp(&left.0)
                .unwrap_or(core::cmp::Ordering::Equal)
                .then_with(|| node_path(left.1).cmp(&node_path(right.1)))
        });
        top_neighbors.truncate(3usize);
        let top_neighbor_values: Vec<Value> = top_neighbors
            .iter()
            .map(|(weight, neighbor)| {
                json!({
                    "type": node_path(*neighbor),
                    "weight": weight,
                    "cluster": cluster_ids[cluster_of[*neighbor]],
                })
            })
            .collect();
        let best_neighbor = neighbor_cluster_weights
            .iter()
            .max_by(|left, right| {
                left.1
                    .partial_cmp(right.1)
                    .unwrap_or(core::cmp::Ordering::Equal)
                    .then_with(|| right.0.cmp(left.0))
            })
            .map(|(&cluster, &weight)| (cluster, weight));
        if let Some(domain) = &node.domain_ {
            let mut reasons: Vec<&'static str> = Vec::new();
            if let Some(cluster_domain) = &majority_domain[own_cluster]
                && cluster_domain != domain
            {
                reasons.push("cluster_domain_mismatch");
            }
            if let Some(layer) = &node.layer_
                && let Some(cluster_layer) = &majority_layer[own_cluster]
                && cluster_layer != layer
            {
                reasons.push("cluster_layer_mismatch");
            }
            if let Some((best_cluster, best_weight)) = best_neighbor
                && best_cluster != own_cluster
                && best_weight
                    > neighbor_cluster_weights
                        .get(&own_cluster)
                        .copied()
                        .unwrap_or(0.0)
            {
                reasons.push("neighbor_cluster_drift");
            }
            if !reasons.is_empty() {
                cluster_drift.push(json!({
                    "type": node.full_path_,
                    "declared_domain": domain,
                    "declared_layer": node.layer_,
                    "own_cluster": cluster_ids[own_cluster],
                    "cluster_domain": majority_domain[own_cluster],
                    "cluster_layer": majority_layer[own_cluster],
                    "neighbor_cluster": best_neighbor.map(|(cluster, _)| cluster_ids[cluster].clone()),
                    "reasons": reasons,
                    "top_neighbors": top_neighbor_values,
                }));
            }
        } else {
            suggested_domain.push(json!({
                "type": node.full_path_,
                "suggested_cluster": cluster_ids[own_cluster],
                "cluster_domain": majority_domain[own_cluster],
                "cluster_layer": majority_layer[own_cluster],
                "top_neighbors": top_neighbor_values,
            }));
        }
    }
    let report = json!({
        "clusters": cluster_values,
        "domain_candidates": domain_candidates,
        "sccs": scc_values,
        "community": {
            "algorithm": cluster_name_(params_.cluster_),
            "modularity": modularity,
            "seed": params_.seed_,
            "resolution": params_.resolution_,
            "min_cluster_size": params_.min_cluster_size_,
            "hub_threshold": params_.hub_threshold_,
            "weights": params_.weights_,
            "weighted_edges": weighted_pair.len(),
        },
        "similarity": {
            "metric": "jaccard+adamic_adar",
            "top": similarity_values,
        },
        "condensation": {
            "scc_count": sccs.len(),
            "edges": condensation_edge_values,
            "ranks": condensation_ranks,
            "layer_hints": layer_hints,
            "feedback_edges": feedback_edges,
        },
        "edge_betweenness": edge_betweenness_values,
        "entry_exit_flows": entry_flow_values,
        "entry_exit_ability_candidates": entry_ability_values,
        "cochange": {
            "commits": cochange_commits_.len(),
            "pairs": cochange_pairs,
        },
        "cluster_drift": cluster_drift,
        "suggested_domain": suggested_domain,
        "dsm": {
            "unit": "type",
            "nodes": sorted_paths,
            "edges": dsm_edge_values,
        },
        "dsm_clusters": {
            "unit": "cluster",
            "nodes": cluster_ids,
            "matrix": matrix,
            "edges": cluster_edge_values,
        },
        "fan_in_out": fan_in_out_values,
        "external_dependencies": external_dependency_values,
        "layer_directions": {
            "edges": layer_direction_edges,
            "inferred": inferred_directions,
        },
        "vertical_flows": vertical_flows,
        "ability_candidates": ability_candidates,
        "label_conflicts": label_conflicts,
        "violations": violation_values,
    });
    Analysis_ {
        report_: report,
        violations_: violations,
    }
}
