//! cqb_graph 的架构契约模型、默认契约与参数加载。

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

use abs_denco::message::{OptionRepr, UnknownPolicy};
use abs_str::String as AbsString;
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
pub(super) struct ArchContract_<A: AllocatorClone = Global> {
    /// 层 -> 允许依赖的层集合。
    pub(super) layer_dependencies_: BTreeMap<AbsString<A>, BTreeSet<AbsString<A>, A>, A>,
    /// 领域 -> 允许依赖的领域集合；为空表示不检查领域方向。
    pub(super) domain_dependencies_: BTreeMap<AbsString<A>, BTreeSet<AbsString<A>, A>, A>,
}

impl<A: AllocatorClone> ArchContract_<A> {
    /// 使用给定 allocator 构造空契约。
    pub(super) fn new_in_(alloc_: A) -> Self {
        Self {
            layer_dependencies_: BTreeMap::new_in(A::clone(&alloc_)),
            domain_dependencies_: BTreeMap::new_in(alloc_),
        }
    }
}

/// 契约违规条目。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug)]
pub(super) struct Violation_<A: AllocatorClone = Global> {
    pub(super) rule_id_: AbsString<A>,
    pub(super) level_: AbsString<A>,
    pub(super) message_: AbsString<A>,
    pub(super) source_: Option<AbsString<A>>,
    pub(super) target_: Option<AbsString<A>>,
    pub(super) kind_: Option<AbsString<A>>,
    pub(super) file_: Option<AbsString<A>>,
    pub(super) line_: Option<u32>,
    pub(super) column_: Option<u32>,
}

/// 分析结果。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub(super) struct Analysis_<A: AllocatorClone = Global> {
    pub(super) report_: AnalysisSections_<A>,
    pub(super) violations_: Vec<Violation_<A>, A>,
}

/// 外部 crate 聚合信息（计数、来源类型、关系种类计数）。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
// 类型别名上的约束不会被检查；保留 `AllocatorClone` 作为文档说明，使用点自带约束。
#[allow(type_alias_bounds)]
pub(super) type ExternalDepsAgg_<A: AllocatorClone = Global> = BTreeMap<
    AbsString<A>,
    (
        u64,
        BTreeSet<AbsString<A>, A>,
        BTreeMap<AbsString<A>, u64, A>,
    ),
    A,
>;

/// 内置默认契约：dev-notes 中的 9 层依赖方向（含 analysis_layer）。
pub(super) fn default_contract_in_<A: AllocatorClone>(alloc_: &A) -> ArchContract_<A> {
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
    let mut contract = ArchContract_::new_in_(A::clone(alloc_));
    for (layer, deps) in table {
        let mut allowed = BTreeSet::new_in(A::clone(alloc_));
        for dep in deps {
            allowed.insert(AbsString::from_str_in(dep, A::clone(alloc_)));
        }
        contract.layer_dependencies_.insert(
            AbsString::from_str_in(layer, A::clone(alloc_)),
            allowed,
        );
    }
    contract
}

/// 使用 `Global` 构造内置默认契约（测试与兼容调用方使用）。
#[cfg(test)]
pub(super) fn default_contract_() -> ArchContract_<Global> {
    default_contract_in_(&Global)
}

/// 把契约转换为报告/任务请求使用的 JSON 结构。
pub(super) fn report_contract_<A: AllocatorClone>(
    contract_: &ArchContract_<A>,
) -> ReportContract_<A> {
    let mut layer_dependencies_ = BTreeMap::new();
    for (layer, dependencies) in &contract_.layer_dependencies_ {
        let mut allowed = BTreeSet::new();
        for dependency in dependencies {
            allowed.insert(dependency.clone());
        }
        layer_dependencies_.insert(layer.clone(), allowed);
    }
    let mut domain_dependencies_ = BTreeMap::new();
    for (domain, dependencies) in &contract_.domain_dependencies_ {
        let mut allowed = BTreeSet::new();
        for dependency in dependencies {
            allowed.insert(dependency.clone());
        }
        domain_dependencies_.insert(domain.clone(), allowed);
    }
    ReportContract_ {
        layer_dependencies_,
        domain_dependencies_,
    }
}

/// 契约 JSON 文件的可选字段。
#[derive(Decode)]
struct ContractFile_<A: core::alloc::Allocator = Global> {
    #[denco(rename = "layer_dependencies")]
    layer_dependencies_: Option<
        BTreeMap<abs_str::String<A>, Vec<abs_str::String<A>, A>, Global>,
    >,
    #[denco(rename = "layers")]
    layers_: Option<BTreeMap<abs_str::String<A>, Vec<abs_str::String<A>, A>, Global>>,
    #[denco(rename = "domain_dependencies")]
    domain_dependencies_: Option<
        BTreeMap<abs_str::String<A>, Vec<abs_str::String<A>, A>, Global>,
    >,
    #[denco(rename = "domains")]
    domains_: Option<BTreeMap<abs_str::String<A>, Vec<abs_str::String<A>, A>, Global>>,
}

