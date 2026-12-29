//! cqb_svr：通过 UDS 提供面向 coding agent 的 HTTP/JSON 代码搜索服务。
//!
//! 数据访问全部经过 `cidb` 的类型化 API；本服务只处理 HTTP、查询语法解析、协议编解码
//! 与 rs_scan 子进程生命周期，不直接接触 Turso、表或 SQL。

#![feature(allocator_ext, btreemap_alloc)]

mod analysis_create;
mod analysis_handlers;
mod analysis_task;
mod handlers;
mod http;
mod jobs;
mod target_handlers;
mod tag_handlers;
mod util;

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
};

use abs_str::String as AbsString;
use bumplist_alloc::{BigPage, BumpListAlloc, MostFullFirst, PageSize};
use cidb::IndexDb;
use compio::{net::UnixListener, runtime::spawn_blocking};

use crate::{
    handlers::build_router_,
    jobs::{AnalysisJobs_, new_jobs_},
};

/// 数据库文件在 `.cqb/` 下的相对路径。
const K_DB_FILE: &str = "cidb.db";

/// 分析算法与报告版本。
const K_ALGORITHM_VERSION: &str = "cqb-analysis/2";

/// cqb_svr 常驻状态使用的 arena 分配器：大页承接超页请求，free-list 采用最满页优先。
type ServerAlloc = BumpListAlloc<BigPage<MostFullFirst>>;

/// HTTP 服务状态。
///
/// @ability serve
/// @domain service
/// @layer service_layer
#[derive(Clone)]
struct AppState_<A: AllocatorClone = Global> {
    /// cidb 数据库句柄。
    db_: IndexDb,
    /// 异步分析任务管理器。
    jobs_: AnalysisJobs_<A>,
}

/// 查找同目录辅助可执行文件：优先显式路径，其次当前可执行文件同目录，最后交给 PATH。
fn locate_executable_(name_: &str, explicit: Option<&Path>) -> PathBuf {
    if let Some(path) = explicit {
        return path.to_path_buf();
    }
    if let Ok(current) = std::env::current_exe()
        && let Some(parent) = current.parent()
    {
        let sibling = parent.join(name_);
        if sibling.exists() {
            return sibling;
        }
    }
    PathBuf::from(name_)
}

/// 启动 rs_scan 子进程，使用 Cargo.toml 作为初始扫描范围。
fn spawn_rs_scan_(root: &Path, socket: &Path, explicit: Option<&Path>) -> Result<Child, String> {
    let executable = locate_executable_("rs_scan", explicit);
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
struct ServerArgs_<A: AllocatorClone = Global> {
    /// 显式 rs_scan 路径。
    rs_scan_: Option<AbsString<A>>,
    /// 显式 cqb_graph 路径。
    cqb_navi_: Option<AbsString<A>>,
    /// 是否跳过启动时的初始 rs_scan 子进程。
    no_initial_scan_: bool,
}

/// 解析命令行参数。
fn parse_args_<I, A>(mut iter: I, alloc_: &A) -> Result<ServerArgs_<A>, String>
where
    I: Iterator<Item = String>,
    A: AllocatorClone,
{
    let mut rs_scan = None;
    let mut cqb_navi = None;
    let mut no_initial_scan = false;
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--rs-scan" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "选项 --rs-scan 缺少参数".to_string())?;
                rs_scan = Some(AbsString::from_str_in(&value, A::clone(alloc_)));
            }
            "--cqb-navi" | "--cqb-graph" => {
                let value = iter
                    .next()
                    .ok_or_else(|| format!("选项 {arg} 缺少参数"))?;
                cqb_navi = Some(AbsString::from_str_in(&value, A::clone(alloc_)));
            }
            "--no-initial-scan" => no_initial_scan = true,
            "--help" | "-h" => {
                return Err(
                    "用法: cqb_svr [--rs-scan <path>] [--cqb-navi <path>] [--no-initial-scan]\n\
                     --cqb-graph <path> 是 --cqb-navi 的过渡兼容别名"
                        .to_string(),
                );
            }
            other => return Err(format!("未知参数：{other}")),
        }
    }
    Ok(ServerArgs_ {
        rs_scan_: rs_scan,
        cqb_navi_: cqb_navi,
        no_initial_scan_: no_initial_scan,
    })
}

