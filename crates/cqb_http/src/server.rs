//! axum 服务端的通用 HTTP 响应与查询参数辅助。
//!
//! 与 cidb 业务相关的错误映射（`db_error_response`）和阻塞数据库调用留在
//! `cqb_svr`；这里只放与业务无关的响应构造与查询字符串解析。

use core::alloc::AllocatorClone;
use std::{alloc::Global, collections::HashMap};

use abs_str::String as AbsString;
use axum::{
    http::{StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use cqb_core::indexing::ErrorResponse;

use crate::wire;

/// 构造 `application/json` 响应。
pub fn json_response(status: StatusCode, body: Vec<u8>) -> Response {
    (
        status,
        [(CONTENT_TYPE, "application/json; charset=utf-8")],
        body,
    )
        .into_response()
}

/// 构造 JSON 错误响应；编码失败时回退到固定的内部错误 JSON。
pub fn error_response(status: StatusCode, message: &str) -> Response {
    let response = ErrorResponse {
        error: AbsString::from_str_in(message, Global),
    };
    match wire::encode_json(&response) {
        Ok(body) => json_response(status, body),
        Err(_) => json_response(status, b"{\"error\":\"internal error\"}".to_vec()),
    }
}

/// 解析简单的查询字符串（用于 `?format=`、`?revision=`）。
///
/// 支持 `%XX` 百分号编码、`+` 空格与无值参数；同名参数后者覆盖前者。键、值、哈希表
/// 与解码缓冲都使用调用方注入的 allocator。
pub fn query_params<A>(
    query: Option<&str>,
    alloc: A,
) -> HashMap<AbsString<A>, AbsString<A>, std::collections::hash_map::RandomState, A>
where
    A: AllocatorClone,
{
    let mut out = HashMap::new_in(A::clone(&alloc));
    let Some(query) = query else {
        return out;
    };
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        out.insert(decode_query_(key, &alloc), decode_query_(value, &alloc));
    }
    out
}

/// 解码一个查询键或值（`%XX` 与 `+`）。
fn decode_query_<A>(text: &str, alloc_: &A) -> AbsString<A>
where
    A: AllocatorClone,
{
    let mut bytes = Vec::new_in(A::clone(alloc_));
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
    let text = String::from_utf8_lossy(&bytes);
    AbsString::from_str_in(&text, A::clone(alloc_))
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
        let params = query_params(Some("format=json&revision=v1%2B2&flag"), Global);
        assert_eq!(params.get("format").map(|value| value.as_str()), Some("json"));
        assert_eq!(params.get("revision").map(|value| value.as_str()), Some("v1+2"));
        assert_eq!(params.get("flag").map(|value| value.as_str()), Some(""));
    }

    /// 测试目标：错误响应返回 JSON 内容与 `application/json` 头。
    /// Test goal: an error response carries JSON content and an `application/json` header.
    ///
    /// - 手段：调用 `error_response(StatusCode::BAD_REQUEST, "bad")` 并读取响应体与
    ///   `Content-Type`。
    /// - 判定：状态码为 400，JSON 体包含 `"bad"`，`Content-Type` 为
    ///   `application/json; charset=utf-8`。
    /// - Method: call `error_response(StatusCode::BAD_REQUEST, "bad")` and inspect the
    ///   response body and `Content-Type`.
    /// - Verdict: status is 400, the JSON body contains `"bad"`, and `Content-Type` is
    ///   `application/json; charset=utf-8`.
    #[compio::test]
    async fn error_response_encodes_message_() {
        use http_body_util::BodyExt;

        let response = error_response(StatusCode::BAD_REQUEST, "bad");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/json; charset=utf-8")
        );
        let body = response
            .into_body()
            .collect()
            .await
            .expect("响应体应可读取")
            .to_bytes();
        assert!(String::from_utf8_lossy(&body).contains("\"bad\""));
    }
}
