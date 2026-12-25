//! cqb_graph：通过 cqb_svr 查询接口抓取类型与关系并生成径向 SVG 图。
//!
//! 抓取流程分为：按符号种类获取全部符号、按 crate 前缀批量获取关系、把函数/impl
//! 关系投影到所属类型、汇总类型之间的有向边、布局并渲染 SVG。

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    process::ExitCode,
};
use serde_json::{Value, json};

mod algorithms;
mod client;
mod contract;
mod graph;
mod layout;
mod render;
mod options;
mod params;

use algorithms::{
    collect_git_cochange_commits_, community_groups_, conflict_value_, connected_components_,
    dfs_entry_paths_, dfs_layer_paths_, edge_betweenness_, edge_evidence_, induced_components_,
    kind_weight_, leiden_communities_, louvain_communities_, modularity_, strongly_connected_,
};
use client::{Client_, fetch_relations_, fetch_symbols_};
use contract::{
    Analysis_, ArchContract_, ExternalDepsAgg_, Violation_, is_analysis_kind_, is_contract_kind_,
    is_signature_kind_, load_contract_, load_params_,
};
use graph::{EdgeData_, TypeNode_, build_graph_};
use layout::{layout_architecture_, layout_radial_};
use render::{render_architecture_svg_, render_svg_};
use options::{
    LayoutMode_, Options_, ReportFormat_, find_repo_root_, parse_options_,
};
use params::{AnalysisParams_, ClusterBy_, cluster_name_, params_value_};

/// 分析/抓取流程的简化结果类型。
///
/// @ability analyze
/// @domain query
/// @layer analysis_layer
type Result_<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn run_() -> Result_<()> {
    let options = match parse_options_() {
        Ok(options) => options,
        Err(message) => {
            if message.starts_with("用法:") {
                eprintln!("{message}");
                return Ok(());
            }
            return Err(message.into());
        }
    };
    let params = load_params_(options.params_.as_ref(), options.cluster_)?;
    if options.async_ {
        if options.report_.is_none() {
            return Err("--async 需要同时提供 --report".into());
        }
        return run_async_report_(&options, &params);
    }
    let client = Client_::new_(options.socket_.clone(), options.rev_.clone());
    let symbols = fetch_symbols_(&client)?;
    eprintln!("cqb_graph: symbols={}", symbols.len());
    let relations = fetch_relations_(&client, &symbols)?;
    let (mut nodes, edges, mut stats) = build_graph_(&symbols, &relations);
    let contract = load_contract_(options.contract_.as_ref())?;
    let (git_commits, cochange_error) = if params.cochange_commits_ > 0usize {
        collect_git_cochange_commits_(&find_repo_root_(), params.cochange_commits_)
    } else {
        (Vec::new(), None)
    };
    let cochange_sets: Vec<BTreeSet<String>> = git_commits
        .iter()
        .filter_map(|files| {
            let set: BTreeSet<String> = nodes
                .iter()
                .filter(|node| !node.external_ && files.contains(&node.file_))
                .map(|node| node.full_path_.clone())
                .collect();
            if set.is_empty() {
                None
            } else {
                Some(set)
            }
        })
        .collect();
    let layout = layout_radial_(&nodes, &edges, &mut stats);
    let architecture_layout = (options.layout_ == LayoutMode_::Architecture)
        .then(|| layout_architecture_(&nodes, &contract));
    eprintln!(
        "cqb_graph: types={} relations={} edges={} mapped_relations={} skipped=(unresolved={}, source={}, target={}) self={} components={} isolated={} root={} depth={}",
        stats.type_nodes_,
        stats.relations_fetched_,
        stats.edges_aggregated_,
        stats.mapped_relations_,
        stats.skipped_unresolved_target_,
        stats.skipped_source_owner_,
        stats.skipped_target_owner_,
        stats.self_edges_,
        stats.components_,
        stats.isolated_nodes_,
        if layout.virtual_root_ { "ROOT" } else { "type" },
        stats.max_depth_,
    );
    eprintln!(
        "cqb_graph: layer edges internal={} cross={} unknown={}; domain edges internal={} cross={} unknown={}",
        stats.layer_internal_,
        stats.layer_cross_,
        stats.layer_unknown_,
        stats.domain_internal_,
        stats.domain_cross_,
        stats.domain_unknown_,
    );
    eprintln!(
        "cqb_graph: source-owner skip kinds={:?}",
        stats.source_skip_kinds_
    );
    eprintln!(
        "cqb_graph: target-owner skip kinds={:?}",
        stats.target_skip_kinds_
    );
    let positions: &[(f64, f64)] = architecture_layout
        .as_ref()
        .map(|architecture| architecture.positions_.as_slice())
        .unwrap_or(layout.positions_.as_slice());
    for (index, node) in nodes.iter_mut().enumerate() {
        if let Some((x, y)) = positions.get(index) {
            node.x_ = *x;
            node.y_ = *y;
        }
    }
    if !options.no_svg_ {
        let svg = match &architecture_layout {
            Some(architecture) => {
                render_architecture_svg_(&nodes, &edges, &stats, architecture)
            }
            None => render_svg_(&nodes, &edges, &stats, &layout, options.color_by_),
        };
        if let Some(parent) = options.output_.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(&options.output_, svg)?;
        eprintln!("cqb_graph: wrote {}", options.output_.display());
    }
    if let Some(report_path) = &options.report_ {
        let analysis =
            analyze_graph_(&nodes, &edges, &params, &contract, &cochange_sets);
        let sarif = sarif_report_(&analysis.violations_);
        let mut report = json!({
            "schema": "cqb-architecture-report/v2",
            "algorithm_version": "cqb-analysis/1",
            "cluster_algorithm": cluster_name_(params.cluster_),
            "revision": options.rev_,
            "seed": params.seed_,
            "params": params_value_(&params),
            "generated_at": std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_secs())
                .unwrap_or(0),
            "cochange_error": cochange_error,
            "summary": {
                "symbols": stats.total_symbols_,
                "type_nodes": stats.type_nodes_,
                "external_nodes": stats.external_nodes_,
                "relations_fetched": stats.relations_fetched_,
                "edges_aggregated": stats.edges_aggregated_,
                "mapped_relations": stats.mapped_relations_,
            },
            "contract": {
                "layer_dependencies": contract.layer_dependencies_,
                "domain_dependencies": contract.domain_dependencies_,
            },
        });
        if let (Some(target), Some(analysis_object)) =
            (report.as_object_mut(), analysis.report_.as_object())
        {
            for (key, value) in analysis_object {
                target.insert(key.clone(), value.clone());
            }
        }
        if let Some(parent) = report_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let sarif_path = report_path.with_extension("sarif");
        match options.format_ {
            ReportFormat_::Json => {
                fs::write(report_path, serde_json::to_string_pretty(&report)?)?;
            }
            ReportFormat_::Sarif => {
                fs::write(report_path, serde_json::to_string_pretty(&sarif)?)?;
            }
            ReportFormat_::Both => {
                fs::write(report_path, serde_json::to_string_pretty(&report)?)?;
                fs::write(&sarif_path, serde_json::to_string_pretty(&sarif)?)?;
            }
        }
        eprintln!(
            "cqb_graph: wrote report {} (clusters={}, violations={})",
            report_path.display(),
            analysis
                .report_
                .get("clusters")
                .and_then(|value| value.as_array())
                .map(|value| value.len())
                .unwrap_or(0usize),
            analysis.violations_.len()
        );
    }
    Ok(())
}

