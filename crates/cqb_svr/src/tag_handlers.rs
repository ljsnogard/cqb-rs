//! cqb_svr 的标签列表、审核与缺失标签 HTTP 处理器。

use core::alloc::AllocatorClone;
use std::alloc::Global;

use axum::{
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::Response,
};
use cqb_core::indexing::{
    TagGapRequest, TagListRequest, TagOccurrenceRequest, TagReviewRequest,
    TagVocabularyLockRequest,
};
use cqb_http::server::{error_response, json_response};

use crate::{
    AppState_,
    http::{blocking_db_, db_error_response_},
};

/// `POST /tags`：列出标签及其审核状态。
pub(super) async fn handle_tag_list_<A>(State(state): State<AppState_<A>>, body: Bytes) -> Response
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let request: TagListRequest<Global> = match cqb_http::wire::decode_json(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    match blocking_db_(state.db_.clone(), move |db| db.tag_list(request)).await {
        Ok(response) => encode_response_(response),
        Err(error) => db_error_response_(error),
    }
}

/// `POST /tags/review`：批准、锁定或删除标签。
pub(super) async fn handle_tag_review_<A>(State(state): State<AppState_<A>>, body: Bytes) -> Response
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let request: TagReviewRequest<Global> = match cqb_http::wire::decode_json(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    match blocking_db_(state.db_.clone(), move |db| db.tag_review(request)).await {
        Ok(response) => encode_response_(response),
        Err(error) => db_error_response_(error),
    }
}

/// `POST /tags/gaps`：查找缺少要求元标签的符号。
pub(super) async fn handle_tag_gaps_<A>(State(state): State<AppState_<A>>, body: Bytes) -> Response
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let request: TagGapRequest<Global> = match cqb_http::wire::decode_json(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    match blocking_db_(state.db_.clone(), move |db| db.tag_gaps(request)).await {
        Ok(response) => encode_response_(response),
        Err(error) => db_error_response_(error),
    }
}


/// `POST /tags/lock`：锁定或解锁用户标签词汇表。
pub(super) async fn handle_tag_lock_<A>(State(state): State<AppState_<A>>, body: Bytes) -> Response
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let request: TagVocabularyLockRequest = match cqb_http::wire::decode_json(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    match blocking_db_(state.db_.clone(), move |db| db.tag_vocabulary_lock(request)).await {
        Ok(response) => encode_response_(response),
        Err(error) => db_error_response_(error),
    }
}

/// `POST /tags/occurrences`：查询用户标签出现位置。
pub(super) async fn handle_tag_occurrences_<A>(
    State(state): State<AppState_<A>>,
    body: Bytes,
) -> Response
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let request: TagOccurrenceRequest<Global> = match cqb_http::wire::decode_json(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    match blocking_db_(state.db_.clone(), move |db| db.tag_occurrences(request)).await {
        Ok(response) => encode_response_(response),
        Err(error) => db_error_response_(error),
    }
}

/// 把标签协议响应编码为 JSON HTTP 响应。
fn encode_response_<T: abs_denco::message::TrEncode>(response: T) -> Response {
    match cqb_http::wire::encode_json(&response) {
        Ok(body) => json_response(StatusCode::OK, body),
        Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}
