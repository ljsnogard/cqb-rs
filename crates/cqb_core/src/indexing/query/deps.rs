//! 依赖查询、历史查询与健康检查消息。

use alloc::{alloc::Global, vec::Vec};
use core::alloc::Allocator;

use denco_macro::{Decode, Encode};

use crate::{
    indexing::symbol::{
        CheckStatus, RelationKind, RelationResolution, SymbolSnapshot, VersionInfo,
    },
    wire_enum::impl_wire_string_enum_,
};

use super::messages::RelationDirection;

/// `/deps` 任意度数依赖查询的默认最大深度。
pub const DEPS_DEFAULT_MAX_DEPTH: u32 = 5u32;

/// `/deps` 任意度数依赖查询允许的最大深度上限。
pub const DEPS_MAX_DEPTH: u32 = 32u32;

/// `/deps` 任意度数依赖查询请求。
///
/// `direction` 缺省为 outgoing；`kinds` 缺省为 TypeContains、SignatureDepends、
/// TypeDepends；`max_depth` 缺省为 [`DEPS_DEFAULT_MAX_DEPTH`] 且不得超过
/// [`DEPS_MAX_DEPTH`]；`include_external` 缺省为 false。`include_external` 为 true 时
/// 额外允许遍历 ExternalDepends 边并返回外部 crate 终点，外部 crate 不继续展开。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct DepsRequest<A: Allocator = Global> {
    /// 起点符号名或全路径（类型或函数）。
    pub symbol: abs_str::String<A>,
    /// 遍历方向；`None` 表示 outgoing。
    pub direction: Option<RelationDirection>,
    /// 允许遍历的关系种类；`None` 或空列表表示默认语义依赖种类。
    pub kinds: Option<Vec<RelationKind, A>>,
    /// 最大深度；1 表示直接边，`None` 表示默认值。
    pub max_depth: Option<u32>,
    /// 是否包含并遍历外部 crate 终点的依赖边。
    pub include_external: Option<bool>,
    /// 目标版本（提交号或 `v<编号>`）。
    pub revision: Option<abs_str::String<A>>,
}

/// `/deps` 响应中的一条最短依赖路径。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct DepsEntry<A: Allocator = Global> {
    /// 终点符号（项目符号全路径或外部 crate 根名）。
    pub symbol: abs_str::String<A>,
    /// 最短度数：1 为直接边，2 为经过一条中间边。
    pub degree: u32,
    /// 从起点到终点的最短路径，包含起点与终点。
    pub path: Vec<abs_str::String<A>, A>,
    /// 路径最后一条边的关系种类。
    pub kind: RelationKind,
    /// 路径最后一条边的解析状态。
    pub resolution: RelationResolution,
}

/// `/deps` 任意度数依赖查询响应。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct DepsResponse<A: Allocator = Global> {
    /// 请求的起点符号。
    pub symbol: abs_str::String<A>,
    /// 实际遍历方向。
    pub direction: RelationDirection,
    /// 实际查询的版本。
    pub revision: Option<abs_str::String<A>>,
    /// 实际使用的最大深度。
    pub max_depth: u32,
    /// 实际是否包含外部 crate。
    pub include_external: bool,
    /// 依赖结果条目，按最短度数与符号稳定排序。
    pub entries: Vec<DepsEntry<A>, A>,
    /// 条目总数。
    pub total: u64,
}

/// 符号历史中的一个变化类别。
///
/// @ability search
/// @domain history
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum HistoryChange {
    /// 新增。
    Added,
    /// 删除。
    Removed,
    /// 内容更新。
    Updated,
    /// 位置移动。
    Moved,
    /// 改名或路径变化。
    Renamed,
    /// 无变化。
    Unchanged,
}

impl_wire_string_enum_!(HistoryChange, {
    Added => "added",
    Removed => "removed",
    Updated => "updated",
    Moved => "moved",
    Renamed => "renamed",
    Unchanged => "unchanged",
});

/// 符号历史中的一项。
///
/// @ability search
/// @domain history
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct SymbolHistoryEntry<A: Allocator = Global> {
    /// 版本信息。
    pub version: VersionInfo<A>,
    /// 该版本中的符号；删除时可为 `None`。
    pub symbol: Option<SymbolSnapshot<A>>,
    /// 相对上一版本的变化类别。
    pub change: HistoryChange,
}

/// HTTP 历史查询请求。
///
/// @ability search
/// @domain history
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct HistoryRequest<A: Allocator = Global> {
    /// 符号名或全路径。
    pub symbol: abs_str::String<A>,
    /// 只查询到该版本为止。
    pub revision: Option<abs_str::String<A>>,
}

/// HTTP 历史查询响应。
///
/// @ability search
/// @domain history
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct HistoryResponse<A: Allocator = Global> {
    /// 查询的符号。
    pub symbol: abs_str::String<A>,
    /// 查询截止版本。
    pub revision: Option<abs_str::String<A>>,
    /// 历史条目。
    pub entries: Vec<SymbolHistoryEntry<A>, A>,
    /// 条目总数。
    pub total: u64,
}

/// `/health` 的响应。
///
/// @ability indexing, search
/// @domain index
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct HealthResponse<A: Allocator = Global> {
    /// 是否已经索引过至少一个版本。
    pub indexed: bool,
    /// 当前版本。
    pub version: Option<VersionInfo<A>>,
    /// 当前版本的符号数。
    pub symbols: u64,
    /// 当前版本的关系数。
    pub relations: u64,
    /// 历史版本数。
    pub versions: u64,
    /// 当前版本的检查状态。
    pub check: CheckStatus,
}

