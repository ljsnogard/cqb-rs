//! 架构分析报告与 SARIF 的静态 JSON 类型。
//!
//! 报告格式为 `cqb-architecture-report/v2`，SARIF 格式为 SARIF 2.1.0；输出字段与嵌套
//! 形状由这里的静态类型固定，序列化走 `json_denco`。`serde_json` 只保留在写文件前的
//! pretty-print 边界。

#![allow(clippy::too_many_arguments)]

use core::alloc::{Allocator, AllocatorClone};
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
pub(crate) struct EdgeEvidence_<A: Allocator = Global> {
    #[denco(rename = "source")]
    pub(crate) source_: abs_str::String<A>,
    #[denco(rename = "target")]
    pub(crate) target_: abs_str::String<A>,
    #[denco(rename = "kind")]
    pub(crate) kind_: abs_str::String<A>,
    #[denco(rename = "file")]
    pub(crate) file_: abs_str::String<A>,
    #[denco(rename = "line")]
    pub(crate) line_: u32,
    #[denco(rename = "column")]
    pub(crate) column_: u32,
}

/// 标签冲突条目。
#[derive(Clone, Encode)]
pub(crate) struct LabelConflict_<A: Allocator = Global> {
    #[denco(rename = "kind")]
    pub(crate) kind_: abs_str::String<A>,
    #[denco(rename = "message")]
    pub(crate) message_: abs_str::String<A>,
    #[denco(rename = "types")]
    pub(crate) types_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "layers")]
    pub(crate) layers_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "domains")]
    pub(crate) domains_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "clusters")]
    pub(crate) clusters_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "evidence")]
    pub(crate) evidence_: Vec<EdgeEvidence_<A>, A>,
}

/// 一个簇的视图。
#[derive(Clone, Encode)]
pub(crate) struct ClusterItem_<A: Allocator = Global> {
    #[denco(rename = "id")]
    pub(crate) id_: abs_str::String<A>,
    #[denco(rename = "size")]
    pub(crate) size_: u64,
    #[denco(rename = "members")]
    pub(crate) members_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "layers")]
    pub(crate) layers_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "domains")]
    pub(crate) domains_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "abilities")]
    pub(crate) abilities_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "internal_edges")]
    pub(crate) internal_edges_: BTreeMap<abs_str::String<A>, u64, Global>,
}

/// domain 候选。
#[derive(Clone, Encode)]
pub(crate) struct DomainCandidate_<A: Allocator = Global> {
    #[denco(rename = "id")]
    pub(crate) id_: abs_str::String<A>,
    #[denco(rename = "cluster")]
    pub(crate) cluster_: abs_str::String<A>,
    #[denco(rename = "size")]
    pub(crate) size_: u64,
    #[denco(rename = "members")]
    pub(crate) members_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "layers")]
    pub(crate) layers_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "domains")]
    pub(crate) domains_: Vec<abs_str::String<A>, A>,
}

/// 强连通分量条目。
#[derive(Clone, Encode)]
pub(crate) struct SccItem_<A: Allocator = Global> {
    #[denco(rename = "id")]
    pub(crate) id_: abs_str::String<A>,
    #[denco(rename = "size")]
    pub(crate) size_: u64,
    #[denco(rename = "cyclic")]
    pub(crate) cyclic_: bool,
    #[denco(rename = "members")]
    pub(crate) members_: Vec<abs_str::String<A>, A>,
}

/// 社区发现 section。
#[derive(Clone, Encode)]
pub(crate) struct CommunityReport_<A: Allocator = Global> {
    #[denco(rename = "algorithm")]
    pub(crate) algorithm_: abs_str::String<A>,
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
    pub(crate) weights_: BTreeMap<abs_str::String<A>, f64, Global>,
    #[denco(rename = "weighted_edges")]
    pub(crate) weighted_edges_: u64,
}

/// 相似度条目。
#[derive(Clone, Encode)]
pub(crate) struct SimilarityItem_<A: Allocator = Global> {
    #[denco(rename = "left")]
    pub(crate) left_: abs_str::String<A>,
    #[denco(rename = "right")]
    pub(crate) right_: abs_str::String<A>,
    #[denco(rename = "jaccard")]
    pub(crate) jaccard_: f64,
    #[denco(rename = "adamic_adar")]
    pub(crate) adamic_adar_: f64,
}

