//! 度数公式扩展点与默认加权公式。

use alloc::{alloc::Global, collections::BTreeMap};
use core::alloc::AllocatorClone;

use cqb_core::indexing::RelationKind;

use crate::weights::RelationWeights;

/// 受追踪的关系种类数量。
const KIND_COUNT_: usize = 10;

/// 固定顺序的关系种类表，供累加器与结果映射使用。
const KINDS_: [RelationKind; KIND_COUNT_] = [
    RelationKind::Contains,
    RelationKind::Impl,
    RelationKind::Uses,
    RelationKind::Calls,
    RelationKind::TypeRef,
    RelationKind::Depends,
    RelationKind::TypeContains,
    RelationKind::SignatureDepends,
    RelationKind::TypeDepends,
    RelationKind::ExternalDepends,
];

/// 返回关系种类在固定数组中的下标。
fn kind_index_(kind: RelationKind) -> usize {
    match kind {
        RelationKind::Contains => 0usize,
        RelationKind::Impl => 1usize,
        RelationKind::Uses => 2usize,
        RelationKind::Calls => 3usize,
        RelationKind::TypeRef => 4usize,
        RelationKind::Depends => 5usize,
        RelationKind::TypeContains => 6usize,
        RelationKind::SignatureDepends => 7usize,
        RelationKind::TypeDepends => 8usize,
        RelationKind::ExternalDepends => 9usize,
    }
}

/// 一条度数贡献项：分析图中某个符号的一条已解析入/出邻接边。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DegreeItem {
    /// 关系种类。
    pub kind: RelationKind,
    /// 同一关系的源码出现次数，供公式选择使用。
    pub occurrences: u64,
    /// 目标是否为外部 crate（仅 ExternalDepends 为 true）。
    pub external: bool,
}

/// 一次度数计算的结果。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug, PartialEq)]
pub struct DegreeValue<A: AllocatorClone = Global> {
    /// 最终度数值。
    pub value: f64,
    /// 按关系种类的贡献；默认加权公式填充，自定义公式可留空。
    pub by_kind: BTreeMap<RelationKind, f64, A>,
}

/// 可扩展的度数公式。
///
/// 类似 `std::hash::BuildHasher` + `Hasher` 的增量模式：对每个符号与方向，从空
/// [`Default`] 累加器开始，逐项调用 [`DegreeFormula::add`] 更新状态，最后调用
/// [`DegreeFormula::finish`] 得到结果。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub trait DegreeFormula<A: AllocatorClone = Global> {
    /// 每个符号、每个方向的累加状态。
    type Accumulator: Default;

    /// 公式名称，用于响应回显与结果复现。
    fn name(&self) -> &'static str;

    /// 加入一条贡献项并更新一次累加状态。
    fn add(&self, accumulator: &mut Self::Accumulator, item: &DegreeItem);

    /// 结束累加并输出度数与按关系种类的分解。
    fn finish(&self, accumulator: Self::Accumulator, alloc: &A) -> DegreeValue<A>;
}

/// 默认公式：`Σ w_kind × 不同邻居数`。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug)]
pub struct WeightedDegree<A: AllocatorClone = Global> {
    weights_: RelationWeights<A>,
}

impl<A: AllocatorClone> WeightedDegree<A> {
    /// 使用给定权重创建默认加权公式。
    ///
    /// @ability analyze
    /// @domain analysis
    /// @layer analysis_layer
    pub fn new(weights: RelationWeights<A>) -> Self {
        Self { weights_: weights }
    }

    /// 返回公式使用的权重表。
    ///
    /// @ability analyze
    /// @domain analysis
    /// @layer analysis_layer
    pub fn weights(&self) -> &RelationWeights<A> {
        &self.weights_
    }
}

/// 默认加权公式的累加状态：固定顺序的分关系种类计数。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug)]
pub struct WeightedAccumulator {
    /// 按关系种类累计的加权计数。
    by_kind_: [f64; KIND_COUNT_],
}

impl Default for WeightedAccumulator {
    fn default() -> Self {
        Self {
            by_kind_: [0.0; KIND_COUNT_],
        }
    }
}

impl<A: AllocatorClone> DegreeFormula<A> for WeightedDegree<A> {
    type Accumulator = WeightedAccumulator;

    fn name(&self) -> &'static str {
        "weighted"
    }

    fn add(&self, accumulator: &mut Self::Accumulator, item: &DegreeItem) {
        let weight = self.weights_.weight(item.kind);
        if weight == 0.0 {
            return;
        }
        accumulator.by_kind_[kind_index_(item.kind)] += weight;
    }

    fn finish(&self, accumulator: Self::Accumulator, alloc: &A) -> DegreeValue<A> {
        let mut by_kind = BTreeMap::new_in(A::clone(alloc));
        let mut value = 0.0f64;
        for (index, weight) in accumulator.by_kind_.into_iter().enumerate() {
            if weight != 0.0 {
                value += weight;
                by_kind.insert(KINDS_[index], weight);
            }
        }
        DegreeValue { value, by_kind }
    }
}
