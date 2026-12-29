//! 扇入/扇出四象限目标分析。

use alloc::{alloc::Global, collections::BTreeMap, vec::Vec};
use core::{alloc::AllocatorClone, cmp::Ordering};
use std::{collections::HashMap, hash::RandomState};

use abs_str::String;
use cqb_core::indexing::{
    DeclKind, RelationKind, RelationResolution, RelationTarget, SymbolId, Visibility,
};

use crate::{
    degree::{DegreeFormula, DegreeItem, WeightedDegree},
    error::AnalyzeError,
    model::AnalysisGraph,
    scope::{TargetProfile, TargetScope, scope_active_, test_entry_, test_only_},
    weights::RelationWeights,
};

/// 目标分析的算法版本。
pub const TARGETS_ALGORITHM_VERSION: &str = "cqb-rs-analyze/targets/2";

/// 默认候选符号种类：类型与函数。
pub const DEFAULT_CANDIDATE_KINDS: [DeclKind; 6] = [
    DeclKind::Function,
    DeclKind::Struct,
    DeclKind::Enum,
    DeclKind::Union,
    DeclKind::Trait,
    DeclKind::TypeAlias,
];

/// 用给定 allocator 构造默认候选符号种类列表。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub fn default_candidate_kinds_in<A: AllocatorClone>(alloc: A) -> Vec<DeclKind, A> {
    let mut kinds = Vec::with_capacity_in(DEFAULT_CANDIDATE_KINDS.len(), alloc);
    kinds.extend(DEFAULT_CANDIDATE_KINDS);
    kinds
}

/// 阈值覆盖：未提供的字段由候选值分布的 p25/p75 自动给出。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Copy, Debug, Default, PartialEq)]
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
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Copy, Debug, PartialEq)]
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

impl TargetThresholds {
    /// 校验阈值均为有限非负数且 low 不大于 high。
    ///
    /// @ability analyze
    /// @domain analysis
    /// @layer analysis_layer
    pub fn validate(&self) -> Result<(), AnalyzeError> {
        for (name, value) in [
            ("fan_in_low", self.fan_in_low),
            ("fan_in_high", self.fan_in_high),
            ("fan_out_low", self.fan_out_low),
            ("fan_out_high", self.fan_out_high),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(AnalyzeError::InvalidThreshold { name, value });
            }
        }
        if self.fan_in_low > self.fan_in_high {
            return Err(AnalyzeError::ThresholdOrder { axis: "fan_in" });
        }
        if self.fan_out_low > self.fan_out_high {
            return Err(AnalyzeError::ThresholdOrder { axis: "fan_out" });
        }
        Ok(())
    }
}

/// 目标分析参数。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub struct TargetParams<F, A: AllocatorClone = Global> {
    /// 度数公式。
    pub formula: F,
    /// 候选输出符号种类。
    pub candidate_kinds: Vec<DeclKind, A>,
    /// 阈值覆盖；空覆盖时按候选值分布取 p25/p75。
    pub thresholds: TargetThresholdOverrides,
    /// 分析作用域（配置视图）。
    pub scope: TargetScope,
}

/// 目标四象限类别及外部/测试边界分组。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TargetCategory {
    /// 高扇入 + 低扇出。
    HighInLowOut,
    /// 低扇入 + 高扇出。
    LowInHighOut,
    /// 高扇入 + 高扇出。
    HighInHighOut,
    /// 低扇入 + 低扇出。
    LowInLowOut,
    /// 外部/测试入口边界：内部扇入不可观测。
    ExternalSurface,
}

/// 一个权重档位下的条目度量与排名。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug, PartialEq)]
pub struct TargetProfileMeasure {
    /// 档位名称。
    pub profile: TargetProfile,
    /// 该档位下的分类；中段或未进入分组时为 `None`。
    pub category: Option<TargetCategory>,
    /// 该档位内同一分类中的名次（1 起）；未分组时为 `None`。
    pub rank: Option<u64>,
    /// 该档位下的扇入度；未分组时为 `None`。
    pub fan_in: Option<f64>,
    /// 该档位下的扇出度；未分组时为 `None`。
    pub fan_out: Option<f64>,
}

/// 一个目标条目。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug)]
pub struct TargetEntry<A: AllocatorClone = Global> {
    /// 符号身份。
    pub symbol: SymbolId<A>,
    /// 精确可见性。
    pub visibility: Visibility<A>,
    /// 是否为测试入口。
    pub test_entry: bool,
    /// 加权扇入度。
    pub fan_in: f64,
    /// 加权扇出度。
    pub fan_out: f64,
    /// 平滑扇出比值：`(fan_out + 0.5) / (fan_in + fan_out + 1.0)`。
    pub instability: f64,
    /// 扇入按关系种类的贡献。
    pub fan_in_by_kind: BTreeMap<RelationKind, f64, A>,
    /// 扇出按关系种类的贡献。
    pub fan_out_by_kind: BTreeMap<RelationKind, f64, A>,
    /// 组内共识名次（1 起）；单档位时等于主档位名次。
    pub consensus_rank: u64,
    /// 各档位与主档位分类一致的比例。
    pub category_support: f64,
    /// 同分类档位中的排名中位数。
    pub rank_median: f64,
    /// 各档位的度量与排名；单档位分析时为空。
    pub profile_measures: Vec<TargetProfileMeasure, A>,
}

/// 一个类别的目标列表。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug)]
pub struct TargetGroup<A: AllocatorClone = Global> {
    /// 类别。
    pub category: TargetCategory,
    /// 已按类别规则排序的完整条目。
    pub entries: Vec<TargetEntry<A>, A>,
}

/// 目标分析的统计信息。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TargetStats {
    /// 所选作用域内的活动符号数。
    pub symbols: u64,
    /// 作用域内候选符号数。
    pub candidates: u64,
    /// 作用域内归并后的内部已解析关系数。
    pub resolved_edges: u64,
    /// 作用域内归并后的外部 `ExternalDepends` 关系数。
    pub external_edges: u64,
}

/// 目标分析报告。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug)]
pub struct TargetReport<A: AllocatorClone = Global> {
    /// 分析算法版本。
    pub algorithm_version: String<A>,
    /// 实际使用的公式名称。
    pub formula_name: String<A>,
    /// 分析作用域。
    pub scope: TargetScope,
    /// 实际生效的阈值。
    pub thresholds: TargetThresholds,
    /// 五个类别，顺序固定为 HighInLowOut、LowInHighOut、HighInHighOut、
    /// LowInLowOut、ExternalSurface。
    pub groups: Vec<TargetGroup<A>, A>,
    /// 分析统计信息。
    pub stats: TargetStats,
}

/// 单个档位在一张图中查到的证据。
#[derive(Clone, Copy)]
struct ProfileInfo_ {
    /// 分类。
    category_: TargetCategory,
    /// 分类内名次。
    rank_: u64,
    /// 扇入。
    fan_in_: f64,
    /// 扇出。
    fan_out_: f64,
}

/// 轴分类。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AxisClass_ {
    /// 低。
    Low,
    /// 高。
    High,
}

/// 对单个轴按阈值分类；中段返回 `None`。
fn classify_axis_(value: f64, low: f64, high: f64) -> Option<AxisClass_> {
    if value <= low {
        Some(AxisClass_::Low)
    } else if value >= high {
        Some(AxisClass_::High)
    } else {
        None
    }
}

/// 平滑扇出比值（Martin instability 的平滑版，避免零分母与小数值抖动）。
fn instability_(fan_in: f64, fan_out: f64) -> f64 {
    (fan_out + 0.5) / (fan_in + fan_out + 1.0)
}

/// 对已排序的值取分位数；空集合返回 0。
fn quantile_(values: &mut [f64], quantile: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_unstable_by(|left, right| left.total_cmp(right));
    let last = values.len() - 1usize;
    let index = ((last as f64) * quantile).floor() as usize;
    values[index]
}

