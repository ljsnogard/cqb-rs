//! 通过 cqb_svr 查询健康状态与搜索结果。

use std::{
    alloc::Global,
    path::{Path, PathBuf},
};

use abs_str::String as AbsString;
use cqb_core::indexing::{ErrorResponse, HealthResponse, QueryRequest, QueryResponse, QueryResult};
use cqb_http::client::UdsClient;

/// 当前索引服务状态摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HealthInfo_ {
    /// 是否已经索引过至少一个版本。
    pub(super) indexed_: bool,
    /// 当前版本的编号。
    pub(super) version_id_: Option<u64>,
    /// 当前版本的提交号；工作区快照可能没有。
    pub(super) commit_: Option<String>,
    /// 当前版本的符号数。
    pub(super) symbols_: u64,
    /// 当前版本的关系数。
    pub(super) relations_: u64,
    /// 历史版本数。
    pub(super) versions_: u64,
}

/// 一条可在搜索列表中展示的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SearchItem_ {
    /// 当前结果列表内的稳定编号。
    pub(super) id_: u64,
    /// 结果类别（符号种类或 `relation`）。
    pub(super) kind_: String,
    /// 主标题，通常是符号全路径。
    pub(super) title_: String,
    /// 次标题，例如签名或关系目标。
    pub(super) detail_: Option<String>,
    /// 点击结果后应打开的绝对文件路径。
    pub(super) file_: PathBuf,
    /// 起始行号，从 1 开始。
    pub(super) line_: u32,
    /// 起始列号，从 1 开始。
    pub(super) column_: u32,
}

/// 一次搜索的响应摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SearchResponse_ {
    /// 当前页结果。
    pub(super) items_: Vec<SearchItem_>,
    /// 满足条件的总数。
    pub(super) total_: u64,
    /// 实际查询的版本。
    pub(super) revision_: Option<String>,
}

/// 查询当前工作区的 `/health`。
pub(super) fn health_(socket: &Path) -> Result<HealthInfo_, String> {
    let runtime = compio::runtime::Runtime::new()
        .map_err(|error| format!("创建 compio 运行时失败：{error}"))?;
    runtime.block_on(async {
        let client = UdsClient::new(socket);
        let response = client
            .get("/health")
            .await
            .map_err(|error| format!("连接 cqb_svr 失败：{error}"))?;
        if !(200u16..300u16).contains(&response.status) {
            return Err(decode_error_(&response.body, response.status));
        }
        let health: HealthResponse<Global> = cqb_http::wire::decode_json(&response.body, Global)
            .map_err(|error| format!("解析 /health 响应失败：{error}"))?;
        Ok(health_info_(health))
    })
}

/// 向当前工作区的 `cqb_svr` 发起一次 `/query`。
pub(super) fn search_(
    socket: &Path,
    workspace: &Path,
    query: &str,
    limit: u64,
) -> Result<SearchResponse_, String> {
    let runtime = compio::runtime::Runtime::new()
        .map_err(|error| format!("创建 compio 运行时失败：{error}"))?;
    runtime.block_on(async {
        let request = QueryRequest::<Global> {
            query: Some(AbsString::from_str_in(query, Global)),
            spec: None,
            revision: None,
            limit: Some(limit),
            offset: None,
        };
        let body = cqb_http::wire::encode_json(&request)
            .map_err(|error| format!("编码查询请求失败：{error}"))?;
        let client = UdsClient::new(socket);
        let response = client
            .post("/query", &body)
            .await
            .map_err(|error| format!("连接 cqb_svr 失败：{error}"))?;
        if !(200u16..300u16).contains(&response.status) {
            return Err(decode_error_(&response.body, response.status));
        }
        let response: QueryResponse<Global> =
            cqb_http::wire::decode_json(&response.body, Global)
                .map_err(|error| format!("解析查询响应失败：{error}"))?;
        let total_ = response.total;
        let revision_ = response
            .revision
            .as_ref()
            .map(|revision| revision.as_str().to_owned());
        Ok(SearchResponse_ {
            items_: search_items_(response, workspace),
            total_,
            revision_,
        })
    })
}

/// 把 `/health` 响应压缩成界面需要的字段。
fn health_info_(response: HealthResponse<Global>) -> HealthInfo_ {
    HealthInfo_ {
        indexed_: response.indexed,
        version_id_: response.version.as_ref().map(|version| version.id),
        commit_: response
            .version
            .as_ref()
            .and_then(|version| version.meta.commit.as_ref())
            .map(|commit| commit.as_str().to_owned()),
        symbols_: response.symbols,
        relations_: response.relations,
        versions_: response.versions,
    }
}

