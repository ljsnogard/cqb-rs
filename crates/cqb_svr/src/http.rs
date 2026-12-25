//! cqb_svr 的 HTTP 响应与阻塞数据库调用辅助。

use std::{alloc::Global, collections::HashMap};

use abs_str::String as AbsString;
use axum::{
    http::{StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use cidb::{DbError, IndexDb};
use compio::runtime::spawn_blocking;
use cqb_core::indexing::ErrorResponse;

use cqb_http::wire;

/// 请求体上限（byte）：足够容纳一次较大的索引快照或增量。
pub(super) const K_MAX_BODY_BYTES: usize = 64usize * 1024usize * 1024usize;

/// 构造 JSON 响应。
pub(super) fn json_response_(status: StatusCode, body: Vec<u8>) -> Response {
    (
        status,
        [(CONTENT_TYPE, "application/json; charset=utf-8")],
        body,
    )
        .into_response()
}

/// 构造 JSON 错误响应。
pub(super) fn error_response_(status: StatusCode, message: &str) -> Response {
    let response = ErrorResponse {
        error: AbsString::from_str_in(message, Global),
    };
    match wire::encode_json(&response) {
        Ok(body) => json_response_(status, body),
        Err(_) => json_response_(status, b"{\"error\":\"internal error\"}".to_vec()),
    }
}

/// 把 cidb 错误映射为 HTTP 响应。
pub(super) fn db_error_response_(error: DbError) -> Response {
    let status = match error {
        DbError::InvalidQuery(_) | DbError::VersionNotFound(_) | DbError::BaseMismatch { .. } => {
            StatusCode::BAD_REQUEST
        }
        DbError::NotIndexed => StatusCode::CONFLICT,
        DbError::Database(_) | DbError::Closed => StatusCode::INTERNAL_SERVER_ERROR,
    };
    error_response_(status, &error.to_string())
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

/// 解析简单的查询字符串（用于 `?format=`、`?revision=`）。
pub(super) fn query_params_(query_: Option<&str>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(query) = query_ else {
        return out;
    };
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let decode = |text: &str| -> String {
            let mut bytes = Vec::new();
            let mut chars = text.bytes();
            while let Some(byte) = chars.next() {
                match byte {
                    b'%' => {
                        let first = chars.next();
                        let second = chars.next();
                        if let (Some(first), Some(second)) = (first, second) {
                            let hex = [first, second];
                            if let Ok(text) = std::str::from_utf8(&hex)
                                && let Ok(value) = u8::from_str_radix(text, 16)
                            {
                                bytes.push(value);
                                continue;
                            }
                        }
                        bytes.push(b'%');
                    }
                    b'+' => bytes.push(b' '),
                    other => bytes.push(other),
                }
            }
            String::from_utf8_lossy(&bytes).to_string()
        };
        out.insert(decode(key), decode(value));
    }
    out
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：查询字符串解析支持百分号编码、加号与无值参数。
    /// Test goal: query-string parsing supports percent-encoding, plus signs and valueless
    /// parameters.
    ///
    /// - 手段：解析 `format=json&revision=v1%2B2&flag`。
    /// - 判定：`format` 为 `json`，`revision` 解码为 `v1+2`，`flag` 的值是空字符串。
    /// - Method: parse `format=json&revision=v1%2B2&flag`.
    /// - Verdict: `format` is `json`, `revision` decodes to `v1+2`, and `flag` has an empty
    ///   value.
    #[test]
    fn query_params_decodes_encoded_values_() {
        let params = query_params_(Some("format=json&revision=v1%2B2&flag"));
        assert_eq!(params.get("format").map(String::as_str), Some("json"));
        assert_eq!(params.get("revision").map(String::as_str), Some("v1+2"));
        assert_eq!(params.get("flag").map(String::as_str), Some(""));
    }
}
