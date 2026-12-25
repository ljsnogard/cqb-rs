//! cqb_svr 的异步分析任务 HTTP 处理器。

use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
};

use axum::{
    body::Bytes,
    extract::{Path as AxumPath, State},
    http::StatusCode,
    response::Response,
};
use serde_json::{Value, json};

use crate::{
    AppState_, K_ALGORITHM_VERSION,
    http::{blocking_db_, db_error_response_, error_response_, json_response_, query_params_},
    jobs::{JobState_, JobTask_, job_response_, update_job_},
    util::{fnv1a_, now_secs_},
};

/// `POST /analysis/jobs`：提交或复用异步架构分析任务。
pub(super) async fn handle_analysis_job_create_(State(state): State<AppState_>, body: Bytes) -> Response {
    let value: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(error) => {
            return error_response_(
                StatusCode::BAD_REQUEST,
                &format!("分析请求不是有效 JSON：{error}"),
            );
        }
    };
    let Some(object) = value.as_object() else {
        return error_response_(StatusCode::BAD_REQUEST, "分析请求必须是 JSON 对象");
    };
    let revision = match object.get("revision") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(_) => {
            return error_response_(
                StatusCode::BAD_REQUEST,
                "revision 必须是字符串或 null",
            );
        }
    };
    let params = object
        .get("params")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !params.is_object() {
        return error_response_(StatusCode::BAD_REQUEST, "params 必须是 JSON 对象");
    }
    let contract = match object.get("contract") {
        None | Some(Value::Null) => None,
        Some(value @ Value::Object(_)) => Some(value.clone()),
        Some(_) => {
            return error_response_(
                StatusCode::BAD_REQUEST,
                "contract 必须是 JSON 对象或 null",
            );
        }
    };
    let params_text = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
    let contract_text = contract
        .as_ref()
        .and_then(|value| serde_json::to_string(value).ok())
        .unwrap_or_else(|| "null".to_string());
    let params_hash = fnv1a_(
        format!("{K_ALGORITHM_VERSION}|{params_text}|{contract_text}").as_bytes(),
    );
    let revision_for_db = revision.clone();
    let version = match blocking_db_(state.db_.clone(), move |db| {
        db.version(revision_for_db.as_deref())
    })
    .await
    {
        Ok(version) => version,
        Err(error) => return db_error_response_(error),
    };
    let version_id = version.id;
    let analysis_dir = state.jobs_.inner_.analysis_dir_.clone();
    if let Err(error) = fs::create_dir_all(&analysis_dir) {
        return error_response_(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("创建分析缓存目录失败：{error}"),
        );
    }
    let base = format!("v{version_id}-{params_hash}");
    let json_path = analysis_dir.join(format!("{base}.json"));
    let sarif_path = analysis_dir.join(format!("{base}.sarif"));
    let cached = json_path.exists() && sarif_path.exists();
    if let Ok(map) = state.jobs_.inner_.jobs_.lock()
        && let Some(existing) = map.values().find(|job| {
            job.version_id_ == version_id
                && job.params_hash_ == params_hash
                && matches!(job.status_.as_str(), "queued" | "running")
        })
    {
        return job_response_(StatusCode::ACCEPTED, existing);
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let job_id = format!(
        "job-{}",
        state
            .jobs_
            .inner_
            .next_id_
            .fetch_add(1, Ordering::Relaxed)
            + 1u64
    );
    let created_at = now_secs_();
    let state_entry = JobState_ {
        job_id_: job_id.clone(),
        status_: if cached {
            "succeeded".to_string()
        } else {
            "queued".to_string()
        },
        progress_: if cached { 100u8 } else { 0u8 },
        revision_: Some(format!("v{version_id}")),
        version_id_: version_id,
        params_hash_: params_hash.clone(),
        algorithm_version_: K_ALGORITHM_VERSION.to_string(),
        cached_: cached,
        error_: None,
        created_at_: created_at,
        started_at_: if cached { Some(created_at) } else { None },
        finished_at_: if cached { Some(created_at) } else { None },
        json_path_: json_path.to_string_lossy().to_string(),
        sarif_path_: sarif_path.to_string_lossy().to_string(),
        cancel_: Arc::clone(&cancel),
    };
    if cached {
        if let Ok(mut map) = state.jobs_.inner_.jobs_.lock() {
            map.insert(job_id, state_entry.clone());
        }
        return job_response_(StatusCode::OK, &state_entry);
    }
    let params_path = analysis_dir.join(format!("{base}.params.json"));
    let contract_path = contract
        .as_ref()
        .map(|_| analysis_dir.join(format!("{base}.contract.json")));
    if let Err(error) = fs::write(&params_path, params_text.as_bytes()) {
        return error_response_(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("写入分析参数失败：{error}"),
        );
    }
    if let Some(path) = &contract_path
        && let Err(error) = fs::write(path, contract_text.as_bytes())
    {
        let _ = fs::remove_file(&params_path);
        return error_response_(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("写入分析契约失败：{error}"),
        );
    }
    if let Ok(mut map) = state.jobs_.inner_.jobs_.lock() {
        map.insert(job_id.clone(), state_entry.clone());
    }
    let task = JobTask_ {
        job_id_: job_id.clone(),
        version_id_: version_id,
        params_path_: params_path,
        contract_path_: contract_path,
        cancel_: cancel,
        json_path_: json_path,
        sarif_path_: sarif_path,
        socket_: state.jobs_.inner_.socket_.clone(),
        cqb_graph_: state.jobs_.inner_.cqb_graph_.clone(),
    };
    let sent = state
        .jobs_
        .inner_
        .sender_
        .lock()
        .map(|sender| sender.send(task).is_ok())
        .unwrap_or(false);
    if !sent {
        update_job_(&state.jobs_.inner_.jobs_, &job_id, |state| {
            state.status_ = "failed".to_string();
            state.error_ = Some("无法提交分析任务到 worker".to_string());
            state.finished_at_ = Some(now_secs_());
        });
        return error_response_(
            StatusCode::INTERNAL_SERVER_ERROR,
            "无法提交分析任务到 worker",
        );
    }
    job_response_(StatusCode::ACCEPTED, &state_entry)
}

