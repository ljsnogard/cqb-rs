//! cqb_svr 的异步分析任务状态与 worker 调度。
//!
//! 任务状态中的自有字符串、任务表 `BTreeMap`、共享 `Arc` 与取消标记使用泛型
//! allocator `A` 分配；`std::path::PathBuf`、`std::sync::mpsc` 内部节点与
//! `std::thread` 仍由 `Global` 承接，属于已记录的边界。任务响应 JSON 已改为静态
//! `Encode` 类型；分析请求的动态 JSON 信封仍在 `analysis_create` 边界保留。

use core::alloc::{Allocator, AllocatorClone};
use std::{
    alloc::Global,
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64},
        mpsc,
    },
    thread,
};

use abs_denco::{
    driver::sync::XtWriteEncode,
    message::{
        DuplicatePolicy, MessageConfig, OptionRepr, OrderPolicy, TrEncode, UnknownPolicy,
    },
};
use abs_str::String as AbsString;
use axum::{http::StatusCode, response::Response};
use denco_macro::Encode;
use json_denco::message::{JsonEncoder, JsonFormatConfig};

use cqb_http::server::{error_response, json_response};

use crate::analysis_task::run_analysis_task_;

/// 分析任务表：共享 `Arc` 包住按任务 ID 索引的 `BTreeMap`。
pub(super) type JobsMap_<A> = Arc<Mutex<BTreeMap<AbsString<A>, JobState_<A>, A>>, A>;

/// 异步分析任务状态。
///
/// @ability serve
/// @domain service
/// @layer service_layer
#[derive(Clone)]
pub(super) struct JobState_<A: AllocatorClone = Global> {
    pub(super) job_id_: AbsString<A>,
    pub(super) status_: AbsString<A>,
    pub(super) progress_: u8,
    pub(super) revision_: Option<AbsString<A>>,
    pub(super) version_id_: u64,
    pub(super) params_hash_: AbsString<A>,
    pub(super) algorithm_version_: AbsString<A>,
    pub(super) cached_: bool,
    pub(super) error_: Option<AbsString<A>>,
    pub(super) created_at_: u64,
    pub(super) started_at_: Option<u64>,
    pub(super) finished_at_: Option<u64>,
    pub(super) json_path_: AbsString<A>,
    pub(super) sarif_path_: AbsString<A>,
    pub(super) cancel_: Arc<AtomicBool, A>,
}

/// 发往分析 worker 的任务。
///
/// @ability serve
/// @domain service
/// @layer service_layer
pub(super) struct JobTask_<A: AllocatorClone = Global> {
    pub(super) job_id_: AbsString<A>,
    pub(super) version_id_: u64,
    pub(super) params_path_: PathBuf,
    pub(super) contract_path_: Option<PathBuf>,
    pub(super) cancel_: Arc<AtomicBool, A>,
    pub(super) json_path_: PathBuf,
    pub(super) sarif_path_: PathBuf,
    pub(super) socket_: PathBuf,
    pub(super) cqb_navi_: PathBuf,
}

/// 分析任务管理器。
///
/// @ability serve
/// @domain service
/// @layer service_layer
#[derive(Clone)]
pub(super) struct AnalysisJobs_<A: AllocatorClone = Global> {
    pub(super) inner_: Arc<AnalysisJobsInner_<A>, A>,
}

/// 分析任务管理器共享状态。
///
/// @ability serve
/// @domain service
/// @layer service_layer
pub(super) struct AnalysisJobsInner_<A: AllocatorClone = Global> {
    pub(super) jobs_: JobsMap_<A>,
    pub(super) next_id_: AtomicU64,
    pub(super) sender_: Mutex<mpsc::Sender<JobTask_<A>>>,
    pub(super) analysis_dir_: PathBuf,
    pub(super) socket_: PathBuf,
    pub(super) cqb_navi_: PathBuf,
    pub(super) alloc_: A,
}

/// 创建任务管理器的薄包装，供入口以统一的自由函数名调用（避免泛型关联函数在
/// rustqual 调用图里与父类型名失配）。
pub(super) fn new_jobs_<A>(
    analysis_dir_: PathBuf,
    socket_: PathBuf,
    cqb_navi_: PathBuf,
    alloc_: A,
) -> AnalysisJobs_<A>
where
    A: AllocatorClone + Send + Sync + 'static,
{
    AnalysisJobs_::new_(analysis_dir_, socket_, cqb_navi_, alloc_)
}

