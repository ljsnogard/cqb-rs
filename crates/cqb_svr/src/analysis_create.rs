//! cqb_svr 的异步分析任务创建处理器。

use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use axum::{
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::Response,
};
use serde_json::{Value, json};

use cqb_http::server::error_response;

use crate::{
    AppState_, K_ALGORITHM_VERSION,
    http::{blocking_db_, db_error_response_},
    jobs::{JobState_, JobTask_, job_response_, update_job_},
    util::{fnv1a_, now_secs_},
};

/// `POST /analysis/jobs`：提交或复用异步架构分析任务。
pub(super) async fn handle_analysis_job_create_(State(state): State<AppState_>, body: Bytes) -> Response {
    let value: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(error) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                &format!("分析请求不是有效 JSON：{error}"),
            );
        }
    };
    let Some(object) = value.as_object() else {
        return error_response(StatusCode::BAD_REQUEST, "分析请求必须是 JSON 对象");
    };
    let revision = match object.get("revision") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(_) => {
            return error_response(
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
        return error_response(StatusCode::BAD_REQUEST, "params 必须是 JSON 对象");
    }
    let contract = match object.get("contract") {
        None | Some(Value::Null) => None,
        Some(value @ Value::Object(_)) => Some(value.clone()),
        Some(_) => {
            return error_response(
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
        return error_response(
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
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("写入分析参数失败：{error}"),
        );
    }
    if let Some(path) = &contract_path
        && let Err(error) = fs::write(path, contract_text.as_bytes())
    {
        let _ = fs::remove_file(&params_path);
        return error_response(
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
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "无法提交分析任务到 worker",
        );
    }
    job_response_(StatusCode::ACCEPTED, &state_entry)
}
