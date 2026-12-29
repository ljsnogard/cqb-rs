//! cqb_svr 的索引、查询、历史、依赖与健康检查处理器及路由。

use core::alloc::AllocatorClone;
use std::alloc::Global;

use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
    response::Response,
    routing::{get, post},
};
use cidb::IndexDb;
use cqb_core::indexing::{DepsRequest, HistoryRequest, IndexRequest, QueryRequest};
use cqb_http::server::{error_response, json_response};

use crate::{
    AppState_,
    analysis_create::handle_analysis_job_create_,
    analysis_handlers::{
        handle_analysis_job_cancel_, handle_analysis_job_result_, handle_analysis_job_status_,
        handle_analysis_latest_,
    },
    http::{K_MAX_BODY_BYTES, blocking_db_, db_error_response_},
    jobs::AnalysisJobs_,
    target_handlers::handle_targets_,
    tag_handlers::{
        handle_tag_gaps_, handle_tag_list_, handle_tag_lock_, handle_tag_occurrences_,
        handle_tag_review_,
    },
};

/// `POST /index`：应用 rs_scan 提交的快照或增量。
async fn handle_index_<A>(State(state): State<AppState_<A>>, body: Bytes) -> Response
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let request: IndexRequest<Global> = match cqb_http::wire::decode_json(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    let result = match request {
        IndexRequest::Snapshot(snapshot) => {
            blocking_db_(state.db_.clone(), move |db| db.apply_snapshot(snapshot)).await
        }
        IndexRequest::Delta(delta) => {
            blocking_db_(state.db_.clone(), move |db| db.apply_delta(delta)).await
        }
    };
    match result {
        Ok(response) => match cqb_http::wire::encode_json(&response) {
            Ok(body) => json_response(StatusCode::OK, body),
            Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
        },
        Err(error) => db_error_response_(error),
    }
}

/// `POST /query`：解析文本查询或直接接收 `QuerySpec`，返回当前/历史版本结果。
async fn handle_query_<A>(State(state): State<AppState_<A>>, body: Bytes) -> Response
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let request: QueryRequest<Global> = match cqb_http::wire::decode_json(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    let (mut spec, original_query) = match (request.query, request.spec) {
        (Some(text), None) => {
            let spec = match cqb_query::parse_query(text.as_str()) {
                Ok(spec) => spec,
                Err(error) => {
                    return error_response(StatusCode::BAD_REQUEST, &error.to_string());
                }
            };
            (spec, Some(text))
        }
        (None, Some(spec)) => (spec, None),
        (Some(_), Some(_)) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                "query 与 spec 只能提供一个",
            );
        }
        (None, None) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                "缺少 query 或 spec",
            );
        }
    };
    if let Some(revision) = request.revision {
        spec.revision = Some(revision);
    }
    if let Some(limit) = request.limit {
        spec.limit = Some(limit);
    }
    if let Some(offset) = request.offset {
        spec.offset = Some(offset);
    }
    match blocking_db_(state.db_.clone(), move |db| db.search(spec)).await {
        Ok(mut response) => {
            response.query = original_query;
            match cqb_http::wire::encode_json(&response) {
                Ok(body) => json_response(StatusCode::OK, body),
                Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
            }
        }
        Err(error) => db_error_response_(error),
    }
}

/// `POST /history`：查询一个符号跨版本的历史。
async fn handle_history_<A>(State(state): State<AppState_<A>>, body: Bytes) -> Response
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let request: HistoryRequest<Global> = match cqb_http::wire::decode_json(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    match blocking_db_(state.db_.clone(), move |db| db.history(request)).await {
        Ok(response) => match cqb_http::wire::encode_json(&response) {
            Ok(body) => json_response(StatusCode::OK, body),
            Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
        },
        Err(error) => db_error_response_(error),
    }
}

/// `POST /deps`：查询任意度数的依赖路径（最短度数 BFS，支持方向、种类、深度与外部 crate）。
async fn handle_deps_<A>(State(state): State<AppState_<A>>, body: Bytes) -> Response
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let request: DepsRequest<Global> = match cqb_http::wire::decode_json(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    match blocking_db_(state.db_.clone(), move |db| db.deps(request)).await {
        Ok(response) => match cqb_http::wire::encode_json(&response) {
            Ok(body) => json_response(StatusCode::OK, body),
            Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
        },
        Err(error) => db_error_response_(error),
    }
}

/// `GET /health`：返回当前版本、索引状态与符号/关系数。
async fn handle_health_<A>(State(state): State<AppState_<A>>) -> Response
where
    A: AllocatorClone + Send + Sync + 'static,
{
    match blocking_db_(state.db_.clone(), move |db| db.health()).await {
        Ok(response) => match cqb_http::wire::encode_json(&response) {
            Ok(body) => json_response(StatusCode::OK, body),
            Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
        },
        Err(error) => db_error_response_(error),
    }
}

/// 构造路由。
pub(super) fn build_router_<A>(db: IndexDb, jobs: AnalysisJobs_<A>) -> Router
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let state = AppState_ {
        db_: db,
        jobs_: jobs,
    };
    Router::new()
        .route("/index", post(handle_index_::<A>))
        .route("/query", post(handle_query_::<A>))
        .route("/history", post(handle_history_::<A>))
        .route("/deps", post(handle_deps_::<A>))
        .route("/targets", post(handle_targets_::<A>))
        .route("/tags", post(handle_tag_list_::<A>))
        .route("/tags/review", post(handle_tag_review_::<A>))
        .route("/tags/lock", post(handle_tag_lock_::<A>))
        .route("/tags/occurrences", post(handle_tag_occurrences_::<A>))
        .route("/tags/gaps", post(handle_tag_gaps_::<A>))
        .route("/analysis/jobs", post(handle_analysis_job_create_::<A>))
        .route(
            "/analysis/jobs/{job_id}",
            get(handle_analysis_job_status_::<A>).delete(handle_analysis_job_cancel_::<A>),
        )
        .route(
            "/analysis/jobs/{job_id}/result",
            get(handle_analysis_job_result_::<A>),
        )
        .route("/analysis/latest", get(handle_analysis_latest_::<A>))
        .route("/health", get(handle_health_::<A>))
        .layer(DefaultBodyLimit::max(K_MAX_BODY_BYTES))
        .with_state(state)
}