/// 服务主流程。
async fn run_async_<A>(args: ServerArgs_<A>, alloc: A) -> Result<(), String>
where
    A: AllocatorClone + Send + Sync + 'static,
{
    let root = cqb_http::path::find_repo_root()
        .await
        .map_err(|error| error.to_string())?;
    let cqb_dir = root.join(".cqb");
    compio::fs::create_dir_all(&cqb_dir)
        .await
        .map_err(|error| format!("创建 {} 失败：{error}", cqb_dir.display()))?;
    let socket = cqb_http::path::uds_path(&root);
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
    let cqb_navi_explicit = args
        .cqb_navi_
        .as_ref()
        .map(|path| Path::new(path.as_str()));
    let jobs = new_jobs_(
        analysis_dir,
        socket.clone(),
        locate_executable_("cqb_navi", cqb_navi_explicit),
        A::clone(&alloc),
    );
    let rs_scan_explicit = args
        .rs_scan_
        .as_ref()
        .map(|path| Path::new(path.as_str()));
    let child = if args.no_initial_scan_ {
        None
    } else {
        match spawn_rs_scan_(&root, &socket, rs_scan_explicit) {
            Ok(child) => Some(child),
            Err(error) => {
                eprintln!("cqb_svr: 警告：{error}");
                None
            }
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
    let alloc: ServerAlloc =
        match BumpListAlloc::with_policy::<BigPage<MostFullFirst>>(Global, PageSize::P64K) {
            Ok(alloc) => alloc,
            Err(error) => {
                eprintln!("cqb_svr: 创建 BumpListAlloc 失败：{error}");
                return std::process::ExitCode::FAILURE;
            }
        };
    let args = match parse_args_(std::env::args().skip(1usize), &alloc) {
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
    match runtime.block_on(run_async_(args, alloc)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cqb_svr: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：命令行参数解析识别显式辅助可执行文件路径并报告错误组合。
    /// Test goal: argument parsing recognizes explicit helper executable paths and reports
    /// invalid combinations.
    ///
    /// - 手段：用合成参数迭代器调用 `parse_args_`，覆盖两个显式路径、缺少取值、未知参数。
    /// - 判定：显式路径写入对应字段；缺少取值、未知参数与 `--help` 返回 `Err`。
    /// - Method: call `parse_args_` with synthetic argument iterators covering both explicit
    ///   paths, missing values and unknown arguments.
    /// - Verdict: explicit paths populate the matching fields; missing values, unknown
    ///   arguments and `--help` return `Err`.
    #[test]
    fn parse_args_reads_explicit_helper_paths_() {
        let alloc: ServerAlloc =
            BumpListAlloc::with_policy::<BigPage<MostFullFirst>>(Global, PageSize::P4K)
                .expect("P4K 应受支持");
        let args = parse_args_(
            ["--rs-scan", "bin/rs_scan", "--cqb-navi", "bin/cqb_navi"]
                .into_iter()
                .map(str::to_string),
            &alloc,
        )
        .expect("参数应解析成功");
        assert_eq!(args.rs_scan_.as_deref(), Some("bin/rs_scan"));
        assert_eq!(args.cqb_navi_.as_deref(), Some("bin/cqb_navi"));
        let legacy = parse_args_(
            ["--cqb-graph", "bin/cqb_graph_legacy"]
                .into_iter()
                .map(str::to_string),
            &alloc,
        )
        .expect("过渡兼容选项应解析成功");
        assert_eq!(legacy.cqb_navi_.as_deref(), Some("bin/cqb_graph_legacy"));
        for argv in [
            vec!["--rs-scan"],
            vec!["--cqb-navi"],
            vec!["--cqb-graph"],
            vec!["--unknown"],
            vec!["--help"],
        ] {
            assert!(
                parse_args_(argv.iter().copied().map(str::to_string), &alloc).is_err(),
                "参数 {argv:?} 应失败"
            );
        }
    }

    /// 测试目标：辅助可执行文件查找优先返回显式路径，缺失时回退 PATH 名称。
    /// Test goal: helper executable lookup prefers the explicit path and falls back to the
    /// PATH name when missing.
    ///
    /// - 手段：分别以显式路径与不存在的名称调用 `locate_executable_`。
    /// - 判定：显式路径原样返回；不存在的名称返回同名 `PathBuf`。
    /// - Method: call `locate_executable_` with an explicit path and a missing name.
    /// - Verdict: the explicit path is returned unchanged; the missing name yields a
    ///   same-named `PathBuf`.
    #[test]
    fn locate_executable_prefers_explicit_path_() {
        let explicit = PathBuf::from("/tmp/rs_scan_custom");
        assert_eq!(
            locate_executable_("rs_scan", Some(&explicit)),
            explicit
        );
        assert_eq!(
            locate_executable_("cqb_missing_helper_xyz", None),
            PathBuf::from("cqb_missing_helper_xyz")
        );
    }

    /// 测试目标：`--no-initial-scan` 被识别且默认不启用。
    /// Test goal: `--no-initial-scan` is recognized and is off by default.
    ///
    /// - 手段：用空参数与带 `--no-initial-scan` 的参数分别调用 `parse_args_`。
    /// - 判定：默认 `no_initial_scan_` 为 false；显式传入后为 true。
    /// - Method: call `parse_args_` with empty arguments and with `--no-initial-scan`.
    /// - Verdict: `no_initial_scan_` defaults to false and becomes true when passed.
    #[test]
    fn parse_args_reads_no_initial_scan_() {
        let alloc: ServerAlloc =
            BumpListAlloc::with_policy::<BigPage<MostFullFirst>>(Global, PageSize::P4K)
                .expect("P4K 应受支持");
        let defaults =
            parse_args_(std::iter::empty(), &alloc).expect("默认参数应解析成功");
        assert!(!defaults.no_initial_scan_);
        let args = parse_args_(
            ["--no-initial-scan"].into_iter().map(str::to_string),
            &alloc,
        )
        .expect("参数应解析成功");
        assert!(args.no_initial_scan_);
    }
}
