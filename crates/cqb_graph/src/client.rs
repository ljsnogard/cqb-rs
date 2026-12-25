//! cqb_graph 的异步 Unix socket 查询客户端与符号/关系抓取。

use std::{
    alloc::Global,
    collections::{BTreeSet, HashSet},
    path::PathBuf,
};

use abs_str::String as AbsString;
use cqb_core::indexing::{
    ErrorResponse, QueryRequest, QueryResponse, QueryResult, RelationHit, SymbolSnapshot,
};
use cqb_http::client::UdsClient;

use crate::Result_;

/// 基于共享 UDS 客户端的查询客户端。
///
/// @ability analyze
/// @domain query
/// @layer analysis_layer
pub(super) struct Client_ {
    http_: UdsClient,
    revision_: Option<String>,
}

impl Client_ {
    /// 创建客户端。
    pub(super) fn new_(socket_: PathBuf, revision_: Option<String>) -> Self {
        Self {
            http_: UdsClient::new(socket_),
            revision_,
        }
    }

    /// 发送一次 JSON POST 请求并读取完整响应。
    pub(super) async fn post_(&self, path_: &str, body_: &[u8]) -> Result_<cqb_http::client::Response> {
        Ok(self.http_.post(path_, body_).await?)
    }

    /// 执行查询文本。
    async fn query_(&self, expr_: &str, limit_: u64, offset_: u64) -> Result_<QueryResponse<Global>> {
        let request = QueryRequest::<Global> {
            query: Some(AbsString::from_str_in(expr_, Global)),
            spec: None,
            revision: self
                .revision_
                .as_deref()
                .map(|value| AbsString::from_str_in(value, Global)),
            limit: Some(limit_),
            offset: Some(offset_),
        };
        let body = cqb_http::wire::encode_json(&request)?;
        let response = self.post_("/query", &body).await?;
        if !(200u16..300u16).contains(&response.status) {
            let message = cqb_http::wire::decode_json::<ErrorResponse<Global>>(&response.body, Global)
                .map(|response| response.error.as_str().to_string())
                .unwrap_or_else(|_| String::from_utf8_lossy(&response.body).to_string());
            return Err(message.into());
        }
        let response = cqb_http::wire::decode_json::<QueryResponse<Global>>(&response.body, Global)?;
        Ok(response)
    }
}

/// 抓取全部符号。
pub(super) async fn fetch_symbols_(client_: &Client_) -> Result_<Vec<SymbolSnapshot<Global>>> {
    const KINDS: [&str; 11] = [
        "function",
        "struct",
        "enum",
        "union",
        "trait",
        "type_alias",
        "const",
        "static",
        "module",
        "impl",
        "macro",
    ];
    let mut symbols = Vec::new();
    let mut seen = HashSet::new();
    for kind in KINDS {
        let mut offset = 0u64;
        loop {
            let response = client_.query_(&format!("kind:{kind}"), 1000, offset).await?;
            let count = response.results.len();
            for result in response.results {
                if let QueryResult::Symbol(hit) = result {
                    let key = format!("{:?}", hit.symbol.id);
                    if seen.insert(key) {
                        symbols.push(hit.symbol);
                    }
                }
            }
            offset += count as u64;
            if offset >= response.total || count == 0 {
                break;
            }
        }
    }
    Ok(symbols)
}

/// 抓取一个关系查询字段的全部结果页。
async fn fetch_relation_field_(
    client_: &Client_,
    expr_: &str,
    relations_: &mut Vec<RelationHit<Global>>,
    seen_: &mut HashSet<String>,
) -> Result_<()> {
    let mut offset = 0u64;
    loop {
        let response = client_.query_(expr_, 1000, offset).await?;
        let count = response.results.len();
        for result in response.results {
            if let QueryResult::Relation(hit) = result {
                let key = format!("{:?}", hit.relation);
                if seen_.insert(key) {
                    relations_.push(hit);
                }
            }
        }
        offset += count as u64;
        if offset >= response.total || count == 0 {
            break;
        }
    }
    Ok(())
}

/// 为查询字段值加引号和转义。
pub(super) fn quote_relation_value_(value_: &str) -> String {
    let escaped = value_.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// 抓取全部可查询关系。
pub(super) async fn fetch_relations_(
    client_: &Client_,
    symbols_: &[SymbolSnapshot<Global>],
) -> Result_<Vec<RelationHit<Global>>> {
    let mut relations = Vec::new();
    let mut seen = HashSet::new();
    let prefixes: BTreeSet<String> = symbols_
        .iter()
        .filter_map(|symbol| {
            symbol
                .full_path
                .as_str()
                .split_once("::")
                .map(|(prefix, _)| prefix.to_string())
        })
        .collect();
    for prefix in &prefixes {
        for field in [
            "references",
            "implements",
            "contains",
            "depends",
            "external-depends",
        ] {
            let expr = if prefix
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            {
                format!("{field}:{prefix}*")
            } else {
                format!("{field}:{}*", quote_relation_value_(prefix))
            };
            fetch_relation_field_(client_, &expr, &mut relations, &mut seen).await?;
        }
        eprintln!("cqb_graph: 已按 crate 前缀 {prefix} 抓取关系");
    }
    Ok(relations)
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：关系查询值中的引号与反斜杠被正确转义。
    /// Test goal: quotes and backslashes in relation query values are escaped correctly.
    ///
    /// - 手段：构造包含双引号与反斜杠的符号路径并调用 `quote_relation_value_`。
    /// - 判定：返回的字符串以双引号包围，内部特殊字符前均有反斜杠。
    /// - Method: call `quote_relation_value_` with a path containing a quote and backslash.
    /// - Verdict: the result is wrapped in quotes and every special character is
    ///   backslash-escaped.
    #[test]
    fn quote_relation_value_escapes_() {
        assert_eq!(quote_relation_value_("a\\b\"c"), "\"a\\\\b\\\"c\"");
    }
}
