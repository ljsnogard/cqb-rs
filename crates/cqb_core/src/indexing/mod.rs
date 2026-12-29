//! 扫描器与搜索服务共用的索引协议。
//!
//! 本模块定义 rs_scan 与 cqb_svr 之间传递的声明、标签、索引更新、查询请求与响应
//! 以及扫描范围类型；类型均带 allocator 参数（默认 `Global`），并派生
//! `denco_macro` 的 `Encode` / `Decode`，由 `json_denco` 负责 JSON 编解码。

mod diff;
mod model;
pub mod query;
mod symbol;
mod tag_review;

pub use diff::{changes_to_ops, diff_declarations};
pub use model::{
    DeclChange, DeclId, DeclKind, DeclSnapshot, ErrorResponse, IndexOp, IndexUpdate,
    IndexUpdateResponse, ScanRange, ScanScope, SourcePos, SourceSpan, TagKind, TagOccurrence,
    TextRange,
};
pub use query::{
    DEPS_DEFAULT_MAX_DEPTH, DEPS_MAX_DEPTH, DepsEntry, DepsRequest, DepsResponse, HealthResponse,
    HistoryChange, HistoryRequest, HistoryResponse, QueryExpr, QueryField, QueryRequest,
    QueryResponse, QueryResult, QuerySpec, RelationDirection, RelationHit, RelationQuery,
    SymbolHistoryEntry, SymbolHit, TARGETS_DEFAULT_LIMIT, TARGETS_MAX_LIMIT, TagFilter,
    TargetCategory, TargetEntry, TargetFormula, TargetGroup, TargetParamsEcho, TargetProfile,
    TargetProfileMeasure, TargetScope, TargetStats, TargetThresholdOverrides, TargetThresholds,
    TargetsRequest, TargetsResponse, parse_tag_filter,
};
pub use symbol::{
    CfgCondition, CheckDiagnostic, CheckStatus, Delta, DiagnosticLevel, IndexRequest, IndexResponse,
    RelationChange, RelationKind, RelationResolution, RelationSnapshot, RelationTarget, Snapshot,
    SymbolChange, SymbolId, SymbolSnapshot, VersionInfo, VersionMeta, Visibility, delta_from_snapshots,
    diff_relations, diff_symbols, symbol_from_decl,
};
pub use tag_review::{
    TagAction, TagGapEntry, TagGapRequest, TagGapResponse, TagListRequest, TagListResponse,
    TagOccurrenceEntry, TagOccurrenceRequest, TagOccurrenceResponse, TagReviewRequest,
    TagReviewResponse, TagStatus, TagVocabularyEntry, TagVocabularyLockRequest,
    TagVocabularyLockResponse, default_tag_gap_kinds, default_tag_gap_required,
};
