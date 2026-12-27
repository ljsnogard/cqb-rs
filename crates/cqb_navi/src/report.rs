//! 架构分析报告与 SARIF 的静态 JSON 类型。
//!
//! 报告格式为 `cqb-architecture-report/v2`，SARIF 格式为 SARIF 2.1.0；输出字段与嵌套
//! 形状由这里的静态类型固定，序列化走 `json_denco`。`serde_json` 只保留在写文件前的
//! pretty-print 边界。

#![allow(clippy::too_many_arguments)]

use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet},
};

use abs_denco::{
    driver::sync::{XtReadDecode, XtWriteEncode},
    message::{
        DecodeCtx, DuplicatePolicy, MessageConfig, OptionRepr, OrderPolicy, TrDecode, TrEncode,
        UnknownPolicy,
    },
};
use denco_macro::Encode;
use json_denco::message::{JsonDecoder, JsonEncoder, JsonFormatConfig};
use serde_json::Value;

use crate::contract::Violation_;

/// 一条关系边的证据。
#[derive(Clone, Encode)]
pub(crate) struct EdgeEvidence_ {
    #[denco(rename = "source")]
    pub(crate) source_: String,
    #[denco(rename = "target")]
    pub(crate) target_: String,
    #[denco(rename = "kind")]
    pub(crate) kind_: String,
    #[denco(rename = "file")]
    pub(crate) file_: String,
    #[denco(rename = "line")]
    pub(crate) line_: u32,
    #[denco(rename = "column")]
    pub(crate) column_: u32,
}

/// 标签冲突条目。
#[derive(Clone, Encode)]
pub(crate) struct LabelConflict_ {
    #[denco(rename = "kind")]
    pub(crate) kind_: String,
    #[denco(rename = "message")]
    pub(crate) message_: String,
    #[denco(rename = "types")]
    pub(crate) types_: Vec<String>,
    #[denco(rename = "layers")]
    pub(crate) layers_: Vec<String>,
    #[denco(rename = "domains")]
    pub(crate) domains_: Vec<String>,
    #[denco(rename = "clusters")]
    pub(crate) clusters_: Vec<String>,
    #[denco(rename = "evidence")]
    pub(crate) evidence_: Vec<EdgeEvidence_>,
}

/// 一个簇的视图。
#[derive(Clone, Encode)]
pub(crate) struct ClusterItem_ {
    #[denco(rename = "id")]
    pub(crate) id_: String,
    #[denco(rename = "size")]
    pub(crate) size_: u64,
    #[denco(rename = "members")]
    pub(crate) members_: Vec<String>,
    #[denco(rename = "layers")]
    pub(crate) layers_: Vec<String>,
    #[denco(rename = "domains")]
    pub(crate) domains_: Vec<String>,
    #[denco(rename = "abilities")]
    pub(crate) abilities_: Vec<String>,
    #[denco(rename = "internal_edges")]
    pub(crate) internal_edges_: BTreeMap<String, u64>,
}

/// domain 候选。
#[derive(Clone, Encode)]
pub(crate) struct DomainCandidate_ {
    #[denco(rename = "id")]
    pub(crate) id_: String,
    #[denco(rename = "cluster")]
    pub(crate) cluster_: String,
    #[denco(rename = "size")]
    pub(crate) size_: u64,
    #[denco(rename = "members")]
    pub(crate) members_: Vec<String>,
    #[denco(rename = "layers")]
    pub(crate) layers_: Vec<String>,
    #[denco(rename = "domains")]
    pub(crate) domains_: Vec<String>,
}

/// 强连通分量条目。
#[derive(Clone, Encode)]
pub(crate) struct SccItem_ {
    #[denco(rename = "id")]
    pub(crate) id_: String,
    #[denco(rename = "size")]
    pub(crate) size_: u64,
    #[denco(rename = "cyclic")]
    pub(crate) cyclic_: bool,
    #[denco(rename = "members")]
    pub(crate) members_: Vec<String>,
}

