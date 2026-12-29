//! cqb_graph：通过 cqb_svr 查询接口抓取类型与关系并生成径向 SVG 图。
//!
//! 抓取流程分为：按符号种类获取全部符号、按 crate 前缀批量获取关系、把函数/impl
//! 关系投影到所属类型、汇总类型之间的有向边、布局并渲染 SVG。

#![feature(allocator_ext, btreemap_alloc)]
// 分配器泛型（`BTreeMap<K, V, A>`、`Vec<T, A>` 等）与报告 wire 类型使若干
// 签名变长，这是 issue #14 allocator 参数化的固有结果，作为合理例外统一放行。
#![allow(clippy::type_complexity)]

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    collections::BTreeSet,
    fs,
    process::ExitCode,
};

use abs_str::String as AbsString;
use bumplist_alloc::{BigPage, BumpListAlloc, PageSize};

/// 在给定 allocator 的 `abs_str::String` 中格式化文本。
///
/// `$alloc` 必须是 allocator 引用（`&A`）；结果字符串与传入 allocator 同源。
macro_rules! format_in_ {
    ($alloc:expr, $($arg:tt)*) => {{
        let mut text__ = ::abs_str::String::new_in(::core::clone::Clone::clone($alloc));
        let _ = ::core::fmt::Write::write_fmt(
            &mut text__,
            ::core::format_args!($($arg)*),
        );
        text__
    }};
}

mod alloc_util;
mod algorithms;
mod analysis;
mod architecture_layout;
mod async_report;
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
mod report;

#[cfg(all(feature = "gui", target_os = "linux"))]
mod gui;

use algorithms::collect_git_cochange_commits_;
use analysis::{analyze_graph_, sarif_report_};
use async_report::run_async_report_;
use client::{Client_, fetch_relations_, fetch_symbols_};
use contract::{load_contract_, load_params_, report_contract_};
use graph_build::build_graph_;
use architecture_layout::layout_architecture_;
use layout::layout_radial_;
use render::render_svg_;
use render_arch::render_architecture_svg_;
use options::{LayoutMode_, ReportFormat_, parse_options_};
use params::{cluster_name_, params_report_};
use report::{
    AnalysisSections_, ArchitectureReport_, ReportSummary_, report_pretty_, sarif_pretty_,
};

/// 无头分析流程使用的 arena allocator：大页承接超页请求，默认关闭 free-list。
type NaviAlloc = BumpListAlloc<BigPage>;

/// 分析/抓取流程的简化结果类型。
///
/// @ability analyze
/// @domain query
/// @layer analysis_layer
type Result_<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// 组装 `cqb-architecture-report/v2` 顶层报告。
fn architecture_report_<A: AllocatorClone>(
    sections_: AnalysisSections_<A>,
    params_: &params::AnalysisParams_<A>,
    contract_: &contract::ArchContract_<A>,
    stats_: &graph::GraphStats_<A>,
    revision_: Option<AbsString<A>>,
    cochange_error_: Option<AbsString<A>>,
    alloc_: &A,
) -> ArchitectureReport_<A> {
    ArchitectureReport_ {
        schema_: AbsString::from_str_in("cqb-architecture-report/v2", A::clone(alloc_)),
        algorithm_version_: AbsString::from_str_in("cqb-analysis/2", A::clone(alloc_)),
        cluster_algorithm_: AbsString::from_str_in(
            cluster_name_(params_.cluster_),
            A::clone(alloc_),
        ),
        revision_,
        seed_: params_.seed_,
        params_: params_report_(params_, alloc_),
        generated_at_: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0),
        cochange_error_,
        summary_: ReportSummary_ {
            symbols_: stats_.total_symbols_ as u64,
            type_nodes_: stats_.type_nodes_ as u64,
            external_nodes_: stats_.external_nodes_ as u64,
            relations_fetched_: stats_.relations_fetched_ as u64,
            edges_aggregated_: stats_.edges_aggregated_ as u64,
            mapped_relations_: stats_.mapped_relations_,
        },
        contract_: report_contract_(contract_),
        clusters_: sections_.clusters_,
        domain_candidates_: sections_.domain_candidates_,
        sccs_: sections_.sccs_,
        community_: sections_.community_,
        similarity_: sections_.similarity_,
        condensation_: sections_.condensation_,
        edge_betweenness_: sections_.edge_betweenness_,
        entry_exit_flows_: sections_.entry_exit_flows_,
        entry_exit_ability_candidates_: sections_.entry_exit_ability_candidates_,
        cochange_: sections_.cochange_,
        cluster_drift_: sections_.cluster_drift_,
        suggested_domain_: sections_.suggested_domain_,
        dsm_: sections_.dsm_,
        dsm_clusters_: sections_.dsm_clusters_,
        fan_in_out_: sections_.fan_in_out_,
        external_dependencies_: sections_.external_dependencies_,
        layer_directions_: sections_.layer_directions_,
        vertical_flows_: sections_.vertical_flows_,
        ability_candidates_: sections_.ability_candidates_,
        label_conflicts_: sections_.label_conflicts_,
        violations_: sections_.violations_,
    }
}

