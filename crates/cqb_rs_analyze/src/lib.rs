//! Rust 项目结构分析库。
//!
//! 本 crate 只关注 Rust 类型系统自身的结构信息：分析图模型、关系权重与度数公式、
//! 结构指标算法。它不处理数据库、HTTP、版本解析或序列化协议。

#![feature(allocator_ext, btreemap_alloc)]

extern crate alloc;

mod degree;
mod error;
mod model;
mod scope;
mod targets;
mod weights;

pub use degree::{DegreeFormula, DegreeItem, DegreeValue, WeightedAccumulator, WeightedDegree};
pub use error::AnalyzeError;
pub use model::{AnalysisGraph, AnalysisRelation, AnalysisSymbol};
pub use scope::{TargetProfile, TargetScope};
pub use targets::{
    DEFAULT_CANDIDATE_KINDS, TARGETS_ALGORITHM_VERSION, TargetCategory, TargetEntry, TargetGroup,
    TargetParams, TargetProfileMeasure, TargetReport, TargetStats, TargetThresholdOverrides,
    TargetThresholds, analyze_targets, analyze_targets_consensus, default_candidate_kinds_in,
};
pub use weights::RelationWeights;