impl<A> AnalysisJobs_<A>
where
    A: AllocatorClone + Send + Sync + 'static,
{
    /// 创建任务管理器并启动独立分析 worker 线程。
    pub(super) fn new_(
        analysis_dir_: PathBuf,
        socket_: PathBuf,
        cqb_navi_: PathBuf,
        alloc_: A,
    ) -> Self {
        let (sender, receiver) = mpsc::channel::<JobTask_<A>>();
        let jobs: JobsMap_<A> = Arc::new_in(
            Mutex::new(BTreeMap::new_in(A::clone(&alloc_))),
            A::clone(&alloc_),
        );
        let worker_jobs = Arc::clone(&jobs);
        let worker_alloc = A::clone(&alloc_);
        let _ = thread::Builder::new()
            .name("cqb-analysis".to_string())
            .spawn(move || {
                while let Ok(task) = receiver.recv() {
                    run_analysis_task_(&task, &worker_jobs, &worker_alloc);
                }
            });
        let inner_alloc = A::clone(&alloc_);
        Self {
            inner_: Arc::new_in(
                AnalysisJobsInner_ {
                    jobs_: jobs,
                    next_id_: AtomicU64::new(0),
                    sender_: Mutex::new(sender),
                    analysis_dir_,
                    socket_,
                    cqb_navi_,
                    alloc_,
                },
                inner_alloc,
            ),
        }
    }
}

/// 更新任务状态。
pub(super) fn update_job_<A>(
    jobs_: &JobsMap_<A>,
    job_id_: &str,
    update_: impl FnOnce(&mut JobState_<A>),
) where
    A: AllocatorClone,
{
    if let Ok(mut map) = jobs_.lock()
        && let Some(state) = map.get_mut(job_id_)
    {
        update_(state);
    }
}

/// 任务状态的 JSON 响应结构。
///
/// 这是 denco 编码的 wire 类型：嵌套容器机器只转发 `A: Allocator`，因此这里沿用
/// wire 类型约定；字段字符串复制进调用方 allocator，避免借用 `JobState_` 的生命周期。
#[derive(Encode)]
pub(super) struct JobValue_<A: Allocator = Global> {
    pub(super) job_id: abs_str::String<A>,
    pub(super) status: abs_str::String<A>,
    pub(super) progress: u8,
    pub(super) revision: Option<abs_str::String<A>>,
    pub(super) version_id: u64,
    pub(super) params_hash: abs_str::String<A>,
    pub(super) algorithm_version: abs_str::String<A>,
    pub(super) cached: bool,
    pub(super) error: Option<abs_str::String<A>>,
    pub(super) created_at: u64,
    pub(super) started_at: Option<u64>,
    pub(super) finished_at: Option<u64>,
}

/// 把任务状态转换为可编码的 JSON 视图；字段随 `JobState_` 的 allocator 克隆。
pub(super) fn job_value_<A: AllocatorClone>(state_: &JobState_<A>) -> JobValue_<A> {
    JobValue_ {
        job_id: state_.job_id_.clone(),
        status: state_.status_.clone(),
        progress: state_.progress_,
        revision: state_.revision_.clone(),
        version_id: state_.version_id_,
        params_hash: state_.params_hash_.clone(),
        algorithm_version: state_.algorithm_version_.clone(),
        cached: state_.cached_,
        error: state_.error_.clone(),
        created_at: state_.created_at_,
        started_at: state_.started_at_,
        finished_at: state_.finished_at_,
    }
}

/// 用 `OptionRepr::Null` 编码任务响应，保持 `revision`/`error` 等可空字段为 `null`。
fn encode_job_json_<T: TrEncode>(value_: &T) -> Result<Vec<u8>, String> {
    let config = JsonFormatConfig::new(MessageConfig {
        order: OrderPolicy::Any,
        unknown: UnknownPolicy::Error,
        duplicate: DuplicatePolicy::Error,
        option_repr: OptionRepr::Null,
    });
    let generator = value_.encoder_with_ctx(config.message);
    let mut encoder = JsonEncoder::new(generator, config);
    let mut out = Vec::new();
    let mut window = [0u8; 8192usize];
    out.encode::<T, _>(&mut encoder, &mut window)
        .map_err(|error| format!("编码任务响应失败：{error}"))?;
    Ok(out)
}

/// 向客户端返回任务 JSON。
pub(super) fn job_response_<A: AllocatorClone>(
    status: StatusCode,
    state_: &JobState_<A>,
) -> Response {
    match encode_job_json_(&job_value_(state_)) {
        Ok(body) => json_response(status, body),
        Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &error),
    }
}

#[cfg(test)]
mod tests_ {
    use super::*;
    use std::sync::atomic::AtomicBool;

    use axum::http::header::CONTENT_TYPE;

