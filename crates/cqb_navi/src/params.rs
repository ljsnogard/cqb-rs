//! cqb_graph 的架构分析参数与聚类算法选项。

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    collections::BTreeMap,
};

use abs_denco::message::{OptionRepr, UnknownPolicy};
use abs_str::String as AbsString;
use cqb_core::indexing::RelationKind;
use denco_macro::Decode;

use crate::report::{ReportParams_, decode_json_};

/// 簇/聚类算法。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ClusterBy_ {
    Scc,
    Component,
    Louvain,
    Leiden,
}

/// 架构分析的算法参数。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug)]
pub(super) struct AnalysisParams_<A: AllocatorClone = Global> {
    /// 聚类算法。
    pub(super) cluster_: ClusterBy_,
    /// 随机顺序/确定性 seed。
    pub(super) seed_: u64,
    /// 模块度分辨率。
    pub(super) resolution_: f64,
    /// 最小簇大小（louvain/leiden 后处理）。
    pub(super) min_cluster_size_: usize,
    /// hub 加权度阈值；0 表示不降权。
    pub(super) hub_threshold_: f64,
    /// 关系种类线上名 -> 权重。
    pub(super) weights_: BTreeMap<AbsString<A>, f64, A>,
    /// 相似度输出对数。
    pub(super) similarity_top_n_: usize,
    /// ability 入口符号过滤（空表示入度为 0 的节点）。
    pub(super) entry_symbols_: Vec<AbsString<A>, A>,
    /// 入口路径最大条数与最大长度。
    pub(super) max_paths_: usize,
    pub(super) max_path_length_: usize,
    /// Git 共变采集的最近提交数；0 表示关闭。
    pub(super) cochange_commits_: usize,
    /// 共变 Jaccard 对聚类权重的修正系数。
    pub(super) cochange_weight_: f64,
}

impl<A: AllocatorClone> AnalysisParams_<A> {
    /// 使用给定 allocator 构造默认分析参数。
    pub(super) fn new_in_(alloc_: A) -> Self {
        let mut weights_ = BTreeMap::new_in(A::clone(&alloc_));
        for (name, weight) in [
            ("contains", 0.5),
            ("impl", 2.0),
            ("uses", 0.5),
            ("calls", 2.0),
            ("type_ref", 1.0),
            ("depends", 0.5),
            ("type_contains", 4.0),
            ("signature_depends", 3.5),
            ("type_depends", 3.0),
            ("external_depends", 0.0),
        ] {
            weights_.insert(AbsString::from_str_in(name, A::clone(&alloc_)), weight);
        }
        Self {
            cluster_: ClusterBy_::Scc,
            seed_: 42u64,
            resolution_: 1.0,
            min_cluster_size_: 1usize,
            hub_threshold_: 20.0,
            weights_,
            similarity_top_n_: 20usize,
            entry_symbols_: Vec::new_in(alloc_),
            max_paths_: 200usize,
            max_path_length_: 8usize,
            cochange_commits_: 100usize,
            cochange_weight_: 0.5,
        }
    }
}

impl Default for AnalysisParams_<Global> {
    fn default() -> Self {
        Self::new_in_(Global)
    }
}

/// 解析聚类算法名。
pub(super) fn cluster_by_name_(name_: &str) -> std::result::Result<ClusterBy_, String> {
    match name_ {
        "scc" => Ok(ClusterBy_::Scc),
        "component" | "components" | "weak" => Ok(ClusterBy_::Component),
        "louvain" => Ok(ClusterBy_::Louvain),
        "leiden" => Ok(ClusterBy_::Leiden),
        other => Err(format!(
            "cluster 只支持 scc|component|louvain|leiden，收到 {other:?}"
        )),
    }
}

/// 把分析参数转换为静态报告结构。
pub(super) fn params_report_<A: AllocatorClone>(
    params_: &AnalysisParams_<A>,
    alloc_: &A,
) -> ReportParams_<A> {
    let mut weights_ = BTreeMap::new();
    for (name, weight) in &params_.weights_ {
        weights_.insert(name.clone(), *weight);
    }
    ReportParams_ {
        cluster_: AbsString::from_str_in(
            cluster_name_(params_.cluster_),
            A::clone(alloc_),
        ),
        seed_: params_.seed_,
        resolution_: params_.resolution_,
        min_cluster_size_: params_.min_cluster_size_ as u64,
        hub_threshold_: params_.hub_threshold_,
        weights_,
        similarity_top_n_: params_.similarity_top_n_ as u64,
        entry_symbols_: params_.entry_symbols_.clone(),
        max_paths_: params_.max_paths_ as u64,
        max_path_length_: params_.max_path_length_ as u64,
        cochange_commits_: params_.cochange_commits_ as u64,
        cochange_weight_: params_.cochange_weight_,
    }
}

/// 返回聚类算法的报告名。
pub(super) fn cluster_name_(cluster_: ClusterBy_) -> &'static str {
    match cluster_ {
        ClusterBy_::Scc => "scc",
        ClusterBy_::Component => "component",
        ClusterBy_::Louvain => "louvain",
        ClusterBy_::Leiden => "leiden",
    }
}

