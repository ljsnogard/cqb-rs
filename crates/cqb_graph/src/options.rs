//! cqb_graph 的命令行选项解析。

use std::path::PathBuf;

use crate::params::{ClusterBy_, cluster_by_name_};

/// 节点着色维度。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ColorBy_ {
    Kind,
    Layer,
    Domain,
}

/// SVG 布局模式。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LayoutMode_ {
    /// 默认：按 layer 分环、ability 分扇区、domain 着色的声明架构单图。
    Architecture,
    /// 兼容旧版：按关系图 BFS 径向布局。
    Radial,
}

/// 报告输出格式。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ReportFormat_ {
    Json,
    Sarif,
    Both,
}

/// 命令行选项。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub(super) struct Options_ {
    pub(super) socket_: PathBuf,
    pub(super) output_: PathBuf,
    pub(super) layout_: LayoutMode_,
    pub(super) color_by_: ColorBy_,
    pub(super) report_: Option<PathBuf>,
    pub(super) format_: ReportFormat_,
    pub(super) cluster_: Option<ClusterBy_>,
    pub(super) contract_: Option<PathBuf>,
    pub(super) params_: Option<PathBuf>,
    pub(super) rev_: Option<String>,
    pub(super) no_svg_: bool,
    pub(super) async_: bool,
}

/// 找出仓库根目录，以便默认定位 `.cqb/cqb_svr.http.uds`。
pub(super) fn find_repo_root_() -> PathBuf {
    let current = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut dir = current.clone();
    loop {
        if dir.join(".git").exists() {
            return dir;
        }
        if !dir.pop() {
            return current;
        }
    }
}

/// 解析命令行选项。
pub(super) fn parse_options_() -> std::result::Result<Options_, String> {
    let mut socket = find_repo_root_().join(".cqb/cqb_svr.http.uds");
    let mut output = PathBuf::from("type-graph.svg");
    let mut layout = LayoutMode_::Architecture;
    let mut color_by = ColorBy_::Kind;
    let mut report = None;
    let mut format = ReportFormat_::Json;
    let mut cluster = None;
    let mut contract = None;
    let mut params = None;
    let mut rev = None;
    let mut no_svg = false;
    let mut async_run = false;
    let mut args = std::env::args().skip(1usize);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => {
                socket = PathBuf::from(args.next().ok_or_else(|| "--socket 缺少数值".to_string())?);
            }
            "--output" => {
                output = PathBuf::from(args.next().ok_or_else(|| "--output 缺少数值".to_string())?);
            }
            "--layout" => {
                layout = match args.next().as_deref() {
                    Some("architecture") => LayoutMode_::Architecture,
                    Some("radial") => LayoutMode_::Radial,
                    other => {
                        return Err(format!(
                            "--layout 只支持 architecture|radial，收到 {other:?}"
                        ));
                    }
                };
            }
            "--color-by" => {
                color_by = match args.next().as_deref() {
                    Some("kind") => ColorBy_::Kind,
                    Some("layer") => ColorBy_::Layer,
                    Some("domain") => ColorBy_::Domain,
                    other => {
                        return Err(format!(
                            "--color-by 只支持 kind|layer|domain，收到 {other:?}"
                        ));
                    }
                };
            }
            "--report" => {
                report = Some(PathBuf::from(
                    args.next().ok_or_else(|| "--report 缺少数值".to_string())?,
                ));
            }
            "--format" => {
                format = match args.next().as_deref() {
                    Some("json") => ReportFormat_::Json,
                    Some("sarif") => ReportFormat_::Sarif,
                    Some("both") => ReportFormat_::Both,
                    other => {
                        return Err(format!(
                            "--format 只支持 json|sarif|both，收到 {other:?}"
                        ));
                    }
                };
            }
            "--cluster" => {
                let Some(value) = args.next() else {
                    return Err("--cluster 缺少数值".to_string());
                };
                cluster = Some(cluster_by_name_(&value)?);
            }
            "--contract" => {
                contract = Some(PathBuf::from(
                    args.next()
                        .ok_or_else(|| "--contract 缺少数值".to_string())?,
                ));
            }
            "--params" => {
                params = Some(PathBuf::from(
                    args.next().ok_or_else(|| "--params 缺少数值".to_string())?,
                ));
            }
            "--rev" => {
                rev = Some(args.next().ok_or_else(|| "--rev 缺少数值".to_string())?);
            }
            "--no-svg" => no_svg = true,
            "--async" => async_run = true,
            "--help" | "-h" => {
                return Err(
                    "用法: cqb_graph [--socket <uds>] [--output <svg>] [--layout architecture|radial] [--color-by kind|layer|domain] [--report <path>] [--format json|sarif|both] [--cluster scc|component|louvain|leiden] [--contract <json>] [--params <json>] [--rev <rev>] [--no-svg] [--async]"
                        .into(),
                );
            }
            other => return Err(format!("未知参数：{other}")),
        }
    }
    Ok(Options_ {
        socket_: socket,
        output_: output,
        layout_: layout,
        color_by_: color_by,
        report_: report,
        format_: format,
        cluster_: cluster,
        contract_: contract,
        params_: params,
        rev_: rev,
        no_svg_: no_svg,
        async_: async_run,
    })
}