    /// 构造一个测试用任务状态。
    fn sample_job_() -> JobState_<Global> {
        JobState_ {
            job_id_: AbsString::from_str_in("job-1", Global),
            status_: AbsString::from_str_in("succeeded", Global),
            progress_: 100u8,
            revision_: Some(AbsString::from_str_in("v1", Global)),
            version_id_: 3u64,
            params_hash_: AbsString::from_str_in("hash", Global),
            algorithm_version_: AbsString::from_str_in("cqb-analysis/2", Global),
            cached_: true,
            error_: None,
            created_at_: 1u64,
            started_at_: Some(2u64),
            finished_at_: Some(3u64),
            json_path_: AbsString::from_str_in("/tmp/report.json", Global),
            sarif_path_: AbsString::from_str_in("/tmp/report.sarif", Global),
            cancel_: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 测试目标：任务状态静态响应的字段与 HTTP 响应头保持稳定。
    /// Test goal: the static job response fields and HTTP headers stay stable.
    ///
    /// - 手段：用固定 `JobState_` 调用 `job_value_` 与 `job_response_`。
    /// - 判定：静态字段值匹配；响应状态为 200 且 `Content-Type` 存在。
    /// - Method: call `job_value_` and `job_response_` with a fixed `JobState_`.
    /// - Verdict: static field values match; the response status is 200 and `Content-Type`
    ///   is present.
    #[test]
    fn job_value_and_response_encode_state_() {
        let state = sample_job_();
        let value = job_value_(&state);
        assert_eq!(value.job_id.as_str(), "job-1");
        assert_eq!(value.status.as_str(), "succeeded");
        assert_eq!(value.revision.as_deref(), Some("v1"));
        assert_eq!(value.version_id, 3);
        assert!(value.cached);
        assert_eq!(value.error, None);
        let bytes = encode_job_json_(&value).expect("任务响应应可编码");
        let json: serde_json::Value =
            serde_json::from_slice(&bytes).expect("任务响应应为合法 JSON");
        assert!(json["error"].is_null());
        assert!(json["revision"].is_string());
        let response = job_response_(StatusCode::OK, &state);
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers().get(CONTENT_TYPE).is_some());
    }

    /// 测试目标：任务响应视图可在带 `BumpListAlloc` 的任务状态上构造并编码。
    /// Test goal: the job response view can be built and encoded from job state using
    /// `BumpListAlloc`.
    ///
    /// - 手段：用 `BumpListAlloc::new(PageSize::P64K)` 构造 `JobState_`，调用 `job_value_`
    ///   与 `encode_job_json_` 编码 JSON。
    /// - 判定：字段值与状态一致，JSON 中 `job_id` 正确且缺失的 `error` 为 `null`。
    /// - Method: construct `JobState_` with `BumpListAlloc::new(PageSize::P64K)`, then call
    ///   `job_value_` and `encode_job_json_`.
    /// - Verdict: the field values match the state, `job_id` is correct and a missing
    ///   `error` is null in the JSON.
    #[test]
    fn job_response_uses_custom_allocator_() {
        use bumplist_alloc::{BumpListAlloc, PageSize};

        let alloc = BumpListAlloc::new(PageSize::P64K).expect("P64K 应受支持");
        let state = JobState_ {
            job_id_: AbsString::from_str_in("job-2", alloc.clone()),
            status_: AbsString::from_str_in("queued", alloc.clone()),
            progress_: 0u8,
            revision_: None,
            version_id_: 4u64,
            params_hash_: AbsString::from_str_in("hash-2", alloc.clone()),
            algorithm_version_: AbsString::from_str_in("cqb-analysis/2", alloc.clone()),
            cached_: false,
            error_: None,
            created_at_: 4u64,
            started_at_: None,
            finished_at_: None,
            json_path_: AbsString::from_str_in("/tmp/report.json", alloc.clone()),
            sarif_path_: AbsString::from_str_in("/tmp/report.sarif", alloc.clone()),
            cancel_: Arc::new_in(AtomicBool::new(false), alloc),
        };
        let value = job_value_(&state);
        assert_eq!(value.job_id.as_str(), "job-2");
        assert_eq!(value.revision, None);
        let bytes = encode_job_json_(&value).expect("任务响应应可编码");
        let json: serde_json::Value =
            serde_json::from_slice(&bytes).expect("任务响应应为合法 JSON");
        assert_eq!(json["job_id"], "job-2");
        assert!(json["error"].is_null());
    }

    /// 测试目标：任务管理器可通过薄包装构造并共享空任务表。
    /// Test goal: the job manager can be constructed through the wrapper and shares an empty
    /// job table.
    ///
    /// - 手段：调用 `new_jobs_` 构造管理器并锁住任务表读取长度。
    /// - 判定：构造成功，任务表为空。
    /// - Method: call `new_jobs_` to construct the manager and lock the job table to read its
    ///   length.
    /// - Verdict: construction succeeds and the job table is empty.
    #[test]
    fn new_jobs_creates_empty_manager_() {
        let jobs = new_jobs_(
            PathBuf::new(),
            PathBuf::new(),
            PathBuf::new(),
            Global,
        );
        let map = jobs.inner_.jobs_.lock().expect("任务表锁应可用");
        assert_eq!(map.len(), 0usize);
    }
}