/// 社区发现 section。
#[derive(Clone, Encode)]
pub(crate) struct CommunityReport_ {
    #[denco(rename = "algorithm")]
    pub(crate) algorithm_: String,
    #[denco(rename = "modularity")]
    pub(crate) modularity_: f64,
    #[denco(rename = "seed")]
    pub(crate) seed_: u64,
    #[denco(rename = "resolution")]
    pub(crate) resolution_: f64,
    #[denco(rename = "min_cluster_size")]
    pub(crate) min_cluster_size_: u64,
    #[denco(rename = "hub_threshold")]
    pub(crate) hub_threshold_: f64,
    #[denco(rename = "weights")]
    pub(crate) weights_: BTreeMap<String, f64>,
    #[denco(rename = "weighted_edges")]
    pub(crate) weighted_edges_: u64,
}

/// 相似度条目。
#[derive(Clone, Encode)]
pub(crate) struct SimilarityItem_ {
    #[denco(rename = "left")]
    pub(crate) left_: String,
    #[denco(rename = "right")]
    pub(crate) right_: String,
    #[denco(rename = "jaccard")]
    pub(crate) jaccard_: f64,
    #[denco(rename = "adamic_adar")]
    pub(crate) adamic_adar_: f64,
}

/// 相似度 section。
#[derive(Clone, Encode)]
pub(crate) struct SimilarityReport_ {
    #[denco(rename = "metric")]
    pub(crate) metric_: String,
    #[denco(rename = "top")]
    pub(crate) top_: Vec<SimilarityItem_>,
}

/// 共变对。
#[derive(Clone, Encode)]
pub(crate) struct CochangePair_ {
    #[denco(rename = "left")]
    pub(crate) left_: String,
    #[denco(rename = "right")]
    pub(crate) right_: String,
    #[denco(rename = "count")]
    pub(crate) count_: u64,
    #[denco(rename = "jaccard")]
    pub(crate) jaccard_: f64,
}

/// 共变 section。
#[derive(Clone, Encode)]
pub(crate) struct CochangeReport_ {
    #[denco(rename = "commits")]
    pub(crate) commits_: u64,
    #[denco(rename = "pairs")]
    pub(crate) pairs_: Vec<CochangePair_>,
}

/// 凝聚 DAG 的边。
#[derive(Clone, Encode)]
pub(crate) struct CondensationEdge_ {
    #[denco(rename = "from_scc")]
    pub(crate) from_scc_: String,
    #[denco(rename = "to_scc")]
    pub(crate) to_scc_: String,
    #[denco(rename = "count")]
    pub(crate) count_: u64,
}

/// 凝聚 DAG 的层级。
#[derive(Clone, Encode)]
pub(crate) struct CondensationRank_ {
    #[denco(rename = "scc")]
    pub(crate) scc_: String,
    #[denco(rename = "rank")]
    pub(crate) rank_: u64,
    #[denco(rename = "members")]
    pub(crate) members_: Vec<String>,
}

/// 节点层级提示。
#[derive(Clone, Encode)]
pub(crate) struct LayerHint_ {
    #[denco(rename = "type")]
    pub(crate) type_: String,
    #[denco(rename = "rank")]
    pub(crate) rank_: u64,
}

/// 凝聚 section。
#[derive(Clone, Encode)]
pub(crate) struct CondensationReport_ {
    #[denco(rename = "scc_count")]
    pub(crate) scc_count_: u64,
    #[denco(rename = "edges")]
    pub(crate) edges_: Vec<CondensationEdge_>,
    #[denco(rename = "ranks")]
    pub(crate) ranks_: Vec<CondensationRank_>,
    #[denco(rename = "layer_hints")]
    pub(crate) layer_hints_: Vec<LayerHint_>,
    #[denco(rename = "feedback_edges")]
    pub(crate) feedback_edges_: Vec<EdgeEvidence_>,
}

/// 边介数条目。
#[derive(Clone, Encode)]
pub(crate) struct BetweennessItem_ {
    #[denco(rename = "source")]
    pub(crate) source_: String,
    #[denco(rename = "target")]
    pub(crate) target_: String,
    #[denco(rename = "score")]
    pub(crate) score_: f64,
}