/// JSON 参数文件中的可选字段；未提供的字段保留默认值。
#[derive(Decode)]
struct ParamsFile_<A: core::alloc::Allocator = Global> {
    #[denco(rename = "cluster")]
    cluster_: Option<abs_str::String<A>>,
    #[denco(rename = "seed")]
    seed_: Option<u64>,
    #[denco(rename = "resolution")]
    resolution_: Option<f64>,
    #[denco(rename = "min_cluster_size")]
    min_cluster_size_: Option<u64>,
    #[denco(rename = "hub_threshold")]
    hub_threshold_: Option<f64>,
    #[denco(rename = "weights")]
    weights_: Option<BTreeMap<abs_str::String<A>, f64, Global>>,
    #[denco(rename = "similarity_top_n")]
    similarity_top_n_: Option<u64>,
    #[denco(rename = "entry_symbols")]
    entry_symbols_: Option<Vec<abs_str::String<A>, A>>,
    #[denco(rename = "max_paths")]
    max_paths_: Option<u64>,
    #[denco(rename = "max_path_length")]
    max_path_length_: Option<u64>,
    #[denco(rename = "cochange_commits")]
    cochange_commits_: Option<u64>,
    #[denco(rename = "cochange_weight")]
    cochange_weight_: Option<f64>,
}

/// 解析分析参数 JSON 字节；未知字段跳过。
pub(super) fn parse_params_bytes_<A: AllocatorClone>(
    bytes_: &[u8],
    alloc_: A,
) -> Result<AnalysisParams_<A>, String> {
    let file: ParamsFile_<A> =
        decode_json_(bytes_, OptionRepr::Absent, UnknownPolicy::Skip, A::clone(&alloc_))?;
    parse_params_file_(file, alloc_)
}

/// 把参数文件字段应用到默认参数并校验取值。
fn parse_params_file_<A: AllocatorClone>(
    file_: ParamsFile_<A>,
    alloc_: A,
) -> Result<AnalysisParams_<A>, String> {
    let mut params = AnalysisParams_::new_in_(A::clone(&alloc_));
    if let Some(name) = file_.cluster_ {
        params.cluster_ = cluster_by_name_(&name)?;
    }
    if let Some(seed) = file_.seed_ {
        params.seed_ = seed;
    }
    if let Some(resolution) = file_.resolution_ {
        if !resolution.is_finite() || resolution <= 0.0 {
            return Err("params.resolution 必须大于 0".to_string());
        }
        params.resolution_ = resolution;
    }
    if let Some(size) = file_.min_cluster_size_ {
        params.min_cluster_size_ = usize::try_from(size)
            .map_err(|_| "params.min_cluster_size 过大".to_string())?;
    }
    if let Some(threshold) = file_.hub_threshold_ {
        if threshold < 0.0 {
            return Err("params.hub_threshold 不能为负".to_string());
        }
        params.hub_threshold_ = threshold;
    }
    if let Some(weights) = file_.weights_ {
        for (name, weight) in weights {
            if RelationKind::parse_name(&name).is_none() {
                return Err(format!("params.weights 包含未知关系种类：{name}"));
            }
            if weight < 0.0 {
                return Err(format!("params.weights.{name} 不能为负"));
            }
            params.weights_.insert(name, weight);
        }
    }
    if let Some(top_n) = file_.similarity_top_n_ {
        params.similarity_top_n_ = usize::try_from(top_n)
            .map_err(|_| "params.similarity_top_n 过大".to_string())?;
    }
    if let Some(symbols) = file_.entry_symbols_ {
        params.entry_symbols_ = symbols;
    }
    if let Some(max_paths) = file_.max_paths_ {
        params.max_paths_ = usize::try_from(max_paths)
            .map_err(|_| "params.max_paths 过大".to_string())?;
    }
    if let Some(max_length) = file_.max_path_length_ {
        params.max_path_length_ = usize::try_from(max_length)
            .map_err(|_| "params.max_path_length 过大".to_string())?;
    }
    if let Some(commits) = file_.cochange_commits_ {
        params.cochange_commits_ = usize::try_from(commits)
            .map_err(|_| "params.cochange_commits 过大".to_string())?;
    }
    if let Some(weight) = file_.cochange_weight_ {
        if weight < 0.0 {
            return Err("params.cochange_weight 不能为负".to_string());
        }
        params.cochange_weight_ = weight;
    }
    Ok(params)
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：参数报告结构包含聚类、seed 与权重，且未知字段的参数文件可解析。
    /// Test goal: the report parameter structure includes cluster, seed and weights, and a
    /// parameter file with unknown fields parses.
    ///
    /// - 手段：构造 `AnalysisParams_` 调用 `params_report_`，并解析含未知字段的 JSON 字节。
    /// - 判定：报告字段符合输入；未知字段被跳过且已知字段生效。
    /// - Method: build `AnalysisParams_` and call `params_report_`, then parse JSON bytes with
    ///   an unknown field.
    /// - Verdict: report fields match the input; the unknown field is skipped and known fields
    ///   take effect.
    #[test]
    fn params_report_and_decode_round_trip_() {
        let mut params = AnalysisParams_ {
            cluster_: ClusterBy_::Leiden,
            seed_: 7u64,
            ..AnalysisParams_::default()
        };
        params.weights_.insert(
            AbsString::from_str_in("type_contains", Global),
            9.0,
        );
        let value = params_report_(&params, &Global);
        assert_eq!(value.cluster_.as_str(), "leiden");
        assert_eq!(value.seed_, 7);
        assert_eq!(value.hub_threshold_, 20.0);
        assert_eq!(value.weights_["type_contains"], 9.0);
        let parsed = parse_params_bytes_(
            br#"{"cluster":"leiden","seed":9,"unknown_field":true}"#,
            Global,
        )
        .expect("未知字段应被跳过");
        assert_eq!(parsed.cluster_, ClusterBy_::Leiden);
        assert_eq!(parsed.seed_, 9);
    }
}
