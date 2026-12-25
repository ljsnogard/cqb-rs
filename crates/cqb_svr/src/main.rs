//! cqb_svr：通过 UDS 提供面向 coding agent 的 HTTP/JSON 代码搜索服务。
//!
//! 数据访问全部经过 `cidb` 的类型化 API；本服务只处理 HTTP、查询语法解析、协议编解码
//! 与 rs_scan 子进程生命周期，不直接接触 Turso、表或 SQL。

mod wire;

use std::{
    alloc::Global,
    path::{Path, PathBuf},
    process::{Child, Command},
};

use abs_str::String as AbsString;
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use cidb::{DbError, IndexDb};
use compio::{net::UnixListener, runtime::spawn_blocking};
use cqb_core::indexing::{
    DepsRequest, ErrorResponse, HistoryRequest, IndexRequest, QueryRequest,
};

/// 请求体上限（byte）：足够容纳一次较大的索引快照或增量。
const K_MAX_BODY_BYTES: usize = 64usize * 1024usize * 1024usize;

/// 数据库文件在 `.cqb/` 下的相对路径。
const K_DB_FILE: &str = "cidb.db";

/// HTTP 服务状态。
///
/// @ability serve
/// @domain service
/// @layer service_layer
#[derive(Clone)]
struct AppState_ {
    /// cidb 数据库句柄。
    db_: IndexDb,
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
fn build_router_(db: IndexDb) -> Router {
    let state = AppState_ {
        db_: db,
    };
    Router::new()
        .route("/index", post(handle_index_))
        .route("/query", post(handle_query_))
        .route("/history", post(handle_history_))
        .route("/deps", post(handle_deps_))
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

/// 解析命令行参数：只需要可选 `--rs-scan <path>`。
fn parse_args_() -> Result<Option<PathBuf>, String> {
    let mut iter = std::env::args().skip(1usize);
    let mut rs_scan = None;
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--rs-scan" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "选项 --rs-scan 缺少参数".to_string())?;
                rs_scan = Some(PathBuf::from(value));
            }
            "--help" | "-h" => {
                return Err("用法: cqb_svr [--rs-scan <path>]".to_string());
            }
            other => return Err(format!("未知参数：{other}")),
        }
    }
    Ok(rs_scan)
}

/// 服务主流程。
async fn run_async_(rs_scan: Option<PathBuf>) -> Result<(), String> {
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

    let child = match spawn_rs_scan_(&root, &socket, rs_scan.as_deref()) {
        Ok(child) => Some(child),
        Err(error) => {
            eprintln!("cqb_svr: 警告：{error}");
            None
        }
    };

    let result = cyper_axum::serve(listener, build_router_(db))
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
    let rs_scan = match parse_args_() {
        Ok(path) => path,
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
    match runtime.block_on(run_async_(rs_scan)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cqb_svr: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