/// 从错误响应体提取错误文本。
fn error_message_(body_: &[u8]) -> String {
    serde_json::from_slice::<Value>(body_)
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(|error| error.as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| String::from_utf8_lossy(body_).to_string())
}

/// 作为推荐客户端，向 cqb_svr 提交异步分析任务、轮询并下载结果。
fn run_async_report_(
    options_: &Options_,
    params_: &AnalysisParams_,
) -> Result_<()> {
    let Some(report_path) = options_.report_.as_ref() else {
        return Err("--async 需要 --report".into());
    };
    let contract_value = if let Some(path) = &options_.contract_ {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("读取契约 {} 失败：{error}", path.display()))?;
        Some(
            serde_json::from_str::<Value>(&text)
                .map_err(|error| format!("解析契约 {} 失败：{error}", path.display()))?,
        )
    } else {
        None
    };
    let request = json!({
        "revision": options_.rev_,
        "params": params_value_(params_),
        "contract": contract_value,
    });
    let body = serde_json::to_vec(&request)?;
    let client = Client_::new_(options_.socket_.clone(), None);
    let (status, response) = client.post_("/analysis/jobs", &body)?;
    if !(200u16..300u16).contains(&status) {
        return Err(format!(
            "提交分析任务失败（HTTP {status}）：{}",
            error_message_(&response)
        )
        .into());
    }
    let submitted: Value = serde_json::from_slice(&response)
        .map_err(|error| format!("解析分析任务响应失败：{error}"))?;
    let Some(job_id) = submitted
        .get("job_id")
        .and_then(|value| value.as_str())
        .map(str::to_string)
    else {
        return Err("分析任务响应缺少 job_id".into());
    };
    eprintln!("cqb_graph: 已提交分析任务 {job_id}");
    let mut current = submitted;
    loop {
        let status_name = current
            .get("status")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        match status_name {
            "succeeded" => break,
            "failed" | "cancelled" => {
                let message = current
                    .get("error")
                    .and_then(|value| value.as_str())
                    .unwrap_or("分析任务未成功");
                return Err(format!(
                    "分析任务 {job_id} 状态 {status_name}：{message}"
                )
                .into());
            }
            _ => {
                std::thread::sleep(std::time::Duration::from_millis(100));
                let (code, body) = client.get_(&format!("/analysis/jobs/{job_id}"))?;
                if !(200u16..300u16).contains(&code) {
                    return Err(format!(
                        "查询分析任务失败（HTTP {code}）：{}",
                        error_message_(&body)
                    )
                    .into());
                }
                current = serde_json::from_slice(&body)
                    .map_err(|error| format!("解析任务状态失败：{error}"))?;
            }
        }
    }
    let fetch = |format_: &str| -> Result_<Vec<u8>> {
        let (code, body) =
            client.get_(&format!("/analysis/jobs/{job_id}/result?format={format_}"))?;
        if !(200u16..300u16).contains(&code) {
            return Err(format!(
                "读取分析结果失败（HTTP {code}）：{}",
                error_message_(&body)
            )
            .into());
        }
        Ok(body)
    };
    if let Some(parent) = report_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let sarif_path = report_path.with_extension("sarif");
    match options_.format_ {
        ReportFormat_::Json => {
            fs::write(report_path, fetch("json")?)?;
        }
        ReportFormat_::Sarif => {
            fs::write(report_path, fetch("sarif")?)?;
        }
        ReportFormat_::Both => {
            fs::write(report_path, fetch("json")?)?;
            fs::write(&sarif_path, fetch("sarif")?)?;
        }
    }
    eprintln!(
        "cqb_graph: 分析任务 {job_id} 完成，已写入 {}",
        report_path.display()
    );
    Ok(())
}

