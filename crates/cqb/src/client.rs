//! cqb 的 UDS HTTP 客户端与 QuerySpec 读取。

use std::{alloc::Global, path::PathBuf};

use cqb_core::indexing::QuerySpec;

/// 查找仓库根目录；找不到时返回当前目录，保持旧版默认 socket 行为。
pub(super) async fn repo_root_() -> PathBuf {
    match cqb_http::path::find_repo_root().await {
        Ok(root) => root,
        Err(_) => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    }
}

/// 读取 `--json-query` 指定的 QuerySpec。
pub(super) fn read_json_query_(path: &str) -> Result<QuerySpec<Global>, String> {
    let bytes = if path == "-" {
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut std::io::stdin(), &mut buf)
            .map_err(|error| format!("读取 stdin 失败：{error}"))?;
        buf
    } else {
        std::fs::read(path).map_err(|error| format!("读取 {path} 失败：{error}"))?
    };
    cqb_http::wire::decode_json::<QuerySpec<Global>>(&bytes, Global)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests_ {
    use std::alloc::Global;

    use cqb_core::indexing::QuerySpec;

    use super::*;

    /// 测试目标：QuerySpec 文件可被读取并解码，缺失文件返回错误。
    /// Test goal: a QuerySpec file is read and decoded, and a missing file returns an error.
    ///
    /// - 手段：把编码后的空 `QuerySpec<Global>` 写入临时文件并调用 `read_json_query_`，
    ///   再对不存在的路径调用同一函数。
    /// - 判定：成功路径返回空节点规格；不存在路径返回 `Err`。
    /// - Method: write an encoded empty `QuerySpec<Global>` to a temporary file and call
    ///   `read_json_query_`, then call it again with a missing path.
    /// - Verdict: the success path returns an empty-node spec; the missing path returns
    ///   `Err`.
    #[test]
    fn read_json_query_reads_file_and_reports_missing_() {
        let spec = QuerySpec::<Global> {
            nodes: Vec::new(),
            root: 0u32,
            revision: None,
            limit: None,
            offset: None,
        };
        let bytes = cqb_http::wire::encode_json(&spec).expect("编码应成功");
        let path = std::env::temp_dir().join(format!(
            "cqb_json_query_{}.json",
            std::process::id()
        ));
        std::fs::write(&path, bytes).expect("临时文件应可写入");
        let loaded = read_json_query_(path.to_str().expect("路径应为 UTF-8"))
            .expect("QuerySpec 应可读取");
        assert!(loaded.nodes.is_empty());
        assert!(
            read_json_query_("/definitely/missing/query.json").is_err()
        );
        let _ = std::fs::remove_file(path);
    }

    /// 测试目标：仓库根查找返回含 `.git` 的祖先目录（或当前目录回退）。
    /// Test goal: repo-root discovery returns an ancestor containing `.git` (or the current
    /// directory fallback).
    ///
    /// - 手段：在 compio 运行时中调用 `repo_root_`。
    /// - 判定：返回路径存在且其祖先链含 `.git`，或等于当前工作目录。
    /// - Method: call `repo_root_` inside the compio runtime.
    /// - Verdict: the returned path exists and has a `.git` ancestor, or equals the current
    ///   working directory.
    #[compio::test]
    async fn repo_root_finds_git_ancestor_() {
        let root = repo_root_().await;
        let has_git = root
            .ancestors()
            .any(|ancestor| ancestor.join(".git").exists());
        let is_current = std::env::current_dir()
            .map(|current| current == root)
            .unwrap_or(false);
        assert!(has_git || is_current);
    }
}
