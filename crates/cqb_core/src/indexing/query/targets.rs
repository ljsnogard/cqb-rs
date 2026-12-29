//! 高价值目标分析的 wire 协议类型。
//!
//! `/targets` 的请求包含版本、公式名称、可覆盖的关系权重、候选符号种类、阈值
//! 覆盖与分页参数；响应回显实际生效的参数，并按四象限分组返回目标列表。

use alloc::{alloc::Global, collections::BTreeMap, vec::Vec};
use core::alloc::Allocator;

use denco_macro::{Decode, Encode};

use crate::{
    indexing::{model::DeclKind, query::messages::SymbolHit},
    wire_enum::impl_wire_string_enum_,
};

/// `/targets` 每类默认返回条数。
pub const TARGETS_DEFAULT_LIMIT: u64 = 100u64;

/// `/targets` 每类最多返回条数。
pub const TARGETS_MAX_LIMIT: u64 = 1000u64;

/// 分析作用域（配置视图）。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TargetScope {
    /// 生产视图：排除仅存在于 test 配置的符号与其发起的边。
    Production,
    /// 测试视图：候选为 test-only 符号，生产符号可作为依赖目标。
    Test,
    /// 全量视图：保留旧口径，测试与生产混合。
    All,
}

impl_wire_string_enum_!(TargetScope, {
    Production => "production",
    Test => "test",
    All => "all",
});

/// 参与共识排名的权重档位名称。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TargetProfile {
    /// 基础权重（可由请求 `weights` 覆盖）。
    Default,
    /// 强调类型包含/签名/类型依赖。
    Structural,
    /// 强调调用与使用关系。
    CallUsage,
    /// 强调语法包含/impl/依赖关系。
    Syntax,
    /// 对基础权重作确定性扰动。
    Perturbed,
}

impl_wire_string_enum_!(TargetProfile, {
    Default => "default",
    Structural => "structural",
    CallUsage => "call_usage",
    Syntax => "syntax",
    Perturbed => "perturbed",
});

/// 度数计算公式的名称。
///
/// 当前只提供 `weighted`（加权不同邻居数）；后续新增公式时在这里扩展。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TargetFormula {
    /// 加权求和：`Σ w_kind × 不同邻居数`。
    Weighted,
}

impl_wire_string_enum_!(TargetFormula, {
    Weighted => "weighted",
});

/// 阈值覆盖：未提供的字段由候选值分布的 p25/p75 自动给出。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Copy, Debug, Default, Decode, Encode)]
pub struct TargetThresholdOverrides {
    /// 扇入低阈值覆盖。
    pub fan_in_low: Option<f64>,
    /// 扇入高阈值覆盖。
    pub fan_in_high: Option<f64>,
    /// 扇出低阈值覆盖。
    pub fan_out_low: Option<f64>,
    /// 扇出高阈值覆盖。
    pub fan_out_high: Option<f64>,
}

/// 实际生效的判定阈值。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Copy, Debug, Decode, Encode, PartialEq)]
pub struct TargetThresholds {
    /// 扇入低阈值；`≤` 该值判为 Low。
    pub fan_in_low: f64,
    /// 扇入高阈值；`≥` 该值判为 High。
    pub fan_in_high: f64,
    /// 扇出低阈值；`≤` 该值判为 Low。
    pub fan_out_low: f64,
    /// 扇出高阈值；`≥` 该值判为 High。
    pub fan_out_high: f64,
}

/// `/targets` 请求。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TargetsRequest<A: Allocator = Global> {
    /// 目标版本（提交号或 `v<编号>`）；缺省为当前版本。
    pub revision: Option<abs_str::String<A>>,
    /// 分析作用域；缺省为 `production`。
    pub scope: Option<TargetScope>,
    /// 计算公式名称；缺省为 `weighted`。
    pub formula: Option<TargetFormula>,
    /// 共识排名使用的权重档位列表；缺省等价于 `["default"]`。
    pub profiles: Option<Vec<TargetProfile, A>>,
    /// 覆盖默认权重的关系种类名 -> 权重；未列出的关系使用默认值。
    pub weights: Option<BTreeMap<abs_str::String<A>, f64, Global>>,
    /// 候选符号种类；缺省为 function/struct/enum/union/trait/type_alias。
    pub kinds: Option<Vec<DeclKind, A>>,
    /// 阈值覆盖；缺省使用分位数。
    pub thresholds: Option<TargetThresholdOverrides>,
    /// 每类最多返回条数；默认 100，上限 1000。
    pub limit: Option<u64>,
    /// 每类跳过的条数；默认 0。
    pub offset: Option<u64>,
}