/// `GET /analysis/jobs/{job_id}`：查询任务状态。
pub(super) async fn handle_analysis_job_status_(
    State(state): State<AppState_>,
    AxumPath(job_id): AxumPath<String>,
) -> Response {
    let map = match state.jobs_.inner_.jobs_.lock() {
        Ok(map) => map,
        Err(_) => {
            return error_response_(
                StatusCode::INTERNAL_SERVER_ERROR,
                "任务表锁不可用",
            );
        }
    };
    match map.get(&job_id) {
        Some(job) => job_response_(StatusCode::OK, job),
        None => error_response_(StatusCode::NOT_FOUND, "找不到分析任务"),
    }
}

/// `GET /analysis/jobs/{job_id}/result`：读取已完成任务的 JSON/SARIF 结果。
pub(super) async fn handle_analysis_job_result_(
    State(state): State<AppState_>,
    AxumPath(job_id): AxumPath<String>,
    uri: axum::http::Uri,
) -> Response {
    let query = query_params_(uri.query());
    let format = query
        .get("format")
        .map(|value| value.as_str())
        .unwrap_or("json");
    if !matches!(format, "json" | "sarif") {
        return error_response_(
            StatusCode::BAD_REQUEST,
            "format 只支持 json 或 sarif",
        );
    }
    let path = {
        let map = match state.jobs_.inner_.jobs_.lock() {
            Ok(map) => map,
            Err(_) => {
                return error_response_(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "任务表锁不可用",
                );
            }
        };
        let Some(job) = map.get(&job_id) else {
            return error_response_(StatusCode::NOT_FOUND, "找不到分析任务");
        };
        if job.status_ != "succeeded" {
            return error_response_(StatusCode::CONFLICT, "分析任务尚未完成");
        }
        if format == "sarif" {
            job.sarif_path_.clone()
        } else {
            job.json_path_.clone()
        }
    };
    match fs::read(&path) {
        Ok(bytes) => json_response_(StatusCode::OK, bytes),
        Err(error) => error_response_(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("读取分析结果失败：{error}"),
        ),
    }
}

/// `DELETE /analysis/jobs/{job_id}`：请求取消任务。
pub(super) async fn handle_analysis_job_cancel_(
    State(state): State<AppState_>,
    AxumPath(job_id): AxumPath<String>,
) -> Response {
    let snapshot = {
        let mut map = match state.jobs_.inner_.jobs_.lock() {
            Ok(map) => map,
            Err(_) => {
                return error_response_(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "任务表锁不可用",
                );
            }
        };
        let Some(job) = map.get_mut(&job_id) else {
            return error_response_(StatusCode::NOT_FOUND, "找不到分析任务");
        };
        job.cancel_.store(true, Ordering::Relaxed);
        if matches!(job.status_.as_str(), "queued" | "running") {
            job.status_ = "cancelled".to_string();
            job.finished_at_ = Some(now_secs_());
        }
        job.clone()
    };
    job_response_(StatusCode::OK, &snapshot)
}

/// `GET /analysis/latest`：读取某版本最近缓存的分析 JSON。
pub(super) async fn handle_analysis_latest_(
    State(state): State<AppState_>,
    uri: axum::http::Uri,
) -> Response {
    let query = query_params_(uri.query());
    let revision = query.get("revision").cloned();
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
            Ok(bytes) => json_response_(StatusCode::OK, bytes),
            Err(error) => error_response_(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("读取分析缓存失败：{error}"),
            ),
        },
        None => error_response_(StatusCode::NOT_FOUND, "该版本尚无缓存分析报告"),
    }
}
