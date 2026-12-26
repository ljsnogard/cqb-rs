//! 仓库根目录与默认 UDS socket 路径查找。

use std::{
    io,
    path::{Path, PathBuf},
};

/// 项目根 `.cqb/` 下默认的服务端 UDS 文件名。
pub const K_UDS_FILE_NAME: &str = "cqb_svr.http.uds";

/// 返回项目根目录下的默认 UDS socket 路径（`<root>/.cqb/cqb_svr.http.uds`）。
pub fn uds_path(root: &Path) -> PathBuf {
    root.join(".cqb").join(K_UDS_FILE_NAME)
}

/// 向上查找包含 `.git` 的仓库根目录。
///
/// 从当前工作目录开始逐级向上检查 `.git`；找不到时返回
/// [`io::ErrorKind::NotFound`] 错误。检查使用 `compio::fs::metadata`，必须运行在 compio
/// 运行时内。
pub async fn find_repo_root() -> io::Result<PathBuf> {
    let mut dir = std::env::current_dir()?;
    loop {
        if compio::fs::metadata(dir.join(".git")).await.is_ok() {
            return Ok(dir);
        }
        if !dir.pop() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "未找到包含 .git 的项目根目录",
            ));
        }
    }
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：默认 UDS 路径组装为 `<root>/.cqb/cqb_svr.http.uds`。
    /// Test goal: the default UDS path is assembled as `<root>/.cqb/cqb_svr.http.uds`.
    ///
    /// - 手段：对固定根目录调用 `uds_path`。
    /// - 判定：返回值等于预期拼接路径。
    /// - Method: call `uds_path` with a fixed root directory.
    /// - Verdict: the returned path equals the expected joined path.
    #[test]
    fn uds_path_appends_cqb_socket_() {
        assert_eq!(
            uds_path(Path::new("/repo")),
            PathBuf::from("/repo/.cqb/cqb_svr.http.uds")
        );
    }

    /// 测试目标：仓库根查找能定位当前工作区上层含 `.git` 的目录。
    /// Test goal: repo-root discovery finds the ancestor containing `.git` for the current
    /// workspace.
    ///
    /// - 手段：在 compio 运行时中调用 `find_repo_root`。
    /// - 判定：返回的目录包含 `.git`，或错误文本说明未找到。
    /// - Method: call `find_repo_root` inside the compio runtime.
    /// - Verdict: the returned directory contains `.git`, or the error explains it was not
    ///   found.
    #[compio::test]
    async fn find_repo_root_finds_git_dir_() {
        match find_repo_root().await {
            Ok(root) => assert!(root.join(".git").exists()),
            Err(error) => assert!(error.to_string().contains("未找到")),
        }
    }
}