/// 相似度 section。
#[derive(Clone, Encode)]
pub(crate) struct SimilarityReport_<A: Allocator = Global> {
    #[denco(rename = "metric")]
    pub(crate) metric_: abs_str::String<A>,
    #[denco(rename = "top")]
    pub(crate) top_: Vec<SimilarityItem_<A>, A>,
}

/// 共变对。
#[derive(Clone, Encode)]
pub(crate) struct CochangePair_<A: Allocator = Global> {
    #[denco(rename = "left")]
    pub(crate) left_: abs_str::String<A>,
    #[denco(rename = "right")]
    pub(crate) right_: abs_str::String<A>,
    #[denco(rename = "count")]
    pub(crate) count_: u64,
    #[denco(rename = "jaccard")]
    pub(crate) jaccard_: f64,
}

/// 共变 section。
#[derive(Clone, Encode)]
pub(crate) struct CochangeReport_<A: Allocator = Global> {
    #[denco(rename = "commits")]
    pub(crate) commits_: u64,
    #[denco(rename = "pairs")]
    pub(crate) pairs_: Vec<CochangePair_<A>, A>,
}

/// 凝聚 DAG 的边。
#[derive(Clone, Encode)]
pub(crate) struct CondensationEdge_<A: Allocator = Global> {
    #[denco(rename = "from_scc")]
    pub(crate) from_scc_: abs_str::String<A>,
    #[denco(rename = "to_scc")]
    pub(crate) to_scc_: abs_str::String<A>,
    #[denco(rename = "count")]
    pub(crate) count_: u64,
}

/// 凝聚 DAG 的层级。
#[derive(Clone, Encode)]
pub(crate) struct CondensationRank_<A: Allocator = Global> {
    #[denco(rename = "scc")]
    pub(crate) scc_: abs_str::String<A>,
    #[denco(rename = "rank")]
    pub(crate) rank_: u64,
    #[denco(rename = "members")]
    pub(crate) members_: Vec<abs_str::String<A>, A>,
}

/// 节点层级提示。
#[derive(Clone, Encode)]
pub(crate) struct LayerHint_<A: Allocator = Global> {
    #[denco(rename = "type")]
    pub(crate) type_: abs_str::String<A>,
    #[denco(rename = "rank")]
    pub(crate) rank_: u64,
}

/// 凝聚 section。
#[derive(Clone, Encode)]
pub(crate) struct CondensationReport_<A: Allocator = Global> {
    #[denco(rename = "scc_count")]
    pub(crate) scc_count_: u64,
    #[denco(rename = "edges")]
    pub(crate) edges_: Vec<CondensationEdge_<A>, A>,
    #[denco(rename = "ranks")]
    pub(crate) ranks_: Vec<CondensationRank_<A>, A>,
    #[denco(rename = "layer_hints")]
    pub(crate) layer_hints_: Vec<LayerHint_<A>, A>,
    #[denco(rename = "feedback_edges")]
    pub(crate) feedback_edges_: Vec<EdgeEvidence_<A>, A>,
}

/// 边介数条目。
#[derive(Clone, Encode)]
pub(crate) struct BetweennessItem_<A: Allocator = Global> {
    #[denco(rename = "source")]
    pub(crate) source_: abs_str::String<A>,
    #[denco(rename = "target")]
    pub(crate) target_: abs_str::String<A>,
    #[denco(rename = "score")]
    pub(crate) score_: f64,
}

/// 入口到出口路径。
#[derive(Clone, Encode)]
pub(crate) struct EntryFlow_<A: Allocator = Global> {
    #[denco(rename = "id")]
    pub(crate) id_: abs_str::String<A>,
    #[denco(rename = "entry")]
    pub(crate) entry_: abs_str::String<A>,
    #[denco(rename = "exit")]
    pub(crate) exit_: abs_str::String<A>,
    #[denco(rename = "length")]
    pub(crate) length_: u64,
    #[denco(rename = "weight")]
    pub(crate) weight_: u64,
    #[denco(rename = "path")]
    pub(crate) path_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "layers")]
    pub(crate) layers_: Vec<abs_str::String<A>, A>,
}