/// 入口到出口路径。
#[derive(Clone, Encode)]
pub(crate) struct EntryFlow_ {
    #[denco(rename = "id")]
    pub(crate) id_: String,
    #[denco(rename = "entry")]
    pub(crate) entry_: String,
    #[denco(rename = "exit")]
    pub(crate) exit_: String,
    #[denco(rename = "length")]
    pub(crate) length_: u64,
    #[denco(rename = "weight")]
    pub(crate) weight_: u64,
    #[denco(rename = "path")]
    pub(crate) path_: Vec<String>,
    #[denco(rename = "layers")]
    pub(crate) layers_: Vec<String>,
}

/// 入口/出口 ability 候选。
#[derive(Clone, Encode)]
pub(crate) struct EntryAbility_ {
    #[denco(rename = "id")]
    pub(crate) id_: String,
    #[denco(rename = "entry")]
    pub(crate) entry_: String,
    #[denco(rename = "exit")]
    pub(crate) exit_: String,
    #[denco(rename = "path_count")]
    pub(crate) path_count_: u64,
    #[denco(rename = "weight")]
    pub(crate) weight_: u64,
    #[denco(rename = "layers")]
    pub(crate) layers_: Vec<String>,
    #[denco(rename = "paths")]
    pub(crate) paths_: Vec<Vec<String>>,
}

/// 聚类漂移的邻居条目。
#[derive(Clone, Encode)]
pub(crate) struct NeighborItem_ {
    #[denco(rename = "type")]
    pub(crate) type_: String,
    #[denco(rename = "weight")]
    pub(crate) weight_: f64,
    #[denco(rename = "cluster")]
    pub(crate) cluster_: String,
}

/// 聚类标签漂移条目。
#[derive(Clone, Encode)]
pub(crate) struct ClusterDrift_ {
    #[denco(rename = "type")]
    pub(crate) type_: String,
    #[denco(rename = "declared_domain")]
    pub(crate) declared_domain_: String,
    #[denco(rename = "declared_layer")]
    pub(crate) declared_layer_: Option<String>,
    #[denco(rename = "own_cluster")]
    pub(crate) own_cluster_: String,
    #[denco(rename = "cluster_domain")]
    pub(crate) cluster_domain_: Option<String>,
    #[denco(rename = "cluster_layer")]
    pub(crate) cluster_layer_: Option<String>,
    #[denco(rename = "neighbor_cluster")]
    pub(crate) neighbor_cluster_: Option<String>,
    #[denco(rename = "reasons")]
    pub(crate) reasons_: Vec<String>,
    #[denco(rename = "top_neighbors")]
    pub(crate) top_neighbors_: Vec<NeighborItem_>,
}

/// 无 domain 类型的只读建议。
#[derive(Clone, Encode)]
pub(crate) struct SuggestedDomain_ {
    #[denco(rename = "type")]
    pub(crate) type_: String,
    #[denco(rename = "suggested_cluster")]
    pub(crate) suggested_cluster_: String,
    #[denco(rename = "cluster_domain")]
    pub(crate) cluster_domain_: Option<String>,
    #[denco(rename = "cluster_layer")]
    pub(crate) cluster_layer_: Option<String>,
    #[denco(rename = "top_neighbors")]
    pub(crate) top_neighbors_: Vec<NeighborItem_>,
}

/// 类型级 DSM 边。
#[derive(Clone, Encode)]
pub(crate) struct DsmEdge_ {
    #[denco(rename = "source")]
    pub(crate) source_: String,
    #[denco(rename = "target")]
    pub(crate) target_: String,
    #[denco(rename = "total")]
    pub(crate) total_: u64,
    #[denco(rename = "counts")]
    pub(crate) counts_: BTreeMap<String, u64>,
}

/// 类型级 DSM section。
#[derive(Clone, Encode)]
pub(crate) struct DsmReport_ {
    #[denco(rename = "unit")]
    pub(crate) unit_: String,
    #[denco(rename = "nodes")]
    pub(crate) nodes_: Vec<String>,
    #[denco(rename = "edges")]
    pub(crate) edges_: Vec<DsmEdge_>,
}

/// 簇级 DSM section。
#[derive(Clone, Encode)]
pub(crate) struct DsmClustersReport_ {
    #[denco(rename = "unit")]
    pub(crate) unit_: String,
    #[denco(rename = "nodes")]
    pub(crate) nodes_: Vec<String>,
    #[denco(rename = "matrix")]
    pub(crate) matrix_: Vec<Vec<u64>>,
    #[denco(rename = "edges")]
    pub(crate) edges_: Vec<DsmEdge_>,
}