/// 解析实际阈值并校验。
fn resolve_thresholds_(
    overrides: &TargetThresholdOverrides,
    fan_in_values: &mut [f64],
    fan_out_values: &mut [f64],
) -> Result<TargetThresholds, AnalyzeError> {
    let thresholds = TargetThresholds {
        fan_in_low: overrides
            .fan_in_low
            .unwrap_or_else(|| quantile_(fan_in_values, 0.25)),
        fan_in_high: overrides
            .fan_in_high
            .unwrap_or_else(|| quantile_(fan_in_values, 0.75)),
        fan_out_low: overrides
            .fan_out_low
            .unwrap_or_else(|| quantile_(fan_out_values, 0.25)),
        fan_out_high: overrides
            .fan_out_high
            .unwrap_or_else(|| quantile_(fan_out_values, 0.75)),
    };
    thresholds.validate()?;
    Ok(thresholds)
}

/// 按类别规则比较两个条目的主排序键；平滑比值作为解释性 tie-breaker。
fn compare_entries_<A: AllocatorClone>(
    category: TargetCategory,
    left: &TargetEntry<A>,
    right: &TargetEntry<A>,
    left_path: &str,
    right_path: &str,
) -> Ordering {
    let path_order = || {
        left_path
            .cmp(right_path)
            .then_with(|| compare_symbol_ids_(&left.symbol, &right.symbol))
    };
    match category {
        TargetCategory::HighInLowOut => left
            .fan_in
            .total_cmp(&right.fan_in)
            .reverse()
            .then_with(|| left.fan_out.total_cmp(&right.fan_out))
            .then_with(|| left.instability.total_cmp(&right.instability))
            .then_with(path_order),
        TargetCategory::LowInHighOut => left
            .fan_out
            .total_cmp(&right.fan_out)
            .reverse()
            .then_with(|| left.fan_in.total_cmp(&right.fan_in))
            .then_with(|| left.instability.total_cmp(&right.instability).reverse())
            .then_with(path_order),
        TargetCategory::HighInHighOut => (left.fan_in * left.fan_out)
            .total_cmp(&(right.fan_in * right.fan_out))
            .reverse()
            .then_with(|| left.fan_in.total_cmp(&right.fan_in).reverse())
            .then_with(|| left.fan_out.total_cmp(&right.fan_out).reverse())
            .then_with(path_order),
        TargetCategory::LowInLowOut => (left.fan_in + left.fan_out)
            .total_cmp(&(right.fan_in + right.fan_out))
            .then_with(|| left.fan_in.total_cmp(&right.fan_in))
            .then_with(|| left.fan_out.total_cmp(&right.fan_out))
            .then_with(|| left.instability.total_cmp(&right.instability))
            .then_with(path_order),
        TargetCategory::ExternalSurface => left
            .fan_in
            .total_cmp(&right.fan_in)
            .reverse()
            .then_with(|| left.fan_out.total_cmp(&right.fan_out).reverse())
            .then_with(path_order),
    }
}

/// 比较符号身份，作为排序的最终稳定 tie-breaker。
fn compare_symbol_ids_<A: AllocatorClone>(left: &SymbolId<A>, right: &SymbolId<A>) -> Ordering {
    left.file
        .as_str()
        .cmp(right.file.as_str())
        .then_with(|| left.kind.cmp(&right.kind))
        .then_with(|| left.path.iter().cmp(right.path.iter()))
}

/// 排序一个类别的条目并转换为分组。
fn finish_group_<A: AllocatorClone>(
    mut pairs: Vec<(usize, TargetEntry<A>), A>,
    category: TargetCategory,
    graph: &AnalysisGraph<A>,
    alloc: &A,
) -> TargetGroup<A> {
    pairs.sort_unstable_by(|(left_index, left), (right_index, right)| {
        let left_path = &graph.symbols_[*left_index].full_path;
        let right_path = &graph.symbols_[*right_index].full_path;
        compare_entries_(
            category,
            left,
            right,
            left_path.as_str(),
            right_path.as_str(),
        )
    });
    let mut entries = Vec::with_capacity_in(pairs.len(), A::clone(alloc));
    for (order, (_, mut entry)) in pairs.into_iter().enumerate() {
        entry.consensus_rank = (order + 1usize) as u64;
        entry.category_support = 1.0f64;
        entry.rank_median = (order + 1usize) as f64;
        entries.push(entry);
    }
    TargetGroup { category, entries }
}

/// 计算扇入/扇出并按四象限分类（含 external_surface 边界分组）。
///
/// 对每个候选符号分别计算扇出与扇入：每个方向创建公式的累加器，逐条传入
/// 邻接项（每次 `add` 更新一次状态），最后 `finish` 得到度数与分关系种类贡献。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub fn analyze_targets<F, A>(
    graph: &AnalysisGraph<A>,
    params: &TargetParams<F, A>,
    alloc: A,
) -> Result<TargetReport<A>, AnalyzeError>
where
    F: DegreeFormula<A>,
    A: AllocatorClone,
{
    let mut active_flags = Vec::with_capacity_in(graph.symbols_.len(), A::clone(&alloc));
    let mut active_symbols = 0u64;
    for symbol in &graph.symbols_ {
        let active = scope_active_(symbol, params.scope);
        if active {
            active_symbols += 1u64;
        }
        active_flags.push(active);
    }

    let mut computed: Vec<(usize, TargetEntry<A>), A> = Vec::new_in(A::clone(&alloc));
    let mut candidates = 0u64;
    for (index, symbol) in graph.symbols_.iter().enumerate() {
        if !active_flags[index] || !params.candidate_kinds.contains(&symbol.kind) {
            continue;
        }
        if params.scope == TargetScope::Test && !test_only_(symbol) {
            continue;
        }
        candidates += 1u64;

        let mut in_accumulator = F::Accumulator::default();
        for edge_index in &graph.incoming_[index] {
            let edge = &graph.edges_[*edge_index];
            if edge.resolution != RelationResolution::Resolved {
                continue;
            }
            if edge.source.eq_id(&symbol.id) {
                continue;
            }
            let Some(source_index) = graph.index_of_(&edge.source) else {
                continue;
            };
            if !active_flags[source_index] {
                continue;
            }
            let item = DegreeItem {
                kind: edge.kind,
                occurrences: edge.occurrences,
                external: false,
            };
            params.formula.add(&mut in_accumulator, &item);
        }
        let in_value = params.formula.finish(in_accumulator, &alloc);

        let mut out_accumulator = F::Accumulator::default();
        for edge_index in &graph.outgoing_[index] {
            let edge = &graph.edges_[*edge_index];
            let external = match (&edge.resolution, &edge.target) {
                (RelationResolution::Resolved, RelationTarget::Symbol(target)) => {
                    if target.eq_id(&symbol.id) {
                        continue;
                    }
                    let Some(target_index) = graph.index_of_(target) else {
                        continue;
                    };
                    if !active_flags[target_index] {
                        continue;
                    }
                    false
                }
                (RelationResolution::External, RelationTarget::External(_))
                    if edge.kind == RelationKind::ExternalDepends =>
                {
                    true
                }
                _ => continue,
            };
            let item = DegreeItem {
                kind: edge.kind,
                occurrences: edge.occurrences,
                external,
            };
            params.formula.add(&mut out_accumulator, &item);
        }
        let out_value = params.formula.finish(out_accumulator, &alloc);
        let fan_in = in_value.value;
        let fan_out = out_value.value;

        computed.push((
            index,
            TargetEntry {
                symbol: symbol.id.clone(),
                visibility: symbol.visibility.clone(),
                test_entry: test_entry_(symbol),
                fan_in,
                fan_out,
                instability: instability_(fan_in, fan_out),
                fan_in_by_kind: in_value.by_kind,
                fan_out_by_kind: out_value.by_kind,
                consensus_rank: 0u64,
                category_support: 0.0f64,
                rank_median: 0.0f64,
                profile_measures: Vec::new_in(A::clone(&alloc)),
            },
        ));
    }

    let mut fan_in_values = Vec::with_capacity_in(computed.len(), A::clone(&alloc));
    let mut fan_out_values = Vec::with_capacity_in(computed.len(), A::clone(&alloc));
    for (_, entry) in &computed {
        fan_in_values.push(entry.fan_in);
        fan_out_values.push(entry.fan_out);
    }
    let thresholds =
        resolve_thresholds_(&params.thresholds, &mut fan_in_values, &mut fan_out_values)?;

    let mut high_in_low_out = Vec::new_in(A::clone(&alloc));
    let mut low_in_high_out = Vec::new_in(A::clone(&alloc));
    let mut high_in_high_out = Vec::new_in(A::clone(&alloc));
    let mut low_in_low_out = Vec::new_in(A::clone(&alloc));
    let mut external_surface = Vec::new_in(A::clone(&alloc));
    for (index, entry) in computed {
        let fan_in_uncertain =
            entry.fan_in < thresholds.fan_in_high || entry.fan_in <= thresholds.fan_in_low;
        let public_boundary = params.scope != TargetScope::Test
            && matches!(&entry.visibility, Visibility::Public)
            && fan_in_uncertain;
        let test_boundary =
            params.scope != TargetScope::Production && entry.test_entry && fan_in_uncertain;
        if public_boundary || test_boundary {
            external_surface.push((index, entry));
            continue;
        }
        let in_class = classify_axis_(entry.fan_in, thresholds.fan_in_low, thresholds.fan_in_high);
        let out_class = classify_axis_(
            entry.fan_out,
            thresholds.fan_out_low,
            thresholds.fan_out_high,
        );
        match (in_class, out_class) {
            (Some(AxisClass_::High), Some(AxisClass_::Low)) => {
                high_in_low_out.push((index, entry));
            }
            (Some(AxisClass_::Low), Some(AxisClass_::High)) => {
                low_in_high_out.push((index, entry));
            }
            (Some(AxisClass_::High), Some(AxisClass_::High)) => {
                high_in_high_out.push((index, entry));
            }
            (Some(AxisClass_::Low), Some(AxisClass_::Low)) => {
                low_in_low_out.push((index, entry));
            }
            _ => {}
        }
    }

    let mut groups = Vec::with_capacity_in(5usize, A::clone(&alloc));
    groups.push(finish_group_(
        high_in_low_out,
        TargetCategory::HighInLowOut,
        graph,
        &alloc,
    ));
    groups.push(finish_group_(
        low_in_high_out,
        TargetCategory::LowInHighOut,
        graph,
        &alloc,
    ));
    groups.push(finish_group_(
        high_in_high_out,
        TargetCategory::HighInHighOut,
        graph,
        &alloc,
    ));
    groups.push(finish_group_(
        low_in_low_out,
        TargetCategory::LowInLowOut,
        graph,
        &alloc,
    ));
    groups.push(finish_group_(
        external_surface,
        TargetCategory::ExternalSurface,
        graph,
        &alloc,
    ));

    let mut resolved_edges = 0u64;
    let mut external_edges = 0u64;
    for edge in &graph.edges_ {
        let Some(source_index) = graph.index_of_(&edge.source) else {
            continue;
        };
        if !active_flags[source_index] {
            continue;
        }
        match edge.resolution {
            RelationResolution::Resolved => {
                if let RelationTarget::Symbol(target) = &edge.target
                    && let Some(target_index) = graph.index_of_(target)
                    && active_flags[target_index]
                {
                    resolved_edges += 1u64;
                }
            }
            RelationResolution::External if edge.kind == RelationKind::ExternalDepends => {
                external_edges += 1u64;
            }
            _ => {}
        }
    }

    Ok(TargetReport {
        algorithm_version: String::from_str_in(TARGETS_ALGORITHM_VERSION, A::clone(&alloc)),
        formula_name: String::from_str_in(params.formula.name(), A::clone(&alloc)),
        scope: params.scope,
        thresholds,
        groups,
        stats: TargetStats {
            symbols: active_symbols,
            candidates,
            resolved_edges,
            external_edges,
        },
    })
}