/// 程序入口。
fn main() -> ExitCode {
    match run_() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cqb_graph: {error}");
            ExitCode::FAILURE
        }
    }
}

/// 执行架构分析并生成 JSON 报告（不含顶层 schema/summary/contract）。
fn analyze_graph_(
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

/// 把契约违规转换为 SARIF 2.1.0 报告。
fn sarif_report_(violations_: &[Violation_]) -> Value {
    let rules = vec![
        json!({
            "id": "layer-direction",
            "name": "LayerDirection",
            "shortDescription": {"text": "依赖边必须遵守契约声明的层依赖方向"},
            "helpUri": "https://github.com/ljsnogard/cqb-rs/issues/1",
        }),
        json!({
            "id": "domain-direction",
            "name": "DomainDirection",
            "shortDescription": {"text": "依赖边必须遵守契约声明的领域依赖方向"},
            "helpUri": "https://github.com/ljsnogard/cqb-rs/issues/1",
        }),
        json!({
            "id": "layer-cycle",
            "name": "LayerCycle",
            "shortDescription": {"text": "层依赖图不得存在环"},
            "helpUri": "https://github.com/ljsnogard/cqb-rs/issues/1",
        }),
    ];
    let results: Vec<Value> = violations_
        .iter()
        .map(|violation| {
            let mut result = json!({
                "ruleId": violation.rule_id_,
                "level": violation.level_,
                "message": {"text": violation.message_},
                "properties": {
                    "source": violation.source_,
                    "target": violation.target_,
                    "kind": violation.kind_,
                },
            });
            if let Some(file) = &violation.file_ {
                let mut region = json!({
                    "startLine": violation.line_.unwrap_or(1u32),
                });
                if let Some(column) = violation.column_ {
                    region["startColumn"] = json!(column);
                }
                result["locations"] = json!([{
                    "physicalLocation": {
                        "artifactLocation": {"uri": file},
                        "region": region,
                    }
                }]);
            }
            result
        })
        .collect();
    json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "cqb_graph",
                    "informationUri": "https://github.com/ljsnogard/cqb-rs",
                    "rules": rules,
                }
            },
            "results": results,
        }],
    })
}

#[cfg(test)]
mod tests_ {
    use super::*;

    use std::alloc::Global;

    use abs_str::String as AbsString;
    use cqb_core::indexing::{
        DeclKind, RelationHit, RelationKind, RelationResolution, RelationTarget, SymbolSnapshot,
    };

    use crate::{
        client::quote_relation_value_,
        contract::default_contract_,
        graph::{GraphStats_, choose_primary_ability_},
        layout::layer_depths_,
        options::ColorBy_,
        params::parse_params_,
        render::{relation_style_, xml_escape_},
    };

    /// 测试目标：关系查询值中的引号与反斜杠被正确转义。
    /// Test goal: quotes and backslashes in relation query values are escaped correctly.
    ///
    /// - 手段：构造包含双引号与反斜杠的符号路径并调用 `quote_relation_value_`。
    /// - 判定：返回的字符串以双引号包围，内部特殊字符前均有反斜杠。
    /// - Method: call `quote_relation_value_` with a path containing a quote and backslash.
    /// - Verdict: the result is wrapped in quotes and every special character is
    ///   backslash-escaped.
    #[test]
    fn quote_relation_value_escapes_() {
        assert_eq!(quote_relation_value_("a\\b\"c"), "\"a\\\\b\\\"c\"");
    }

    /// 测试目标：SVG/XML 文本中的五种特殊字符被转义。
    /// Test goal: the five XML special characters are escaped in generated SVG text.
    ///
    /// - 手段：对包含 `& < > " '` 的字符串调用 `xml_escape_`。
    /// - 判定：返回结果包含对应的实体且不残留原始特殊字符。
    /// - Method: call `xml_escape_` on a string containing `& < > " '`.
    /// - Verdict: the result contains escaped entities and no raw special characters.
    #[test]
    fn xml_escape_handles_markup_() {
        assert_eq!(
            xml_escape_("<a & \"b\" 'c'>"),
            "&lt;a &amp; &quot;b&quot; &apos;c&apos;&gt;"
        );
    }

