//! cqb_graph 的架构契约模型、默认契约与参数加载。

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

use abs_denco::message::{OptionRepr, UnknownPolicy};
use cqb_core::indexing::RelationKind;
use denco_macro::Decode;

use crate::{
    params::{AnalysisParams_, ClusterBy_, parse_params_bytes_},
    report::{AnalysisSections_, ReportContract_, decode_json_},
};

/// 判断关系种类是否参与架构结构分析。
pub(super) fn is_analysis_kind_(kind_: RelationKind) -> bool {
    matches!(
        kind_,
        RelationKind::TypeContains
            | RelationKind::SignatureDepends
            | RelationKind::TypeDepends
            | RelationKind::Calls
            | RelationKind::TypeRef
            | RelationKind::Uses
            | RelationKind::Impl
    )
}

/// 判断关系种类是否用于层级/领域契约检查。
///
/// 方法调用 `Calls` 当前来自语法级方法名启发式，可能把 `x.as_str()` / `Vec::new()` 等同名
/// 方法误配到其它类型；在解析器升级前，契约检查只采用类型/签名/实现等高置信关系。
pub(super) fn is_contract_kind_(kind_: RelationKind) -> bool {
    is_analysis_kind_(kind_) && kind_ != RelationKind::Calls
}

/// 判断关系种类是否属于签名依赖（用于层方向与垂直流）。
pub(super) fn is_signature_kind_(kind_: RelationKind) -> bool {
    matches!(
        kind_,
        RelationKind::SignatureDepends | RelationKind::TypeDepends
    )
}

/// 架构契约：显式声明允许的层间/领域间依赖。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug)]
pub(super) struct ArchContract_ {
    /// 层 -> 允许依赖的层集合。
    pub(super) layer_dependencies_: BTreeMap<String, BTreeSet<String>>,
    /// 领域 -> 允许依赖的领域集合；为空表示不检查领域方向。
    pub(super) domain_dependencies_: BTreeMap<String, BTreeSet<String>>,
}

/// 契约违规条目。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug)]
pub(super) struct Violation_ {
    pub(super) rule_id_: String,
    pub(super) level_: String,
    pub(super) message_: String,
    pub(super) source_: Option<String>,
    pub(super) target_: Option<String>,
    pub(super) kind_: Option<String>,
    pub(super) file_: Option<String>,
    pub(super) line_: Option<u32>,
    pub(super) column_: Option<u32>,
}

/// 分析结果。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub(super) struct Analysis_ {
    pub(super) report_: AnalysisSections_,
    pub(super) violations_: Vec<Violation_>,
}

/// 外部 crate 聚合信息（计数、来源类型、关系种类计数）。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub(super) type ExternalDepsAgg_ = BTreeMap<String, (u64, BTreeSet<String>, BTreeMap<String, u64>)>;

/// 内置默认契约：dev-notes 中的 9 层依赖方向（含 analysis_layer）。
pub(super) fn default_contract_() -> ArchContract_ {
    let table: [(&str, &[&str]); 9] = [
        ("model_layer", &[]),
        ("analysis_layer", &["model_layer"]),
        ("acquisition_layer", &["model_layer"]),
        ("semantic_layer", &["model_layer", "acquisition_layer"]),
        ("reporting_layer", &["model_layer", "semantic_layer"]),
        ("persistence_layer", &["model_layer"]),
        ("query_layer", &["model_layer", "persistence_layer"]),
        (
            "service_layer",
            &["model_layer", "persistence_layer", "query_layer"],
        ),
        ("client_layer", &["model_layer", "query_layer"]),
    ];
    let mut layer_dependencies_ = BTreeMap::new();
    for (layer, deps) in table {
        layer_dependencies_.insert(
            layer.to_string(),
            deps.iter().map(|dep| dep.to_string()).collect(),
        );
    }
    ArchContract_ {
        layer_dependencies_,
        domain_dependencies_: BTreeMap::new(),
    }
}

/// 把契约转换为报告/任务请求使用的 JSON 结构。
pub(super) fn report_contract_(contract_: &ArchContract_) -> ReportContract_ {
    ReportContract_ {
        layer_dependencies_: contract_.layer_dependencies_.clone(),
        domain_dependencies_: contract_.domain_dependencies_.clone(),
    }
}

/// 契约 JSON 文件的可选字段。
#[derive(Decode)]
struct ContractFile_ {
    #[denco(rename = "layer_dependencies")]
    layer_dependencies_: Option<BTreeMap<String, Vec<String>>>,
    #[denco(rename = "layers")]
    layers_: Option<BTreeMap<String, Vec<String>>>,
    #[denco(rename = "domain_dependencies")]
    domain_dependencies_: Option<BTreeMap<String, Vec<String>>>,
    #[denco(rename = "domains")]
    domains_: Option<BTreeMap<String, Vec<String>>>,
}

/// 把契约文件映射转换为集合形式；规范字段优先于别名。
fn contract_map_from_file_(
    canonical_: Option<BTreeMap<String, Vec<String>>>,
    alias_: Option<BTreeMap<String, Vec<String>>>,
) -> BTreeMap<String, BTreeSet<String>> {
    canonical_
        .or(alias_)
        .unwrap_or_default()
        .into_iter()
        .map(|(key, targets)| (key, targets.into_iter().collect()))
        .collect()
}