/// 目标四象限类别。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TargetCategory {
    /// 高扇入 + 低扇出：建模起点/基础锚点。
    HighInLowOut,
    /// 低扇入 + 高扇出：建模起点/入口编排。
    LowInHighOut,
    /// 高扇入 + 高扇出：优化目标（枢纽）。
    HighInHighOut,
    /// 低扇入 + 低扇出：优化目标（边缘/孤立）。
    LowInLowOut,
    /// 外部/测试入口边界：内部扇入不可观测，不作低扇入判断。
    ExternalSurface,
}

impl_wire_string_enum_!(TargetCategory, {
    HighInLowOut => "high_in_low_out",
    LowInHighOut => "low_in_high_out",
    HighInHighOut => "high_in_high_out",
    LowInLowOut => "low_in_low_out",
    ExternalSurface => "external_surface",
});

/// 一个权重档位下的条目度量与排名。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TargetProfileMeasure {
    /// 档位名称。
    pub profile: TargetProfile,
    /// 该档位下的分类；中段或未进入任何分组时为 `None`。
    pub category: Option<TargetCategory>,
    /// 该档位内同一分类中的名次（1 起）；未分组时为 `None`。
    pub rank: Option<u64>,
    /// 该档位下的扇入度；未进入任何分类时为 `None`。
    pub fan_in: Option<f64>,
    /// 该档位下的扇出度；未进入任何分类时为 `None`。
    pub fan_out: Option<f64>,
}

/// 一个目标条目：搜索结果 + 度数与分关系种类贡献。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TargetEntry<A: Allocator = Global> {
    /// 命中符号与版本，结构与 `/query` 的符号结果一致。
    pub hit: SymbolHit<A>,
    /// 加权扇入度。
    pub fan_in: f64,
    /// 加权扇出度。
    pub fan_out: f64,
    /// 扇入按关系种类的贡献；未产生贡献的关系省略。
    pub fan_in_by_kind: BTreeMap<abs_str::String<A>, f64, Global>,
    /// 扇出按关系种类的贡献；未产生贡献的关系省略。
    pub fan_out_by_kind: BTreeMap<abs_str::String<A>, f64, Global>,
    /// 平滑扇出比值：`(fan_out + 0.5) / (fan_in + fan_out + 1.0)`。
    pub instability: f64,
    /// 组内共识名次（1 起）；单档位时等于主档位名次。
    pub consensus_rank: u64,
    /// 各档位与主档位分类一致的比例。
    pub category_support: f64,
    /// 同分类档位中的排名中位数。
    pub rank_median: f64,
    /// 各档位的度量与排名；单档位分析时为空。
    pub profile_measures: Vec<TargetProfileMeasure, A>,
}

/// 一个类别的目标列表（当前页与分页前总数）。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TargetGroup<A: Allocator = Global> {
    /// 四象限类别。
    pub category: TargetCategory,
    /// 该类别分页前的目标总数。
    pub total: u64,
    /// 当前页目标条目。
    pub entries: Vec<TargetEntry<A>, A>,
}

/// 实际生效的分析参数。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TargetParamsEcho<A: Allocator = Global> {
    /// 实际使用的分析作用域。
    pub scope: TargetScope,
    /// 实际使用的计算公式名称。
    pub formula: TargetFormula,
    /// 实际参与共识的权重档位。
    pub profiles: Vec<TargetProfile, A>,
    /// 实际生效的权重（包含默认值）。
    pub weights: BTreeMap<abs_str::String<A>, f64, Global>,
    /// 实际使用的候选符号种类。
    pub kinds: Vec<DeclKind, A>,
    /// 实际生效的判定阈值。
    pub thresholds: TargetThresholds,
    /// 实际使用的每类返回条数。
    pub limit: u64,
    /// 实际使用的每类跳过条数。
    pub offset: u64,
}

/// 目标分析的统计信息。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Copy, Debug, Decode, Encode, Eq, PartialEq)]
pub struct TargetStats {
    /// 版本中的符号总数。
    pub symbols: u64,
    /// 候选符号数（按 kinds 过滤后）。
    pub candidates: u64,
    /// 归并后的内部已解析关系数。
    pub resolved_edges: u64,
    /// 归并后的外部 `ExternalDepends` 关系数。
    pub external_edges: u64,
}

/// `/targets` 响应。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TargetsResponse<A: Allocator = Global> {
    /// 实际查询的版本（回显请求）。
    pub revision: Option<abs_str::String<A>>,
    /// 分析算法版本。
    pub algorithm_version: abs_str::String<A>,
    /// 实际生效的分析参数。
    pub params: TargetParamsEcho<A>,
    /// 四个类别的目标列表，顺序固定为 high_in_low_out、low_in_high_out、
    /// high_in_high_out、low_in_low_out。
    pub groups: Vec<TargetGroup<A>, A>,
    /// 分析统计信息。
    pub stats: TargetStats,
}
