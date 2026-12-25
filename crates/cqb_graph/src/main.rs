//! cqb_graph：通过 cqb_svr 查询接口抓取类型与关系并生成径向 SVG 图。
//!
//! 抓取流程分为：按符号种类获取全部符号、按 crate 前缀批量获取关系、把函数/impl
//! 关系投影到所属类型、汇总类型之间的有向边、布局并渲染 SVG。

use std::{
    collections::BTreeSet,
    fs,
    process::ExitCode,
};
use serde_json::{Value, json};

mod algorithms;
mod analysis;
mod architecture_layout;
mod client;
mod community;
mod contract;
mod graph;
mod graph_build;
mod layout;
mod options;
mod params;
mod render;
mod render_arch;

use algorithms::collect_git_cochange_commits_;
use analysis::{analyze_graph_, sarif_report_};
use client::{Client_, fetch_relations_, fetch_symbols_};
use contract::{load_contract_, load_params_};
use graph_build::build_graph_;
use architecture_layout::layout_architecture_;
use layout::layout_radial_;
use render::render_svg_;
use render_arch::render_architecture_svg_;
use options::{
    LayoutMode_, Options_, ReportFormat_, find_repo_root_, parse_options_,
};
use params::{AnalysisParams_, cluster_name_, params_value_};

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

#[cfg(test)]
mod tests_ {
    use super::*;

    use std::{alloc::Global, collections::BTreeMap};

    use abs_str::String as AbsString;
    use cqb_core::indexing::{
        DeclKind, RelationHit, RelationKind, RelationResolution, RelationTarget, SymbolSnapshot,
    };

    use crate::{
        client::quote_relation_value_,
        contract::default_contract_,
        graph::{EdgeData_, GraphStats_, TypeNode_},
        architecture_layout::layer_depths_,
        graph_build::choose_primary_ability_,
        options::ColorBy_,
        params::{ClusterBy_, parse_params_},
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