/// fan-in/fan-out 条目。
#[derive(Clone, Encode)]
pub(crate) struct FanInOut_ {
    #[denco(rename = "type")]
    pub(crate) type_: String,
    #[denco(rename = "layer")]
    pub(crate) layer_: Option<String>,
    #[denco(rename = "domain")]
    pub(crate) domain_: Option<String>,
    #[denco(rename = "ability")]
    pub(crate) ability_: Option<String>,
    #[denco(rename = "fan_in")]
    pub(crate) fan_in_: u64,
    #[denco(rename = "fan_out")]
    pub(crate) fan_out_: u64,
    #[denco(rename = "external_out")]
    pub(crate) external_out_: BTreeMap<String, u64>,
}

/// 外部依赖聚合条目。
#[derive(Clone, Encode)]
pub(crate) struct ExternalDependency_ {
    #[denco(rename = "crate")]
    pub(crate) crate_: String,
    #[denco(rename = "count")]
    pub(crate) count_: u64,
    #[denco(rename = "sources")]
    pub(crate) sources_: Vec<String>,
    #[denco(rename = "kinds")]
    pub(crate) kinds_: BTreeMap<String, u64>,
}

/// 层方向边。
#[derive(Clone, Encode)]
pub(crate) struct LayerEdge_ {
    #[denco(rename = "from")]
    pub(crate) from_: String,
    #[denco(rename = "to")]
    pub(crate) to_: String,
    #[denco(rename = "count")]
    pub(crate) count_: u64,
    #[denco(rename = "kinds")]
    pub(crate) kinds_: BTreeMap<String, u64>,
}

/// 推断的层方向。
#[derive(Clone, Encode)]
pub(crate) struct InferredDirection_ {
    #[denco(rename = "from")]
    pub(crate) from_: String,
    #[denco(rename = "to")]
    pub(crate) to_: String,
    #[denco(rename = "count")]
    pub(crate) count_: u64,
    #[denco(rename = "reverse")]
    pub(crate) reverse_: u64,
    #[denco(rename = "conflict")]
    pub(crate) conflict_: bool,
}

/// 层方向 section。
#[derive(Clone, Encode)]
pub(crate) struct LayerDirectionsReport_ {
    #[denco(rename = "edges")]
    pub(crate) edges_: Vec<LayerEdge_>,
    #[denco(rename = "inferred")]
    pub(crate) inferred_: Vec<InferredDirection_>,
}

/// 垂直流的单步。
#[derive(Clone, Encode)]
pub(crate) struct FlowStep_ {
    #[denco(rename = "from_layer")]
    pub(crate) from_layer_: String,
    #[denco(rename = "to_layer")]
    pub(crate) to_layer_: String,
    #[denco(rename = "count")]
    pub(crate) count_: u64,
    #[denco(rename = "evidence")]
    pub(crate) evidence_: Option<EdgeEvidence_>,
}

/// 垂直流条目。
#[derive(Clone, Encode)]
pub(crate) struct VerticalFlow_ {
    #[denco(rename = "id")]
    pub(crate) id_: String,
    #[denco(rename = "layers")]
    pub(crate) layers_: Vec<String>,
    #[denco(rename = "length")]
    pub(crate) length_: u64,
    #[denco(rename = "weight")]
    pub(crate) weight_: u64,
    #[denco(rename = "steps")]
    pub(crate) steps_: Vec<FlowStep_>,
}

/// ability 候选。
#[derive(Clone, Encode)]
pub(crate) struct AbilityCandidate_ {
    #[denco(rename = "id")]
    pub(crate) id_: String,
    #[denco(rename = "layers")]
    pub(crate) layers_: Vec<String>,
    #[denco(rename = "length")]
    pub(crate) length_: u64,
    #[denco(rename = "weight")]
    pub(crate) weight_: u64,
}

