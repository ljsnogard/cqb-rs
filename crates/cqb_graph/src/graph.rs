//! cqb_graph 的类型节点模型与符号/关系投影。

use std::collections::BTreeMap;

use cqb_core::indexing::{DeclKind, RelationKind};

/// 一个类型节点。
///
/// @ability analyze
/// @domain symbol
/// @layer analysis_layer
pub(super) struct TypeNode_ {
    pub(super) full_path_: String,
    pub(super) name_: String,
    pub(super) kind_: DeclKind,
    pub(super) external_: bool,
    pub(super) file_: String,
    pub(super) public_: bool,
    pub(super) layer_: Option<String>,
    pub(super) domain_: Option<String>,
    pub(super) ability_: Option<String>,
    pub(super) abilities_: Vec<String>,
    pub(super) sector_ability_: Option<String>,
    pub(super) x_: f64,
    pub(super) y_: f64,
}

/// 一条聚合后的类型级有向边。
///
/// @ability analyze
/// @domain relation
/// @layer analysis_layer
pub(super) struct EdgeData_ {
    pub(super) src_: usize,
    pub(super) dst_: usize,
    pub(super) kind_: RelationKind,
    pub(super) count_: u64,
    pub(super) sample_file_: String,
    pub(super) sample_line_: u32,
    pub(super) sample_column_: u32,
}

/// 关系抓取与投影统计。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Default)]
pub(super) struct GraphStats_ {
    pub(super) total_symbols_: usize,
    pub(super) type_nodes_: usize,
    pub(super) external_nodes_: usize,
    pub(super) relations_fetched_: usize,
    pub(super) edges_aggregated_: usize,
    pub(super) skipped_unresolved_target_: usize,
    pub(super) skipped_source_owner_: usize,
    pub(super) skipped_target_owner_: usize,
    pub(super) self_edges_: usize,
    pub(super) components_: usize,
    pub(super) isolated_nodes_: usize,
    pub(super) max_depth_: usize,
    pub(super) mapped_relations_: u64,
    pub(super) source_skip_kinds_: BTreeMap<String, usize>,
    pub(super) target_skip_kinds_: BTreeMap<String, usize>,
    pub(super) layer_internal_: u64,
    pub(super) layer_cross_: u64,
    pub(super) layer_unknown_: u64,
    pub(super) domain_internal_: u64,
    pub(super) domain_cross_: u64,
    pub(super) domain_unknown_: u64,
}