/// 返回档位相对基础权重的扰动系数。
fn perturb_factor_(kind: RelationKind) -> f64 {
    match kind {
        RelationKind::Contains => 0.75,
        RelationKind::Impl => 1.25,
        RelationKind::Uses => 0.75,
        RelationKind::Calls => 1.25,
        RelationKind::TypeRef => 0.75,
        RelationKind::Depends => 1.25,
        RelationKind::TypeContains => 0.75,
        RelationKind::SignatureDepends => 1.25,
        RelationKind::TypeDepends => 0.75,
        RelationKind::ExternalDepends => 1.25,
    }
}

/// 返回固定权重档位的覆盖表。
fn profile_overrides_(profile: TargetProfile) -> &'static [(RelationKind, f64)] {
    match profile {
        TargetProfile::Structural => &[
            (RelationKind::Contains, 0.0),
            (RelationKind::Impl, 2.0),
            (RelationKind::Uses, 0.5),
            (RelationKind::Calls, 0.5),
            (RelationKind::TypeRef, 1.5),
            (RelationKind::Depends, 0.5),
            (RelationKind::TypeContains, 6.0),
            (RelationKind::SignatureDepends, 5.0),
            (RelationKind::TypeDepends, 4.0),
            (RelationKind::ExternalDepends, 0.0),
        ],
        TargetProfile::CallUsage => &[
            (RelationKind::Contains, 0.0),
            (RelationKind::Impl, 1.0),
            (RelationKind::Uses, 1.5),
            (RelationKind::Calls, 4.0),
            (RelationKind::TypeRef, 1.5),
            (RelationKind::Depends, 0.5),
            (RelationKind::TypeContains, 1.0),
            (RelationKind::SignatureDepends, 1.0),
            (RelationKind::TypeDepends, 1.0),
            (RelationKind::ExternalDepends, 0.0),
        ],
        TargetProfile::Syntax => &[
            (RelationKind::Contains, 1.0),
            (RelationKind::Impl, 2.5),
            (RelationKind::Uses, 0.75),
            (RelationKind::Calls, 0.75),
            (RelationKind::TypeRef, 0.75),
            (RelationKind::Depends, 1.0),
            (RelationKind::TypeContains, 1.0),
            (RelationKind::SignatureDepends, 1.0),
            (RelationKind::TypeDepends, 1.0),
            (RelationKind::ExternalDepends, 0.0),
        ],
        TargetProfile::Default | TargetProfile::Perturbed => &[],
    }
}

/// 为档位构造权重。
fn weights_for_profile_<A: AllocatorClone>(
    profile: TargetProfile,
    base: &RelationWeights<A>,
    alloc: A,
) -> Result<RelationWeights<A>, AnalyzeError> {
    match profile {
        TargetProfile::Default => Ok(base.clone()),
        TargetProfile::Perturbed => {
            let mut out = RelationWeights::defaults_in(A::clone(&alloc));
            for (kind, weight) in base.iter() {
                out.set(kind, weight * perturb_factor_(kind))?;
            }
            Ok(out)
        }
        TargetProfile::Structural | TargetProfile::CallUsage | TargetProfile::Syntax => {
            let mut out = RelationWeights::defaults_in(alloc);
            for (kind, weight) in profile_overrides_(profile) {
                out.set(*kind, *weight)?;
            }
            Ok(out)
        }
    }
}