/// 契约违规的 JSON 条目。
#[derive(Clone, Encode)]
pub(crate) struct ViolationItem_ {
    #[denco(rename = "rule")]
    pub(crate) rule_: String,
    #[denco(rename = "level")]
    pub(crate) level_: String,
    #[denco(rename = "message")]
    pub(crate) message_: String,
    #[denco(rename = "source")]
    pub(crate) source_: Option<String>,
    #[denco(rename = "target")]
    pub(crate) target_: Option<String>,
    #[denco(rename = "kind")]
    pub(crate) kind_: Option<String>,
    #[denco(rename = "file")]
    pub(crate) file_: Option<String>,
    #[denco(rename = "line")]
    pub(crate) line_: Option<u32>,
    #[denco(rename = "column")]
    pub(crate) column_: Option<u32>,
}

/// 报告中的分析参数。
#[derive(Clone, Encode)]
pub(crate) struct ReportParams_ {
    #[denco(rename = "cluster")]
    pub(crate) cluster_: String,
    #[denco(rename = "seed")]
    pub(crate) seed_: u64,
    #[denco(rename = "resolution")]
    pub(crate) resolution_: f64,
    #[denco(rename = "min_cluster_size")]
    pub(crate) min_cluster_size_: u64,
    #[denco(rename = "hub_threshold")]
    pub(crate) hub_threshold_: f64,
    #[denco(rename = "weights")]
    pub(crate) weights_: BTreeMap<String, f64>,
    #[denco(rename = "similarity_top_n")]
    pub(crate) similarity_top_n_: u64,
    #[denco(rename = "entry_symbols")]
    pub(crate) entry_symbols_: Vec<String>,
    #[denco(rename = "max_paths")]
    pub(crate) max_paths_: u64,
    #[denco(rename = "max_path_length")]
    pub(crate) max_path_length_: u64,
    #[denco(rename = "cochange_commits")]
    pub(crate) cochange_commits_: u64,
    #[denco(rename = "cochange_weight")]
    pub(crate) cochange_weight_: f64,
}

/// 报告 summary。
#[derive(Clone, Encode)]
pub(crate) struct ReportSummary_ {
    #[denco(rename = "symbols")]
    pub(crate) symbols_: u64,
    #[denco(rename = "type_nodes")]
    pub(crate) type_nodes_: u64,
    #[denco(rename = "external_nodes")]
    pub(crate) external_nodes_: u64,
    #[denco(rename = "relations_fetched")]
    pub(crate) relations_fetched_: u64,
    #[denco(rename = "edges_aggregated")]
    pub(crate) edges_aggregated_: u64,
    #[denco(rename = "mapped_relations")]
    pub(crate) mapped_relations_: u64,
}

/// 报告中的契约快照。
#[derive(Clone, Encode)]
pub(crate) struct ReportContract_ {
    #[denco(rename = "layer_dependencies")]
    pub(crate) layer_dependencies_: BTreeMap<String, BTreeSet<String>>,
    #[denco(rename = "domain_dependencies")]
    pub(crate) domain_dependencies_: BTreeMap<String, BTreeSet<String>>,
}

/// 分析流程产出的 section 集合（不含顶层元数据）。
#[allow(clippy::too_many_arguments)]
#[derive(Clone, Encode)]
pub(crate) struct AnalysisSections_ {
    #[denco(rename = "clusters")]
    pub(crate) clusters_: Vec<ClusterItem_>,
    #[denco(rename = "domain_candidates")]
    pub(crate) domain_candidates_: Vec<DomainCandidate_>,
    #[denco(rename = "sccs")]
    pub(crate) sccs_: Vec<SccItem_>,
    #[denco(rename = "community")]
    pub(crate) community_: CommunityReport_,
    #[denco(rename = "similarity")]
    pub(crate) similarity_: SimilarityReport_,
    #[denco(rename = "condensation")]
    pub(crate) condensation_: CondensationReport_,
    #[denco(rename = "edge_betweenness")]
    pub(crate) edge_betweenness_: Vec<BetweennessItem_>,
    #[denco(rename = "entry_exit_flows")]
    pub(crate) entry_exit_flows_: Vec<EntryFlow_>,
    #[denco(rename = "entry_exit_ability_candidates")]
    pub(crate) entry_exit_ability_candidates_: Vec<EntryAbility_>,
    #[denco(rename = "cochange")]
    pub(crate) cochange_: CochangeReport_,
    #[denco(rename = "cluster_drift")]
    pub(crate) cluster_drift_: Vec<ClusterDrift_>,
    #[denco(rename = "suggested_domain")]
    pub(crate) suggested_domain_: Vec<SuggestedDomain_>,
    #[denco(rename = "dsm")]
    pub(crate) dsm_: DsmReport_,
    #[denco(rename = "dsm_clusters")]
    pub(crate) dsm_clusters_: DsmClustersReport_,
    #[denco(rename = "fan_in_out")]
    pub(crate) fan_in_out_: Vec<FanInOut_>,
    #[denco(rename = "external_dependencies")]
    pub(crate) external_dependencies_: Vec<ExternalDependency_>,
    #[denco(rename = "layer_directions")]
    pub(crate) layer_directions_: LayerDirectionsReport_,
    #[denco(rename = "vertical_flows")]
    pub(crate) vertical_flows_: Vec<VerticalFlow_>,
    #[denco(rename = "ability_candidates")]
    pub(crate) ability_candidates_: Vec<AbilityCandidate_>,
    #[denco(rename = "label_conflicts")]
    pub(crate) label_conflicts_: Vec<LabelConflict_>,
    #[denco(rename = "violations")]
    pub(crate) violations_: Vec<ViolationItem_>,
}

