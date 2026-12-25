//! cqb_svr：通过 UDS 提供面向 coding agent 的 HTTP/JSON 代码搜索服务。
//!
//! 数据访问全部经过 `cidb` 的类型化 API；本服务只处理 HTTP、查询语法解析、协议编解码
//! 与 rs_scan 子进程生命周期，不直接接触 Turso、表或 SQL。

mod wire;

use std::{
    alloc::Global,
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use abs_str::String as AbsString;
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path as AxumPath, State},
    http::{StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use cidb::{DbError, IndexDb};
use compio::{net::UnixListener, runtime::spawn_blocking};
use cqb_core::indexing::{
    DepsRequest, ErrorResponse, HistoryRequest, IndexRequest, QueryRequest,
};
use serde_json::{Value, json};

/// 请求体上限（byte）：足够容纳一次较大的索引快照或增量。
const K_MAX_BODY_BYTES: usize = 64usize * 1024usize * 1024usize;

/// 数据库文件在 `.cqb/` 下的相对路径。
const K_DB_FILE: &str = "cidb.db";

/// 分析算法与报告版本。
const K_ALGORITHM_VERSION: &str = "cqb-analysis/1";

/// HTTP 服务状态。
///
/// @ability serve
/// @domain service
/// @layer service_layer
#[derive(Clone)]
struct AppState_ {
    /// cidb 数据库句柄。
    db_: IndexDb,
    /// 异步分析任务管理器。
    jobs_: AnalysisJobs_,
}

/// 构造 JSON 响应。
fn json_response_(status: StatusCode, body: Vec<u8>) -> Response {
    (
        status,
        [(CONTENT_TYPE, "application/json; charset=utf-8")],
        body,
    )
        .into_response()
}

/// 构造 JSON 错误响应。
fn error_response_(status: StatusCode, message: &str) -> Response {
    let response = ErrorResponse {
        error: AbsString::from_str_in(message, Global),
    };
    match wire::encode_json_(&response) {
        Ok(body) => json_response_(status, body),
        Err(_) => json_response_(status, b"{\"error\":\"internal error\"}".to_vec()),
    }
}

/// 把 cidb 错误映射为 HTTP 响应。
fn db_error_response_(error: DbError) -> Response {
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
async fn blocking_db_<T: Send + 'static>(
    db: IndexDb,
    work: impl FnOnce(IndexDb) -> Result<T, DbError> + Send + 'static,
) -> Result<T, DbError> {
    match spawn_blocking(move || work(db)).await {
        Ok(result) => result,
        Err(error) => Err(DbError::database(format!("cidb 任务失败：{error}"))),
    }
}

/// 当前 Unix 秒。
fn now_secs_() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// 计算稳定的 FNV-1a 哈希文本。
fn fnv1a_(bytes_: &[u8]) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for &byte in bytes_ {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3u64);
    }
    format!("{hash:016x}")
}

/// 异步分析任务状态。
///
/// @ability serve
/// @domain service
/// @layer service_layer
#[derive(Clone)]
struct JobState_ {
    job_id_: String,
    status_: String,
    progress_: u8,
    revision_: Option<String>,
    version_id_: u64,
    params_hash_: String,
    algorithm_version_: String,
    cached_: bool,
    error_: Option<String>,
    created_at_: u64,
    started_at_: Option<u64>,
    finished_at_: Option<u64>,
    json_path_: String,
    sarif_path_: String,
    cancel_: Arc<AtomicBool>,
}

/// 发往分析 worker 的任务。
///
/// @ability serve
/// @domain service
/// @layer service_layer
struct JobTask_ {
    job_id_: String,
    version_id_: u64,
    params_path_: PathBuf,
    contract_path_: Option<PathBuf>,
    cancel_: Arc<AtomicBool>,
    json_path_: PathBuf,
    sarif_path_: PathBuf,
    socket_: PathBuf,
    cqb_graph_: PathBuf,
}

