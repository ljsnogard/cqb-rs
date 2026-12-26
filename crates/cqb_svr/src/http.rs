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

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：cidb 错误按类别映射到 400/409/500 HTTP 状态码。
    /// Test goal: cidb errors map by category to 400/409/500 HTTP status codes.
    ///
    /// - 手段：对 `InvalidQuery`、`VersionNotFound`、`BaseMismatch`、`NotIndexed`、`Closed`
    ///   与 `Database` 调用 `db_error_response_`。
    /// - 判定：前三者为 400，`NotIndexed` 为 409，其余为 500。
    /// - Method: call `db_error_response_` for `InvalidQuery`, `VersionNotFound`,
    ///   `BaseMismatch`, `NotIndexed`, `Closed` and `Database`.
    /// - Verdict: the first three map to 400, `NotIndexed` to 409 and the rest to 500.
    #[test]
    fn db_error_response_maps_status_codes_() {
        assert_eq!(
            db_error_response_(DbError::InvalidQuery("bad".to_string())).status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            db_error_response_(DbError::VersionNotFound("v9".to_string())).status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            db_error_response_(DbError::BaseMismatch {
                expected: "a".to_string(),
                actual: None,
            })
            .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            db_error_response_(DbError::NotIndexed).status(),
            StatusCode::CONFLICT
        );
        assert_eq!(
            db_error_response_(DbError::Closed).status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(
            db_error_response_(DbError::Database("db".to_string())).status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }
}