    /// 测试目标：图构建消费新语义关系并创建外部 crate 节点，SVG 包含对应关系颜色与外部节点。
    /// Test goal: graph building consumes new semantic relations and creates external crate
    /// nodes, and the SVG contains the matching relation colors and external nodes.
    ///
    /// - 手段：构造两个项目类型与 TypeContains/TypeDepends/TypeRef->External("std") 关系，
    ///   调用 `build_graph_`、`layout_radial_` 与 `render_svg_`，并检查新关系样式函数。
    /// - 判定：统计有 1 个外部节点、3 个节点；边包含新关系种类与到 std 的 ExternalDepends；
    ///   SVG 含 ExternalDepends 图例、external-node 节点与 std 标签；SignatureDepends 有独立样式。
    /// - Method: build two project types plus TypeContains/TypeDepends/TypeRef->External("std")
    ///   relations, call `build_graph_`, `layout_radial_` and `render_svg_`, and inspect the
    ///   style helper for new kinds.
    /// - Verdict: stats report one external node and three nodes; edges include the new kinds
    ///   and ExternalDepends to std; the SVG contains the ExternalDepends legend, an
    ///   external-node element and the std label; SignatureDepends has its own style.
    #[test]
    fn graph_handles_semantic_and_external_nodes_() {
        let symbol = |name: &str| SymbolSnapshot::<Global> {
            id: cqb_core::indexing::SymbolId {
                file: AbsString::from_str_in("src/lib.rs", Global),
                kind: DeclKind::Struct,
                path: vec![AbsString::from_str_in(name, Global)],
            },
            name: AbsString::from_str_in(name, Global),
            full_path: AbsString::from_str_in(&format!("demo::{name}"), Global),
            crate_name: Some(AbsString::from_str_in("demo", Global)),
            module_path: Vec::new(),
            visibility: cqb_core::indexing::Visibility::Public,
            signature: AbsString::from_str_in(&format!("struct {name}"), Global),
            doc: AbsString::from_str_in("", Global),
            span: cqb_core::indexing::SourceSpan {
                file: AbsString::from_str_in("src/lib.rs", Global),
                range: cqb_core::indexing::TextRange { start: 0, end: 1 },
                start: cqb_core::indexing::SourcePos { line: 1, column: 1 },
                end: cqb_core::indexing::SourcePos { line: 1, column: 2 },
            },
            tags: Vec::new(),
            fingerprint: 1,
        };
        let a = symbol("A");
        let b = symbol("B");
        let hit = |kind: RelationKind, target: RelationTarget<Global>, resolution, line: u32| {
            RelationHit::<Global> {
                relation: cqb_core::indexing::RelationSnapshot {
                    source: a.id.clone(),
                    target,
                    kind,
                    resolution,
                    span: cqb_core::indexing::SourceSpan {
                        file: AbsString::from_str_in("src/lib.rs", Global),
                        range: cqb_core::indexing::TextRange {
                            start: u64::from(line),
                            end: u64::from(line) + 1,
                        },
                        start: cqb_core::indexing::SourcePos { line, column: 1 },
                        end: cqb_core::indexing::SourcePos { line, column: 2 },
                    },
                },
                source: a.clone(),
                target: None,
                revision: None,
            }
        };
        let contains = RelationHit::<Global> {
            target: Some(b.clone()),
            ..hit(
                RelationKind::TypeContains,
                RelationTarget::Symbol(b.id.clone()),
                RelationResolution::Resolved,
                1,
            )
        };
        let depends = RelationHit::<Global> {
            target: Some(b.clone()),
            ..hit(
                RelationKind::TypeDepends,
                RelationTarget::Symbol(b.id.clone()),
                RelationResolution::Resolved,
                2,
            )
        };
        let external = hit(
            RelationKind::TypeRef,
            RelationTarget::External(AbsString::from_str_in("std", Global)),
            RelationResolution::External,
            3,
        );
        let relations = vec![contains, depends, external];
        let (mut nodes, edges, mut stats) =
            build_graph_(&[a.clone(), b.clone()], &relations);
        assert_eq!(stats.type_nodes_, 2usize);
        assert_eq!(stats.external_nodes_, 1usize);
        assert_eq!(nodes.len(), 3usize);
        let external_index = nodes
            .iter()
            .position(|node| node.external_)
            .expect("应创建外部 crate 节点");
        assert_eq!(nodes[external_index].name_, "std");
        assert!(edges.iter().any(|edge| edge.kind_ == RelationKind::TypeContains));
        assert!(edges.iter().any(|edge| edge.kind_ == RelationKind::TypeDepends));
        assert!(edges.iter().any(|edge| {
            edge.kind_ == RelationKind::ExternalDepends && edge.dst_ == external_index
        }));
        let layout = layout_radial_(&nodes, &edges, &mut stats);
        for (index, node) in nodes.iter_mut().enumerate() {
            if let Some((x, y)) = layout.positions_.get(index) {
                node.x_ = *x;
                node.y_ = *y;
            }
        }
        let svg = render_svg_(&nodes, &edges, &stats, &layout, ColorBy_::Kind);
        assert!(svg.contains("外部依赖 ExternalDepends"));
        assert!(svg.contains("external-node"));
        assert!(svg.contains(">std<"));
        assert_eq!(
            relation_style_(RelationKind::SignatureDepends).0,
            "signature_depends"
        );
    }

