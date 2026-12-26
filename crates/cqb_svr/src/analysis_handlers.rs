//! cqb_svr 的异步分析任务 HTTP 处理器。

use core::alloc::AllocatorClone;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::Ordering,
    time::SystemTime,
};

use abs_str::String as AbsString;
use axum::{
    extract::{Path as AxumPath, State},
    http::StatusCode,
    response::Response,
};

use cqb_http::server::{error_response, json_response, query_params};

use crate::{
    AppState_,
    http::{blocking_db_, db_error_response_},
    jobs::job_response_,
    util::now_secs_,
};

/// `GET /analysis/jobs/{job_id}`：查询任务状态。
pub(super) async fn handle_analysis_job_status_<A>(
    State(state): State<AppState_<A>>,
    AxumPath(job_id): AxumPath<String>,
) -> Response
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let map = match state.jobs_.inner_.jobs_.lock() {
        Ok(map) => map,
        Err(_) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "任务表锁不可用",
            );
        }
    };
    match map.get(job_id.as_str()) {
        Some(job) => job_response_(StatusCode::OK, job),
        None => error_response(StatusCode::NOT_FOUND, "找不到分析任务"),
    }
}

/// `GET /analysis/jobs/{job_id}/result`：读取已完成任务的 JSON/SARIF 结果。
pub(super) async fn handle_analysis_job_result_<A>(
    State(state): State<AppState_<A>>,
    AxumPath(job_id): AxumPath<String>,
    uri: axum::http::Uri,
) -> Response
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let query = query_params(uri.query(), A::clone(&state.jobs_.inner_.alloc_));
    let format = query
        .get("format")
        .map(|value| value.as_str())
        .unwrap_or("json");
    if !matches!(format, "json" | "sarif") {
        return error_response(
            StatusCode::BAD_REQUEST,
            "format 只支持 json 或 sarif",
        );
    }
    let path = {
        let map = match state.jobs_.inner_.jobs_.lock() {
            Ok(map) => map,
            Err(_) => {
                return error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "任务表锁不可用",
                );
            }
        };
        let Some(job) = map.get(job_id.as_str()) else {
            return error_response(StatusCode::NOT_FOUND, "找不到分析任务");
        };
        if job.status_.as_str() != "succeeded" {
            return error_response(StatusCode::CONFLICT, "分析任务尚未完成");
        }
        if format == "sarif" {
            job.sarif_path_.clone()
        } else {
            job.json_path_.clone()
        }
    };
    match fs::read(PathBuf::from(path.as_str())) {
        Ok(bytes) => json_response(StatusCode::OK, bytes),
        Err(error) => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("读取分析结果失败：{error}"),
        ),
    }
}

/// `DELETE /analysis/jobs/{job_id}`：请求取消任务。
pub(super) async fn handle_analysis_job_cancel_<A>(
    State(state): State<AppState_<A>>,
    AxumPath(job_id): AxumPath<String>,
) -> Response
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let snapshot = {
        let mut map = match state.jobs_.inner_.jobs_.lock() {
            Ok(map) => map,
            Err(_) => {
                return error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "任务表锁不可用",
                );
            }
        };
        let Some(job) = map.get_mut(job_id.as_str()) else {
            return error_response(StatusCode::NOT_FOUND, "找不到分析任务");
        };
        job.cancel_.store(true, Ordering::Relaxed);
        if matches!(job.status_.as_str(), "queued" | "running") {
            job.status_ = AbsString::from_str_in(
                "cancelled",
                A::clone(&state.jobs_.inner_.alloc_),
            );
            job.finished_at_ = Some(now_secs_());
        }
        job.clone()
    };
    job_response_(StatusCode::OK, &snapshot)
}

/// `GET /analysis/latest`：读取某版本最近缓存的分析 JSON。
pub(super) async fn handle_analysis_latest_<A>(
    State(state): State<AppState_<A>>,
    uri: axum::http::Uri,
) -> Response
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let query = query_params(uri.query(), A::clone(&state.jobs_.inner_.alloc_));
    let revision = query
        .get("revision")
        .map(|value| value.as_str().to_string());
    let version = match blocking_db_(state.db_.clone(), move |db| {
        db.version(revision.as_deref())
    })
    .await
    {
        Ok(version) => version,
        Err(error) => return db_error_response_(error),
    };
    let prefix = format!("v{}-", version.id);
    let mut best: Option<(SystemTime, PathBuf)> = None;
    if let Ok(entries) = fs::read_dir(&state.jobs_.inner_.analysis_dir_) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with(&prefix)
                || !name.ends_with(".json")
                || name.ends_with(".params.json")
                || name.ends_with(".contract.json")
            {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let replace = match &best {
                None => true,
                Some((best_time, _)) => modified > *best_time,
            };
            if replace {
                best = Some((modified, entry.path()));
            }
        }
    }
    match best {
        Some((_, path)) => match fs::read(&path) {
            Ok(bytes) => json_response(StatusCode::OK, bytes),
            Err(error) => error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("读取分析缓存失败：{error}"),
            ),
        },
        None => error_response(StatusCode::NOT_FOUND, "该版本尚无缓存分析报告"),
    }
}