/// 入口/出口 ability 候选。
#[derive(Clone, Encode)]
pub(crate) struct EntryAbility_<A: Allocator = Global> {
    #[denco(rename = "id")]
    pub(crate) id_: abs_str::String<A>,
    #[denco(rename = "entry")]
    pub(crate) entry_: abs_str::String<A>,
    #[denco(rename = "exit")]
    pub(crate) exit_: abs_str::String<A>,
    #[denco(rename = "path_count")]
    pub(crate) path_count_: u64,
    #[denco(rename = "weight")]
    pub(crate) weight_: u64,
    #[denco(rename = "layers")]
    pub(crate) layers_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "paths")]
    pub(crate) paths_: Vec<Vec<abs_str::String<A>, A>, A>,
}

/// 聚类漂移的邻居条目。
#[derive(Clone, Encode)]
pub(crate) struct NeighborItem_<A: Allocator = Global> {
    #[denco(rename = "type")]
    pub(crate) type_: abs_str::String<A>,
    #[denco(rename = "weight")]
    pub(crate) weight_: f64,
    #[denco(rename = "cluster")]
    pub(crate) cluster_: abs_str::String<A>,
}

/// 聚类标签漂移条目。
#[derive(Clone, Encode)]
pub(crate) struct ClusterDrift_<A: Allocator = Global> {
    #[denco(rename = "type")]
    pub(crate) type_: abs_str::String<A>,
    #[denco(rename = "declared_domain")]
    pub(crate) declared_domain_: abs_str::String<A>,
    #[denco(rename = "declared_layer")]
    pub(crate) declared_layer_: Option<abs_str::String<A>>,
    #[denco(rename = "own_cluster")]
    pub(crate) own_cluster_: abs_str::String<A>,
    #[denco(rename = "cluster_domain")]
    pub(crate) cluster_domain_: Option<abs_str::String<A>>,
    #[denco(rename = "cluster_layer")]
    pub(crate) cluster_layer_: Option<abs_str::String<A>>,
    #[denco(rename = "neighbor_cluster")]
    pub(crate) neighbor_cluster_: Option<abs_str::String<A>>,
    #[denco(rename = "reasons")]
    pub(crate) reasons_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "top_neighbors")]
    pub(crate) top_neighbors_: Vec<NeighborItem_<A>, A>,
}

/// 无 domain 类型的只读建议。
#[derive(Clone, Encode)]
pub(crate) struct SuggestedDomain_<A: Allocator = Global> {
    #[denco(rename = "type")]
    pub(crate) type_: abs_str::String<A>,
    #[denco(rename = "suggested_cluster")]
    pub(crate) suggested_cluster_: abs_str::String<A>,
    #[denco(rename = "cluster_domain")]
    pub(crate) cluster_domain_: Option<abs_str::String<A>>,
    #[denco(rename = "cluster_layer")]
    pub(crate) cluster_layer_: Option<abs_str::String<A>>,
    #[denco(rename = "top_neighbors")]
    pub(crate) top_neighbors_: Vec<NeighborItem_<A>, A>,
}

/// 类型级 DSM 边。
#[derive(Clone, Encode)]
pub(crate) struct DsmEdge_<A: Allocator = Global> {
    #[denco(rename = "source")]
    pub(crate) source_: abs_str::String<A>,
    #[denco(rename = "target")]
    pub(crate) target_: abs_str::String<A>,
    #[denco(rename = "total")]
    pub(crate) total_: u64,
    #[denco(rename = "counts")]
    pub(crate) counts_: BTreeMap<abs_str::String<A>, u64, Global>,
}

/// 类型级 DSM section。
#[derive(Clone, Encode)]
pub(crate) struct DsmReport_<A: Allocator = Global> {
    #[denco(rename = "unit")]
    pub(crate) unit_: abs_str::String<A>,
    #[denco(rename = "nodes")]
    pub(crate) nodes_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "edges")]
    pub(crate) edges_: Vec<DsmEdge_<A>, A>,
}

