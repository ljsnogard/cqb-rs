//! 分析错误类型。

use core::fmt;

use cqb_core::indexing::RelationKind;

/// 分析参数校验或分析过程的错误。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug, PartialEq)]
pub enum AnalyzeError {
    /// 关系权重必须为有限非负数。
    InvalidWeight {
        /// 违规的关系种类。
        kind: RelationKind,
        /// 请求的权重值。
        value: f64,
    },
    /// 阈值必须为有限非负数。
    InvalidThreshold {
        /// 阈值名称。
        name: &'static str,
        /// 请求的阈值。
        value: f64,
    },
    /// 低阈值大于高阈值。
    ThresholdOrder {
        /// 阈值轴（`fan_in` 或 `fan_out`）。
        axis: &'static str,
    },
    /// 权重档位列表为空。
    EmptyProfiles,
}

impl fmt::Display for AnalyzeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnalyzeError::InvalidWeight { kind, value } => {
                write!(formatter, "关系 {kind:?} 的权重 {value} 必须为有限非负数")
            }
            AnalyzeError::InvalidThreshold { name, value } => {
                write!(formatter, "阈值 {name} 的值 {value} 必须为有限非负数")
            }
            AnalyzeError::ThresholdOrder { axis } => {
                write!(formatter, "阈值 {axis} 的 low 不能大于 high")
            }
            AnalyzeError::EmptyProfiles => write!(formatter, "profiles 不能为空"),
        }
    }
}

impl std::error::Error for AnalyzeError {}