/// 把查询结果转换成界面列表项。
fn search_items_(response: QueryResponse<Global>, workspace: &Path) -> Vec<SearchItem_> {
    response
        .results
        .into_iter()
        .enumerate()
        .map(|(index, result)| match result {
            QueryResult::Symbol(hit) => {
                let symbol = hit.symbol;
                let detail = symbol.signature.as_str().trim();
                SearchItem_ {
                    id_: index as u64,
                    kind_: symbol.id.kind.name().to_owned(),
                    title_: symbol.full_path.as_str().to_owned(),
                    detail_: (!detail.is_empty()).then(|| detail.to_owned()),
                    file_: resolve_file_(workspace, symbol.span.file.as_str()),
                    line_: symbol.span.start.line,
                    column_: symbol.span.start.column,
                }
            }
            QueryResult::Relation(hit) => {
                let detail = match &hit.target {
                    Some(target) => format!(
                        "{} → {}",
                        hit.relation.kind.name(),
                        target.full_path.as_str()
                    ),
                    None => format!("{} → 外部/未解析", hit.relation.kind.name()),
                };
                SearchItem_ {
                    id_: index as u64,
                    kind_: "relation".to_owned(),
                    title_: hit.source.full_path.as_str().to_owned(),
                    detail_: Some(detail),
                    file_: resolve_file_(workspace, hit.source.span.file.as_str()),
                    line_: hit.source.span.start.line,
                    column_: hit.source.span.start.column,
                }
            }
        })
        .collect()
}

/// 把查询响应里的路径解析为绝对路径。
pub(super) fn resolve_file_(workspace: &Path, file: &str) -> PathBuf {
    let path = PathBuf::from(file);
    if path.is_absolute() {
        path
    } else {
        workspace.join(path)
    }
}

/// 解析服务端错误响应；失败时回退到响应原文。
pub(super) fn decode_error_(body: &[u8], status: u16) -> String {
    cqb_http::wire::decode_json::<ErrorResponse<Global>>(body, Global)
        .map(|error| error.error.as_str().to_owned())
        .unwrap_or_else(|_| {
            let text = String::from_utf8_lossy(body);
            format!("cqb_svr 返回 {status}：{text}")
        })
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：查询结果中的相对路径按工作区解析为绝对路径，符号种类保留稳定名字。
    /// Test goal: relative paths in query results resolve against the workspace and symbol
    /// kinds keep their stable names.
    ///
    /// - 手段：构造只含一个符号结果的 `QueryResponse`，调用结果转换函数。
    /// - 判定：文件路径基于工作区拼接，行号/列号与种类名字符合输入。
    /// - Method: build a `QueryResponse` with one symbol result and call the result converter.
    /// - Verdict: the file path is joined to the workspace, and line/column/kind match the input.
    #[test]
    fn search_items_resolve_symbol_paths_() {
        use std::alloc::Global;

        use abs_str::String as AbsString;
        use cqb_core::indexing::{
            DeclKind, QueryResult, SourcePos, SourceSpan, SymbolHit, SymbolId, SymbolSnapshot,
            TextRange, Visibility,
        };

        let path = AbsString::from_str_in("src/lib.rs", Global);
        let symbol = SymbolSnapshot::<Global> {
            id: SymbolId {
                file: path.clone(),
                kind: DeclKind::Function,
                path: vec![AbsString::from_str_in("demo", Global)],
            },
            name: AbsString::from_str_in("demo", Global),
            full_path: AbsString::from_str_in("demo::demo", Global),
            crate_name: None,
            module_path: Vec::new(),
            visibility: Visibility::Public,
            signature: AbsString::from_str_in("fn demo()", Global),
            doc: AbsString::from_str_in("", Global),
            span: SourceSpan {
                file: path,
                range: TextRange { start: 0, end: 1 },
                start: SourcePos { line: 7, column: 3 },
                end: SourcePos { line: 7, column: 4 },
            },
            tags: Vec::new(),
            fingerprint: 1,
        };
        let response = QueryResponse::<Global> {
            query: Some(AbsString::from_str_in("demo", Global)),
            revision: Some(AbsString::from_str_in("v1", Global)),
            results: vec![QueryResult::Symbol(SymbolHit {
                symbol,
                revision: None,
            })],
            total: 1,
        };
        let workspace = std::env::temp_dir();
        let items = search_items_(response, &workspace);
        assert_eq!(items.len(), 1usize);
        assert_eq!(items[0].file_, workspace.join("src/lib.rs"));
        assert_eq!(items[0].line_, 7u32);
        assert_eq!(items[0].column_, 3u32);
        assert_eq!(items[0].kind_, "function");
    }
}
