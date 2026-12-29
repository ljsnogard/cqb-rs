//! 版本化的符号、关系、标签与变化追踪协议。
//!
//! 这些类型是 rs_scan 与 cidb 之间的新协议：rs_scan 产出当前版本的完整快照或相对
//! 父版本的增量，cidb 负责以版本为单位持久化与查询。旧的声明协议
//! [`DeclSnapshot`](super::model::DeclSnapshot) 仍保留，并可通过
//! [`symbol_from_decl`] 迁移为新模型。

mod diff;
mod model;

pub use diff::{
    delta_from_snapshots, diff_relations, diff_symbols, symbol_from_decl,
};
pub use model::{
    CfgCondition, CheckDiagnostic, CheckStatus, Delta, DiagnosticLevel, IndexRequest, IndexResponse,
    RelationChange, RelationKind, RelationResolution, RelationSnapshot, RelationTarget, Snapshot,
    SymbolChange, SymbolId, SymbolSnapshot, VersionInfo, VersionMeta, Visibility,
};