/// `cqb-architecture-report/v2` 顶层报告。
#[allow(clippy::too_many_arguments)]
#[derive(Clone, Encode)]
pub(crate) struct ArchitectureReport_ {
    #[denco(rename = "schema")]
    pub(crate) schema_: String,
    #[denco(rename = "algorithm_version")]
    pub(crate) algorithm_version_: String,
    #[denco(rename = "cluster_algorithm")]
    pub(crate) cluster_algorithm_: String,
    #[denco(rename = "revision")]
    pub(crate) revision_: Option<String>,
    #[denco(rename = "seed")]
    pub(crate) seed_: u64,
    #[denco(rename = "params")]
    pub(crate) params_: ReportParams_,
    #[denco(rename = "generated_at")]
    pub(crate) generated_at_: u64,
    #[denco(rename = "cochange_error")]
    pub(crate) cochange_error_: Option<String>,
    #[denco(rename = "summary")]
    pub(crate) summary_: ReportSummary_,
    #[denco(rename = "contract")]
    pub(crate) contract_: ReportContract_,
    #[denco(rename = "clusters")]
    pub(crate) clusters_: Vec<ClusterItem_>,
    #[denco(rename = "domain_candidates")]
    pub(crate) domain_candidates_: Vec<DomainCandidate_>,
    #[denco(rename = "sccs")]
    pub(crate) sccs_: Vec<SccItem_>,
    #[denco(rename = "community")]
    pub(crate) community_: CommunityReport_,
    #[denco(rename = "similarity")]
    pub(crate) similarity_: SimilarityReport_,
    #[denco(rename = "condensation")]
    pub(crate) condensation_: CondensationReport_,
    #[denco(rename = "edge_betweenness")]
    pub(crate) edge_betweenness_: Vec<BetweennessItem_>,
    #[denco(rename = "entry_exit_flows")]
    pub(crate) entry_exit_flows_: Vec<EntryFlow_>,
    #[denco(rename = "entry_exit_ability_candidates")]
    pub(crate) entry_exit_ability_candidates_: Vec<EntryAbility_>,
    #[denco(rename = "cochange")]
    pub(crate) cochange_: CochangeReport_,
    #[denco(rename = "cluster_drift")]
    pub(crate) cluster_drift_: Vec<ClusterDrift_>,
    #[denco(rename = "suggested_domain")]
    pub(crate) suggested_domain_: Vec<SuggestedDomain_>,
    #[denco(rename = "dsm")]
    pub(crate) dsm_: DsmReport_,
    #[denco(rename = "dsm_clusters")]
    pub(crate) dsm_clusters_: DsmClustersReport_,
    #[denco(rename = "fan_in_out")]
    pub(crate) fan_in_out_: Vec<FanInOut_>,
    #[denco(rename = "external_dependencies")]
    pub(crate) external_dependencies_: Vec<ExternalDependency_>,
    #[denco(rename = "layer_directions")]
    pub(crate) layer_directions_: LayerDirectionsReport_,
    #[denco(rename = "vertical_flows")]
    pub(crate) vertical_flows_: Vec<VerticalFlow_>,
    #[denco(rename = "ability_candidates")]
    pub(crate) ability_candidates_: Vec<AbilityCandidate_>,
    #[denco(rename = "label_conflicts")]
    pub(crate) label_conflicts_: Vec<LabelConflict_>,
    #[denco(rename = "violations")]
    pub(crate) violations_: Vec<ViolationItem_>,
}