/// 分析任务管理器。
///
/// @ability serve
/// @domain service
/// @layer service_layer
#[derive(Clone)]
struct AnalysisJobs_ {
    inner_: Arc<AnalysisJobsInner_>,
}

/// 分析任务管理器共享状态。
///
/// @ability serve
/// @domain service
/// @layer service_layer
struct AnalysisJobsInner_ {
    jobs_: Arc<Mutex<BTreeMap<String, JobState_>>>,
    next_id_: AtomicU64,
    sender_: Mutex<mpsc::Sender<JobTask_>>,
    analysis_dir_: PathBuf,
    socket_: PathBuf,
    cqb_graph_: PathBuf,
}

impl AnalysisJobs_ {
    /// 创建任务管理器并启动独立分析 worker 线程。
    fn new_(analysis_dir_: PathBuf, socket_: PathBuf, cqb_graph_: PathBuf) -> Self {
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

/// 解析简单的查询字符串（用于 `?format=`、`?revision=`）。
fn query_params_(query_: Option<&str>) -> HashMap<String, String> {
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

/// 更新任务状态。
fn update_job_(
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

/// 执行一个异步分析任务（在独立 worker 线程中运行 cqb_graph）。
fn run_analysis_task_(
    task_: &JobTask_,
    jobs_: &Arc<Mutex<BTreeMap<String, JobState_>>>,
) {
    if task_.cancel_.load(Ordering::Relaxed) {
        update_job_(jobs_, &task_.job_id_, |state| {
            state.status_ = "cancelled".to_string();
            state.finished_at_ = Some(now_secs_());
        });
        let _ = fs::remove_file(&task_.params_path_);
        if let Some(path) = &task_.contract_path_ {
            let _ = fs::remove_file(path);
        }
        return;
    }
    update_job_(jobs_, &task_.job_id_, |state| {
        state.status_ = "running".to_string();
        state.progress_ = 5u8;
        state.started_at_ = Some(now_secs_());
    });
    let mut command = Command::new(&task_.cqb_graph_);
    command
        .arg("--socket")
        .arg(&task_.socket_)
        .arg("--no-svg")
        .arg("--report")
        .arg(&task_.json_path_)
        .arg("--format")
        .arg("both")
        .arg("--params")
        .arg(&task_.params_path_)
        .arg("--rev")
        .arg(format!("v{}", task_.version_id_));
    if let Some(contract) = &task_.contract_path_ {
        command.arg("--contract").arg(contract);
    }
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            update_job_(jobs_, &task_.job_id_, |state| {
                state.status_ = "failed".to_string();
                state.error_ = Some(format!(
                    "无法启动 cqb_graph {}：{error}",
                    task_.cqb_graph_.display()
                ));
                state.finished_at_ = Some(now_secs_());
            });
            let _ = fs::remove_file(&task_.params_path_);
            if let Some(path) = &task_.contract_path_ {
                let _ = fs::remove_file(path);
            }
            return;
        }
    };
    let exit_status = loop {
        if task_.cancel_.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            update_job_(jobs_, &task_.job_id_, |state| {
                state.status_ = "cancelled".to_string();
                state.finished_at_ = Some(now_secs_());
            });
            let _ = fs::remove_file(&task_.params_path_);
            if let Some(path) = &task_.contract_path_ {
                let _ = fs::remove_file(path);
            }
            return;
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(Duration::from_millis(100)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                update_job_(jobs_, &task_.job_id_, |state| {
                    state.status_ = "failed".to_string();
                    state.error_ = Some(format!("等待 cqb_graph 失败：{error}"));
                    state.finished_at_ = Some(now_secs_());
                });
                let _ = fs::remove_file(&task_.params_path_);
                if let Some(path) = &task_.contract_path_ {
                    let _ = fs::remove_file(path);
                }
                return;
            }
        }
    };
    let _ = fs::remove_file(&task_.params_path_);
    if let Some(path) = &task_.contract_path_ {
        let _ = fs::remove_file(path);
    }
    if task_.cancel_.load(Ordering::Relaxed) {
        update_job_(jobs_, &task_.job_id_, |state| {
            state.status_ = "cancelled".to_string();
            state.finished_at_ = Some(now_secs_());
        });
        return;
    }
    if exit_status.success()
        && task_.json_path_.exists()
        && task_.sarif_path_.exists()
    {
        update_job_(jobs_, &task_.job_id_, |state| {
            state.status_ = "succeeded".to_string();
            state.progress_ = 100u8;
            state.finished_at_ = Some(now_secs_());
        });
    } else {
        update_job_(jobs_, &task_.job_id_, |state| {
            state.status_ = "failed".to_string();
            state.error_ = Some(format!(
                "cqb_graph 退出码 {:?}",
                exit_status.code()
            ));
            state.finished_at_ = Some(now_secs_());
        });
    }
}

/// 把任务状态编码为 JSON 值。
fn job_value_(state_: &JobState_) -> Value {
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
fn job_response_(status: StatusCode, state_: &JobState_) -> Response {
    match serde_json::to_vec(&job_value_(state_)) {
        Ok(body) => json_response_(status, body),
        Err(error) => error_response_(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

/// `POST /analysis/jobs`：提交或复用异步架构分析任务。
async fn handle_analysis_job_create_(State(state): State<AppState_>, body: Bytes) -> Response {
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
async fn handle_analysis_job_status_(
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
async fn handle_analysis_job_result_(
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
async fn handle_analysis_job_cancel_(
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
async fn handle_analysis_latest_(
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

/// `POST /index`：应用 rs_scan 提交的快照或增量。
async fn handle_index_(State(state): State<AppState_>, body: Bytes) -> Response {
    let request: IndexRequest<Global> = match wire::decode_json_(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response_(StatusCode::BAD_REQUEST, &error),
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
        Ok(response) => match wire::encode_json_(&response) {
            Ok(body) => json_response_(StatusCode::OK, body),
            Err(error) => error_response_(StatusCode::INTERNAL_SERVER_ERROR, &error),
        },
        Err(error) => db_error_response_(error),
    }
}

/// `POST /query`：解析文本查询或直接接收 `QuerySpec`，返回当前/历史版本结果。
async fn handle_query_(State(state): State<AppState_>, body: Bytes) -> Response {
    let request: QueryRequest<Global> = match wire::decode_json_(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response_(StatusCode::BAD_REQUEST, &error),
    };
    let (mut spec, original_query) = match (request.query, request.spec) {
        (Some(text), None) => {
            let spec = match cqb_query::parse_query(text.as_str()) {
                Ok(spec) => spec,
                Err(error) => {
                    return error_response_(StatusCode::BAD_REQUEST, &error.to_string());
                }
            };
            (spec, Some(text))
        }
        (None, Some(spec)) => (spec, None),
        (Some(_), Some(_)) => {
            return error_response_(
                StatusCode::BAD_REQUEST,
                "query 与 spec 只能提供一个",
            );
        }
        (None, None) => {
            return error_response_(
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
            match wire::encode_json_(&response) {
                Ok(body) => json_response_(StatusCode::OK, body),
                Err(error) => error_response_(StatusCode::INTERNAL_SERVER_ERROR, &error),
            }
        }
        Err(error) => db_error_response_(error),
    }
}

/// `POST /history`：查询一个符号跨版本的历史。
async fn handle_history_(State(state): State<AppState_>, body: Bytes) -> Response {
    let request: HistoryRequest<Global> = match wire::decode_json_(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response_(StatusCode::BAD_REQUEST, &error),
    };
    match blocking_db_(state.db_.clone(), move |db| db.history(request)).await {
        Ok(response) => match wire::encode_json_(&response) {
            Ok(body) => json_response_(StatusCode::OK, body),
            Err(error) => error_response_(StatusCode::INTERNAL_SERVER_ERROR, &error),
        },
        Err(error) => db_error_response_(error),
    }
}

/// `POST /deps`：查询任意度数的依赖路径（最短度数 BFS，支持方向、种类、深度与外部 crate）。
async fn handle_deps_(State(state): State<AppState_>, body: Bytes) -> Response {
    let request: DepsRequest<Global> = match wire::decode_json_(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response_(StatusCode::BAD_REQUEST, &error),
    };
    match blocking_db_(state.db_.clone(), move |db| db.deps(request)).await {
        Ok(response) => match wire::encode_json_(&response) {
            Ok(body) => json_response_(StatusCode::OK, body),
            Err(error) => error_response_(StatusCode::INTERNAL_SERVER_ERROR, &error),
        },
        Err(error) => db_error_response_(error),
    }
}

/// `GET /health`：返回当前版本、索引状态与符号/关系数。
async fn handle_health_(State(state): State<AppState_>) -> Response {
    match blocking_db_(state.db_.clone(), move |db| db.health()).await {
        Ok(response) => match wire::encode_json_(&response) {
            Ok(body) => json_response_(StatusCode::OK, body),
            Err(error) => error_response_(StatusCode::INTERNAL_SERVER_ERROR, &error),
        },
        Err(error) => db_error_response_(error),
    }
}

/// 构造路由。
fn build_router_(db: IndexDb, jobs: AnalysisJobs_) -> Router {
    let state = AppState_ {
        db_: db,
        jobs_: jobs,
    };
    Router::new()
        .route("/index", post(handle_index_))
        .route("/query", post(handle_query_))
        .route("/history", post(handle_history_))
        .route("/deps", post(handle_deps_))
        .route("/analysis/jobs", post(handle_analysis_job_create_))
        .route(
            "/analysis/jobs/{job_id}",
            get(handle_analysis_job_status_).delete(handle_analysis_job_cancel_),
        )
        .route(
            "/analysis/jobs/{job_id}/result",
            get(handle_analysis_job_result_),
        )
        .route("/analysis/latest", get(handle_analysis_latest_))
        .route("/health", get(handle_health_))
        .layer(DefaultBodyLimit::max(K_MAX_BODY_BYTES))
        .with_state(state)
}

/// 向上查找包含 `.git` 的项目根目录。
async fn find_repo_root_() -> Result<PathBuf, String> {
    let mut dir = std::env::current_dir().map_err(|error| format!("获取当前目录失败：{error}"))?;
    loop {
        let git = dir.join(".git");
        if compio::fs::metadata(&git).await.is_ok() {
            return Ok(dir);
        }
        if !dir.pop() {
            return Err("未找到包含 .git 的项目根目录".to_string());
        }
    }
}

/// 查找 rs_scan 可执行文件：优先使用显式路径，其次当前可执行文件同目录，最后交给 PATH。
fn locate_rs_scan_(explicit: Option<&Path>) -> PathBuf {
    if let Some(path) = explicit {
        return path.to_path_buf();
    }
    if let Ok(current) = std::env::current_exe()
        && let Some(parent) = current.parent()
    {
        let sibling = parent.join("rs_scan");
        if sibling.exists() {
            return sibling;
        }
    }
    PathBuf::from("rs_scan")
}

/// 查找 cqb_graph 可执行文件：优先显式路径，其次当前可执行文件同目录，最后交给 PATH。
fn locate_cqb_graph_(explicit: Option<&Path>) -> PathBuf {
    if let Some(path) = explicit {
        return path.to_path_buf();
    }
    if let Ok(current) = std::env::current_exe()
        && let Some(parent) = current.parent()
    {
        let sibling = parent.join("cqb_graph");
        if sibling.exists() {
            return sibling;
        }
    }
    PathBuf::from("cqb_graph")
}

/// 启动 rs_scan 子进程，使用 Cargo.toml 作为初始扫描范围。
fn spawn_rs_scan_(root: &Path, socket: &Path, explicit: Option<&Path>) -> Result<Child, String> {
    let executable = locate_rs_scan_(explicit);
    let mut command = Command::new(&executable);
    command
        .arg("--root")
        .arg(root)
        .arg("--socket")
        .arg(socket)
        .arg("--cargo")
        .arg(root.join("Cargo.toml"));
    command
        .spawn()
        .map_err(|error| format!("启动 rs_scan 失败（{}）：{error}", executable.display()))
}

/// 命令行参数。
///
/// @ability serve
/// @domain command
/// @layer service_layer
struct ServerArgs_ {
    /// 显式 rs_scan 路径。
    rs_scan_: Option<PathBuf>,
    /// 显式 cqb_graph 路径。
    cqb_graph_: Option<PathBuf>,
}

/// 解析命令行参数。
fn parse_args_() -> Result<ServerArgs_, String> {
    let mut iter = std::env::args().skip(1usize);
    let mut rs_scan = None;
    let mut cqb_graph = None;
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--rs-scan" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "选项 --rs-scan 缺少参数".to_string())?;
                rs_scan = Some(PathBuf::from(value));
            }
            "--cqb-graph" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "选项 --cqb-graph 缺少参数".to_string())?;
                cqb_graph = Some(PathBuf::from(value));
            }
            "--help" | "-h" => {
                return Err(
                    "用法: cqb_svr [--rs-scan <path>] [--cqb-graph <path>]".to_string()
                );
            }
            other => return Err(format!("未知参数：{other}")),
        }
    }
    Ok(ServerArgs_ {
        rs_scan_: rs_scan,
        cqb_graph_: cqb_graph,
    })
}

/// 服务主流程。
async fn run_async_(args: ServerArgs_) -> Result<(), String> {
    let root = find_repo_root_().await?;
    let cqb_dir = root.join(".cqb");
    compio::fs::create_dir_all(&cqb_dir)
        .await
        .map_err(|error| format!("创建 {} 失败：{error}", cqb_dir.display()))?;
    let socket = cqb_dir.join("cqb_svr.http.uds");
    match compio::fs::remove_file(&socket).await {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!("清理旧 socket {} 失败：{error}", socket.display()));
        }
    }
    let db_path = cqb_dir.join(K_DB_FILE);
    let db = {
        let db_path_for_open = db_path.clone();
        match spawn_blocking(move || IndexDb::open(&db_path_for_open)).await {
            Ok(Ok(db)) => db,
            Ok(Err(error)) => {
                return Err(format!("打开数据库 {} 失败：{error}", db_path.display()));
            }
            Err(error) => {
                return Err(format!("打开数据库任务失败：{error}"));
            }
        }
    };
    let listener = UnixListener::bind(&socket)
        .await
        .map_err(|error| format!("绑定 {} 失败：{error}", socket.display()))?;
    eprintln!("cqb_svr: 监听 {}", socket.display());

    let analysis_dir = cqb_dir.join("analysis");
    if let Err(error) = fs::create_dir_all(&analysis_dir) {
        return Err(format!(
            "创建分析缓存目录 {} 失败：{error}",
            analysis_dir.display()
        ));
    }
    let jobs = AnalysisJobs_::new_(
        analysis_dir,
        socket.clone(),
        locate_cqb_graph_(args.cqb_graph_.as_deref()),
    );
    let child = match spawn_rs_scan_(&root, &socket, args.rs_scan_.as_deref()) {
        Ok(child) => Some(child),
        Err(error) => {
            eprintln!("cqb_svr: 警告：{error}");
            None
        }
    };

    let result = cyper_axum::serve(listener, build_router_(db, jobs))
        .await
        .map_err(|error| format!("HTTP 服务退出：{error}"));

    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
    let _ = compio::fs::remove_file(&socket).await;
    result
}

/// 程序入口。
fn main() -> std::process::ExitCode {
    let args = match parse_args_() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("cqb_svr: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let runtime = match compio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("cqb_svr: 创建 compio 运行时失败：{error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run_async_(args)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cqb_svr: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
