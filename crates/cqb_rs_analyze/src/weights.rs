//! 关系权重模型。

use alloc::{alloc::Global, collections::BTreeMap};
use core::alloc::AllocatorClone;

use cqb_core::indexing::RelationKind;

use crate::error::AnalyzeError;

/// 默认关系权重表。
const DEFAULT_WEIGHTS_: [(RelationKind, f64); 10] = [
    (RelationKind::Contains, 0.0),
    (RelationKind::Impl, 2.0),
    (RelationKind::Uses, 0.5),
    (RelationKind::Calls, 2.0),
    (RelationKind::TypeRef, 1.0),
    (RelationKind::Depends, 0.5),
    (RelationKind::TypeContains, 4.0),
    (RelationKind::SignatureDepends, 3.5),
    (RelationKind::TypeDepends, 3.0),
    (RelationKind::ExternalDepends, 0.0),
];

/// 关系种类到权重的映射。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug)]
pub struct RelationWeights<A: AllocatorClone = Global> {
    weights_: BTreeMap<RelationKind, f64, A>,
}

impl<A: AllocatorClone> RelationWeights<A> {
    /// 使用默认权重创建权重表。
    ///
    /// @ability analyze
    /// @domain analysis
    /// @layer analysis_layer
    pub fn defaults_in(alloc: A) -> Self {
        let mut weights = BTreeMap::new_in(A::clone(&alloc));
        for (kind, weight) in DEFAULT_WEIGHTS_ {
            weights.insert(kind, weight);
        }
        Self { weights_: weights }
    }

    /// 设置一个关系种类的权重；负数、NaN 与无穷值返回错误。
    ///
    /// @ability analyze
    /// @domain analysis
    /// @layer analysis_layer
    pub fn set(&mut self, kind: RelationKind, weight: f64) -> Result<(), AnalyzeError> {
        if !weight.is_finite() || weight < 0.0 {
            return Err(AnalyzeError::InvalidWeight {
                kind,
                value: weight,
            });
        }
        self.weights_.insert(kind, weight);
        Ok(())
    }

    /// 返回一个关系种类的当前权重；未配置时视为 0。
    ///
    /// @ability analyze
    /// @domain analysis
    /// @layer analysis_layer
    pub fn weight(&self, kind: RelationKind) -> f64 {
        self.weights_.get(&kind).copied().unwrap_or(0.0)
    }

    /// 遍历所有已配置的关系权重。
    ///
    /// @ability analyze
    /// @domain analysis
    /// @layer analysis_layer
    pub fn iter(&self) -> impl Iterator<Item = (RelationKind, f64)> + '_ {
        self.weights_.iter().map(|(kind, weight)| (*kind, *weight))
    }
}

impl Default for RelationWeights<Global> {
    fn default() -> Self {
        Self::defaults_in(Global)
    }
}
