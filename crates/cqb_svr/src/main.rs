//! cqb_svr：通过 UDS 提供面向 coding agent 的 HTTP/JSON 代码搜索服务。
//!
//! 数据访问全部经过 `cidb` 的类型化 API；本服务只处理 HTTP、查询语法解析、协议编解码
//! 与 rs_scan 子进程生命周期，不直接接触 Turso、表或 SQL。

mod analysis_create;
mod analysis_handlers;
mod analysis_task;
mod handlers;
mod http;
mod jobs;
mod util;
mod wire;

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
};

use cidb::IndexDb;
use compio::{net::UnixListener, runtime::spawn_blocking};

use crate::{handlers::build_router_, jobs::AnalysisJobs_};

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