/// 簇级 DSM section。
#[derive(Clone, Encode)]
pub(crate) struct DsmClustersReport_<A: Allocator = Global> {
    #[denco(rename = "unit")]
    pub(crate) unit_: abs_str::String<A>,
    #[denco(rename = "nodes")]
    pub(crate) nodes_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "matrix")]
    pub(crate) matrix_: Vec<Vec<u64, A>, A>,
    #[denco(rename = "edges")]
    pub(crate) edges_: Vec<DsmEdge_<A>, A>,
}

/// fan-in/fan-out 条目。
#[derive(Clone, Encode)]
pub(crate) struct FanInOut_<A: Allocator = Global> {
    #[denco(rename = "type")]
    pub(crate) type_: abs_str::String<A>,
    #[denco(rename = "layer")]
    pub(crate) layer_: Option<abs_str::String<A>>,
    #[denco(rename = "domain")]
    pub(crate) domain_: Option<abs_str::String<A>>,
    #[denco(rename = "ability")]
    pub(crate) ability_: Option<abs_str::String<A>>,
    #[denco(rename = "fan_in")]
    pub(crate) fan_in_: u64,
    #[denco(rename = "fan_out")]
    pub(crate) fan_out_: u64,
    #[denco(rename = "external_out")]
    pub(crate) external_out_: BTreeMap<abs_str::String<A>, u64, Global>,
}

/// 外部依赖聚合条目。
#[derive(Clone, Encode)]
pub(crate) struct ExternalDependency_<A: Allocator = Global> {
    #[denco(rename = "crate")]
    pub(crate) crate_: abs_str::String<A>,
    #[denco(rename = "count")]
    pub(crate) count_: u64,
    #[denco(rename = "sources")]
    pub(crate) sources_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "kinds")]
    pub(crate) kinds_: BTreeMap<abs_str::String<A>, u64, Global>,
}

/// 层方向边。
#[derive(Clone, Encode)]
pub(crate) struct LayerEdge_<A: Allocator = Global> {
    #[denco(rename = "from")]
    pub(crate) from_: abs_str::String<A>,
    #[denco(rename = "to")]
    pub(crate) to_: abs_str::String<A>,
    #[denco(rename = "count")]
    pub(crate) count_: u64,
    #[denco(rename = "kinds")]
    pub(crate) kinds_: BTreeMap<abs_str::String<A>, u64, Global>,
}

/// 推断的层方向。
#[derive(Clone, Encode)]
pub(crate) struct InferredDirection_<A: Allocator = Global> {
    #[denco(rename = "from")]
    pub(crate) from_: abs_str::String<A>,
    #[denco(rename = "to")]
    pub(crate) to_: abs_str::String<A>,
    #[denco(rename = "count")]
    pub(crate) count_: u64,
    #[denco(rename = "reverse")]
    pub(crate) reverse_: u64,
    #[denco(rename = "conflict")]
    pub(crate) conflict_: bool,
}

/// 层方向 section。
#[derive(Clone, Encode)]
pub(crate) struct LayerDirectionsReport_<A: Allocator = Global> {
    #[denco(rename = "edges")]
    pub(crate) edges_: Vec<LayerEdge_<A>, A>,
    #[denco(rename = "inferred")]
    pub(crate) inferred_: Vec<InferredDirection_<A>, A>,
}

/// 垂直流的单步。
#[derive(Clone, Encode)]
pub(crate) struct FlowStep_<A: Allocator = Global> {
    #[denco(rename = "from_layer")]
    pub(crate) from_layer_: abs_str::String<A>,
    #[denco(rename = "to_layer")]
    pub(crate) to_layer_: abs_str::String<A>,
    #[denco(rename = "count")]
    pub(crate) count_: u64,
    #[denco(rename = "evidence")]
    pub(crate) evidence_: Option<EdgeEvidence_<A>>,
}

