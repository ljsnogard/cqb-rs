//! 托管 cqb_svr 与 rs_scan 子进程。

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};

/// 索引任务种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScanKind_ {
    /// 首次建立索引。
    Initial,
    /// 基于当前索引版本 commit 的增量索引。
    Incremental,
    /// 全量重建索引。
    Full,
}

impl ScanKind_ {
    /// 用于状态显示的短名称。
    pub(super) fn label_(self) -> &'static str {
        match self {
            Self::Initial => "建立索引",
            Self::Incremental => "增量索引",
            Self::Full => "全量索引",
        }
    }
}

/// 一次已启动的索引任务。
struct ScanChild_ {
    /// rs_scan 子进程。
    child_: Child,
    /// 所属工作区。
    workspace_: PathBuf,
    /// 任务种类。
    kind_: ScanKind_,
}

/// 由当前 GUI 启动并托管的子进程表。
#[derive(Default)]
pub(super) struct ProcessRegistry_ {
    /// 工作区根目录到 cqb_svr 子进程的映射。
    servers_: BTreeMap<PathBuf, Child>,
    /// 自增的索引任务编号。
    next_scan_: u64,
    /// 索引任务编号到子进程信息的映射。
    scans_: BTreeMap<u64, ScanChild_>,
}

/// 共享进程表。
pub(super) type Processes_ = Arc<Mutex<ProcessRegistry_>>;

/// 进程表中可观察到的退出事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ProcessEvent_ {
    /// 托管的 cqb_svr 已退出。
    ServerExited {
        /// 工作区根目录。
        workspace_: PathBuf,
        /// 是否正常退出。
        success_: bool,
        /// 退出码；被信号结束时为 `None`。
        code_: Option<i32>,
    },
    /// 索引任务已退出。
    ScanExited {
        /// 任务编号。
        id_: u64,
        /// 工作区根目录。
        workspace_: PathBuf,
        /// 任务种类。
        kind_: ScanKind_,
        /// 是否正常退出。
        success_: bool,
        /// 退出码；被信号结束时为 `None`。
        code_: Option<i32>,
    },
}

/// 全局进程表，供 GUI 与退出清理共享。
static PROCESSES_: OnceLock<Processes_> = OnceLock::new();

/// 取得全局进程表。
pub(super) fn processes_() -> &'static Processes_ {
    PROCESSES_.get_or_init(|| Arc::new(Mutex::new(ProcessRegistry_::default())))
}

/// 当前是否由本进程托管着该工作区的 cqb_svr。
pub(super) fn server_managed_(processes: &Processes_, workspace: &Path) -> bool {
    lock_(processes).servers_.contains_key(workspace)
}

/// 该工作区当前由本进程托管的索引任务。
pub(super) fn running_scan_for_workspace_(
    processes: &Processes_,
    workspace: &Path,
) -> Option<(u64, ScanKind_)> {
    lock_(processes)
        .scans_
        .iter()
        .find(|(_, scan)| scan.workspace_ == workspace)
        .map(|(id, scan)| (*id, scan.kind_))
}

/// 在 PATH 与当前可执行文件同目录中查找辅助可执行文件。
pub(super) fn find_executable_(name: &str) -> Option<PathBuf> {
    let file_name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    if let Ok(current) = std::env::current_exe()
        && let Some(parent) = current.parent()
    {
        let sibling = parent.join(&file_name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(&file_name))
            .find(|candidate| candidate.is_file())
    })
}

/// 锁定进程表；锁被污染时仍取回内部状态，避免退出清理失效。
fn lock_(processes: &Processes_) -> MutexGuard<'_, ProcessRegistry_> {
    processes
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 以工作区为当前目录启动并托管一个 cqb_svr；不启动它的初始 rs_scan。
pub(super) fn start_server_(processes: &Processes_, workspace: &Path) -> Result<(), String> {
    let executable = find_executable_("cqb_svr").ok_or_else(|| {
        "未找到 cqb_svr 可执行文件（应与 cqb_navi 同目录或在 PATH 中）".to_string()
    })?;
    let mut command = Command::new(&executable);
    command
        .current_dir(workspace)
        .arg("--no-initial-scan")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    if lock_(processes).servers_.contains_key(workspace) {
        return Err(format!(
            "工作区 {} 的服务已由本进程托管",
            workspace.display()
        ));
    }
    let child = command
        .spawn()
        .map_err(|error| format!("启动 cqb_svr 失败（{}）：{error}", executable.display()))?;
    let mut registry_ = lock_(processes);
    registry_.servers_.insert(workspace.to_path_buf(), child);
    Ok(())
}

/// 构造 rs_scan 的参数（不含可执行文件本身的路径）。
pub(super) fn scan_args_(
    workspace: &Path,
    socket: &Path,
    kind: ScanKind_,
    base: Option<&str>,
) -> Result<Vec<String>, String> {
    let cargo = workspace.join("Cargo.toml");
    if !cargo.is_file() {
        return Err(format!("工作区缺少 Cargo.toml：{}", cargo.display()));
    }
    let mut args = vec![
        "--root".to_owned(),
        workspace.display().to_string(),
        "--socket".to_owned(),
        socket.display().to_string(),
        "--cargo".to_owned(),
        cargo.display().to_string(),
    ];
    match kind {
        ScanKind_::Initial | ScanKind_::Full => args.push("--init".to_owned()),
        ScanKind_::Incremental => {
            let base = base
                .filter(|base| !base.is_empty())
                .ok_or_else(|| "增量索引缺少基准提交".to_string())?;
            args.push("--incremental".to_owned());
            args.push("--base".to_owned());
            args.push(base.to_owned());
        }
    }
    args.push("--once".to_owned());
    Ok(args)
}

