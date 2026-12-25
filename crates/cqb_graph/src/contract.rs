//! cqb_graph 的架构契约模型、默认契约与参数加载。

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

use cqb_core::indexing::RelationKind;
use serde_json::Value;

use crate::params::{AnalysisParams_, ClusterBy_, parse_params_};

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
    pub(super) report_: Value,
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

/// 读取契约 JSON 中的依赖映射。
pub(super) fn contract_map_(
    value_: &Value,
    keys_: &[&str],
    name_: &str,
) -> std::result::Result<BTreeMap<String, BTreeSet<String>>, String> {
    let mut found: Option<&Value> = None;
    for key in keys_ {
        if let Some(value) = value_.get(*key) {
            found = Some(value);
            break;
        }
    }
    let Some(found) = found else {
        return Ok(BTreeMap::new());
    };
    let Some(object) = found.as_object() else {
        return Err(format!("契约字段 {name_} 必须是对象"));
    };
    let mut out = BTreeMap::new();
    for (key, targets) in object {
        let Some(array) = targets.as_array() else {
            return Err(format!("契约字段 {name_}.{key} 必须是字符串数组"));
        };
        let mut set = BTreeSet::new();
        for target in array {
            let Some(target) = target.as_str() else {
                return Err(format!("契约字段 {name_}.{key} 必须是字符串数组"));
            };
            set.insert(target.to_string());
        }
        out.insert(key.clone(), set);
    }
    Ok(out)
}

/// 从 JSON 值构造契约。
pub(super) fn contract_from_value_(value_: &Value) -> std::result::Result<ArchContract_, String> {
    Ok(ArchContract_ {
        layer_dependencies_: contract_map_(
            value_,
            &["layer_dependencies", "layers"],
            "layer_dependencies",
        )?,
        domain_dependencies_: contract_map_(
            value_,
            &["domain_dependencies", "domains"],
            "domain_dependencies",
        )?,
    })
}

/// 加载契约文件；未指定时使用内置默认契约。
pub(super) fn load_contract_(
    path_: Option<&PathBuf>,
) -> std::result::Result<ArchContract_, String> {
    let Some(path) = path_ else {
        return Ok(default_contract_());
    };
    let text = fs::read_to_string(path)
        .map_err(|error| format!("读取契约 {} 失败：{error}", path.display()))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|error| format!("解析契约 {} 失败：{error}", path.display()))?;
    contract_from_value_(&value)
}

/// 加载分析参数文件；未指定时使用默认参数。
pub(super) fn load_params_(
    path_: Option<&PathBuf>,
    cluster_override_: Option<ClusterBy_>,
) -> std::result::Result<AnalysisParams_, String> {
    let mut params = match path_ {
        Some(path) => {
            let text = fs::read_to_string(path)
                .map_err(|error| format!("读取参数 {} 失败：{error}", path.display()))?;
            let value: Value = serde_json::from_str(&text)
                .map_err(|error| format!("解析参数 {} 失败：{error}", path.display()))?;
            parse_params_(&value)?
        }
        None => AnalysisParams_::default(),
    };
    if let Some(cluster) = cluster_override_ {
        params.cluster_ = cluster;
    }
    Ok(params)
}
