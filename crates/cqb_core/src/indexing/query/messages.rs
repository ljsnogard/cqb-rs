//! 查询请求与响应消息。

use alloc::{alloc::Global, vec::Vec};
use core::alloc::Allocator;

use denco_macro::{Decode, Encode};

use crate::{
    indexing::symbol::{
        RelationKind, RelationSnapshot, SymbolSnapshot,
    },
    wire_enum::impl_wire_string_enum_,
};

use super::expr::QuerySpec;

/// HTTP 查询请求。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct QueryRequest<A: Allocator = Global> {
    /// 文本查询表达式；与 `spec` 二者必须且只能提供一个。
    pub query: Option<abs_str::String<A>>,
    /// 类型化查询规格；与 `query` 二者必须且只能提供一个。
    pub spec: Option<QuerySpec<A>>,
    /// 覆盖文本查询的目标版本。
    pub revision: Option<abs_str::String<A>>,
    /// 覆盖最大返回数。
    pub limit: Option<u64>,
    /// 覆盖跳过数。
    pub offset: Option<u64>,
}

/// 关系方向。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum RelationDirection {
    /// 以给定符号为源。
    Outgoing,
    /// 以给定符号为目标。
    Incoming,
}

impl_wire_string_enum_!(RelationDirection, {
    Outgoing => "outgoing",
    Incoming => "incoming",
});

/// cidb 关系查询参数。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct RelationQuery<A: Allocator = Global> {
    /// 作为查询主体的符号名或全路径。
    pub symbol: abs_str::String<A>,
    /// 关系方向。
    pub direction: RelationDirection,
    /// 限定关系类型；为 `None` 时使用引用关系集合。
    pub kind: Option<RelationKind>,
    /// 目标版本。
    pub revision: Option<abs_str::String<A>>,
    /// 最多返回的结果数。
    pub limit: Option<u64>,
    /// 跳过的结果数。
    pub offset: Option<u64>,
}

/// 一条符号命中。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct SymbolHit<A: Allocator = Global> {
    /// 命中的符号。
    pub symbol: SymbolSnapshot<A>,
    /// 命中所在版本（提交号或 `v<编号>`）。
    pub revision: Option<abs_str::String<A>>,
}

/// 一条关系命中。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct RelationHit<A: Allocator = Global> {
    /// 关系边本身。
    pub relation: RelationSnapshot<A>,
    /// 关系源符号。
    pub source: SymbolSnapshot<A>,
    /// 关系目标符号；目标为外部路径或未解析时为 `None`。
    pub target: Option<SymbolSnapshot<A>>,
    /// 命中所在版本（提交号或 `v<编号>`）。
    pub revision: Option<abs_str::String<A>>,
}

/// 查询结果项。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
#[allow(clippy::large_enum_variant)]
pub enum QueryResult<A: Allocator = Global> {
    /// 符号结果。
    Symbol(SymbolHit<A>),
    /// 关系结果。
    Relation(RelationHit<A>),
}

/// 查询响应。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct QueryResponse<A: Allocator = Global> {
    /// 原始文本查询；类型化查询时为 `None`。
    pub query: Option<abs_str::String<A>>,
    /// 实际查询的版本。
    pub revision: Option<abs_str::String<A>>,
    /// 当前页结果。
    pub results: Vec<QueryResult<A>, A>,
    /// 满足条件的总结果数。
    pub total: u64,
}