/// SARIF 规则元数据。
#[derive(Clone, Encode)]
pub(crate) struct SarifRule_ {
    #[denco(rename = "id")]
    pub(crate) id_: String,
    #[denco(rename = "name")]
    pub(crate) name_: String,
    #[denco(rename = "shortDescription")]
    pub(crate) short_description_: SarifMessage_,
    #[denco(rename = "helpUri")]
    pub(crate) help_uri_: String,
}

/// SARIF 消息。
#[derive(Clone, Encode)]
pub(crate) struct SarifMessage_ {
    #[denco(rename = "text")]
    pub(crate) text_: String,
}

/// SARIF tool driver。
#[derive(Clone, Encode)]
pub(crate) struct SarifDriver_ {
    #[denco(rename = "name")]
    pub(crate) name_: String,
    #[denco(rename = "informationUri")]
    pub(crate) information_uri_: String,
    #[denco(rename = "rules")]
    pub(crate) rules_: Vec<SarifRule_>,
}

/// SARIF tool。
#[derive(Clone, Encode)]
pub(crate) struct SarifTool_ {
    #[denco(rename = "driver")]
    pub(crate) driver_: SarifDriver_,
}

/// SARIF 属性集合。
#[derive(Clone, Encode)]
pub(crate) struct SarifProperties_ {
    #[denco(rename = "source")]
    pub(crate) source_: Option<String>,
    #[denco(rename = "target")]
    pub(crate) target_: Option<String>,
    #[denco(rename = "kind")]
    pub(crate) kind_: Option<String>,
}

/// SARIF 物理位置。
#[derive(Clone, Encode)]
pub(crate) struct SarifPhysicalLocation_ {
    #[denco(rename = "artifactLocation")]
    pub(crate) artifact_location_: SarifArtifactLocation_,
    #[denco(rename = "region")]
    pub(crate) region_: SarifRegion_,
}

/// SARIF 文件位置。
#[derive(Clone, Encode)]
pub(crate) struct SarifArtifactLocation_ {
    #[denco(rename = "uri")]
    pub(crate) uri_: String,
}

/// SARIF 区域。
#[derive(Clone, Encode)]
pub(crate) struct SarifRegion_ {
    #[denco(rename = "startLine")]
    pub(crate) start_line_: u32,
    #[denco(rename = "startColumn")]
    pub(crate) start_column_: u32,
}

/// SARIF 位置。
#[derive(Clone, Encode)]
pub(crate) struct SarifLocation_ {
    #[denco(rename = "physicalLocation")]
    pub(crate) physical_location_: SarifPhysicalLocation_,
}

/// SARIF 结果。
#[derive(Clone, Encode)]
pub(crate) struct SarifResult_ {
    #[denco(rename = "ruleId")]
    pub(crate) rule_id_: String,
    #[denco(rename = "level")]
    pub(crate) level_: String,
    #[denco(rename = "message")]
    pub(crate) message_: SarifMessage_,
    #[denco(rename = "properties")]
    pub(crate) properties_: SarifProperties_,
    #[denco(rename = "locations")]
    pub(crate) locations_: Vec<SarifLocation_>,
}

/// SARIF run。
#[derive(Clone, Encode)]
pub(crate) struct SarifRun_ {
    #[denco(rename = "tool")]
    pub(crate) tool_: SarifTool_,
    #[denco(rename = "results")]
    pub(crate) results_: Vec<SarifResult_>,
}

/// SARIF 2.1.0 顶层报告。
#[derive(Clone, Encode)]
pub(crate) struct SarifReport_ {
    #[denco(rename = "$schema")]
    pub(crate) schema_: String,
    #[denco(rename = "version")]
    pub(crate) version_: String,
    #[denco(rename = "runs")]
    pub(crate) runs_: Vec<SarifRun_>,
}

