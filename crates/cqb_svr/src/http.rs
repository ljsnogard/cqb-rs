//! cqb_svr 的 cidb 错误映射与阻塞数据库调用辅助。

use axum::{http::StatusCode, response::Response};
use cidb::{DbError, IndexDb};
use compio::runtime::spawn_blocking;
use cqb_http::server::error_response;

/// 请求体上限（byte）：足够容纳一次较大的索引快照或增量。
pub(super) const K_MAX_BODY_BYTES: usize = 64usize * 1024usize * 1024usize;

/// 把 cidb 错误映射为 HTTP 响应。
pub(super) fn db_error_response_(error: DbError) -> Response {
    let status = match error {
        DbError::InvalidQuery(_) | DbError::VersionNotFound(_) | DbError::BaseMismatch { .. } => {
            StatusCode::BAD_REQUEST
        }
        DbError::NotIndexed => StatusCode::CONFLICT,
        DbError::Database(_) | DbError::Closed => StatusCode::INTERNAL_SERVER_ERROR,
    };
    error_response(status, &error.to_string())
}

/// 在 compio 阻塞线程池中调用 cidb。
pub(super) async fn blocking_db_<T: Send + 'static>(
    db: IndexDb,
    work: impl FnOnce(IndexDb) -> Result<T, DbError> + Send + 'static,
) -> Result<T, DbError> {
    match spawn_blocking(move || work(db)).await {
        Ok(result) => result,
        Err(error) => Err(DbError::database(format!("cidb 任务失败：{error}"))),
    }
}
