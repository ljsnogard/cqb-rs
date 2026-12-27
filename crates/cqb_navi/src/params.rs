//! cqb_graph 的架构分析参数与聚类算法选项。

use std::collections::BTreeMap;

use cqb_core::indexing::RelationKind;
use serde_json::{Value, json};

use crate::report::ReportParams_;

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
pub(super) struct AnalysisParams_ {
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
    pub(super) weights_: BTreeMap<String, f64>,
    /// 相似度输出对数。
    pub(super) similarity_top_n_: usize,
    /// ability 入口符号过滤（空表示入度为 0 的节点）。
    pub(super) entry_symbols_: Vec<String>,
    /// 入口路径最大条数与最大长度。
    pub(super) max_paths_: usize,
    pub(super) max_path_length_: usize,
    /// Git 共变采集的最近提交数；0 表示关闭。
    pub(super) cochange_commits_: usize,
    /// 共变 Jaccard 对聚类权重的修正系数。
    pub(super) cochange_weight_: f64,
}

impl Default for AnalysisParams_ {
    fn default() -> Self {
        let mut weights_ = BTreeMap::new();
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
            weights_.insert(name.to_string(), weight);
        }
        Self {
            cluster_: ClusterBy_::Scc,
            seed_: 42u64,
            resolution_: 1.0,
            min_cluster_size_: 1usize,
            hub_threshold_: 20.0,
            weights_,
            similarity_top_n_: 20usize,
            entry_symbols_: Vec::new(),
            max_paths_: 200usize,
            max_path_length_: 8usize,
            cochange_commits_: 100usize,
            cochange_weight_: 0.5,
        }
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
pub(super) fn params_report_(params_: &AnalysisParams_) -> ReportParams_ {
    ReportParams_ {
        cluster_: cluster_name_(params_.cluster_).to_string(),
        seed_: params_.seed_,
        resolution_: params_.resolution_,
        min_cluster_size_: params_.min_cluster_size_ as u64,
        hub_threshold_: params_.hub_threshold_,
        weights_: params_.weights_.clone(),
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

/// 解析 JSON 形式的分析参数；未提供的字段使用默认值。
pub(super) fn parse_params_(value_: &Value) -> std::result::Result<AnalysisParams_, String> {
    let mut params = AnalysisParams_::default();
    let Some(object) = value_.as_object() else {
        return Err("params 必须是 JSON 对象".to_string());
    };
    if let Some(value) = object.get("cluster") {
        let Some(name) = value.as_str() else {
            return Err("params.cluster 必须是字符串".to_string());
        };
        params.cluster_ = cluster_by_name_(name)?;
    }
    if let Some(value) = object.get("seed") {
        params.seed_ = value
            .as_u64()
            .ok_or_else(|| "params.seed 必须是非负整数".to_string())?;
    }
    if let Some(value) = object.get("resolution") {
        let resolution = value
            .as_f64()
            .ok_or_else(|| "params.resolution 必须是数字".to_string())?;
        if !resolution.is_finite() || resolution <= 0.0 {
            return Err("params.resolution 必须大于 0".to_string());
        }
        params.resolution_ = resolution;
    }
    if let Some(value) = object.get("min_cluster_size") {
        params.min_cluster_size_ = usize::try_from(
            value
                .as_u64()
                .ok_or_else(|| "params.min_cluster_size 必须是非负整数".to_string())?,
        )
        .map_err(|_| "params.min_cluster_size 过大".to_string())?;
    }
    if let Some(value) = object.get("hub_threshold") {
        let threshold = value
            .as_f64()
            .ok_or_else(|| "params.hub_threshold 必须是数字".to_string())?;
        if threshold < 0.0 {
            return Err("params.hub_threshold 不能为负".to_string());
        }
        params.hub_threshold_ = threshold;
    }
    if let Some(value) = object.get("weights") {
        let Some(weights) = value.as_object() else {
            return Err("params.weights 必须是对象".to_string());
        };
        for (name, weight) in weights {
            if RelationKind::parse_name(name).is_none() {
                return Err(format!("params.weights 包含未知关系种类：{name}"));
            }
            let weight = weight
                .as_f64()
                .ok_or_else(|| format!("params.weights.{name} 必须是数字"))?;
            if weight < 0.0 {
                return Err(format!("params.weights.{name} 不能为负"));
            }
            params.weights_.insert(name.clone(), weight);
        }
    }
    if let Some(value) = object.get("similarity_top_n") {
        params.similarity_top_n_ = usize::try_from(
            value
                .as_u64()
                .ok_or_else(|| "params.similarity_top_n 必须是非负整数".to_string())?,
        )
        .map_err(|_| "params.similarity_top_n 过大".to_string())?;
    }
    if let Some(value) = object.get("entry_symbols") {
        let Some(array) = value.as_array() else {
            return Err("params.entry_symbols 必须是字符串数组".to_string());
        };
        params.entry_symbols_.clear();
        for item in array {
            let Some(symbol) = item.as_str() else {
                return Err("params.entry_symbols 必须是字符串数组".to_string());
            };
            params.entry_symbols_.push(symbol.to_string());
        }
    }
    if let Some(value) = object.get("max_paths") {
        params.max_paths_ = usize::try_from(
            value
                .as_u64()
                .ok_or_else(|| "params.max_paths 必须是非负整数".to_string())?,
        )
        .map_err(|_| "params.max_paths 过大".to_string())?;
    }
    if let Some(value) = object.get("max_path_length") {
        params.max_path_length_ = usize::try_from(
            value
                .as_u64()
                .ok_or_else(|| "params.max_path_length 必须是非负整数".to_string())?,
        )
        .map_err(|_| "params.max_path_length 过大".to_string())?;
    }
    if let Some(value) = object.get("cochange_commits") {
        params.cochange_commits_ = usize::try_from(
            value
                .as_u64()
                .ok_or_else(|| "params.cochange_commits 必须是非负整数".to_string())?,
        )
        .map_err(|_| "params.cochange_commits 过大".to_string())?;
    }
    if let Some(value) = object.get("cochange_weight") {
        let weight = value
            .as_f64()
            .ok_or_else(|| "params.cochange_weight 必须是数字".to_string())?;
        if weight < 0.0 {
            return Err("params.cochange_weight 不能为负".to_string());
        }
        params.cochange_weight_ = weight;
    }
    Ok(params)
}

/// 把分析参数转换为 JSON 值（用于报告与异步任务请求）。
pub(super) fn params_value_(params_: &AnalysisParams_) -> Value {
    json!({
        "cluster": cluster_name_(params_.cluster_),
        "seed": params_.seed_,
        "resolution": params_.resolution_,
        "min_cluster_size": params_.min_cluster_size_,
        "hub_threshold": params_.hub_threshold_,
        "weights": params_.weights_,
        "similarity_top_n": params_.similarity_top_n_,
        "entry_symbols": params_.entry_symbols_,
        "max_paths": params_.max_paths_,
        "max_path_length": params_.max_path_length_,
        "cochange_commits": params_.cochange_commits_,
        "cochange_weight": params_.cochange_weight_,
    })
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：参数转 JSON 时包含聚类、seed 与权重等字段。
    /// Test goal: converting parameters to JSON includes cluster, seed and weights.
    ///
    /// - 手段：构造 `AnalysisParams_` 并调用 `params_value_`。
    /// - 判定：`cluster` 为 `leiden`、`seed` 为 7、`hub_threshold` 与默认权重正确。
    /// - Method: build `AnalysisParams_` and call `params_value_`.
    /// - Verdict: `cluster` is `leiden`, `seed` is 7, and `hub_threshold` and default weights
    ///   are correct.
    #[test]
    fn params_value_serializes_fields_() {
        let mut params = AnalysisParams_ {
            cluster_: ClusterBy_::Leiden,
            seed_: 7u64,
            ..AnalysisParams_::default()
        };
        params.weights_.insert("type_contains".to_string(), 9.0);
        let value = params_value_(&params);
        assert_eq!(value["cluster"], "leiden");
        assert_eq!(value["seed"], 7);
        assert_eq!(value["hub_threshold"], 20.0);
        assert_eq!(value["weights"]["type_contains"], 9.0);
    }
}