/// 从已解码的契约文件构造契约。
fn contract_from_file_(file_: ContractFile_) -> ArchContract_ {
    ArchContract_ {
        layer_dependencies_: contract_map_from_file_(
            file_.layer_dependencies_,
            file_.layers_,
        ),
        domain_dependencies_: contract_map_from_file_(
            file_.domain_dependencies_,
            file_.domains_,
        ),
    }
}

/// 解析契约 JSON 字节；未知字段跳过。
fn decode_contract_(bytes_: &[u8]) -> std::result::Result<ArchContract_, String> {
    let file: ContractFile_ =
        decode_json_(bytes_, OptionRepr::Absent, UnknownPolicy::Skip)?;
    Ok(contract_from_file_(file))
}

/// 加载契约文件；未指定时使用内置默认契约。
pub(super) fn load_contract_(
    path_: Option<&PathBuf>,
) -> std::result::Result<ArchContract_, String> {
    let Some(path) = path_ else {
        return Ok(default_contract_());
    };
    let bytes = fs::read(path)
        .map_err(|error| format!("读取契约 {} 失败：{error}", path.display()))?;
    decode_contract_(&bytes)
        .map_err(|error| format!("解析契约 {} 失败：{error}", path.display()))
}

/// 加载分析参数文件；未指定时使用默认参数。
pub(super) fn load_params_(
    path_: Option<&PathBuf>,
    cluster_override_: Option<ClusterBy_>,
) -> std::result::Result<AnalysisParams_, String> {
    let mut params = match path_ {
        Some(path) => {
            let bytes = fs::read(path)
                .map_err(|error| format!("读取参数 {} 失败：{error}", path.display()))?;
            parse_params_bytes_(&bytes)
                .map_err(|error| format!("解析参数 {} 失败：{error}", path.display()))?
        }
        None => AnalysisParams_::default(),
    };
    if let Some(cluster) = cluster_override_ {
        params.cluster_ = cluster;
    }
    Ok(params)
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 创建测试用临时 JSON 文件。
    fn temp_json_(name_: &str, body_: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "cqb_graph_contract_{}_{}.json",
            std::process::id(),
            name_
        ));
        fs::write(&path, body_).expect("测试 JSON 应可写入");
        path
    }

    /// 测试目标：契约与参数加载支持默认值、JSON 文件和命令行覆盖。
    /// Test goal: contract and parameter loading supports defaults, JSON files and CLI
    /// overrides.
    ///
    /// - 手段：调用 `load_contract_` 读取 `None` 与包含层/域依赖的文件，调用
    ///   `load_params_` 读取默认值、JSON 参数文件并叠加聚类覆盖。
    /// - 判定：默认契约包含 `model_layer`；文件契约为 1 层 1 域；参数覆盖优先于文件值，
    ///   文件 seed 被读取。
    /// - Method: call `load_contract_` with `None` and with a file containing layer/domain
    ///   dependencies, and `load_params_` with defaults, a JSON parameter file and a cluster
    ///   override.
    /// - Verdict: the default contract contains `model_layer`; the file contract has one
    ///   layer and one domain; the cluster override wins over the file and the file seed is
    ///   read.
    #[test]
    fn contract_and_params_load_from_values_and_files_() {
        let default = load_contract_(None).expect("默认契约应加载成功");
        assert!(default.layer_dependencies_.contains_key("model_layer"));
        let contract_path = temp_json_(
            "contract",
            r#"{"layers":{"model_layer":[]},"domains":{"alpha":["alpha","beta"]}}"#,
        );
        let loaded = load_contract_(Some(&contract_path)).expect("文件契约应加载成功");
        assert_eq!(loaded.layer_dependencies_.len(), 1usize);
        assert_eq!(loaded.domain_dependencies_.len(), 1usize);
        let params_path = temp_json_("params", r#"{"cluster":"leiden","seed":9}"#);
        let params = load_params_(Some(&params_path), Some(ClusterBy_::Scc))
            .expect("参数应加载成功");
        assert_eq!(params.cluster_, ClusterBy_::Scc);
        assert_eq!(params.seed_, 9u64);
        let default_params = load_params_(None, Some(ClusterBy_::Leiden))
            .expect("默认参数应加载成功");
        assert_eq!(default_params.cluster_, ClusterBy_::Leiden);
        let _ = fs::remove_file(contract_path);
        let _ = fs::remove_file(params_path);
        let bad = temp_json_("bad", r#"{"layers":[]}"#);
        assert!(load_contract_(Some(&bad)).is_err());
        let _ = fs::remove_file(bad);
        let invalid = decode_contract_(br#"{"layers":{"a":1}}"#);
        assert!(invalid.is_err());
        let map = decode_contract_(br#"{"layers":{"a":["b"]}}"#)
            .expect("映射应解析成功");
        assert!(map.layer_dependencies_.contains_key("a"));
    }
}
