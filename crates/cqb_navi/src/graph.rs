//! cqb_graph 的类型节点模型与符号/关系投影。

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    collections::BTreeMap,
};

use abs_str::String as AbsString;
use cqb_core::indexing::{DeclKind, RelationKind};

/// 一个类型节点。
///
/// @ability analyze
/// @domain symbol
/// @layer analysis_layer
pub(super) struct TypeNode_<A: AllocatorClone = Global> {
    pub(super) full_path_: AbsString<A>,
    pub(super) name_: AbsString<A>,
    pub(super) kind_: DeclKind,
    pub(super) external_: bool,
    pub(super) file_: AbsString<A>,
    pub(super) public_: bool,
    pub(super) layer_: Option<AbsString<A>>,
    pub(super) domain_: Option<AbsString<A>>,
    pub(super) ability_: Option<AbsString<A>>,
    pub(super) abilities_: Vec<AbsString<A>, A>,
    pub(super) sector_ability_: Option<AbsString<A>>,
    pub(super) x_: f64,
    pub(super) y_: f64,
}

/// 一条聚合后的类型级有向边。
///
/// @ability analyze
/// @domain relation
/// @layer analysis_layer
pub(super) struct EdgeData_<A: AllocatorClone = Global> {
    pub(super) src_: usize,
    pub(super) dst_: usize,
    pub(super) kind_: RelationKind,
    pub(super) count_: u64,
    pub(super) sample_file_: AbsString<A>,
    pub(super) sample_line_: u32,
    pub(super) sample_column_: u32,
}

/// 关系抓取与投影统计。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub(super) struct GraphStats_<A: AllocatorClone = Global> {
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
    pub(super) source_skip_kinds_: BTreeMap<AbsString<A>, usize, A>,
    pub(super) target_skip_kinds_: BTreeMap<AbsString<A>, usize, A>,
    pub(super) layer_internal_: u64,
    pub(super) layer_cross_: u64,
    pub(super) layer_unknown_: u64,
    pub(super) domain_internal_: u64,
    pub(super) domain_cross_: u64,
    pub(super) domain_unknown_: u64,
}

impl<A: AllocatorClone> GraphStats_<A> {
    /// 使用给定 allocator 构造零值统计。
    pub(super) fn new_in_(alloc_: A) -> Self {
        Self {
            total_symbols_: 0usize,
            type_nodes_: 0usize,
            external_nodes_: 0usize,
            relations_fetched_: 0usize,
            edges_aggregated_: 0usize,
            skipped_unresolved_target_: 0usize,
            skipped_source_owner_: 0usize,
            skipped_target_owner_: 0usize,
            self_edges_: 0usize,
            components_: 0usize,
            isolated_nodes_: 0usize,
            max_depth_: 0usize,
            mapped_relations_: 0u64,
            source_skip_kinds_: BTreeMap::new_in(A::clone(&alloc_)),
            target_skip_kinds_: BTreeMap::new_in(alloc_),
            layer_internal_: 0u64,
            layer_cross_: 0u64,
            layer_unknown_: 0u64,
            domain_internal_: 0u64,
            domain_cross_: 0u64,
            domain_unknown_: 0u64,
        }
    }
}

impl Default for GraphStats_<Global> {
    fn default() -> Self {
        Self::new_in_(Global)
    }
}