/// 把契约文件映射转换为集合形式；规范字段优先于别名。
fn contract_map_from_file_<A: AllocatorClone>(
    canonical_: Option<BTreeMap<AbsString<A>, Vec<AbsString<A>, A>, Global>>,
    alias_: Option<BTreeMap<AbsString<A>, Vec<AbsString<A>, A>, Global>>,
    alloc_: &A,
) -> BTreeMap<AbsString<A>, BTreeSet<AbsString<A>, A>, A> {
    let source_ = match canonical_ {
        Some(map) => map,
        None => alias_.unwrap_or_default(),
    };
    let mut out = BTreeMap::new_in(A::clone(alloc_));
    for (key, targets) in source_ {
        let mut set = BTreeSet::new_in(A::clone(alloc_));
        for target in targets {
            set.insert(target);
        }
        out.insert(key, set);
    }
    out
}

/// 从已解码的契约文件构造契约。
fn contract_from_file_<A: AllocatorClone>(
    file_: ContractFile_<A>,
    alloc_: &A,
) -> ArchContract_<A> {
    ArchContract_ {
        layer_dependencies_: contract_map_from_file_(
            file_.layer_dependencies_,
            file_.layers_,
            alloc_,
        ),
        domain_dependencies_: contract_map_from_file_(
            file_.domain_dependencies_,
            file_.domains_,
            alloc_,
        ),
    }
}

/// 解析契约 JSON 字节；未知字段跳过。
fn decode_contract_<A: AllocatorClone>(
    bytes_: &[u8],
    alloc_: A,
) -> std::result::Result<ArchContract_<A>, String> {
    let file: ContractFile_<A> =
        decode_json_(bytes_, OptionRepr::Absent, UnknownPolicy::Skip, A::clone(&alloc_))?;
    Ok(contract_from_file_(file, &alloc_))
}

/// 加载契约文件；未指定时使用内置默认契约。
pub(super) fn load_contract_<A: AllocatorClone>(
    path_: Option<&PathBuf>,
    alloc_: A,
) -> std::result::Result<ArchContract_<A>, String> {
    let Some(path) = path_ else {
        return Ok(default_contract_in_(&alloc_));
    };
    let bytes = fs::read(path)
        .map_err(|error| format!("读取契约 {} 失败：{error}", path.display()))?;
    decode_contract_(&bytes, alloc_)
        .map_err(|error| format!("解析契约 {} 失败：{error}", path.display()))
}

/// 加载分析参数文件；未指定时使用默认参数。
pub(super) fn load_params_<A: AllocatorClone>(
    path_: Option<&PathBuf>,
    cluster_override_: Option<ClusterBy_>,
    alloc_: A,
) -> std::result::Result<AnalysisParams_<A>, String> {
    let mut params = match path_ {
        Some(path) => {
            let bytes = fs::read(path)
                .map_err(|error| format!("读取参数 {} 失败：{error}", path.display()))?;
            parse_params_bytes_(&bytes, A::clone(&alloc_))
                .map_err(|error| format!("解析参数 {} 失败：{error}", path.display()))?
        }
        None => AnalysisParams_::new_in_(alloc_),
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
        let default = load_contract_(None, Global).expect("默认契约应加载成功");
        assert!(default.layer_dependencies_.contains_key("model_layer"));
        let contract_path = temp_json_(
            "contract",
            r#"{"layers":{"model_layer":[]},"domains":{"alpha":["alpha","beta"]}}"#,
        );
        let loaded = load_contract_(Some(&contract_path), Global)
            .expect("文件契约应加载成功");
        assert_eq!(loaded.layer_dependencies_.len(), 1usize);
        assert_eq!(loaded.domain_dependencies_.len(), 1usize);
        let params_path = temp_json_("params", r#"{"cluster":"leiden","seed":9}"#);
        let params = load_params_(Some(&params_path), Some(ClusterBy_::Scc), Global)
            .expect("参数应加载成功");
        assert_eq!(params.cluster_, ClusterBy_::Scc);
        assert_eq!(params.seed_, 9u64);
        let default_params = load_params_(None, Some(ClusterBy_::Leiden), Global)
            .expect("默认参数应加载成功");
        assert_eq!(default_params.cluster_, ClusterBy_::Leiden);
        let _ = fs::remove_file(contract_path);
        let _ = fs::remove_file(params_path);
        let bad = temp_json_("bad", r#"{"layers":[]}"#);
        assert!(load_contract_(Some(&bad), Global).is_err());
        let _ = fs::remove_file(bad);
        let invalid = decode_contract_(br#"{"layers":{"a":1}}"#, Global);
        assert!(invalid.is_err());
        let map = decode_contract_(br#"{"layers":{"a":["b"]}}"#, Global)
            .expect("映射应解析成功");
        assert!(map.layer_dependencies_.contains_key("a"));
    }
}
