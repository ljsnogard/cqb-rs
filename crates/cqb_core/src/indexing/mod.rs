//! 扫描器与搜索服务共用的索引协议。
//!
//! 本模块定义 rs_scan 与 cqb_svr 之间传递的声明、标签、索引更新、查询请求与响应
//! 以及扫描范围类型；类型均带 allocator 参数（默认 `Global`），并派生
//! `denco_macro` 的 `Encode` / `Decode`，由 `json_denco` 负责 JSON 编解码。

mod diff;
mod model;

pub use diff::{changes_to_ops, diff_declarations};
pub use model::{
    DeclChange, DeclId, DeclKind, DeclSnapshot, ErrorResponse, HealthResponse, IndexOp,
    IndexUpdate, IndexUpdateResponse, QueryRequest, QueryResponse, ScanRange, ScanScope, SearchHit,
    SourcePos, SourceSpan, TagKind, TagOccurrence, TextRange,
};
