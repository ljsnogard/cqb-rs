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