    /// 测试目标：架构分析夹具输出 domain 簇、DSM、层方向、至少两条垂直流/ability 候选、
    /// 标签冲突与契约违规，并可重复导出 JSON/SARIF。
    /// Test goal: the architecture analysis fixture outputs domain clusters, DSM, layer
    /// directions, at least two vertical-flow/ability candidates, label conflicts and
    /// contract violations, and reproducibly exports JSON/SARIF.
    ///
    /// - 手段：构造 9 个带 layer/domain/ability 标签的类型与签名依赖/类型包含边（含跨层违规与
    ///   双向环），调用 `analyze_graph_`（SCC 与 component 两种聚类）与 `sarif_report_`。
    /// - 判定：clusters/domain_candidates/dsm/fan_in_out/layer_directions 非空；vertical_flows
    ///   与 ability_candidates 至少 2 条且含跨多层流；label_conflicts 覆盖混合 domain、跨层环、
    ///   domain/ability 不连通与层方向冲突；violations 含 layer-direction/layer-cycle/
    ///   domain-direction；SARIF 为 2.1.0 且 result 数与违规数一致；两次分析 JSON 完全相同。
    /// - Method: build nine types with layer/domain/ability tags plus signature-dependency and
    ///   type-containment edges (including a cross-layer violation and a bidirectional cycle),
    ///   then call `analyze_graph_` (SCC and component clustering) and `sarif_report_`.
    /// - Verdict: clusters/domain_candidates/dsm/fan_in_out/layer_directions are nonempty;
    ///   vertical_flows and ability_candidates contain at least two entries including multi-layer
    ///   flows; label_conflicts cover mixed domains, cross-layer cycles, disconnected
    ///   domain/ability and layer-direction conflicts; violations include layer-direction,
    ///   layer-cycle and domain-direction; SARIF is 2.1.0 with one result per violation; two
    ///   analyses produce identical JSON.
    #[test]
    fn architecture_analysis_fixture_() {
        let node = |path: &str, layer: &str, domain: &str, ability: &str| TypeNode_ {
            full_path_: path.to_string(),
            name_: path.rsplit("::").next().unwrap_or(path).to_string(),
            kind_: DeclKind::Struct,
            external_: false,
            file_: "src/lib.rs".to_string(),
            public_: true,
            layer_: Some(layer.to_string()),
            domain_: Some(domain.to_string()),
            ability_: Some(ability.to_string()),
            abilities_: vec![ability.to_string()],
            sector_ability_: Some(ability.to_string()),
            x_: 0.0,
            y_: 0.0,
        };
        let nodes = vec![
            node("demo::ClientAuth", "client_layer", "auth", "login"),
            node("demo::QueryAuth", "query_layer", "auth", "login"),
            node("demo::ModelUser", "model_layer", "user", "login"),
            node("demo::ServiceReport", "service_layer", "report", "report"),
            node(
                "demo::PersistenceReport",
                "persistence_layer",
                "report",
                "report",
            ),
            node("demo::ModelReport", "model_layer", "report", "report"),
            node("demo::ModelMisc", "model_layer", "misc1", "misc"),
            node(
                "demo::AcquisitionMisc",
                "acquisition_layer",
                "misc2",
                "misc",
            ),
            node("demo::ReportingUser", "reporting_layer", "user", "report"),
        ];
        let edge = |src: usize, dst: usize, kind: RelationKind, count: u64, line: u32| {
            EdgeData_ {
                src_: src,
                dst_: dst,
                kind_: kind,
                count_: count,
                sample_file_: "src/lib.rs".to_string(),
                sample_line_: line,
                sample_column_: 1u32,
            }
        };
        let edges = vec![
            edge(0, 1, RelationKind::SignatureDepends, 3, 10),
            edge(1, 2, RelationKind::SignatureDepends, 2, 11),
            edge(0, 2, RelationKind::TypeDepends, 1, 12),
            edge(3, 4, RelationKind::SignatureDepends, 2, 13),
            edge(4, 5, RelationKind::SignatureDepends, 4, 14),
            edge(6, 7, RelationKind::TypeContains, 1, 15),
            edge(7, 6, RelationKind::TypeContains, 1, 16),
        ];
        let mut contract = default_contract_();
        for (domain, allowed) in [
            ("auth", vec!["auth", "user"]),
            ("user", vec!["user"]),
            ("report", vec!["report"]),
            ("misc1", vec!["misc1"]),
            ("misc2", vec!["misc2"]),
        ] {
            contract.domain_dependencies_.insert(
                domain.to_string(),
                allowed.into_iter().map(str::to_string).collect(),
            );
        }
        let params = AnalysisParams_ {
            entry_symbols_: vec![
                "demo::ClientAuth".to_string(),
                "demo::ServiceReport".to_string(),
            ],
            ..AnalysisParams_::default()
        };
        let cochange = vec![
            BTreeSet::from([
                "demo::ClientAuth".to_string(),
                "demo::QueryAuth".to_string(),
            ]),
            BTreeSet::from([
                "demo::ClientAuth".to_string(),
                "demo::ModelUser".to_string(),
            ]),
            BTreeSet::from([
                "demo::ServiceReport".to_string(),
                "demo::PersistenceReport".to_string(),
            ]),
        ];
        let analysis = analyze_graph_(&nodes, &edges, &params, &contract, &cochange);
        let report = &analysis.report_;
        assert!(
            !report["clusters"]
                .as_array()
                .expect("clusters 应为数组")
                .is_empty()
        );
        assert!(
            !report["dsm"]["edges"]
                .as_array()
                .expect("dsm.edges 应为数组")
                .is_empty()
        );
        assert!(
            !report["fan_in_out"]
                .as_array()
                .expect("fan_in_out 应为数组")
                .is_empty()
        );
        assert!(
            !report["layer_directions"]["edges"]
                .as_array()
                .expect("layer_directions.edges 应为数组")
                .is_empty()
        );
        assert_eq!(report["community"]["algorithm"], "scc");
        assert!(
            report["community"]["weighted_edges"]
                .as_u64()
                .unwrap_or(0)
                > 0u64
        );
        assert!(
            !report["similarity"]["top"]
                .as_array()
                .expect("similarity.top 应为数组")
                .is_empty()
        );
        assert!(
            !report["condensation"]["ranks"]
                .as_array()
                .expect("condensation.ranks 应为数组")
                .is_empty()
        );
        assert!(
            !report["condensation"]["feedback_edges"]
                .as_array()
                .expect("condensation.feedback_edges 应为数组")
                .is_empty()
        );
        assert!(
            !report["edge_betweenness"]
                .as_array()
                .expect("edge_betweenness 应为数组")
                .is_empty()
        );
        assert!(
            report["entry_exit_flows"]
                .as_array()
                .expect("entry_exit_flows 应为数组")
                .len()
                >= 2usize
        );
        assert!(
            report["entry_exit_ability_candidates"]
                .as_array()
                .expect("entry_exit_ability_candidates 应为数组")
                .len()
                >= 2usize
        );
        assert_eq!(report["cochange"]["commits"], 3);
        assert!(
            !report["cochange"]["pairs"]
                .as_array()
                .expect("cochange.pairs 应为数组")
                .is_empty()
        );
        assert!(
            !report["cluster_drift"]
                .as_array()
                .expect("cluster_drift 应为数组")
                .is_empty()
        );
        let flows = report["vertical_flows"]
            .as_array()
            .expect("vertical_flows 应为数组");
        assert!(flows.len() >= 2usize, "应至少输出两条垂直流");
        assert!(
            flows
                .iter()
                .filter(|flow| flow["length"].as_u64().unwrap_or(0) >= 2u64)
                .count()
                >= 2usize,
            "应至少两条跨越三层的垂直流"
        );
        let abilities = report["ability_candidates"]
            .as_array()
            .expect("ability_candidates 应为数组");
        assert!(abilities.len() >= 2usize, "应至少输出两个 ability 候选");
        let conflicts = report["label_conflicts"]
            .as_array()
            .expect("label_conflicts 应为数组");
        for kind in [
            "cluster_mixes_domains",
            "cycle_crosses_layers",
            "cycle_mixes_domains",
            "domain_disconnected",
            "ability_disconnected",
            "layer_direction_conflict",
        ] {
            assert!(
                conflicts
                    .iter()
                    .any(|conflict| conflict["kind"].as_str() == Some(kind)),
                "标签冲突应包含 {kind}：{}",
                report["label_conflicts"]
            );
        }
        for rule in ["layer-direction", "layer-cycle", "domain-direction"] {
            assert!(
                analysis
                    .violations_
                    .iter()
                    .any(|violation| violation.rule_id_ == rule),
                "契约违规应包含 {rule}"
            );
        }
        let sarif = sarif_report_(&analysis.violations_);
        assert_eq!(sarif["version"], "2.1.0");
        assert_eq!(
            sarif["runs"][0]["results"]
                .as_array()
                .map(|results| results.len())
                .unwrap_or(0usize),
            analysis.violations_.len()
        );
        assert_eq!(
            sarif["runs"][0]["tool"]["driver"]["rules"]
                .as_array()
                .map(|rules| rules.len())
                .unwrap_or(0usize),
            3usize
        );
        let repeat = analyze_graph_(&nodes, &edges, &params, &contract, &cochange);
        assert_eq!(
            analysis.report_.to_string(),
            repeat.report_.to_string(),
            "分析报告应可复现"
        );
        let component_params = AnalysisParams_ {
            cluster_: ClusterBy_::Component,
            ..AnalysisParams_::default()
        };
        let component =
            analyze_graph_(&nodes, &edges, &component_params, &contract, &[]);
        assert!(
            !component.report_["clusters"]
                .as_array()
                .expect("component clusters 应为数组")
                .is_empty()
        );
    }

