//! 通过 `cqb_svr.http.uds` 提交索引更新的异步 HTTP 客户端。

use core::alloc::Allocator;
use std::path::Path;

use cqb_core::indexing::{IndexRequest, IndexResponse};
use cqb_http::client::UdsClient;

/// 把完整快照或增量请求通过 HTTP 提交给 cqb_svr。
pub(crate) async fn send_index_request_<A: Allocator + Clone>(
    socket: &Path,
    request: &IndexRequest<A>,
    alloc: &A,
) -> Result<IndexResponse<A>, String> {
    let body = cqb_http::wire::encode_json(request).map_err(|error| error.to_string())?;
    let client = UdsClient::new(socket);
    let response = client
        .post("/index", &body)
        .await
        .map_err(|error| error.to_string())?;
    if !(200u16..300u16).contains(&response.status) {
        // HTTP 响应体错误文本属于外部网络边界，保留 std `String` 拼接错误消息。
        let text = String::from_utf8_lossy(&response.body);
        return Err(format!("cqb_svr 返回 HTTP {}：{text}", response.status));
    }
    cqb_http::wire::decode_json::<IndexResponse<A>>(&response.body, A::clone(alloc))
        .map_err(|error| error.to_string())
}
