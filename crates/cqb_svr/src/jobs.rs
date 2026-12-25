//! cqb_svr 的异步分析任务状态与 worker 调度。

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64},
        mpsc,
    },
    thread,
};

use axum::{http::StatusCode, response::Response};
use serde_json::{Value, json};

use cqb_http::server::{error_response, json_response};

use crate::analysis_task::run_analysis_task_;

/// 异步分析任务状态。
///
/// @ability serve
/// @domain service
/// @layer service_layer
#[derive(Clone)]
pub(super) struct JobState_ {
    pub(super) job_id_: String,
    pub(super) status_: String,
    pub(super) progress_: u8,
    pub(super) revision_: Option<String>,
    pub(super) version_id_: u64,
    pub(super) params_hash_: String,
    pub(super) algorithm_version_: String,
    pub(super) cached_: bool,
    pub(super) error_: Option<String>,
    pub(super) created_at_: u64,
    pub(super) started_at_: Option<u64>,
    pub(super) finished_at_: Option<u64>,
    pub(super) json_path_: String,
    pub(super) sarif_path_: String,
    pub(super) cancel_: Arc<AtomicBool>,
}

/// 发往分析 worker 的任务。
///
/// @ability serve
/// @domain service
/// @layer service_layer
pub(super) struct JobTask_ {
    pub(super) job_id_: String,
    pub(super) version_id_: u64,
    pub(super) params_path_: PathBuf,
    pub(super) contract_path_: Option<PathBuf>,
    pub(super) cancel_: Arc<AtomicBool>,
    pub(super) json_path_: PathBuf,
    pub(super) sarif_path_: PathBuf,
    pub(super) socket_: PathBuf,
    pub(super) cqb_graph_: PathBuf,
}

/// 分析任务管理器。
///
/// @ability serve
/// @domain service
/// @layer service_layer
#[derive(Clone)]
pub(super) struct AnalysisJobs_ {
    pub(super) inner_: Arc<AnalysisJobsInner_>,
}

/// 分析任务管理器共享状态。
///
/// @ability serve
/// @domain service
/// @layer service_layer
pub(super) struct AnalysisJobsInner_ {
    pub(super) jobs_: Arc<Mutex<BTreeMap<String, JobState_>>>,
    pub(super) next_id_: AtomicU64,
    pub(super) sender_: Mutex<mpsc::Sender<JobTask_>>,
    pub(super) analysis_dir_: PathBuf,
    pub(super) socket_: PathBuf,
    pub(super) cqb_graph_: PathBuf,
}

impl AnalysisJobs_ {
    /// 创建任务管理器并启动独立分析 worker 线程。
    pub(super) fn new_(analysis_dir_: PathBuf, socket_: PathBuf, cqb_graph_: PathBuf) -> Self {
        let (sender, receiver) = mpsc::channel::<JobTask_>();
        let jobs: Arc<Mutex<BTreeMap<String, JobState_>>> =
            Arc::new(Mutex::new(BTreeMap::new()));
        let worker_jobs = Arc::clone(&jobs);
        let _ = thread::Builder::new()
            .name("cqb-analysis".to_string())
            .spawn(move || {
                while let Ok(task) = receiver.recv() {
                    run_analysis_task_(&task, &worker_jobs);
                }
            });
        Self {
            inner_: Arc::new(AnalysisJobsInner_ {
                jobs_: jobs,
                next_id_: AtomicU64::new(0),
                sender_: Mutex::new(sender),
                analysis_dir_,
                socket_,
                cqb_graph_,
            }),
        }
    }
}

/// 更新任务状态。
pub(super) fn update_job_(
    jobs_: &Arc<Mutex<BTreeMap<String, JobState_>>>,
    job_id_: &str,
    update_: impl FnOnce(&mut JobState_),
) {
    if let Ok(mut map) = jobs_.lock()
        && let Some(state) = map.get_mut(job_id_)
    {
        update_(state);
    }
}

/// 把任务状态编码为 JSON 值。
pub(super) fn job_value_(state_: &JobState_) -> Value {
    json!({
        "job_id": state_.job_id_,
        "status": state_.status_,
        "progress": state_.progress_,
        "revision": state_.revision_,
        "version_id": state_.version_id_,
        "params_hash": state_.params_hash_,
        "algorithm_version": state_.algorithm_version_,
        "cached": state_.cached_,
        "error": state_.error_,
        "created_at": state_.created_at_,
        "started_at": state_.started_at_,
        "finished_at": state_.finished_at_,
    })
}

/// 向客户端返回任务 JSON。
pub(super) fn job_response_(status: StatusCode, state_: &JobState_) -> Response {
    match serde_json::to_vec(&job_value_(state_)) {
        Ok(body) => json_response(status, body),
        Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}