/// 计算多权重档位共识报告。
///
/// 以 `profiles[0]` 为主档位决定分组与展示指标；其余档位提供每档位分类/排名证据、
/// 分类支持率与排名中位数，并按这些共识字段重排组内条目。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub fn analyze_targets_consensus<A: AllocatorClone>(
    graph: &AnalysisGraph<A>,
    base_params: &TargetParams<WeightedDegree<A>, A>,
    profiles: &[TargetProfile],
    alloc: A,
) -> Result<TargetReport<A>, AnalyzeError> {
    if profiles.is_empty() {
        return Err(AnalyzeError::EmptyProfiles);
    }
    let mut reports: Vec<TargetReport<A>, A> =
        Vec::with_capacity_in(profiles.len(), A::clone(&alloc));
    for profile in profiles {
        let weights =
            weights_for_profile_(*profile, base_params.formula.weights(), A::clone(&alloc))?;
        let params = TargetParams {
            formula: WeightedDegree::new(weights),
            candidate_kinds: base_params.candidate_kinds.clone(),
            thresholds: base_params.thresholds,
            scope: base_params.scope,
        };
        reports.push(analyze_targets(graph, &params, A::clone(&alloc))?);
    }
    let mut maps: Vec<HashMap<SymbolId<A>, ProfileInfo_, RandomState, A>, A> =
        Vec::with_capacity_in(reports.len(), A::clone(&alloc));
    for report in &reports {
        let mut map: HashMap<SymbolId<A>, ProfileInfo_, RandomState, A> =
            HashMap::with_hasher_in(Default::default(), A::clone(&alloc));
        for group in &report.groups {
            for (index, entry) in group.entries.iter().enumerate() {
                map.insert(
                    entry.symbol.clone(),
                    ProfileInfo_ {
                        category_: group.category,
                        rank_: (index + 1usize) as u64,
                        fan_in_: entry.fan_in,
                        fan_out_: entry.fan_out,
                    },
                );
            }
        }
        maps.push(map);
    }
    let mut primary = reports.remove(0usize);
    for group in &mut primary.groups {
        for entry in &mut group.entries {
            let mut measures = Vec::with_capacity_in(profiles.len(), A::clone(&alloc));
            let mut support_count = 0usize;
            let mut ranks: std::vec::Vec<u64> = std::vec::Vec::new();
            for (profile, map) in profiles.iter().zip(maps.iter()) {
                if let Some(info) = map.get(&entry.symbol) {
                    if info.category_ == group.category {
                        support_count += 1usize;
                        ranks.push(info.rank_);
                    }
                    measures.push(TargetProfileMeasure {
                        profile: *profile,
                        category: Some(info.category_),
                        rank: Some(info.rank_),
                        fan_in: Some(info.fan_in_),
                        fan_out: Some(info.fan_out_),
                    });
                } else {
                    measures.push(TargetProfileMeasure {
                        profile: *profile,
                        category: None,
                        rank: None,
                        fan_in: None,
                        fan_out: None,
                    });
                }
            }
            entry.profile_measures = measures;
            entry.category_support = support_count as f64 / profiles.len() as f64;
            ranks.sort_unstable();
            entry.rank_median = if ranks.is_empty() {
                0.0f64
            } else if ranks.len() % 2usize == 1usize {
                ranks[ranks.len() / 2usize] as f64
            } else {
                (ranks[ranks.len() / 2usize - 1usize] + ranks[ranks.len() / 2usize]) as f64 / 2.0f64
            };
        }
        group.entries.sort_unstable_by(|left, right| {
            right
                .category_support
                .total_cmp(&left.category_support)
                .then_with(|| left.rank_median.total_cmp(&right.rank_median))
                .then_with(|| left.consensus_rank.cmp(&right.consensus_rank))
        });
        for (index, entry) in group.entries.iter_mut().enumerate() {
            entry.consensus_rank = (index + 1usize) as u64;
        }
    }
    Ok(primary)
}

#[cfg(test)]
mod tests_ {
    use std::alloc::Global;

    use abs_str::String as AbsString;
    use bumplist_alloc::{BigPage, BumpListAlloc, PageSize};
    use cqb_core::indexing::{
        CfgCondition, RelationResolution, RelationSnapshot, RelationTarget, SourcePos, SourceSpan,
        SymbolId, SymbolSnapshot, TextRange, Visibility,
    };

    use super::*;
    use crate::{
        degree::{DegreeFormula, DegreeItem, DegreeValue, WeightedDegree},
        error::AnalyzeError,
        scope::{TargetProfile, TargetScope},
        weights::RelationWeights,
    };

    /// 构造测试用源码位置。
    fn span_in_<A: AllocatorClone>(alloc: &A) -> SourceSpan<A> {
        SourceSpan {
            file: AbsString::from_str_in("src/lib.rs", A::clone(alloc)),
            range: TextRange {
                start: 0u64,
                end: 10u64,
            },
            start: SourcePos {
                line: 1u32,
                column: 1u32,
            },
            end: SourcePos {
                line: 1u32,
                column: 10u32,
            },
        }
    }

    /// 构造测试用符号快照。
    fn symbol_in_<A: AllocatorClone>(alloc: &A, kind: DeclKind, name: &str) -> SymbolSnapshot<A> {
        let mut path = Vec::new_in(A::clone(alloc));
        path.push(AbsString::from_str_in(name, A::clone(alloc)));
        SymbolSnapshot {
            id: SymbolId {
                file: AbsString::from_str_in("src/lib.rs", A::clone(alloc)),
                kind,
                path,
            },
            name: AbsString::from_str_in(name, A::clone(alloc)),
            full_path: AbsString::from_str_in(&format!("demo::{name}"), A::clone(alloc)),
            crate_name: Some(AbsString::from_str_in("demo", A::clone(alloc))),
            module_path: Vec::new_in(A::clone(alloc)),
            cfg: None,
            visibility: Visibility::Private,
            signature: AbsString::from_str_in(&format!("pub {name}"), A::clone(alloc)),
            doc: AbsString::from_str_in("", A::clone(alloc)),
            span: span_in_(alloc),
            tags: Vec::new_in(A::clone(alloc)),
            fingerprint: 1u64,
        }
    }

    /// 为符号设置测试 cfg 条件。
    fn cfg_symbol_in_<A: AllocatorClone>(
        mut symbol: SymbolSnapshot<A>,
        alloc: &A,
        conditions: &[&str],
        test_entry: bool,
    ) -> SymbolSnapshot<A> {
        let mut list = Vec::new_in(A::clone(alloc));
        for condition in conditions {
            list.push(AbsString::from_str_in(condition, A::clone(alloc)));
        }
        symbol.cfg = Some(CfgCondition {
            conditions: list,
            test_entry,
        });
        symbol
    }

    /// 构造测试用内部关系。
    fn relation_in_<A: AllocatorClone>(
        alloc: &A,
        source: &SymbolId<A>,
        target: &SymbolId<A>,
        kind: RelationKind,
        resolution: RelationResolution,
    ) -> RelationSnapshot<A> {
        RelationSnapshot {
            source: source.clone(),
            target: RelationTarget::Symbol(target.clone()),
            kind,
            resolution,
            span: span_in_(alloc),
        }
    }

    /// 构造测试用外部关系。
    fn external_relation_in_<A: AllocatorClone>(
        alloc: &A,
        source: &SymbolId<A>,
        external: &str,
        kind: RelationKind,
        resolution: RelationResolution,
    ) -> RelationSnapshot<A> {
        RelationSnapshot {
            source: source.clone(),
            target: RelationTarget::External(AbsString::from_str_in(external, A::clone(alloc))),
            kind,
            resolution,
            span: span_in_(alloc),
        }
    }

    /// 构造覆盖四类度量的固定图：A 类型含 B、f 调用 g 且签名依赖 A。
    fn fixture_degrees_<A: AllocatorClone>(
        alloc: &A,
    ) -> (Vec<SymbolSnapshot<A>, A>, Vec<RelationSnapshot<A>, A>) {
        let symbol_a = symbol_in_(alloc, DeclKind::Struct, "A");
        let symbol_b = symbol_in_(alloc, DeclKind::Struct, "B");
        let symbol_f = symbol_in_(alloc, DeclKind::Function, "f");
        let symbol_g = symbol_in_(alloc, DeclKind::Function, "g");
        let mut symbols = Vec::new_in(A::clone(alloc));
        symbols.push(symbol_a.clone());
        symbols.push(symbol_b.clone());
        symbols.push(symbol_f.clone());
        symbols.push(symbol_g.clone());
        let mut relations = Vec::new_in(A::clone(alloc));
        relations.push(relation_in_(
            alloc,
            &symbol_a.id,
            &symbol_b.id,
            RelationKind::TypeContains,
            RelationResolution::Resolved,
        ));
        relations.push(relation_in_(
            alloc,
            &symbol_a.id,
            &symbol_b.id,
            RelationKind::TypeRef,
            RelationResolution::Resolved,
        ));
        relations.push(relation_in_(
            alloc,
            &symbol_f.id,
            &symbol_g.id,
            RelationKind::Calls,
            RelationResolution::Resolved,
        ));
        relations.push(relation_in_(
            alloc,
            &symbol_f.id,
            &symbol_a.id,
            RelationKind::SignatureDepends,
            RelationResolution::Resolved,
        ));
        relations.push(relation_in_(
            alloc,
            &symbol_f.id,
            &symbol_a.id,
            RelationKind::TypeRef,
            RelationResolution::Resolved,
        ));
        (symbols, relations)
    }

