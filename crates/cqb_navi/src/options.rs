//! cqb_graph 的命令行选项解析。

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    path::PathBuf,
};

use abs_str::String as AbsString;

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
/// 路径字段保留 `PathBuf`（文件系统边界），`rev_` 使用 `abs_str::String<A>`；
/// 解析错误的文本仍为标准 `String`（命令行错误边界）。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub(super) struct Options_<A: AllocatorClone = Global> {
    pub(super) socket_: Option<PathBuf>,
    pub(super) output_: PathBuf,
    pub(super) layout_: LayoutMode_,
    pub(super) color_by_: ColorBy_,
    pub(super) report_: Option<PathBuf>,
    pub(super) format_: ReportFormat_,
    pub(super) cluster_: Option<ClusterBy_>,
    pub(super) contract_: Option<PathBuf>,
    pub(super) params_: Option<PathBuf>,
    pub(super) rev_: Option<AbsString<A>>,
    pub(super) no_svg_: bool,
    pub(super) async_: bool,
}

/// 解析命令行选项。
pub(super) fn parse_options_<I, A>(
    mut args: I,
    alloc_: &A,
) -> std::result::Result<Options_<A>, String>
where
    I: Iterator<Item = String>,
    A: AllocatorClone,
{
    let mut socket = None;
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
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => {
                socket = Some(PathBuf::from(
                    args.next()
                        .ok_or_else(|| "--socket 缺少数值".to_string())?,
                ));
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
                let value = args.next().ok_or_else(|| "--rev 缺少数值".to_string())?;
                rev = Some(AbsString::from_str_in(&value, A::clone(alloc_)));
            }
            "--no-svg" => no_svg = true,
            "--async" => async_run = true,
            "--help" | "-h" => {
                return Err(
                    "用法: cqb_navi [--socket <uds>] [--output <svg>] [--layout architecture|radial] [--color-by kind|layer|domain] [--report <path>] [--format json|sarif|both] [--cluster scc|component|louvain|leiden] [--contract <json>] [--params <json>] [--rev <rev>] [--no-svg] [--async]"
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

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：默认选项与完整选项列表解析正确。
    /// Test goal: default options and a full option list parse correctly.
    ///
    /// - 手段：以空参数与完整参数迭代器调用 `parse_options_`。
    /// - 判定：默认 socket 为 `None`、布局为 architecture、格式为 json；完整参数得到对应选项。
    /// - Method: call `parse_options_` with empty and full argument iterators.
    /// - Verdict: the default socket is `None`, layout is architecture and format is json;
    ///   the full argument list yields the expected options.
    #[test]
    fn parse_options_reads_defaults_and_all_flags_() {
        let defaults = parse_options_(std::iter::empty(), &Global)
            .expect("默认选项应解析成功");
        assert!(defaults.socket_.is_none());
        assert_eq!(defaults.output_, PathBuf::from("type-graph.svg"));
        assert_eq!(defaults.layout_, LayoutMode_::Architecture);
        assert_eq!(defaults.format_, ReportFormat_::Json);
        let options = parse_options_(
            [
                "--socket",
                "/tmp/cqb.uds",
                "--output",
                "out.svg",
                "--layout",
                "radial",
                "--color-by",
                "layer",
                "--report",
                "report.json",
                "--format",
                "both",
                "--cluster",
                "leiden",
                "--contract",
                "c.json",
                "--params",
                "p.json",
                "--rev",
                "v1",
                "--no-svg",
                "--async",
            ]
            .into_iter()
            .map(str::to_string),
            &Global,
        )
        .expect("完整选项应解析成功");
        assert_eq!(options.socket_, Some(PathBuf::from("/tmp/cqb.uds")));
        assert_eq!(options.layout_, LayoutMode_::Radial);
        assert_eq!(options.color_by_, ColorBy_::Layer);
        assert_eq!(options.format_, ReportFormat_::Both);
        assert_eq!(options.cluster_, Some(ClusterBy_::Leiden));
        assert_eq!(options.rev_.as_deref(), Some("v1"));
        assert!(options.no_svg_);
        assert!(options.async_);
    }

    /// 测试目标：非法选项值与缺少取值返回错误。
    /// Test goal: invalid option values and missing values return errors.
    ///
    /// - 手段：分别传入非法 `--layout`、`--color-by`、`--format`、未知参数和 `--help`。
    /// - 判定：前四者返回 `Err`，`--help` 返回以 `用法:` 开头的错误文本。
    /// - Method: pass invalid `--layout`, `--color-by`, `--format`, an unknown argument and
    ///   `--help`.
    /// - Verdict: the first four return `Err`; `--help` returns an error starting with
    ///   `用法:`.
    #[test]
    fn parse_options_rejects_invalid_values_() {
        for args in [
            vec!["--layout", "nope"],
            vec!["--color-by", "nope"],
            vec!["--format", "nope"],
            vec!["--socket"],
            vec!["--unknown"],
        ] {
            let result =
                parse_options_(args.iter().copied().map(str::to_string), &Global);
            assert!(result.is_err(), "参数 {args:?} 应失败");
        }
        let help = parse_options_(["--help"].into_iter().map(str::to_string), &Global)
            .err()
            .expect("help 应返回用法");
        assert!(help.starts_with("用法:"));
    }
}