/// 垂直流条目。
#[derive(Clone, Encode)]
pub(crate) struct VerticalFlow_<A: Allocator = Global> {
    #[denco(rename = "id")]
    pub(crate) id_: abs_str::String<A>,
    #[denco(rename = "layers")]
    pub(crate) layers_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "length")]
    pub(crate) length_: u64,
    #[denco(rename = "weight")]
    pub(crate) weight_: u64,
    #[denco(rename = "steps")]
    pub(crate) steps_: Vec<FlowStep_<A>, A>,
}

/// ability 候选。
#[derive(Clone, Encode)]
pub(crate) struct AbilityCandidate_<A: Allocator = Global> {
    #[denco(rename = "id")]
    pub(crate) id_: abs_str::String<A>,
    #[denco(rename = "layers")]
    pub(crate) layers_: Vec<abs_str::String<A>, A>,
    #[denco(rename = "length")]
    pub(crate) length_: u64,
    #[denco(rename = "weight")]
    pub(crate) weight_: u64,
}

/// 契约违规的 JSON 条目。
#[derive(Clone, Encode)]
pub(crate) struct ViolationItem_<A: Allocator = Global> {
    #[denco(rename = "rule")]
    pub(crate) rule_: abs_str::String<A>,
    #[denco(rename = "level")]
    pub(crate) level_: abs_str::String<A>,
    #[denco(rename = "message")]
    pub(crate) message_: abs_str::String<A>,
    #[denco(rename = "source")]
    pub(crate) source_: Option<abs_str::String<A>>,
    #[denco(rename = "target")]
    pub(crate) target_: Option<abs_str::String<A>>,
    #[denco(rename = "kind")]
    pub(crate) kind_: Option<abs_str::String<A>>,
    #[denco(rename = "file")]
    pub(crate) file_: Option<abs_str::String<A>>,
    #[denco(rename = "line")]
    pub(crate) line_: Option<u32>,
    #[denco(rename = "column")]
    pub(crate) column_: Option<u32>,
}