async fn run_async_() -> Result_<()> {
    let alloc: NaviAlloc = BumpListAlloc::with_big_page(Global, PageSize::P64K)
        .map_err(|error| format!("创建 BumpListAlloc 失败：{error}"))?;
    let options = match parse_options_(std::env::args().skip(1usize), &alloc) {
        Ok(options) => options,
        Err(message) => {
            if message.starts_with("用法:") {
                eprintln!("{message}");
                return Ok(());
            }
            return Err(message.into());
        }
    };
    let params = load_params_(options.params_.as_ref(), options.cluster_, alloc.clone())?;
    let root = match cqb_http::path::find_repo_root().await {
        Ok(root) => root,
        Err(_) => std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")),
    };
    let socket = options
        .socket_
        .clone()
        .unwrap_or_else(|| cqb_http::path::uds_path(&root));
    if options.async_ {
        if options.report_.is_none() {
            return Err("--async 需要同时提供 --report".into());
        }
        return run_async_report_(&options, &params, &socket, &alloc).await;
    }
    let client = Client_::new_(socket, options.rev_.clone(), alloc.clone());
    let symbols = fetch_symbols_(&client).await?;
    eprintln!("cqb_navi: symbols={}", symbols.len());
    let relations = fetch_relations_(&client, &symbols).await?;
    let (mut nodes, edges, mut stats) = build_graph_(&symbols, &relations, &alloc);
    let contract = load_contract_(options.contract_.as_ref(), alloc.clone())?;
    let (git_commits, cochange_error) = if params.cochange_commits_ > 0usize {
        collect_git_cochange_commits_(&root, params.cochange_commits_)
    } else {
        (Vec::new(), None)
    };
    let mut cochange_sets: Vec<BTreeSet<AbsString<NaviAlloc>, NaviAlloc>, NaviAlloc> =
        Vec::new_in(alloc.clone());
    for files in &git_commits {
        let mut set: BTreeSet<AbsString<NaviAlloc>, NaviAlloc> =
            BTreeSet::new_in(alloc.clone());
        for node in &nodes {
            if !node.external_ && files.contains(node.file_.as_str()) {
                set.insert(node.full_path_.clone());
            }
        }
        if !set.is_empty() {
            cochange_sets.push(set);
        }
    }
    let layout = layout_radial_(&nodes, &edges, &mut stats, &alloc);
    let architecture_layout = (options.layout_ == LayoutMode_::Architecture)
        .then(|| layout_architecture_(&nodes, &contract, &alloc));
    eprintln!(
        "cqb_navi: types={} relations={} edges={} mapped_relations={} skipped=(unresolved={}, source={}, target={}) self={} components={} isolated={} root={} depth={}",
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
        "cqb_navi: layer edges internal={} cross={} unknown={}; domain edges internal={} cross={} unknown={}",
        stats.layer_internal_,
        stats.layer_cross_,
        stats.layer_unknown_,
        stats.domain_internal_,
        stats.domain_cross_,
        stats.domain_unknown_,
    );
    eprintln!(
        "cqb_navi: source-owner skip kinds={:?}",
        stats.source_skip_kinds_
    );
    eprintln!(
        "cqb_navi: target-owner skip kinds={:?}",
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
                render_architecture_svg_(&nodes, &edges, &stats, architecture, &alloc)
            }
            None => render_svg_(
                &nodes,
                &edges,
                &stats,
                &layout,
                options.color_by_,
                &alloc,
            ),
        };
        if let Some(parent) = options.output_.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(&options.output_, svg)?;
        eprintln!("cqb_navi: wrote {}", options.output_.display());
    }
    if let Some(report_path) = &options.report_ {
        let analysis =
            analyze_graph_(&nodes, &edges, &params, &contract, &cochange_sets, &alloc);
        let sarif = sarif_report_(&analysis.violations_, &alloc);
        let violation_count = analysis.violations_.len();
        let report = architecture_report_(
            analysis.report_,
            &params,
            &contract,
            &stats,
            options.rev_.clone(),
            cochange_error
                .map(|message| AbsString::from_str_in(&message, alloc.clone())),
            &alloc,
        );
        if let Some(parent) = report_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let sarif_path = report_path.with_extension("sarif");
        match options.format_ {
            ReportFormat_::Json => {
                fs::write(report_path, report_pretty_(&report)?)?;
            }
            ReportFormat_::Sarif => {
                fs::write(report_path, sarif_pretty_(&sarif)?)?;
            }
            ReportFormat_::Both => {
                fs::write(report_path, report_pretty_(&report)?)?;
                fs::write(&sarif_path, sarif_pretty_(&sarif)?)?;
            }
        }
        eprintln!(
            "cqb_navi: wrote report {} (clusters={}, violations={})",
            report_path.display(),
            report.clusters_.len(),
            violation_count
        );
    }
    Ok(())
}

