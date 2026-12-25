//! cidb 存储层的 worker 状态与公共基础类型。

use cqb_core::indexing::{VersionInfo, VersionMeta};
use turso::{Connection, Database, Value as SqlValue};

use crate::error::DbError;

use super::rows::i64_to_u64_;

/// 一个 worker 线程独占的连接状态。
///
/// @ability indexing
/// @domain index
/// @layer persistence_layer
pub(crate) struct WorkerState_ {
    /// 保持数据库句柄存活。
    pub(crate) _db_: Database,
    /// 当前连接。
    pub(crate) conn_: Connection,
}

/// SQL 参数列表。
///
/// @ability indexing
/// @domain query
/// @layer persistence_layer
pub(crate) type SqlParams_ = Vec<SqlValue>;

/// 版本行。
///
/// @ability indexing
/// @domain index
/// @layer persistence_layer
pub(crate) struct VersionRow_ {
    /// 版本号。
    pub(crate) id_: i64,
    /// 版本元数据。
    pub(crate) meta_: VersionMeta<std::alloc::Global>,
    /// 是否当前版本。
    pub(crate) current_: bool,
}

impl VersionRow_ {
    /// 转换为协议版本信息。
    pub(crate) fn info_(&self) -> VersionInfo {
        VersionInfo {
            id: i64_to_u64_(self.id_),
            meta: self.meta_.clone(),
            current: self.current_,
        }
    }

    /// 返回版本的可读标识（提交号或 `v<编号>`）。
    pub(crate) fn revision_(&self) -> String {
        self.meta_
            .commit
            .as_ref()
            .map(|commit| commit.as_str().to_string())
            .unwrap_or_else(|| format!("v{}", self.id_))
    }
}

/// 把 Turso 错误转为 cidb 错误。
pub(crate) fn db_err_(error: turso::Error) -> DbError {
    DbError::database(error.to_string())
}
