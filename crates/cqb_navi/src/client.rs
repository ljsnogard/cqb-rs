//! cqb_graph 的异步 Unix socket 查询客户端与符号/关系抓取。

use core::alloc::AllocatorClone;
use core::fmt::Write as _;
use std::{
    alloc::Global,
    collections::{BTreeSet, HashSet},
    hash::RandomState,
    path::PathBuf,
};

use abs_str::String as AbsString;
use cqb_core::indexing::{
    ErrorResponse, QueryRequest, QueryResponse, QueryResult, RelationHit, RelationSnapshot,
    RelationTarget, SymbolId, SymbolSnapshot,
};
use cqb_http::client::UdsClient;

use crate::Result_;

/// 基于共享 UDS 客户端的查询客户端。
///
/// @ability analyze
/// @domain query
/// @layer analysis_layer
pub(super) struct Client_<A: AllocatorClone = Global> {
    http_: UdsClient,
    revision_: Option<AbsString<A>>,
    /// 查询与解码结果使用的 allocator。
    alloc_: A,
}

impl<A: AllocatorClone> Client_<A> {
    /// 创建客户端。
    pub(super) fn new_(
        socket_: PathBuf,
        revision_: Option<AbsString<A>>,
        alloc_: A,
    ) -> Self {
        Self {
            http_: UdsClient::new(socket_),
            revision_,
            alloc_,
        }
    }

    /// 发送一次 JSON POST 请求并读取完整响应。
    pub(super) async fn post_(&self, path_: &str, body_: &[u8]) -> Result_<cqb_http::client::Response> {
        Ok(self.http_.post(path_, body_).await?)
    }

    /// 执行查询文本。
    async fn query_(&self, expr_: &str, limit_: u64, offset_: u64) -> Result_<QueryResponse<A>> {
        let request = QueryRequest::<A> {
            query: Some(AbsString::from_str_in(expr_, A::clone(&self.alloc_))),
            spec: None,
            revision: self.revision_.clone(),
            limit: Some(limit_),
            offset: Some(offset_),
        };
        let body = cqb_http::wire::encode_json(&request)?;
        let response = self.post_("/query", &body).await?;
        if !(200u16..300u16).contains(&response.status) {
            let message = cqb_http::wire::decode_json::<ErrorResponse<A>>(
                &response.body,
                A::clone(&self.alloc_),
            )
            .map(|response| response.error.as_str().to_string())
            .unwrap_or_else(|_| String::from_utf8_lossy(&response.body).to_string());
            return Err(message.into());
        }
        let response = cqb_http::wire::decode_json::<QueryResponse<A>>(
            &response.body,
            A::clone(&self.alloc_),
        )?;
        Ok(response)
    }
}

/// 抓取全部符号。
pub(super) async fn fetch_symbols_<A: AllocatorClone>(
    client_: &Client_<A>,
) -> Result_<Vec<SymbolSnapshot<A>, A>> {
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
    let mut symbols: Vec<SymbolSnapshot<A>, A> =
        Vec::new_in(A::clone(&client_.alloc_));
    let mut seen: HashSet<SymbolId<A>, RandomState, A> =
        HashSet::with_hasher_in(Default::default(), A::clone(&client_.alloc_));
    for kind in KINDS {
        let mut offset = 0u64;
        loop {
            let response = client_.query_(&format!("kind:{kind}"), 1000, offset).await?;
            let count = response.results.len();
            for result in response.results {
                if let QueryResult::Symbol(hit) = result
                    && seen.insert(hit.symbol.id.clone())
                {
                    symbols.push(hit.symbol);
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

/// 生成不依赖 allocator 的 `Debug` 实现的关系去重键。
///
/// 键由源符号身份、目标、关系种类、解析状态与位置编出，内容等价于旧版
/// `Debug` 输出，但不要求 `A: Debug`（`BumpListAlloc` 未实现 `Debug`）。
fn relation_key_<A: AllocatorClone>(
    relation_: &RelationSnapshot<A>,
    alloc_: &A,
) -> AbsString<A> {
    let mut key = AbsString::new_in(A::clone(alloc_));
    let _ = write!(
        key,
        "{}|{:?}",
        relation_.source.file.as_str(),
        relation_.source.kind
    );
    for segment in &relation_.source.path {
        let _ = write!(key, "/{}", segment.as_str());
    }
    let _ = write!(key, "|");
    match &relation_.target {
        RelationTarget::Symbol(id) => {
            let _ = write!(key, "symbol/{}|{:?}", id.file.as_str(), id.kind);
            for segment in &id.path {
                let _ = write!(key, "/{}", segment.as_str());
            }
        }
        RelationTarget::External(name) => {
            let _ = write!(key, "external/{}", name.as_str());
        }
    }
    let _ = write!(
        key,
        "|{}|{:?}|{}|{:?}|{:?}|{:?}",
        relation_.kind.name(),
        relation_.resolution,
        relation_.span.file.as_str(),
        relation_.span.range,
        relation_.span.start,
        relation_.span.end
    );
    key
}

/// 抓取一个关系查询字段的全部结果页。
async fn fetch_relation_field_<A: AllocatorClone>(
    client_: &Client_<A>,
    expr_: &str,
    relations_: &mut Vec<RelationHit<A>, A>,
    seen_: &mut HashSet<AbsString<A>, RandomState, A>,
) -> Result_<()> {
    let mut offset = 0u64;
    loop {
        let response = client_.query_(expr_, 1000, offset).await?;
        let count = response.results.len();
        for result in response.results {
            if let QueryResult::Relation(hit) = result {
                let key = relation_key_(&hit.relation, &client_.alloc_);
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
///
/// 返回标准 `String`：结果只用于拼装发往 cqb_svr 的查询表达式文本（网络输入
/// 边界），不进入泛型分析结果。
pub(super) fn quote_relation_value_(value_: &str) -> String {
    let escaped = value_.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// 抓取全部可查询关系。
pub(super) async fn fetch_relations_<A: AllocatorClone>(
    client_: &Client_<A>,
    symbols_: &[SymbolSnapshot<A>],
) -> Result_<Vec<RelationHit<A>, A>> {
    let mut relations: Vec<RelationHit<A>, A> =
        Vec::new_in(A::clone(&client_.alloc_));
    let mut seen: HashSet<AbsString<A>, RandomState, A> =
        HashSet::with_hasher_in(Default::default(), A::clone(&client_.alloc_));
    let mut prefixes: BTreeSet<AbsString<A>, A> =
        BTreeSet::new_in(A::clone(&client_.alloc_));
    for symbol in symbols_ {
        if let Some((prefix, _)) = symbol.full_path.as_str().split_once("::") {
            prefixes.insert(AbsString::from_str_in(prefix, A::clone(&client_.alloc_)));
        }
    }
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
        eprintln!("cqb_navi: 已按 crate 前缀 {prefix} 抓取关系");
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