    /// 构造只含 Calls 的图：A→B/C/D、B→C/D、C→D。
    fn fixture_calls_<A: AllocatorClone>(
        alloc: &A,
    ) -> (Vec<SymbolSnapshot<A>, A>, Vec<RelationSnapshot<A>, A>) {
        let names = ["A", "B", "C", "D", "E"];
        let mut symbols = Vec::new_in(A::clone(alloc));
        let mut ids = Vec::new_in(A::clone(alloc));
        for name in names {
            let symbol = symbol_in_(alloc, DeclKind::Function, name);
            ids.push(symbol.id.clone());
            symbols.push(symbol);
        }
        let mut relations = Vec::new_in(A::clone(alloc));
        for (source, target) in [(0usize, 1usize), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] {
            relations.push(relation_in_(
                alloc,
                &ids[source],
                &ids[target],
                RelationKind::Calls,
                RelationResolution::Resolved,
            ));
        }
        (symbols, relations)
    }

    /// 按完整路径名查找条目。
    fn find_entry_<'a, A: AllocatorClone>(
        report: &'a TargetReport<A>,
        name: &str,
    ) -> Option<(TargetCategory, &'a TargetEntry<A>)> {
        for group in &report.groups {
            for entry in &group.entries {
                if entry
                    .symbol
                    .path
                    .last()
                    .is_some_and(|part| part.as_str() == name)
                {
                    return Some((group.category, entry));
                }
            }
        }
        None
    }

    /// 构造阈值 low=high=0 的二元切分参数。
    fn binary_params_<A: AllocatorClone>(alloc: A) -> TargetParams<WeightedDegree<A>, A> {
        TargetParams {
            formula: WeightedDegree::new(RelationWeights::defaults_in(A::clone(&alloc))),
            candidate_kinds: default_candidate_kinds_in(A::clone(&alloc)),
            thresholds: TargetThresholdOverrides {
                fan_in_low: Some(0.0),
                fan_in_high: Some(0.0),
                fan_out_low: Some(0.0),
                fan_out_high: Some(0.0),
            },
            scope: TargetScope::Production,
        }
    }

    /// 把报告转换为可比较的稳定摘要。
    fn signature_<A: AllocatorClone>(
        report: &TargetReport<A>,
    ) -> std::vec::Vec<(u8, bool, u64, u64, usize)> {
        let mut out = std::vec::Vec::new();
        for group in &report.groups {
            let category = match group.category {
                TargetCategory::HighInLowOut => 0u8,
                TargetCategory::LowInHighOut => 1u8,
                TargetCategory::HighInHighOut => 2u8,
                TargetCategory::LowInLowOut => 3u8,
                TargetCategory::ExternalSurface => 4u8,
            };
            for entry in &group.entries {
                out.push((
                    category,
                    entry
                        .symbol
                        .path
                        .last()
                        .is_some_and(|part| part.as_str() == "A"),
                    entry.fan_in.to_bits(),
                    entry.fan_out.to_bits(),
                    entry.fan_in_by_kind.len(),
                ));
            }
        }
        out
    }

    /// 测试目标：默认加权公式按关系种类分别计数并累加，四象限分类与分种类贡献
    /// 与手算结果一致。
    /// Test goal: the default weighted formula counts each relation kind separately and
    /// accumulates the weighted sum, and the four-quadrant classification and per-kind
    /// breakdown match the hand calculation.
    ///
    /// - 手段：构造类型 A/B 与函数 f/g 的固定图（A 含 B、f 调用 g 且签名依赖 A），
    ///   阈值设为 0/0 使所有非零项进入列表，调用 `analyze_targets`。
    /// - 判定：A 为双高（扇入 4.5、扇出 5），B 为高扇入低扇出，f 为低扇入高扇出，
    ///   g 为高扇入低扇出；分关系种类贡献与统计数均与手算一致。
    /// - Method: build a fixed graph with types A/B and functions f/g (A contains B, f calls
    ///   g and its signature depends on A), set thresholds 0/0 so every non-zero value is
    ///   listed, and call `analyze_targets`.
    /// - Verdict: A is double-high (fan-in 4.5, fan-out 5), B is high-in/low-out, f is
    ///   low-in/high-out and g is high-in/low-out; per-kind contributions and stats match
    ///   the hand calculation.
    #[test]
    fn weighted_degrees_match_manual() {
        let (symbols, relations) = fixture_degrees_(&Global);
        let graph = AnalysisGraph::from_snapshot(&symbols, &relations, Global);
        let params = binary_params_(Global);
        let report = analyze_targets(&graph, &params, Global).expect("分析应成功");
        assert_eq!(report.formula_name.as_str(), "weighted");
        assert_eq!(report.stats.symbols, 4u64);
        assert_eq!(report.stats.candidates, 4u64);
        assert_eq!(report.stats.resolved_edges, 5u64);
        assert_eq!(report.stats.external_edges, 0u64);

        let (category, entry) = find_entry_(&report, "A").expect("A 应进入列表");
        assert_eq!(category, TargetCategory::HighInHighOut);
        assert_eq!(entry.fan_in, 4.5);
        assert_eq!(entry.fan_out, 5.0);
        assert_eq!(
            entry.fan_in_by_kind.get(&RelationKind::SignatureDepends),
            Some(&3.5)
        );
        assert_eq!(entry.fan_in_by_kind.get(&RelationKind::TypeRef), Some(&1.0));
        assert_eq!(
            entry.fan_out_by_kind.get(&RelationKind::TypeContains),
            Some(&4.0)
        );
        assert_eq!(
            entry.fan_out_by_kind.get(&RelationKind::TypeRef),
            Some(&1.0)
        );

        let (category, entry) = find_entry_(&report, "B").expect("B 应进入列表");
        assert_eq!(category, TargetCategory::HighInLowOut);
        assert_eq!(entry.fan_in, 5.0);
        assert_eq!(entry.fan_out, 0.0);

        let (category, entry) = find_entry_(&report, "f").expect("f 应进入列表");
        assert_eq!(category, TargetCategory::LowInHighOut);
        assert_eq!(entry.fan_in, 0.0);
        assert_eq!(entry.fan_out, 6.5);
        assert_eq!(entry.fan_out_by_kind.get(&RelationKind::Calls), Some(&2.0));

        let (category, entry) = find_entry_(&report, "g").expect("g 应进入列表");
        assert_eq!(category, TargetCategory::HighInLowOut);
        assert_eq!(entry.fan_in, 2.0);
        assert_eq!(entry.fan_out, 0.0);
    }

    /// 测试目标：未指定阈值时使用候选值的 p25/p75，中段符号不进入任何列表。
    /// Test goal: when thresholds are omitted the candidate value distribution uses
    /// p25/p75, and mid-range symbols are excluded from every list.
    ///
    /// - 手段：构造只有 Calls 的图（扇出为 6/4/2/0/0，扇入为 0/2/4/6/0），使用默认
    ///   阈值调用 `analyze_targets`。
    /// - 判定：扇入/扇出 low 均为 0、high 均为 4；A 进入低扇入高扇出、D 进入高扇入
    ///   低扇出、E 进入双低，B 与 C 落在中段而不出现。
    /// - Method: build a Calls-only graph (fan-out 6/4/2/0/0, fan-in 0/2/4/6/0) and call
    ///   `analyze_targets` with default thresholds.
    /// - Verdict: low thresholds are 0 and high thresholds are 4 on both axes; A is
    ///   low-in/high-out, D is high-in/low-out, E is double-low, and B/C are mid-range and
    ///   absent.
    #[test]
    fn default_thresholds_use_quantiles_and_omit_mid() {
        let (symbols, relations) = fixture_calls_(&Global);
        let graph = AnalysisGraph::from_snapshot(&symbols, &relations, Global);
        let params = TargetParams {
            formula: WeightedDegree::new(RelationWeights::defaults_in(Global)),
            candidate_kinds: default_candidate_kinds_in(Global),
            thresholds: TargetThresholdOverrides::default(),
            scope: TargetScope::Production,
        };
        let report = analyze_targets(&graph, &params, Global).expect("分析应成功");
        assert_eq!(report.thresholds.fan_in_low, 0.0);
        assert_eq!(report.thresholds.fan_in_high, 4.0);
        assert_eq!(report.thresholds.fan_out_low, 0.0);
        assert_eq!(report.thresholds.fan_out_high, 4.0);
        assert_eq!(
            find_entry_(&report, "A").map(|(category, _)| category),
            Some(TargetCategory::LowInHighOut)
        );
        assert_eq!(
            find_entry_(&report, "D").map(|(category, _)| category),
            Some(TargetCategory::HighInLowOut)
        );
        assert_eq!(
            find_entry_(&report, "E").map(|(category, _)| category),
            Some(TargetCategory::LowInLowOut)
        );
        assert!(find_entry_(&report, "B").is_none(), "B 应落在中段");
        assert!(find_entry_(&report, "C").is_none(), "C 应落在中段");
    }

    /// 测试目标：分析图按 `(source, target, kind, resolution)` 归并并保留出现次数，
    /// 度数引擎忽略自环、unresolved 与非 ExternalDepends 的外部边。
    /// Test goal: the analysis graph merges by `(source, target, kind, resolution)` and
    /// keeps occurrence counts, and the degree engine ignores self loops, unresolved edges
    /// and external edges other than ExternalDepends.
    ///
    /// - 手段：构造含重复 Calls、自环、unresolved TypeRef、外部 Calls 与外部
    ///   ExternalDepends 的图，检查图边表并计算默认公式结果。
    /// - 判定：重复 Calls 归并为一条且 occurrences=2；A 的扇出为 5.5（重复调用只计一次、
    ///   自环/unresolved/外部 Calls 不计、外部 ExternalDepends 权重为 0）；统计中
    ///   resolved_edges=3、external_edges=1。
    /// - Method: build a graph with duplicated Calls, a self loop, an unresolved TypeRef,
    ///   an external Calls edge and an external ExternalDepends edge; inspect the graph edge
    ///   table and compute the default formula.
    /// - Verdict: duplicated Calls merge into one edge with occurrences=2; A's fan-out is
    ///   5.5 (duplicate calls count once, self-loop/unresolved/external Calls are ignored,
    ///   external ExternalDepends has weight 0); stats report resolved_edges=3 and
    ///   external_edges=1.
    #[test]
    fn graph_normalizes_occurrences_and_edges() {
        let symbol_a = symbol_in_(&Global, DeclKind::Function, "A");
        let symbol_b = symbol_in_(&Global, DeclKind::Function, "B");
        let symbol_c = symbol_in_(&Global, DeclKind::Function, "C");
        let mut symbols = Vec::new_in(Global);
        symbols.push(symbol_a.clone());
        symbols.push(symbol_b.clone());
        symbols.push(symbol_c.clone());
        let mut relations = Vec::new_in(Global);
        relations.push(relation_in_(
            &Global,
            &symbol_a.id,
            &symbol_b.id,
            RelationKind::Calls,
            RelationResolution::Resolved,
        ));
        relations.push(relation_in_(
            &Global,
            &symbol_a.id,
            &symbol_b.id,
            RelationKind::Calls,
            RelationResolution::Resolved,
        ));
        relations.push(relation_in_(
            &Global,
            &symbol_a.id,
            &symbol_b.id,
            RelationKind::SignatureDepends,
            RelationResolution::Resolved,
        ));
        relations.push(relation_in_(
            &Global,
            &symbol_a.id,
            &symbol_a.id,
            RelationKind::Calls,
            RelationResolution::Resolved,
        ));
        relations.push(relation_in_(
            &Global,
            &symbol_a.id,
            &symbol_c.id,
            RelationKind::TypeRef,
            RelationResolution::Unresolved,
        ));
        relations.push(external_relation_in_(
            &Global,
            &symbol_a.id,
            "std",
            RelationKind::Calls,
            RelationResolution::External,
        ));
        relations.push(external_relation_in_(
            &Global,
            &symbol_a.id,
            "std",
            RelationKind::ExternalDepends,
            RelationResolution::External,
        ));
        let graph = AnalysisGraph::from_snapshot(&symbols, &relations, Global);
        assert_eq!(graph.edges().len(), 6usize);
        let merged = graph
            .edges()
            .iter()
            .find(|edge| {
                edge.kind == RelationKind::Calls
                    && edge.source.eq_id(&symbol_a.id)
                    && matches!(&edge.target, RelationTarget::Symbol(target) if target.eq_id(&symbol_b.id))
            })
            .expect("归并后的 A->B Calls 应存在");
        assert_eq!(merged.occurrences, 2u64);

        let report = analyze_targets(&graph, &binary_params_(Global), Global).expect("分析应成功");
        let (category, entry) = find_entry_(&report, "A").expect("A 应进入列表");
        assert_eq!(category, TargetCategory::LowInHighOut);
        assert_eq!(entry.fan_out, 5.5);
        assert_eq!(entry.fan_in, 0.0);
        let (category, entry) = find_entry_(&report, "B").expect("B 应进入列表");
        assert_eq!(category, TargetCategory::HighInLowOut);
        assert_eq!(entry.fan_in, 5.5);
        let (category, entry) = find_entry_(&report, "C").expect("C 应进入列表");
        assert_eq!(category, TargetCategory::LowInLowOut);
        assert_eq!(entry.fan_in, 0.0);
        assert_eq!(report.stats.resolved_edges, 3u64);
        assert_eq!(report.stats.external_edges, 1u64);
    }

    /// 测试目标：实现新的 `DegreeFormula` 即可按出现次数计权，无需改图遍历与分类代码。
    /// Test goal: implementing a new `DegreeFormula` enables occurrence-based weighting
    /// without changing graph traversal or classification code.
    ///
    /// - 手段：定义 `OccurrenceDegree`，按 `occurrences` 累加权重；对含两次 A→B Calls 的图
    ///   与默认加权公式分别计算。
    /// - 判定：默认公式扇出/扇入为 2，按发生次数公式为 4；公式名为 `occurrence` 且
    ///   分种类贡献为空。
    /// - Method: define `OccurrenceDegree` accumulating weights by `occurrences`, then
    ///   evaluate it and the default formula on a graph with two A->B Calls edges.
    /// - Verdict: default fan-out/fan-in is 2 while the occurrence formula yields 4; the
    ///   formula name is `occurrence` and per-kind contributions are empty.
    #[test]
    fn custom_occurrence_formula_extends_without_engine_changes() {
        struct OccurrenceDegree {
            weights: RelationWeights<Global>,
        }
        impl DegreeFormula<Global> for OccurrenceDegree {
            type Accumulator = f64;
            fn name(&self) -> &'static str {
                "occurrence"
            }
            fn add(&self, accumulator: &mut f64, item: &DegreeItem) {
                *accumulator += self.weights.weight(item.kind) * (item.occurrences as f64);
            }
            fn finish(&self, accumulator: f64, _alloc: &Global) -> DegreeValue<Global> {
                DegreeValue {
                    value: accumulator,
                    by_kind: alloc::collections::BTreeMap::new_in(Global),
                }
            }
        }

        let symbol_a = symbol_in_(&Global, DeclKind::Function, "A");
        let symbol_b = symbol_in_(&Global, DeclKind::Function, "B");
        let mut symbols = Vec::new_in(Global);
        symbols.push(symbol_a.clone());
        symbols.push(symbol_b.clone());
        let mut relations = Vec::new_in(Global);
        for _ in 0..2usize {
            relations.push(relation_in_(
                &Global,
                &symbol_a.id,
                &symbol_b.id,
                RelationKind::Calls,
                RelationResolution::Resolved,
            ));
        }
        let graph = AnalysisGraph::from_snapshot(&symbols, &relations, Global);

        let default_report =
            analyze_targets(&graph, &binary_params_(Global), Global).expect("默认公式分析应成功");
        assert_eq!(
            find_entry_(&default_report, "A")
                .expect("A 应进入列表")
                .1
                .fan_out,
            2.0
        );

        let params = TargetParams {
            formula: OccurrenceDegree {
                weights: RelationWeights::defaults_in(Global),
            },
            candidate_kinds: default_candidate_kinds_in(Global),
            thresholds: TargetThresholdOverrides {
                fan_in_low: Some(0.0),
                fan_in_high: Some(0.0),
                fan_out_low: Some(0.0),
                fan_out_high: Some(0.0),
            },
            scope: TargetScope::Production,
        };
        let report = analyze_targets(&graph, &params, Global).expect("自定义公式分析应成功");
        assert_eq!(report.formula_name.as_str(), "occurrence");
        let (category, entry) = find_entry_(&report, "A").expect("A 应进入列表");
        assert_eq!(category, TargetCategory::LowInHighOut);
        assert_eq!(entry.fan_out, 4.0);
        assert!(entry.fan_out_by_kind.is_empty());
        let (_, entry) = find_entry_(&report, "B").expect("B 应进入列表");
        assert_eq!(entry.fan_in, 4.0);
    }

    /// 测试目标：非法权重与非法阈值返回对应分析错误。
    /// Test goal: invalid weights and thresholds return the corresponding analysis errors.
    ///
    /// - 手段：分别以负数、NaN 权重视图设置权重，并以 low>high 与 NaN 阈值执行分析。
    /// - 判定：权重返回 `InvalidWeight`，阈值顺序返回 `ThresholdOrder`，NaN 返回
    ///   `InvalidThreshold`。
    /// - Method: try setting negative/NaN weights and run analysis with low>high and NaN
    ///   thresholds.
    /// - Verdict: weights yield `InvalidWeight`, low>high yields `ThresholdOrder` and NaN
    ///   yields `InvalidThreshold`.
    #[test]
    fn weight_and_threshold_validation() {
        let mut weights = RelationWeights::defaults_in(Global);
        assert!(matches!(
            weights.set(RelationKind::Calls, -1.0),
            Err(AnalyzeError::InvalidWeight { .. })
        ));
        assert!(matches!(
            weights.set(RelationKind::Calls, f64::NAN),
            Err(AnalyzeError::InvalidWeight { .. })
        ));
        let empty_symbols: [SymbolSnapshot<Global>; 0] = [];
        let empty_relations: [RelationSnapshot<Global>; 0] = [];
        let graph = AnalysisGraph::from_snapshot(&empty_symbols, &empty_relations, Global);
        let ordered = analyze_targets(
            &graph,
            &TargetParams {
                formula: WeightedDegree::new(RelationWeights::defaults_in(Global)),
                candidate_kinds: default_candidate_kinds_in(Global),
                thresholds: TargetThresholdOverrides {
                    fan_in_low: Some(2.0),
                    fan_in_high: Some(1.0),
                    ..TargetThresholdOverrides::default()
                },
                scope: TargetScope::Production,
            },
            Global,
        );
        assert!(matches!(
            ordered,
            Err(AnalyzeError::ThresholdOrder { axis: "fan_in" })
        ));
        let nan = analyze_targets(
            &graph,
            &TargetParams {
                formula: WeightedDegree::new(RelationWeights::defaults_in(Global)),
                candidate_kinds: default_candidate_kinds_in(Global),
                thresholds: TargetThresholdOverrides {
                    fan_out_low: Some(f64::NAN),
                    ..TargetThresholdOverrides::default()
                },
                scope: TargetScope::Production,
            },
            Global,
        );
        assert!(matches!(
            nan,
            Err(AnalyzeError::InvalidThreshold {
                name: "fan_out_low",
                ..
            })
        ));
    }

    /// 测试目标：`Global` 与 `BumpListAlloc` 下分析结果一致。
    /// Test goal: analysis results are identical under `Global` and `BumpListAlloc`.
    ///
    /// - 手段：用同一固定图分别以 `Global` 与 `BumpListAlloc<BigPage>` 构造分析图、参数并
    ///   执行 `analyze_targets`，比较分组、顺序、度数与分种类贡献数量。
    /// - 判定：两份报告摘要逐项相等。
    /// - Method: build the same fixed graph, params and report under `Global` and
    ///   `BumpListAlloc<BigPage>`, then compare groups, order, degrees and breakdown sizes.
    /// - Verdict: the two report signatures are element-wise equal.
    #[test]
    fn bump_allocator_matches_global() {
        let (symbols_global, relations_global) = fixture_degrees_(&Global);
        let graph_global = AnalysisGraph::from_snapshot(&symbols_global, &relations_global, Global);
        let report_global = analyze_targets(&graph_global, &binary_params_(Global), Global)
            .expect("Global 分析应成功");

        let bump: BumpListAlloc<BigPage> =
            BumpListAlloc::with_big_page(Global, PageSize::P64K).expect("应能创建 BumpListAlloc");
        let (symbols_bump, relations_bump) = fixture_degrees_(&bump);
        let graph_bump = AnalysisGraph::from_snapshot(&symbols_bump, &relations_bump, bump.clone());
        let report_bump = analyze_targets(&graph_bump, &binary_params_(bump.clone()), bump)
            .expect("BumpListAlloc 分析应成功");

        assert_eq!(signature_(&report_global), signature_(&report_bump));
    }

    /// 测试目标：production 作用域排除 test-only 符号及其边，test 作用域以 test-only 为候选，
    /// all 作用域保留全量口径；测试入口进入 external_surface。
    /// Test goal: production scope excludes test-only symbols and their edges, test scope uses
    /// test-only symbols as candidates, all keeps the full graph, and test entries land in
    /// external_surface.
    ///
    /// - 手段：构造生产函数 P、测试函数 T、测试入口 TE，并添加 T→P、TE→P 调用边；
    ///   分别以 production/test/all 作用域及 low=0/high=1 阈值分析。
    /// - 判定：production 只有 P 且边为 0、P 为双低；test 候选为 T/TE、T 为低扇入高扇出、
    ///   TE 为 external_surface、P 不出现；all 中 P 因两个测试调用源进入高扇入低扇出。
    /// - Method: build production P, test fn T, test entry TE with T->P and TE->P calls, then
    ///   analyze under production/test/all scopes with low=0/high=1 thresholds.
    /// - Verdict: production has only P with zero edges and P is double-low; test candidates
    ///   are T/TE where T is low-in/high-out, TE is external_surface and P is absent; in all,
    ///   P becomes high-in/low-out because two test sources call it.
    #[test]
    fn scopes_filter_test_code_and_keep_test_view() {
        let p = symbol_in_(&Global, DeclKind::Function, "P");
        let t = cfg_symbol_in_(
            symbol_in_(&Global, DeclKind::Function, "T"),
            &Global,
            &["test"],
            false,
        );
        let te = cfg_symbol_in_(
            symbol_in_(&Global, DeclKind::Function, "TE"),
            &Global,
            &["test"],
            true,
        );
        let mut symbols = Vec::new_in(Global);
        symbols.push(p.clone());
        symbols.push(t.clone());
        symbols.push(te.clone());
        let mut relations = Vec::new_in(Global);
        relations.push(relation_in_(
            &Global,
            &t.id,
            &p.id,
            RelationKind::Calls,
            RelationResolution::Resolved,
        ));
        relations.push(relation_in_(
            &Global,
            &te.id,
            &p.id,
            RelationKind::Calls,
            RelationResolution::Resolved,
        ));
        let graph = AnalysisGraph::from_snapshot(&symbols, &relations, Global);
        let thresholds = TargetThresholdOverrides {
            fan_in_low: Some(0.0),
            fan_in_high: Some(1.0),
            fan_out_low: Some(0.0),
            fan_out_high: Some(1.0),
        };
        let params_for_ = |scope: TargetScope| TargetParams {
            formula: WeightedDegree::new(RelationWeights::defaults_in(Global)),
            candidate_kinds: default_candidate_kinds_in(Global),
            thresholds,
            scope,
        };

        let production = analyze_targets(&graph, &params_for_(TargetScope::Production), Global)
            .expect("production 分析应成功");
        assert_eq!(production.stats.symbols, 1u64);
        assert_eq!(production.stats.candidates, 1u64);
        assert_eq!(production.stats.resolved_edges, 0u64);
        assert_eq!(
            find_entry_(&production, "P").map(|(category, _)| category),
            Some(TargetCategory::LowInLowOut)
        );
        assert!(find_entry_(&production, "T").is_none());
        assert!(find_entry_(&production, "TE").is_none());

        let tests = analyze_targets(&graph, &params_for_(TargetScope::Test), Global)
            .expect("test 分析应成功");
        assert_eq!(tests.stats.symbols, 3u64);
        assert_eq!(tests.stats.candidates, 2u64);
        assert_eq!(tests.stats.resolved_edges, 2u64);
        assert_eq!(
            find_entry_(&tests, "T").map(|(category, _)| category),
            Some(TargetCategory::LowInHighOut)
        );
        assert_eq!(
            find_entry_(&tests, "TE").map(|(category, _)| category),
            Some(TargetCategory::ExternalSurface)
        );
        assert!(find_entry_(&tests, "P").is_none());

        let all = analyze_targets(&graph, &params_for_(TargetScope::All), Global)
            .expect("all 分析应成功");
        assert_eq!(all.stats.symbols, 3u64);
        assert_eq!(all.stats.candidates, 3u64);
        assert_eq!(
            find_entry_(&all, "P").map(|(category, _)| category),
            Some(TargetCategory::HighInLowOut)
        );
        assert_eq!(
            find_entry_(&all, "TE").map(|(category, _)| category),
            Some(TargetCategory::ExternalSurface)
        );
    }

    /// 测试目标：public 低内部扇入符号进入 external_surface，而私有低扇入符号仍可判双低。
    /// Test goal: public low-internal-fan-in symbols go to external_surface while private
    /// low-degree symbols can still be double-low.
    ///
    /// - 手段：构造公开无引用函数 PubLow、私有无引用函数 PrivLow、被 Caller 调用的公开函数
    ///   PubHigh 与私有 Caller，阈值 low=0/high=1 下分析 production 作用域。
    /// - 判定：PubLow 为 external_surface；PrivLow 为双低；PubHigh 因内部扇入达标进入
    ///   高扇入低扇出；Caller 为低扇入高扇出。
    /// - Method: build unreferenced public PubLow, private PrivLow, public PubHigh called by
    ///   private Caller, and analyze production scope with low=0/high=1 thresholds.
    /// - Verdict: PubLow is external_surface; PrivLow is double-low; PubHigh reaches
    ///   high-in/low-out via internal fan-in; Caller is low-in/high-out.
    #[test]
    fn public_low_fanin_goes_to_external_surface() {
        let mut pub_low = symbol_in_(&Global, DeclKind::Function, "PubLow");
        pub_low.visibility = Visibility::Public;
        let priv_low = symbol_in_(&Global, DeclKind::Function, "PrivLow");
        let mut pub_high = symbol_in_(&Global, DeclKind::Function, "PubHigh");
        pub_high.visibility = Visibility::Public;
        let caller = symbol_in_(&Global, DeclKind::Function, "Caller");
        let mut symbols = Vec::new_in(Global);
        symbols.push(pub_low.clone());
        symbols.push(priv_low.clone());
        symbols.push(pub_high.clone());
        symbols.push(caller.clone());
        let mut relations = Vec::new_in(Global);
        relations.push(relation_in_(
            &Global,
            &caller.id,
            &pub_high.id,
            RelationKind::Calls,
            RelationResolution::Resolved,
        ));
        let graph = AnalysisGraph::from_snapshot(&symbols, &relations, Global);
        let params = TargetParams {
            formula: WeightedDegree::new(RelationWeights::defaults_in(Global)),
            candidate_kinds: default_candidate_kinds_in(Global),
            thresholds: TargetThresholdOverrides {
                fan_in_low: Some(0.0),
                fan_in_high: Some(1.0),
                fan_out_low: Some(0.0),
                fan_out_high: Some(1.0),
            },
            scope: TargetScope::Production,
        };
        let report = analyze_targets(&graph, &params, Global).expect("分析应成功");
        assert_eq!(
            find_entry_(&report, "PubLow").map(|(category, _)| category),
            Some(TargetCategory::ExternalSurface)
        );
        assert_eq!(
            find_entry_(&report, "PrivLow").map(|(category, _)| category),
            Some(TargetCategory::LowInLowOut)
        );
        assert_eq!(
            find_entry_(&report, "PubHigh").map(|(category, _)| category),
            Some(TargetCategory::HighInLowOut)
        );
        assert_eq!(
            find_entry_(&report, "Caller").map(|(category, _)| category),
            Some(TargetCategory::LowInHighOut)
        );
    }

    /// 测试目标：多档位共识报告包含每档位度量、分类支持率、排名中位数与平滑比值。
    /// Test goal: the multi-profile consensus report includes per-profile measures, category
    /// support, median rank and the smoothed ratio.
    ///
    /// - 手段：构造 A→C TypeContains、B→C Calls，运行 default/structural/call_usage 三档位。
    /// - 判定：A 的三档位 fan_out 为 4/6/1，B 为 2/0.5/4；A 共识名次 1、B 为 2；
    ///   category_support 均为 1，A 的平滑比值为 0.9，B 约为 0.8333。
    /// - Method: build A->C TypeContains and B->C Calls, run default/structural/call_usage.
    /// - Verdict: A's per-profile fan_out is 4/6/1 and B's is 2/0.5/4; consensus ranks are
    ///   A=1 and B=2; category_support is 1 for both, A's smoothed ratio is 0.9 and B's is
    ///   about 0.8333.
    #[test]
    fn consensus_profiles_and_smoothed_ratio() {
        let a = symbol_in_(&Global, DeclKind::Function, "A");
        let b = symbol_in_(&Global, DeclKind::Function, "B");
        let c = symbol_in_(&Global, DeclKind::Function, "C");
        let mut symbols = Vec::new_in(Global);
        symbols.push(a.clone());
        symbols.push(b.clone());
        symbols.push(c.clone());
        let mut relations = Vec::new_in(Global);
        relations.push(relation_in_(
            &Global,
            &a.id,
            &c.id,
            RelationKind::TypeContains,
            RelationResolution::Resolved,
        ));
        relations.push(relation_in_(
            &Global,
            &b.id,
            &c.id,
            RelationKind::Calls,
            RelationResolution::Resolved,
        ));
        let graph = AnalysisGraph::from_snapshot(&symbols, &relations, Global);
        let params = TargetParams {
            formula: WeightedDegree::new(RelationWeights::defaults_in(Global)),
            candidate_kinds: default_candidate_kinds_in(Global),
            thresholds: TargetThresholdOverrides {
                fan_in_low: Some(0.0),
                fan_in_high: Some(0.0),
                fan_out_low: Some(0.0),
                fan_out_high: Some(0.0),
            },
            scope: TargetScope::Production,
        };
        let profiles = [
            TargetProfile::Default,
            TargetProfile::Structural,
            TargetProfile::CallUsage,
        ];
        let report =
            analyze_targets_consensus(&graph, &params, &profiles, Global).expect("共识分析应成功");
        assert_eq!(report.groups.len(), 5usize);
        let (category, entry_a) = find_entry_(&report, "A").expect("A 应进入列表");
        assert_eq!(category, TargetCategory::LowInHighOut);
        assert_eq!(entry_a.profile_measures.len(), 3usize);
        let fan_out_of_ = |entry: &TargetEntry<Global>, profile: TargetProfile| {
            entry
                .profile_measures
                .iter()
                .find(|measure| measure.profile == profile)
                .and_then(|measure| measure.fan_out)
                .expect("档位度量应存在")
        };
        assert_eq!(fan_out_of_(entry_a, TargetProfile::Default), 4.0);
        assert_eq!(fan_out_of_(entry_a, TargetProfile::Structural), 6.0);
        assert_eq!(fan_out_of_(entry_a, TargetProfile::CallUsage), 1.0);
        assert_eq!(entry_a.category_support, 1.0);
        assert_eq!(entry_a.rank_median, 1.0);
        assert_eq!(entry_a.consensus_rank, 1u64);
        assert!((entry_a.instability - 0.9).abs() < 1e-12);

        let (_, entry_b) = find_entry_(&report, "B").expect("B 应进入列表");
        assert_eq!(fan_out_of_(entry_b, TargetProfile::Default), 2.0);
        assert_eq!(fan_out_of_(entry_b, TargetProfile::Structural), 0.5);
        assert_eq!(fan_out_of_(entry_b, TargetProfile::CallUsage), 4.0);
        assert_eq!(entry_b.category_support, 1.0);
        assert_eq!(entry_b.rank_median, 2.0);
        assert_eq!(entry_b.consensus_rank, 2u64);
        let expected_ratio = 2.5 / 3.0;
        assert!((entry_b.instability - expected_ratio).abs() < 1e-12);
    }
}
