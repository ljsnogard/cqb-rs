//! 类型化查询协议：DSL 适配层与 cidb 共用的 [`QuerySpec`] 及 HTTP 查询请求/响应。
//!
//! 子模块按职责拆分字段定义、表达式、消息与依赖/历史/标签辅助。

mod deps;
mod expr;
mod fields;
mod messages;
mod tags;
pub mod targets;

pub use deps::{
    DEPS_DEFAULT_MAX_DEPTH, DEPS_MAX_DEPTH, DepsEntry, DepsRequest, DepsResponse, HealthResponse,
    HistoryChange, HistoryRequest, HistoryResponse, SymbolHistoryEntry,
};
pub use expr::{QueryExpr, QuerySpec};
pub use fields::QueryField;
pub use messages::{
    QueryRequest, QueryResponse, QueryResult, RelationDirection, RelationHit, RelationQuery,
    SymbolHit,
};
pub use tags::{TagFilter, parse_tag_filter};
pub use targets::{
    TARGETS_DEFAULT_LIMIT, TARGETS_MAX_LIMIT, TargetCategory, TargetEntry, TargetFormula,
    TargetGroup, TargetParamsEcho, TargetProfile, TargetProfileMeasure, TargetScope, TargetStats,
    TargetThresholdOverrides, TargetThresholds, TargetsRequest, TargetsResponse,
};