/// 运行 cqb_navi 的无头命令行或图形界面。
///
/// 未传入 `--gui` 时保持 `cqb_graph` 的全部参数与无头行为；传入 `--gui` 时
/// 进入 nsh 图形界面。`gui` feature 未启用时，`--gui` 返回失败并给出说明。
pub fn run() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1usize).collect();
    if args.iter().any(|arg| arg == "--gui") {
        return run_gui_(args);
    }
    run_headless_()
}

/// 以无头模式运行命令行入口。
fn run_headless_() -> ExitCode {
    let runtime = match compio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("cqb_navi: 创建 compio 运行时失败：{error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run_async_()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cqb_navi: {error}");
            ExitCode::FAILURE
        }
    }
}

/// 进入 GUI 模式；GUI 不可用时报告当前构建不支持。
fn run_gui_(args: Vec<String>) -> ExitCode {
    #[cfg(all(feature = "gui", target_os = "linux"))]
    {
        gui::run_(args)
    }
    #[cfg(not(all(feature = "gui", target_os = "linux")))]
    {
        let _ = args;
        eprintln!("cqb_navi: 当前构建未启用 gui feature，无法使用 --gui");
        ExitCode::FAILURE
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
        params::{AnalysisParams_, ClusterBy_, parse_params_bytes_},
        render::{relation_style_, xml_escape_},
    };

    /// 在测试用 `Global` allocator 中构造字符串。
    fn s_(text_: &str) -> AbsString<Global> {
        AbsString::from_str_in(text_, Global)
    }

    /// 把分析 section 编码为测试用 JSON 值。
    fn sections_json_(analysis_: &contract::Analysis_) -> serde_json::Value {
        report::sections_value_(&analysis_.report_).expect("分析报告应可编码为 JSON")
    }

    /// 把 SARIF 报告编码为测试用 JSON 值。
    fn sarif_json_(sarif_: &report::SarifReport_) -> serde_json::Value {
        report::sarif_value_(sarif_).expect("SARIF 应可编码为 JSON")
    }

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
            xml_escape_("<a & \"b\" 'c'>", &Global).as_str(),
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
            cfg: None,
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
            build_graph_(&[a.clone(), b.clone()], &relations, &Global);
        assert_eq!(stats.type_nodes_, 2usize);
        assert_eq!(stats.external_nodes_, 1usize);
        assert_eq!(nodes.len(), 3usize);
        let external_index = nodes
            .iter()
            .position(|node| node.external_)
            .expect("应创建外部 crate 节点");
        assert_eq!(nodes[external_index].name_.as_str(), "std");
        assert!(edges.iter().any(|edge| edge.kind_ == RelationKind::TypeContains));
        assert!(edges.iter().any(|edge| edge.kind_ == RelationKind::TypeDepends));
        assert!(edges.iter().any(|edge| {
            edge.kind_ == RelationKind::ExternalDepends && edge.dst_ == external_index
        }));
        let layout = layout_radial_(&nodes, &edges, &mut stats, &Global);
        for (index, node) in nodes.iter_mut().enumerate() {
            if let Some((x, y)) = layout.positions_.get(index) {
                node.x_ = *x;
                node.y_ = *y;
            }
        }
        let svg = render_svg_(&nodes, &edges, &stats, &layout, ColorBy_::Kind, &Global);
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
            full_path_: s_(path),
            name_: s_(path.rsplit("::").next().unwrap_or(path)),
            kind_: DeclKind::Struct,
            external_: false,
            file_: s_("src/lib.rs"),
            public_: true,
            layer_: Some(s_(layer)),
            domain_: Some(s_(domain)),
            ability_: Some(s_(ability)),
            abilities_: vec![s_(ability)],
            sector_ability_: Some(s_(ability)),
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
                sample_file_: s_("src/lib.rs"),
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
                s_(domain),
                allowed.into_iter().map(s_).collect(),
            );
        }
        let params = AnalysisParams_ {
            entry_symbols_: vec![
                s_("demo::ClientAuth"),
                s_("demo::ServiceReport"),
            ],
            ..AnalysisParams_::default()
        };
        let cochange = vec![
            BTreeSet::from([
                s_("demo::ClientAuth"),
                s_("demo::QueryAuth"),
            ]),
            BTreeSet::from([
                s_("demo::ClientAuth"),
                s_("demo::ModelUser"),
            ]),
            BTreeSet::from([
                s_("demo::ServiceReport"),
                s_("demo::PersistenceReport"),
            ]),
        ];
        let analysis = analyze_graph_(&nodes, &edges, &params, &contract, &cochange, &Global);
        let report = sections_json_(&analysis);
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
                    .any(|violation| violation.rule_id_.as_str() == rule),
                "契约违规应包含 {rule}"
            );
        }
        let sarif_typed = sarif_report_(&analysis.violations_, &Global);
        let sarif_pretty =
            report::sarif_pretty_(&sarif_typed).expect("SARIF 应可编码为 JSON");
        assert!(sarif_pretty.contains("\"version\": \"2.1.0\""));
        let sarif = sarif_json_(&sarif_typed);
        let mut sarif_keys: Vec<String> = sarif
            .as_object()
            .expect("SARIF 顶层应为对象")
            .keys()
            .cloned()
            .collect();
        sarif_keys.sort();
        assert_eq!(sarif_keys, vec!["$schema", "runs", "version"]);
        assert_eq!(sarif["version"], "2.1.0");
        assert_eq!(
            sarif["$schema"],
            "https://json.schemastore.org/sarif-2.1.0.json"
        );
        assert_eq!(sarif["runs"][0]["tool"]["driver"]["name"], "cqb_graph");
        let sarif_results = sarif["runs"][0]["results"]
            .as_array()
            .expect("SARIF results 应为数组");
        assert!(
            sarif_results
                .iter()
                .any(|result| result["ruleId"] == "layer-cycle"
                    && result["properties"]["source"].is_null())
        );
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
        let full_report = architecture_report_(
            analysis.report_.clone(),
            &params,
            &contract,
            &GraphStats_::default(),
            None,
            None,
            &Global,
        );
        let full_pretty =
            report::report_pretty_(&full_report).expect("顶层报告应可编码");
        let full: serde_json::Value =
            serde_json::from_str(&full_pretty).expect("顶层报告应为合法 JSON");
        let mut report_keys: Vec<String> = full
            .as_object()
            .expect("顶层报告应为对象")
            .keys()
            .cloned()
            .collect();
        report_keys.sort();
        assert_eq!(
            report_keys,
            vec![
                "ability_candidates",
                "algorithm_version",
                "cluster_algorithm",
                "cluster_drift",
                "clusters",
                "cochange",
                "cochange_error",
                "community",
                "condensation",
                "contract",
                "domain_candidates",
                "dsm",
                "dsm_clusters",
                "edge_betweenness",
                "entry_exit_ability_candidates",
                "entry_exit_flows",
                "external_dependencies",
                "fan_in_out",
                "generated_at",
                "label_conflicts",
                "layer_directions",
                "params",
                "revision",
                "sccs",
                "schema",
                "seed",
                "similarity",
                "suggested_domain",
                "summary",
                "vertical_flows",
                "violations",
            ]
        );
        assert_eq!(full["schema"], "cqb-architecture-report/v2");
        assert_eq!(full["algorithm_version"], "cqb-analysis/2");
        assert_eq!(full["cluster_algorithm"], "scc");
        assert!(full["revision"].is_null());
        assert!(full["cochange_error"].is_null());
        assert_eq!(full["summary"]["symbols"], 0);
        assert_eq!(
            full["contract"]["layer_dependencies"]["model_layer"],
            serde_json::json!([])
        );
        assert!(
            !full["clusters"]
                .as_array()
                .expect("顶层 clusters 应为数组")
                .is_empty()
        );
        let repeat = analyze_graph_(&nodes, &edges, &params, &contract, &cochange, &Global);
        assert_eq!(
            sections_json_(&analysis).to_string(),
            sections_json_(&repeat).to_string(),
            "分析报告应可复现"
        );
        let component_params = AnalysisParams_ {
            cluster_: ClusterBy_::Component,
            ..AnalysisParams_::default()
        };
        let component =
            analyze_graph_(&nodes, &edges, &component_params, &contract, &[], &Global);
        let component_report = sections_json_(&component);
        assert!(
            !component_report["clusters"]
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
                full_path_: s_(path),
                name_: s_(path.rsplit("::").next().unwrap_or(path)),
                kind_: DeclKind::Struct,
                external_: false,
                file_: s_("src/lib.rs"),
                public_: true,
                layer_: Some(s_("model_layer")),
                domain_: domain.map(s_),
                ability_: ability.map(s_),
                abilities_: ability.map(|value| vec![s_(value)]).unwrap_or_default(),
                sector_ability_: ability.map(s_),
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
            sample_file_: s_("src/lib.rs"),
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
            entry_symbols_: vec![s_("demo::A")],
            ..AnalysisParams_::default()
        };
        let leiden =
            analyze_graph_(&nodes, &edges, &leiden_params, &contract, &[], &Global);
        let leiden_report = sections_json_(&leiden);
        assert_eq!(leiden_report["community"]["algorithm"], "leiden");
        assert!(
            leiden_report["community"]["modularity"]
                .as_f64()
                .is_some()
        );
        assert!(
            leiden_report["community"]["modularity"]
                .as_f64()
                .is_some_and(f64::is_finite)
        );
        assert!(
            !leiden_report["clusters"]
                .as_array()
                .expect("clusters 应为数组")
                .is_empty()
        );
        assert!(
            leiden_report["suggested_domain"]
                .as_array()
                .expect("suggested_domain 应为数组")
                .iter()
                .any(|item| item["type"].as_str() == Some("demo::A"))
        );
        assert_eq!(nodes[0].domain_, None, "分析不应改写人工标签");
        let repeat =
            analyze_graph_(&nodes, &edges, &leiden_params, &contract, &[], &Global);
        assert_eq!(
            sections_json_(&leiden).to_string(),
            sections_json_(&repeat).to_string(),
            "Leiden 分析应可复现"
        );
        let mut louvain_params = AnalysisParams_ {
            cluster_: ClusterBy_::Louvain,
            hub_threshold_: 1.0,
            ..leiden_params.clone()
        };
        louvain_params.weights_.insert(s_("type_contains"), 7.0);
        let louvain =
            analyze_graph_(&nodes, &edges, &louvain_params, &contract, &[], &Global);
        let louvain_report = sections_json_(&louvain);
        assert_eq!(louvain_report["community"]["algorithm"], "louvain");
        assert_eq!(
            louvain_report["community"]["hub_threshold"],
            1.0
        );
        assert_eq!(
            louvain_report["community"]["weights"]["type_contains"],
            7.0
        );
        let parsed = parse_params_bytes_(
            br#"{
                "cluster": "leiden",
                "seed": 9,
                "resolution": 1.5,
                "entry_symbols": ["demo::A"],
                "weights": {"type_contains": 5.0}
            }"#,
            Global,
        )
        .expect("合法参数应解析成功");
        assert_eq!(parsed.cluster_, ClusterBy_::Leiden);
        assert_eq!(parsed.seed_, 9u64);
        assert!(parse_params_bytes_(br#"{"cluster": "nope"}"#, Global).is_err());
        assert!(parse_params_bytes_(br#"{"resolution": 0}"#, Global).is_err());
        assert!(parse_params_bytes_(br#"{"weights": {"not_a_kind": 1.0}}"#, Global).is_err());
    }

    /// 测试目标：主 ability 取 domain 内类型/函数支持度最高者，并列时保持标签顺序，
    /// 层深度由契约依赖 DAG 的最长路径计算。
    /// Test goal: the primary ability picks the domain-majority ability among types and
    /// functions, ties preserve the tag order, and layer depth comes from the longest path
    /// in the contract dependency DAG.
    ///
    /// - 手段：构造 domain→ability 计数表并调用 `choose_primary_ability_`，同时调用
    ///   `layer_depths_(&default_contract_(), &Global)`。
    /// - Method: build a domain-to-ability count table and call `choose_primary_ability_`,
    ///   then call `layer_depths_(&default_contract_(), &Global)`.
    /// - 判定：多数 ability 胜出，并列按自身标签顺序，缺失 domain 回退首标签；
    ///   model 深度为 0、semantic 为 2、reporting 为 3。
    /// - Verdict: the majority ability wins, ties keep own tag order, missing domains fall
    ///   back to the first tag; model has depth 0, semantic depth 2 and reporting depth 3.
    #[test]
    fn primary_ability_uses_domain_support_() {
        let mut counts: BTreeMap<AbsString<Global>, BTreeMap<AbsString<Global>, usize>> =
            BTreeMap::new();
        counts.insert(
            s_("query"),
            BTreeMap::from([
                (s_("analyze"), 1usize),
                (s_("search"), 3usize),
            ]),
        );
        assert_eq!(
            choose_primary_ability_(
                &counts,
                Some("query"),
                &[s_("analyze"), s_("search")],
                &Global,
            ),
            Some(s_("search"))
        );
        counts.insert(
            s_("index"),
            BTreeMap::from([
                (s_("indexing"), 2usize),
                (s_("report"), 2usize),
            ]),
        );
        assert_eq!(
            choose_primary_ability_(
                &counts,
                Some("index"),
                &[s_("report"), s_("indexing")],
                &Global,
            ),
            Some(s_("report"))
        );
        assert_eq!(
            choose_primary_ability_(
                &counts,
                Some("missing"),
                &[s_("analyze")],
                &Global,
            ),
            Some(s_("analyze"))
        );
        let depths = layer_depths_(&default_contract_(), &Global);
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
            full_path_: s_(path),
            name_: s_(path.rsplit("::").next().unwrap_or(path)),
            kind_: DeclKind::Struct,
            external_: external,
            file_: s_("demo.rs"),
            public_: true,
            layer_: layer.map(s_),
            domain_: domain.map(s_),
            ability_: ability.map(s_),
            abilities_: ability
                .map(|value| vec![s_(value)])
                .unwrap_or_default(),
            sector_ability_: ability.map(s_),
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
        let layout = layout_architecture_(&nodes, &contract, &Global);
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
            render_architecture_svg_(&nodes, &[], &GraphStats_::default(), &layout, &Global);
        assert!(svg.contains("CQB-rs type graph"));
        assert!(svg.contains("external-node"));
        assert!(svg.contains("sector-label"));
        assert!(svg.contains("alpha"));
        assert!(svg.contains("unclassified"));
    }

    /// 为 allocator 无关的测试构造同一张小型分析图。
    fn fixture_graph_<A: AllocatorClone>(
        alloc_: &A,
    ) -> (Vec<TypeNode_<A>, A>, Vec<EdgeData_<A>, A>) {
        let text_ = |value: &str| AbsString::from_str_in(value, A::clone(alloc_));
        let node = |path: &str, layer: &str, domain: &str, ability: &str| TypeNode_ {
            full_path_: text_(path),
            name_: text_(path.rsplit("::").next().unwrap_or(path)),
            kind_: DeclKind::Struct,
            external_: false,
            file_: text_("src/lib.rs"),
            public_: true,
            layer_: Some(text_(layer)),
            domain_: Some(text_(domain)),
            ability_: Some(text_(ability)),
            abilities_: {
                let mut abilities_: Vec<AbsString<A>, A> =
                    Vec::new_in(A::clone(alloc_));
                abilities_.push(text_(ability));
                abilities_
            },
            sector_ability_: Some(text_(ability)),
            x_: 0.0,
            y_: 0.0,
        };
        let mut nodes: Vec<TypeNode_<A>, A> = Vec::new_in(A::clone(alloc_));
        nodes.push(node("demo::ClientAuth", "client_layer", "auth", "login"));
        nodes.push(node("demo::QueryAuth", "query_layer", "auth", "login"));
        nodes.push(node("demo::ModelUser", "model_layer", "user", "login"));
        nodes.push(node(
            "demo::ServiceReport",
            "service_layer",
            "report",
            "report",
        ));
        let edge = |src: usize, dst: usize, kind: RelationKind, count: u64, line: u32| {
            EdgeData_ {
                src_: src,
                dst_: dst,
                kind_: kind,
                count_: count,
                sample_file_: text_("src/lib.rs"),
                sample_line_: line,
                sample_column_: 1u32,
            }
        };
        let mut edges: Vec<EdgeData_<A>, A> = Vec::new_in(A::clone(alloc_));
        edges.push(edge(0, 1, RelationKind::SignatureDepends, 3, 10));
        edges.push(edge(1, 2, RelationKind::SignatureDepends, 2, 11));
        edges.push(edge(2, 3, RelationKind::TypeDepends, 1, 12));
        (nodes, edges)
    }

    /// 测试目标：分析、报告与 SARIF 流水线使用 `BumpListAlloc` 作为 allocator 时产出与
    /// `Global` 完全一致的 JSON，报告与 SARIF 形状契约不随 allocator 改变。
    /// Test goal: the analysis, report and SARIF pipeline produces identical JSON when
    /// parameterized by `BumpListAlloc` and by `Global`, so the report/SARIF shape contracts
    /// do not depend on the allocator.
    ///
    /// - 手段：分别用 `Global` 与 `BumpListAlloc::with_big_page(Global, P64K)` 构造同一张
    ///   小型类型图、默认参数与默认契约，调用 `analyze_graph_`、`architecture_report_`、
    ///   `sarif_report_`，把 `generated_at_` 归零后比较报告与 SARIF 的 pretty JSON。
    /// - 判定：两次报告 JSON 完全相等，两次 SARIF JSON 完全相等，且报告 schema 为
    ///   `cqb-architecture-report/v2`、SARIF 顶层含 `version: 2.1.0` 与 `runs`。
    /// - Method: build the same small type graph, default params and default contract under
    ///   `Global` and under `BumpListAlloc::with_big_page(Global, P64K)`, run
    ///   `analyze_graph_`, `architecture_report_` and `sarif_report_`, zero out
    ///   `generated_at_`, then compare the pretty JSON of the report and SARIF.
    /// - Verdict: both report JSON values are exactly equal, both SARIF JSON values are
    ///   exactly equal, the report schema is `cqb-architecture-report/v2`, and the SARIF
    ///   top level has `version: 2.1.0` and `runs`.
    #[test]
    fn bump_allocator_pipeline_matches_global_() {
        let alloc_: BumpListAlloc<BigPage> =
            BumpListAlloc::with_big_page(Global, PageSize::P64K)
                .expect("应能创建 BumpListAlloc");
        let (nodes_global, edges_global) = fixture_graph_(&Global);
        let params_global = AnalysisParams_::default();
        let contract_global = default_contract_();
        let analysis_global = analyze_graph_(
            &nodes_global,
            &edges_global,
            &params_global,
            &contract_global,
            &[],
            &Global,
        );
        let mut report_global = architecture_report_(
            analysis_global.report_.clone(),
            &params_global,
            &contract_global,
            &GraphStats_::default(),
            None,
            None,
            &Global,
        );
        report_global.generated_at_ = 0u64;
        let report_global_pretty =
            report::report_pretty_(&report_global).expect("报告应可编码");
        let sarif_global = sarif_report_(&analysis_global.violations_, &Global);
        let sarif_global_pretty =
            report::sarif_pretty_(&sarif_global).expect("SARIF 应可编码");

        let (nodes_alloc, edges_alloc) = fixture_graph_(&alloc_);
        let params_alloc = AnalysisParams_::new_in_(alloc_.clone());
        let contract_alloc = contract::default_contract_in_(&alloc_);
        let analysis_alloc = analyze_graph_(
            &nodes_alloc,
            &edges_alloc,
            &params_alloc,
            &contract_alloc,
            &[],
            &alloc_,
        );
        let mut report_alloc = architecture_report_(
            analysis_alloc.report_.clone(),
            &params_alloc,
            &contract_alloc,
            &GraphStats_::new_in_(alloc_.clone()),
            None,
            None,
            &alloc_,
        );
        report_alloc.generated_at_ = 0u64;
        let report_alloc_pretty =
            report::report_pretty_(&report_alloc).expect("报告应可编码");
        let sarif_alloc = sarif_report_(&analysis_alloc.violations_, &alloc_);
        let sarif_alloc_pretty =
            report::sarif_pretty_(&sarif_alloc).expect("SARIF 应可编码");

        assert_eq!(
            report_alloc_pretty, report_global_pretty,
            "两种 allocator 的报告应一致"
        );
        assert_eq!(
            sarif_alloc_pretty, sarif_global_pretty,
            "两种 allocator 的 SARIF 应一致"
        );
        let report_value: serde_json::Value =
            serde_json::from_str(&report_alloc_pretty).expect("报告应为合法 JSON");
        assert_eq!(report_value["schema"], "cqb-architecture-report/v2");
        let sarif_value: serde_json::Value =
            serde_json::from_str(&sarif_alloc_pretty).expect("SARIF 应为合法 JSON");
        assert_eq!(sarif_value["version"], "2.1.0");
        assert!(sarif_value["runs"].is_array());
    }

    /// 测试目标：布局与社区发现等数值容器在 `BumpListAlloc` 下与 `Global` 产生完全一致的
    /// 结果，确认 allocator 参数化不改变遍历顺序与确定性输出。
    /// Test goal: layout and community-detection numeric containers produce identical results
    /// under `BumpListAlloc` and `Global`, confirming allocator parameterization preserves
    /// traversal order and deterministic output.
    ///
    /// - 手段：对同一张小图分别在 `Global` 与 `BumpListAlloc::with_big_page(Global, P64K)`
    ///   下以 Leiden 参数运行 `analyze_graph_`，并运行 `layout_radial_`、
    ///   `layout_architecture_`、`render_svg_`、`render_architecture_svg_`，比较 section
    ///   JSON、布局坐标与 SVG 文本。
    /// - 判定：两套 section JSON、径向/架构布局坐标序列与两份 SVG 文本完全一致。
    /// - Method: run `analyze_graph_` with Leiden parameters, `layout_radial_`,
    ///   `layout_architecture_`, `render_svg_` and `render_architecture_svg_` on the same
    ///   small graph under `Global` and under `BumpListAlloc::with_big_page(Global, P64K)`,
    ///   then compare section JSON, layout coordinates and SVG text.
    /// - Verdict: both section JSON values, both radial/architecture coordinate sequences and
    ///   both SVG texts are identical.
    #[test]
    fn bump_allocator_layout_and_community_match_global_() {
        let alloc_: BumpListAlloc<BigPage> =
            BumpListAlloc::with_big_page(Global, PageSize::P64K)
                .expect("应能创建 BumpListAlloc");
        let (nodes_global, edges_global) = fixture_graph_(&Global);
        let contract_global = default_contract_();
        let params_global = AnalysisParams_ {
            cluster_: ClusterBy_::Leiden,
            seed_: 7u64,
            ..AnalysisParams_::default()
        };
        let analysis_global = analyze_graph_(
            &nodes_global,
            &edges_global,
            &params_global,
            &contract_global,
            &[],
            &Global,
        );
        let sections_global = report::sections_value_(&analysis_global.report_)
            .expect("分析报告应可编码为 JSON");
        let mut stats_global = GraphStats_::default();
        let layout_global =
            layout_radial_(&nodes_global, &edges_global, &mut stats_global, &Global);
        let architecture_global =
            layout_architecture_(&nodes_global, &contract_global, &Global);
        let radial_svg_global = render_svg_(
            &nodes_global,
            &edges_global,
            &stats_global,
            &layout_global,
            ColorBy_::Kind,
            &Global,
        );
        let architecture_svg_global = render_architecture_svg_(
            &nodes_global,
            &edges_global,
            &stats_global,
            &architecture_global,
            &Global,
        );

        let (nodes_alloc, edges_alloc) = fixture_graph_(&alloc_);
        let contract_alloc = contract::default_contract_in_(&alloc_);
        let params_alloc = AnalysisParams_ {
            cluster_: ClusterBy_::Leiden,
            seed_: 7u64,
            ..AnalysisParams_::new_in_(alloc_.clone())
        };
        let analysis_alloc = analyze_graph_(
            &nodes_alloc,
            &edges_alloc,
            &params_alloc,
            &contract_alloc,
            &[],
            &alloc_,
        );
        let sections_alloc = report::sections_value_(&analysis_alloc.report_)
            .expect("分析报告应可编码为 JSON");
        let mut stats_alloc = GraphStats_::new_in_(alloc_.clone());
        let layout_alloc =
            layout_radial_(&nodes_alloc, &edges_alloc, &mut stats_alloc, &alloc_);
        let architecture_alloc =
            layout_architecture_(&nodes_alloc, &contract_alloc, &alloc_);
        let radial_svg_alloc = render_svg_(
            &nodes_alloc,
            &edges_alloc,
            &stats_alloc,
            &layout_alloc,
            ColorBy_::Kind,
            &alloc_,
        );
        let architecture_svg_alloc = render_architecture_svg_(
            &nodes_alloc,
            &edges_alloc,
            &stats_alloc,
            &architecture_alloc,
            &alloc_,
        );

        assert_eq!(
            sections_alloc, sections_global,
            "两种 allocator 的社区分析 section 应一致"
        );
        assert_eq!(
            layout_alloc.positions_.as_slice(),
            layout_global.positions_.as_slice(),
            "径向布局坐标应一致"
        );
        assert_eq!(
            layout_alloc.component_roots_.as_slice(),
            layout_global.component_roots_.as_slice(),
            "径向布局组件根应一致"
        );
        assert_eq!(
            architecture_alloc.positions_.as_slice(),
            architecture_global.positions_.as_slice(),
            "架构布局坐标应一致"
        );
        assert_eq!(
            radial_svg_alloc.as_str(),
            radial_svg_global.as_str(),
            "径向 SVG 应一致"
        );
        assert_eq!(
            architecture_svg_alloc.as_str(),
            architecture_svg_global.as_str(),
            "架构 SVG 应一致"
        );
    }
}