    /// 测试目标：Leiden/Louvain 加权社区发现、参数解析、hub 降权与只读建议字段可运行且确定。
    /// Test goal: weighted Leiden/Louvain community detection, parameter parsing, hub
    /// down-weighting and read-only suggestion fields run and are deterministic.
    ///
    /// - 手段：构造加权链式类型图与一个无 domain 标签的类型，分别用 Leiden/Louvain 参数分析
    ///   两次，并解析合法/非法 JSON 参数。
    /// - 判定：两次报告 JSON 相等；community.algorithm 与 modularity 字段正确；cluster_drift/
    ///   suggested_domain 只读输出且不修改节点标签；非法参数被拒绝；自定义权重与 hub 阈值生效。
    /// - Method: build a weighted chain of types with one unlabeled domain type, analyze twice
    ///   with Leiden and Louvain parameters, and parse valid/invalid JSON parameters.
    /// - Verdict: the two report JSON values are equal; community.algorithm and modularity are
    ///   correct; cluster_drift/suggested_domain are read-only and do not mutate labels; invalid
    ///   parameters are rejected; custom weights and hub threshold take effect.
    #[test]
    fn community_analysis_extensions_() {
        let node = |path: &str,
                    domain: Option<&str>,
                    ability: Option<&str>|
         -> TypeNode_ {
            TypeNode_ {
                full_path_: path.to_string(),
                name_: path.rsplit("::").next().unwrap_or(path).to_string(),
                kind_: DeclKind::Struct,
                external_: false,
                file_: "src/lib.rs".to_string(),
                public_: true,
                layer_: Some("model_layer".to_string()),
                domain_: domain.map(str::to_string),
                ability_: ability.map(str::to_string),
                abilities_: ability.map(|value| vec![value.to_string()]).unwrap_or_default(),
                sector_ability_: ability.map(str::to_string),
                x_: 0.0,
                y_: 0.0,
            }
        };
        let nodes = vec![
            node("demo::A", None, Some("flow")),
            node("demo::B", Some("core"), Some("flow")),
            node("demo::C", Some("core"), Some("flow")),
            node("demo::D", Some("core"), Some("flow")),
        ];
        let edge = |src: usize, dst: usize, count: u64| EdgeData_ {
            src_: src,
            dst_: dst,
            kind_: RelationKind::TypeContains,
            count_: count,
            sample_file_: "src/lib.rs".to_string(),
            sample_line_: (src * 10 + dst + 1) as u32,
            sample_column_: 1u32,
        };
        let edges = vec![
            edge(0, 1, 10),
            edge(1, 2, 10),
            edge(2, 3, 10),
        ];
        let contract = default_contract_();
        let leiden_params = AnalysisParams_ {
            cluster_: ClusterBy_::Leiden,
            seed_: 7u64,
            entry_symbols_: vec!["demo::A".to_string()],
            ..AnalysisParams_::default()
        };
        let leiden =
            analyze_graph_(&nodes, &edges, &leiden_params, &contract, &[]);
        assert_eq!(leiden.report_["community"]["algorithm"], "leiden");
        assert!(
            leiden.report_["community"]["modularity"]
                .as_f64()
                .is_some()
        );
        assert!(
            leiden.report_["community"]["modularity"]
                .as_f64()
                .is_some_and(f64::is_finite)
        );
        assert!(
            !leiden.report_["clusters"]
                .as_array()
                .expect("clusters 应为数组")
                .is_empty()
        );
        assert!(
            leiden.report_["suggested_domain"]
                .as_array()
                .expect("suggested_domain 应为数组")
                .iter()
                .any(|item| item["type"].as_str() == Some("demo::A"))
        );
        assert_eq!(nodes[0].domain_, None, "分析不应改写人工标签");
        let repeat =
            analyze_graph_(&nodes, &edges, &leiden_params, &contract, &[]);
        assert_eq!(
            leiden.report_.to_string(),
            repeat.report_.to_string(),
            "Leiden 分析应可复现"
        );
        let mut louvain_params = AnalysisParams_ {
            cluster_: ClusterBy_::Louvain,
            hub_threshold_: 1.0,
            ..leiden_params.clone()
        };
        louvain_params.weights_.insert("type_contains".to_string(), 7.0);
        let louvain =
            analyze_graph_(&nodes, &edges, &louvain_params, &contract, &[]);
        assert_eq!(louvain.report_["community"]["algorithm"], "louvain");
        assert_eq!(
            louvain.report_["community"]["hub_threshold"],
            1.0
        );
        assert_eq!(
            louvain.report_["community"]["weights"]["type_contains"],
            7.0
        );
        let parsed = parse_params_(&json!({
            "cluster": "leiden",
            "seed": 9,
            "resolution": 1.5,
            "entry_symbols": ["demo::A"],
            "weights": {"type_contains": 5.0}
        }))
        .expect("合法参数应解析成功");
        assert_eq!(parsed.cluster_, ClusterBy_::Leiden);
        assert_eq!(parsed.seed_, 9u64);
        assert!(parse_params_(&json!({"cluster": "nope"})).is_err());
        assert!(parse_params_(&json!({"resolution": 0})).is_err());
        assert!(
            parse_params_(&json!({"weights": {"not_a_kind": 1.0}})).is_err()
        );
    }