/// 把契约违规转换为报告条目。
pub(crate) fn violation_item_(violation_: &Violation_) -> ViolationItem_ {
    ViolationItem_ {
        rule_: violation_.rule_id_.clone(),
        level_: violation_.level_.clone(),
        message_: violation_.message_.clone(),
        source_: violation_.source_.clone(),
        target_: violation_.target_.clone(),
        kind_: violation_.kind_.clone(),
        file_: violation_.file_.clone(),
        line_: violation_.line_,
        column_: violation_.column_,
    }
}

/// 构造带指定 Option/未知字段策略的 JSON 配置。
fn json_config_(option_repr_: OptionRepr, unknown_: UnknownPolicy) -> JsonFormatConfig {
    JsonFormatConfig::new(MessageConfig {
        order: OrderPolicy::Any,
        unknown: unknown_,
        duplicate: DuplicatePolicy::Error,
        option_repr: option_repr_,
    })
}

/// 把静态类型值编码为紧凑 JSON 字节。
pub(crate) fn encode_json_<T: TrEncode>(
    value_: &T,
    option_repr_: OptionRepr,
) -> Result<Vec<u8>, String> {
    let config = json_config_(option_repr_, UnknownPolicy::Error);
    let generator = value_.encoder_with_ctx(config.message);
    let mut encoder = JsonEncoder::new(generator, config);
    let mut out = Vec::new();
    let mut window = [0u8; 8192usize];
    out.encode::<T, _>(&mut encoder, &mut window)
        .map_err(|error| format!("编码报告 JSON 失败：{error}"))?;
    Ok(out)
}

/// 把 JSON 字节解码为静态类型；调用方可选未知字段与 `Option` 表示策略。
pub(crate) fn decode_json_<T>(
    bytes_: &[u8],
    option_repr_: OptionRepr,
    unknown_: UnknownPolicy,
) -> Result<T, String>
where
    T: TrDecode<Alloc = Global>,
{
    let config = json_config_(option_repr_, unknown_);
    let parser = T::decoder_with_ctx(DecodeCtx::value(config.message, Global));
    let decoder = JsonDecoder::new(parser, config);
    let mut cursor = bytes_;
    let mut window = [0u8; 8192usize];
    cursor
        .decode(decoder, &mut window)
        .map_err(|error| format!("解码 JSON 失败：{error}"))
}

/// 把紧凑 JSON 字节解析为 `serde_json::Value`。
fn value_from_bytes_(bytes_: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(bytes_).map_err(|error| format!("解析报告 JSON 失败：{error}"))
}

/// 把静态类型值转换为 `serde_json::Value`；仅用于测试与兼容性检查。
pub(crate) fn value_<T: TrEncode>(
    value_: &T,
    option_repr_: OptionRepr,
) -> Result<Value, String> {
    value_from_bytes_(&encode_json_(value_, option_repr_)?)
}

/// 把静态报告编码为 pretty JSON 文本。
pub(crate) fn report_pretty_(report_: &ArchitectureReport_) -> Result<String, String> {
    let value = value_(report_, OptionRepr::Null)?;
    serde_json::to_string_pretty(&value)
        .map_err(|error| format!("格式化报告 JSON 失败：{error}"))
}

/// 把分析 section 编码为 `serde_json::Value`；仅用于测试检查。
#[cfg(test)]
pub(crate) fn sections_value_(
    sections_: &AnalysisSections_,
) -> Result<Value, String> {
    value_(sections_, OptionRepr::Null)
}

/// 把 SARIF 报告编码为 `serde_json::Value`；仅用于测试检查。
pub(crate) fn sarif_value_(sarif_: &SarifReport_) -> Result<Value, String> {
    value_(sarif_, OptionRepr::Null)
}

/// 把 SARIF 报告编码为 pretty JSON 文本。
pub(crate) fn sarif_pretty_(sarif_: &SarifReport_) -> Result<String, String> {
    let value = sarif_value_(sarif_)?;
    serde_json::to_string_pretty(&value)
        .map_err(|error| format!("格式化 SARIF JSON 失败：{error}"))
}