/// 启动并托管一个 rs_scan 索引任务，返回任务编号。
pub(super) fn start_scan_(
    processes: &Processes_,
    workspace: &Path,
    socket: &Path,
    kind: ScanKind_,
    base: Option<&str>,
) -> Result<u64, String> {
    let executable = find_executable_("rs_scan").ok_or_else(|| {
        "未找到 rs_scan 可执行文件（应与 cqb_navi 同目录或在 PATH 中）".to_string()
    })?;
    let args = scan_args_(workspace, socket, kind, base)?;
    let mut command = Command::new(&executable);
    command
        .current_dir(workspace)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    let child = command
        .spawn()
        .map_err(|error| format!("启动 rs_scan 失败（{}）：{error}", executable.display()))?;
    let mut registry_ = lock_(processes);
    registry_.next_scan_ += 1;
    let id = registry_.next_scan_;
    registry_.scans_.insert(
        id,
        ScanChild_ {
            child_: child,
            workspace_: workspace.to_path_buf(),
            kind_: kind,
        },
    );
    Ok(id)
}

/// 回收已退出的托管子进程，并返回退出事件。
pub(super) fn reap_(processes: &Processes_) -> Vec<ProcessEvent_> {
    let mut events = Vec::new();
    let mut registry_ = lock_(processes);
    let server_workspaces: Vec<PathBuf> = registry_.servers_.keys().cloned().collect();
    for workspace in server_workspaces {
        let exited = registry_
            .servers_
            .get_mut(&workspace)
            .and_then(|child| child.try_wait().ok().flatten());
        if let Some(status) = exited {
            registry_.servers_.remove(&workspace);
            events.push(ProcessEvent_::ServerExited {
                workspace_: workspace,
                success_: status.success(),
                code_: status.code(),
            });
        }
    }
    let scan_ids: Vec<u64> = registry_.scans_.keys().copied().collect();
    for id in scan_ids {
        let exited = registry_
            .scans_
            .get_mut(&id)
            .and_then(|scan| scan.child_.try_wait().ok().flatten());
        if let Some(status) = exited
            && let Some(scan) = registry_.scans_.remove(&id)
        {
            events.push(ProcessEvent_::ScanExited {
                id_: id,
                workspace_: scan.workspace_,
                kind_: scan.kind_,
                success_: status.success(),
                code_: status.code(),
            });
        }
    }
    events
}

/// 结束并回收本进程启动的全部托管子进程。
pub(super) fn cleanup_(processes: &Processes_) {
    let mut registry_ = lock_(processes);
    for (_, mut child) in std::mem::take(&mut registry_.servers_) {
        let _ = child.kill();
        let _ = child.wait();
    }
    for (_, mut scan) in std::mem::take(&mut registry_.scans_) {
        let _ = scan.child_.kill();
        let _ = scan.child_.wait();
    }
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：索引参数按全量与增量模式生成正确的 rs_scan 命令行。
    /// Test goal: scan arguments produce the correct rs_scan command line for full and
    /// incremental modes.
    ///
    /// - 手段：为含 `Cargo.toml` 的临时工作区分别生成两种模式的参数，并检查缺少
    ///   Cargo.toml 与增量缺少 base 的错误。
    /// - 判定：全量包含 `--init --once`；增量包含 `--incremental --base <rev> --once`；
    ///   两种错误都返回 `Err`。
    /// - Method: generate arguments for both modes for a temporary workspace with a
    ///   `Cargo.toml`, and check missing-manifest and missing-base errors.
    /// - Verdict: full contains `--init --once`; incremental contains
    ///   `--incremental --base <rev> --once`; both error cases return `Err`.
    #[test]
    fn scan_args_select_init_or_incremental_() {
        let workspace =
            std::env::temp_dir().join(format!("cqb_navi_scan_args_{}", std::process::id()));
        std::fs::create_dir_all(&workspace).expect("应创建临时工作区");
        std::fs::write(workspace.join("Cargo.toml"), "[package]\nname = \"x\"\n")
            .expect("应写入 Cargo.toml");
        let socket = workspace.join(".cqb").join("cqb_svr.http.uds");
        let full =
            scan_args_(&workspace, &socket, ScanKind_::Full, None).expect("全量参数应生成成功");
        assert!(full.contains(&"--init".to_owned()));
        assert!(full.contains(&"--once".to_owned()));
        let incremental = scan_args_(&workspace, &socket, ScanKind_::Incremental, Some("abc123"))
            .expect("增量参数应生成成功");
        assert!(incremental.contains(&"--incremental".to_owned()));
        assert!(
            incremental
                .windows(2)
                .any(|pair| pair[0] == "--base" && pair[1] == "abc123")
        );
        assert!(incremental.contains(&"--once".to_owned()));
        assert!(scan_args_(&workspace, &socket, ScanKind_::Incremental, None).is_err());

        let missing = workspace.join("missing");
        std::fs::create_dir_all(&missing).expect("应创建缺失清单的目录");
        assert!(scan_args_(&missing, &socket, ScanKind_::Initial, None).is_err());
        let _ = std::fs::remove_dir_all(&workspace);
    }
}