    /// 测试目标：主 ability 取 domain 内类型/函数支持度最高者，并列时保持标签顺序，
    /// 层深度由契约依赖 DAG 的最长路径计算。
    /// Test goal: the primary ability picks the domain-majority ability among types and
    /// functions, ties preserve the tag order, and layer depth comes from the longest path
    /// in the contract dependency DAG.
    ///
    /// - 手段：构造 domain→ability 计数表并调用 `choose_primary_ability_`，同时调用
    ///   `layer_depths_(&default_contract_())`。
    /// - Method: build a domain-to-ability count table and call `choose_primary_ability_`,
    ///   then call `layer_depths_(&default_contract_())`.
    /// - 判定：多数 ability 胜出，并列按自身标签顺序，缺失 domain 回退首标签；
    ///   model 深度为 0、semantic 为 2、reporting 为 3。
    /// - Verdict: the majority ability wins, ties keep own tag order, missing domains fall
    ///   back to the first tag; model has depth 0, semantic depth 2 and reporting depth 3.
    #[test]
    fn primary_ability_uses_domain_support_() {
        let mut counts: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
        counts.insert(
            "query".to_string(),
            BTreeMap::from([
                ("analyze".to_string(), 1usize),
                ("search".to_string(), 3usize),
            ]),
        );
        assert_eq!(
            choose_primary_ability_(
                &counts,
                Some("query"),
                &["analyze".to_string(), "search".to_string()]
            ),
            Some("search".to_string())
        );
        counts.insert(
            "index".to_string(),
            BTreeMap::from([
                ("indexing".to_string(), 2usize),
                ("report".to_string(), 2usize),
            ]),
        );
        assert_eq!(
            choose_primary_ability_(
                &counts,
                Some("index"),
                &["report".to_string(), "indexing".to_string()]
            ),
            Some("report".to_string())
        );
        assert_eq!(
            choose_primary_ability_(
                &counts,
                Some("missing"),
                &["analyze".to_string()]
            ),
            Some("analyze".to_string())
        );
        let depths = layer_depths_(&default_contract_());
        assert_eq!(depths.get("model_layer").copied(), Some(0usize));
        assert_eq!(depths.get("semantic_layer").copied(), Some(2usize));
        assert_eq!(depths.get("reporting_layer").copied(), Some(3usize));
    }

