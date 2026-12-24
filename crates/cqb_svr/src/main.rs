//! cqb_svr：通过 UDS 提供面向 coding agent 的 HTTP/JSON 代码搜索服务。

mod index;
mod query;
mod wire;

use std::{
    alloc::Global,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{Arc, Mutex},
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
use compio::net::UnixListener;
use cqb_core::indexing::{
    ErrorResponse, HealthResponse, IndexUpdate, IndexUpdateResponse, QueryRequest,
};

use crate::index::Index;

/// 请求体上限（byte）：足够容纳一次较大的索引批量更新。
const K_MAX_BODY_BYTES: usize = 64usize * 1024usize * 1024usize;

/// HTTP 服务状态。
#[derive(Clone)]
struct AppState_ {
    /// 共享内存索引。
    index_: Arc<Mutex<Index>>,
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

/// `POST /index`：应用 rs_scan 提交的索引更新。
async fn handle_index_(State(state): State<AppState_>, body: Bytes) -> Response {
    let update: IndexUpdate<Global> = match wire::decode_json_(&body[..], Global) {
        Ok(update) => update,
        Err(error) => return error_response_(StatusCode::BAD_REQUEST, &error),
    };
    let applied = {
        let mut index = match state.index_.lock() {
            Ok(index) => index,
            Err(poisoned) => poisoned.into_inner(),
        };
        index.apply_ops_(&update.ops)
    };
    match wire::encode_json_(&IndexUpdateResponse { applied }) {
        Ok(body) => json_response_(StatusCode::OK, body),
        Err(error) => error_response_(StatusCode::INTERNAL_SERVER_ERROR, &error),
    }
}

/// `POST /query`：执行查询并返回命中的代码位置。
async fn handle_query_(State(state): State<AppState_>, body: Bytes) -> Response {
    let request: QueryRequest<Global> = match wire::decode_json_(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response_(StatusCode::BAD_REQUEST, &error),
    };
    let response = {
        let index = match state.index_.lock() {
            Ok(index) => index,
            Err(poisoned) => poisoned.into_inner(),
        };
        query::execute_query_(&index, request.query.as_str())
    };
    match response {
        Ok(response) => match wire::encode_json_(&response) {
            Ok(body) => json_response_(StatusCode::OK, body),
            Err(error) => error_response_(StatusCode::INTERNAL_SERVER_ERROR, &error),
        },
        Err(error) => error_response_(StatusCode::BAD_REQUEST, &error),
    }
}

/// `GET /health`：返回当前索引中的声明数。
async fn handle_health_(State(state): State<AppState_>) -> Response {
    let items = {
        let index = match state.index_.lock() {
            Ok(index) => index,
            Err(poisoned) => poisoned.into_inner(),
        };
        index.item_count_()
    };
    match wire::encode_json_(&HealthResponse { items }) {
        Ok(body) => json_response_(StatusCode::OK, body),
        Err(error) => error_response_(StatusCode::INTERNAL_SERVER_ERROR, &error),
    }
}

/// 构造路由。
fn build_router_() -> Router {
    let state = AppState_ {
        index_: Arc::new(Mutex::new(Index::new_())),
    };
    Router::new()
        .route("/index", post(handle_index_))
        .route("/query", post(handle_query_))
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

    let result = cyper_axum::serve(listener, build_router_())
        .await
        .map_err(|error| format!("HTTP 服务退出：{error}"));

    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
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