/// 报告中的分析参数。
#[derive(Clone, Encode)]
pub(crate) struct ReportParams_<A: Allocator = Global> {
    #[denco(rename = "cluster")]
    pub(crate) cluster_: abs_str::String<A>,
    #[denco(rename = "seed")]
    pub(crate) seed_: u64,
    #[denco(rename = "resolution")]
    pub(crate) resolution_: f64,
    #[denco(rename = "min_cluster_size")]
    pub(crate) min_cluster_size_: u64,
    #[denco(rename = "hub_threshold")]
    pub(crate) hub_threshold_: f64,
    #[denco(rename = "weights")]
    pub(crate) weights_: BTreeMap<abs_str::String<A>, f64, Global>,
    #[denco(rename = "similarity_top_n")]
    pub(crate) similarity_top_n_: u64,
    #[denco(rename = "entry_symbols")]
    pub(crate) entry_symbols_: Vec<abs_str::String<A>, A>,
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
pub(crate) struct ReportContract_<A: Allocator = Global> {
    #[denco(rename = "layer_dependencies")]
    pub(crate) layer_dependencies_: BTreeMap<abs_str::String<A>, BTreeSet<abs_str::String<A>, Global>, Global>,
    #[denco(rename = "domain_dependencies")]
    pub(crate) domain_dependencies_: BTreeMap<abs_str::String<A>, BTreeSet<abs_str::String<A>, Global>, Global>,
}

/// 分析流程产出的 section 集合（不含顶层元数据）。
#[allow(clippy::too_many_arguments)]
#[derive(Clone, Encode)]
pub(crate) struct AnalysisSections_<A: Allocator = Global> {
    #[denco(rename = "clusters")]
    pub(crate) clusters_: Vec<ClusterItem_<A>, A>,
    #[denco(rename = "domain_candidates")]
    pub(crate) domain_candidates_: Vec<DomainCandidate_<A>, A>,
    #[denco(rename = "sccs")]
    pub(crate) sccs_: Vec<SccItem_<A>, A>,
    #[denco(rename = "community")]
    pub(crate) community_: CommunityReport_<A>,
    #[denco(rename = "similarity")]
    pub(crate) similarity_: SimilarityReport_<A>,
    #[denco(rename = "condensation")]
    pub(crate) condensation_: CondensationReport_<A>,
    #[denco(rename = "edge_betweenness")]
    pub(crate) edge_betweenness_: Vec<BetweennessItem_<A>, A>,
    #[denco(rename = "entry_exit_flows")]
    pub(crate) entry_exit_flows_: Vec<EntryFlow_<A>, A>,
    #[denco(rename = "entry_exit_ability_candidates")]
    pub(crate) entry_exit_ability_candidates_: Vec<EntryAbility_<A>, A>,
    #[denco(rename = "cochange")]
    pub(crate) cochange_: CochangeReport_<A>,
    #[denco(rename = "cluster_drift")]
    pub(crate) cluster_drift_: Vec<ClusterDrift_<A>, A>,
    #[denco(rename = "suggested_domain")]
    pub(crate) suggested_domain_: Vec<SuggestedDomain_<A>, A>,
    #[denco(rename = "dsm")]
    pub(crate) dsm_: DsmReport_<A>,
    #[denco(rename = "dsm_clusters")]
    pub(crate) dsm_clusters_: DsmClustersReport_<A>,
    #[denco(rename = "fan_in_out")]
    pub(crate) fan_in_out_: Vec<FanInOut_<A>, A>,
    #[denco(rename = "external_dependencies")]
    pub(crate) external_dependencies_: Vec<ExternalDependency_<A>, A>,
    #[denco(rename = "layer_directions")]
    pub(crate) layer_directions_: LayerDirectionsReport_<A>,
    #[denco(rename = "vertical_flows")]
    pub(crate) vertical_flows_: Vec<VerticalFlow_<A>, A>,
    #[denco(rename = "ability_candidates")]
    pub(crate) ability_candidates_: Vec<AbilityCandidate_<A>, A>,
    #[denco(rename = "label_conflicts")]
    pub(crate) label_conflicts_: Vec<LabelConflict_<A>, A>,
    #[denco(rename = "violations")]
    pub(crate) violations_: Vec<ViolationItem_<A>, A>,
}

/// `cqb-architecture-report/v2` 顶层报告。
#[allow(clippy::too_many_arguments)]
#[derive(Clone, Encode)]
pub(crate) struct ArchitectureReport_<A: Allocator = Global> {
    #[denco(rename = "schema")]
    pub(crate) schema_: abs_str::String<A>,
    #[denco(rename = "algorithm_version")]
    pub(crate) algorithm_version_: abs_str::String<A>,
    #[denco(rename = "cluster_algorithm")]
    pub(crate) cluster_algorithm_: abs_str::String<A>,
    #[denco(rename = "revision")]
    pub(crate) revision_: Option<abs_str::String<A>>,
    #[denco(rename = "seed")]
    pub(crate) seed_: u64,
    #[denco(rename = "params")]
    pub(crate) params_: ReportParams_<A>,
    #[denco(rename = "generated_at")]
    pub(crate) generated_at_: u64,
    #[denco(rename = "cochange_error")]
    pub(crate) cochange_error_: Option<abs_str::String<A>>,
    #[denco(rename = "summary")]
    pub(crate) summary_: ReportSummary_,
    #[denco(rename = "contract")]
    pub(crate) contract_: ReportContract_<A>,
    #[denco(rename = "clusters")]
    pub(crate) clusters_: Vec<ClusterItem_<A>, A>,
    #[denco(rename = "domain_candidates")]
    pub(crate) domain_candidates_: Vec<DomainCandidate_<A>, A>,
    #[denco(rename = "sccs")]
    pub(crate) sccs_: Vec<SccItem_<A>, A>,
    #[denco(rename = "community")]
    pub(crate) community_: CommunityReport_<A>,
    #[denco(rename = "similarity")]
    pub(crate) similarity_: SimilarityReport_<A>,
    #[denco(rename = "condensation")]
    pub(crate) condensation_: CondensationReport_<A>,
    #[denco(rename = "edge_betweenness")]
    pub(crate) edge_betweenness_: Vec<BetweennessItem_<A>, A>,
    #[denco(rename = "entry_exit_flows")]
    pub(crate) entry_exit_flows_: Vec<EntryFlow_<A>, A>,
    #[denco(rename = "entry_exit_ability_candidates")]
    pub(crate) entry_exit_ability_candidates_: Vec<EntryAbility_<A>, A>,
    #[denco(rename = "cochange")]
    pub(crate) cochange_: CochangeReport_<A>,
    #[denco(rename = "cluster_drift")]
    pub(crate) cluster_drift_: Vec<ClusterDrift_<A>, A>,
    #[denco(rename = "suggested_domain")]
    pub(crate) suggested_domain_: Vec<SuggestedDomain_<A>, A>,
    #[denco(rename = "dsm")]
    pub(crate) dsm_: DsmReport_<A>,
    #[denco(rename = "dsm_clusters")]
    pub(crate) dsm_clusters_: DsmClustersReport_<A>,
    #[denco(rename = "fan_in_out")]
    pub(crate) fan_in_out_: Vec<FanInOut_<A>, A>,
    #[denco(rename = "external_dependencies")]
    pub(crate) external_dependencies_: Vec<ExternalDependency_<A>, A>,
    #[denco(rename = "layer_directions")]
    pub(crate) layer_directions_: LayerDirectionsReport_<A>,
    #[denco(rename = "vertical_flows")]
    pub(crate) vertical_flows_: Vec<VerticalFlow_<A>, A>,
    #[denco(rename = "ability_candidates")]
    pub(crate) ability_candidates_: Vec<AbilityCandidate_<A>, A>,
    #[denco(rename = "label_conflicts")]
    pub(crate) label_conflicts_: Vec<LabelConflict_<A>, A>,
    #[denco(rename = "violations")]
    pub(crate) violations_: Vec<ViolationItem_<A>, A>,
}

/// SARIF 规则元数据。
#[derive(Clone, Encode)]
pub(crate) struct SarifRule_<A: Allocator = Global> {
    #[denco(rename = "id")]
    pub(crate) id_: abs_str::String<A>,
    #[denco(rename = "name")]
    pub(crate) name_: abs_str::String<A>,
    #[denco(rename = "shortDescription")]
    pub(crate) short_description_: SarifMessage_<A>,
    #[denco(rename = "helpUri")]
    pub(crate) help_uri_: abs_str::String<A>,
}

/// SARIF 消息。
#[derive(Clone, Encode)]
pub(crate) struct SarifMessage_<A: Allocator = Global> {
    #[denco(rename = "text")]
    pub(crate) text_: abs_str::String<A>,
}

/// SARIF tool driver。
#[derive(Clone, Encode)]
pub(crate) struct SarifDriver_<A: Allocator = Global> {
    #[denco(rename = "name")]
    pub(crate) name_: abs_str::String<A>,
    #[denco(rename = "informationUri")]
    pub(crate) information_uri_: abs_str::String<A>,
    #[denco(rename = "rules")]
    pub(crate) rules_: Vec<SarifRule_<A>, A>,
}

/// SARIF tool。
#[derive(Clone, Encode)]
pub(crate) struct SarifTool_<A: Allocator = Global> {
    #[denco(rename = "driver")]
    pub(crate) driver_: SarifDriver_<A>,
}

/// SARIF 属性集合。
#[derive(Clone, Encode)]
pub(crate) struct SarifProperties_<A: Allocator = Global> {
    #[denco(rename = "source")]
    pub(crate) source_: Option<abs_str::String<A>>,
    #[denco(rename = "target")]
    pub(crate) target_: Option<abs_str::String<A>>,
    #[denco(rename = "kind")]
    pub(crate) kind_: Option<abs_str::String<A>>,
}

/// SARIF 物理位置。
#[derive(Clone, Encode)]
pub(crate) struct SarifPhysicalLocation_<A: Allocator = Global> {
    #[denco(rename = "artifactLocation")]
    pub(crate) artifact_location_: SarifArtifactLocation_<A>,
    #[denco(rename = "region")]
    pub(crate) region_: SarifRegion_,
}

/// SARIF 文件位置。
#[derive(Clone, Encode)]
pub(crate) struct SarifArtifactLocation_<A: Allocator = Global> {
    #[denco(rename = "uri")]
    pub(crate) uri_: abs_str::String<A>,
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
pub(crate) struct SarifLocation_<A: Allocator = Global> {
    #[denco(rename = "physicalLocation")]
    pub(crate) physical_location_: SarifPhysicalLocation_<A>,
}

/// SARIF 结果。
#[derive(Clone, Encode)]
pub(crate) struct SarifResult_<A: Allocator = Global> {
    #[denco(rename = "ruleId")]
    pub(crate) rule_id_: abs_str::String<A>,
    #[denco(rename = "level")]
    pub(crate) level_: abs_str::String<A>,
    #[denco(rename = "message")]
    pub(crate) message_: SarifMessage_<A>,
    #[denco(rename = "properties")]
    pub(crate) properties_: SarifProperties_<A>,
    #[denco(rename = "locations")]
    pub(crate) locations_: Vec<SarifLocation_<A>, A>,
}

/// SARIF run。
#[derive(Clone, Encode)]
pub(crate) struct SarifRun_<A: Allocator = Global> {
    #[denco(rename = "tool")]
    pub(crate) tool_: SarifTool_<A>,
    #[denco(rename = "results")]
    pub(crate) results_: Vec<SarifResult_<A>, A>,
}

/// SARIF 2.1.0 顶层报告。
#[derive(Clone, Encode)]
pub(crate) struct SarifReport_<A: Allocator = Global> {
    #[denco(rename = "$schema")]
    pub(crate) schema_: abs_str::String<A>,
    #[denco(rename = "version")]
    pub(crate) version_: abs_str::String<A>,
    #[denco(rename = "runs")]
    pub(crate) runs_: Vec<SarifRun_<A>, A>,
}

/// 把契约违规转换为报告条目。
pub(crate) fn violation_item_<A: AllocatorClone>(
    violation_: &Violation_<A>,
) -> ViolationItem_<A> {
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
///
/// 编码缓冲使用 `json_denco` 的 `Vec<u8>` 汇聚边界（标准 `Global` 分配）；字节随后
/// 立即交给 `serde_json` pretty-print 或写文件，不进入泛型分析结果。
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
pub(crate) fn decode_json_<T, A>(
    bytes_: &[u8],
    option_repr_: OptionRepr,
    unknown_: UnknownPolicy,
    alloc_: A,
) -> Result<T, String>
where
    T: TrDecode<Alloc = A>,
    A: AllocatorClone,
{
    let config = json_config_(option_repr_, unknown_);
    let parser = T::decoder_with_ctx(DecodeCtx::value(config.message, alloc_));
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
///
/// `serde_json` 的 pretty-print 是文档化的标准 `String` 输出边界。
pub(crate) fn report_pretty_<A: AllocatorClone>(
    report_: &ArchitectureReport_<A>,
) -> Result<String, String> {
    let value = value_(report_, OptionRepr::Null)?;
    serde_json::to_string_pretty(&value)
        .map_err(|error| format!("格式化报告 JSON 失败：{error}"))
}

/// 把分析 section 编码为 `serde_json::Value`；仅用于测试检查。
#[cfg(test)]
pub(crate) fn sections_value_<A: AllocatorClone>(
    sections_: &AnalysisSections_<A>,
) -> Result<Value, String> {
    value_(sections_, OptionRepr::Null)
}

/// 把 SARIF 报告编码为 `serde_json::Value`；仅用于测试检查。
pub(crate) fn sarif_value_<A: AllocatorClone>(
    sarif_: &SarifReport_<A>,
) -> Result<Value, String> {
    value_(sarif_, OptionRepr::Null)
}

/// 把 SARIF 报告编码为 pretty JSON 文本。
///
/// `serde_json` 的 pretty-print 是文档化的标准 `String` 输出边界。
pub(crate) fn sarif_pretty_<A: AllocatorClone>(
    sarif_: &SarifReport_<A>,
) -> Result<String, String> {
    let value = sarif_value_(sarif_)?;
    serde_json::to_string_pretty(&value)
        .map_err(|error| format!("格式化 SARIF JSON 失败：{error}"))
}