    /// 测试目标：声明架构布局把 layer 映射为递增半径的环、ability 映射为扇区，
    /// 未分类类型放在独立外环、外部 crate 放在最外环，并渲染出单一架构 SVG。
    /// Test goal: the architecture layout maps layers to rings with increasing radius,
    /// abilities to sectors, unclassified types to a separate outer ring and external
    /// crates to the outermost ring, and renders one architecture SVG.
    ///
    /// - 手段：构造带标签的模型/语义类型、一个未分类类型与一个外部 crate 节点，
    ///   调用 `layout_architecture_` 与 `render_architecture_svg_`。
    /// - Method: construct labeled model/semantic types, an unclassified type and an
    ///   external crate node, then call `layout_architecture_` and `render_architecture_svg_`.
    /// - 判定：半径关系为 model < semantic < unclassified < external；扇区包含
    ///   model/analyze；SVG 含主标题、外部节点、扇区标签与 domain 颜色图例。
    /// - Verdict: radii satisfy model < semantic < unclassified < external; sectors include
    ///   model/analyze; the SVG contains the title, external node, sector labels and domain legend.
    #[test]
    fn architecture_layout_orders_rings_sectors_and_external_() {
        let contract = default_contract_();
        let node = |path: &str,
                    layer: Option<&str>,
                    domain: Option<&str>,
                    ability: Option<&str>,
                    external: bool| TypeNode_ {
            full_path_: path.to_string(),
            name_: path.rsplit("::").next().unwrap_or(path).to_string(),
            kind_: DeclKind::Struct,
            external_: external,
            file_: "demo.rs".to_string(),
            public_: true,
            layer_: layer.map(str::to_string),
            domain_: domain.map(str::to_string),
            ability_: ability.map(str::to_string),
            abilities_: ability
                .map(|value| vec![value.to_string()])
                .unwrap_or_default(),
            sector_ability_: ability.map(str::to_string),
            x_: 0.0,
            y_: 0.0,
        };
        let nodes = vec![
            node(
                "demo::ModelNode",
                Some("model_layer"),
                Some("alpha"),
                Some("model"),
                false,
            ),
            node(
                "demo::SemanticNode",
                Some("semantic_layer"),
                Some("beta"),
                Some("analyze"),
                false,
            ),
            node("demo::Unclassified", None, None, None, false),
            node("std", None, None, None, true),
        ];
        let layout = layout_architecture_(&nodes, &contract);
        assert_eq!(layout.rings_.len(), 4usize);
        assert_eq!(
            layout
                .sectors_
                .iter()
                .map(|sector| sector.label_.as_str())
                .collect::<Vec<_>>(),
            vec!["model", "analyze"]
        );
        let unclassified_radius = layout
            .unclassified_radius_
            .expect("未分类类型应占独立外环");
        let external_radius = layout.external_radius_.expect("外部 crate 应占最外环");
        assert!(layout.rings_[0].radius_ < layout.rings_[2].radius_);
        assert!(layout.rings_[2].radius_ < unclassified_radius);
        assert!(unclassified_radius < external_radius);
        let norm = |index: usize| {
            let (x, y) = layout.positions_[index];
            (x * x + y * y).sqrt()
        };
        assert!((norm(0) - layout.rings_[0].radius_).abs() < 1e-6);
        assert!((norm(1) - layout.rings_[2].radius_).abs() < 1e-6);
        assert!((norm(2) - unclassified_radius).abs() < 1e-6);
        assert!((norm(3) - external_radius).abs() < 1e-6);
        let svg =
            render_architecture_svg_(&nodes, &[], &GraphStats_::default(), &layout);
        assert!(svg.contains("CQB-rs type graph"));
        assert!(svg.contains("external-node"));
        assert!(svg.contains("sector-label"));
        assert!(svg.contains("alpha"));
        assert!(svg.contains("unclassified"));
    }
}
