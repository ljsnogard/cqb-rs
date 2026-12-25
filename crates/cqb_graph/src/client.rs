//! cqb_graph 的同步 Unix socket 查询客户端与符号/关系抓取。

use std::{
    alloc::Global,
    collections::{BTreeSet, HashSet},
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
};

use abs_denco::{
    driver::sync::{XtReadDecode, XtWriteEncode},
    message::{DecodeCtx, TrDecode, TrEncode},
};
use abs_str::String as AbsString;
use cqb_core::indexing::{
    ErrorResponse, QueryRequest, QueryResponse, QueryResult, RelationHit, SymbolSnapshot,
};
use json_denco::message::{JsonDecoder, JsonEncoder, JsonFormatConfig};

use crate::Result_;

/// 使用 json_denco 编码协议请求体。
fn encode_json_<T: TrEncode>(value_: &T) -> std::result::Result<Vec<u8>, String> {
    let config = JsonFormatConfig::compact_default();
    let generator = value_.encoder_with_ctx(config.message);
    let mut encoder = JsonEncoder::new(generator, config);
    let mut out = Vec::new();
    let mut window = [0u8; 8192usize];
    out.encode::<T, _>(&mut encoder, &mut window)
        .map_err(|error| format!("JSON 编码失败：{error}"))?;
    Ok(out)
}

/// 使用 json_denco 解码协议响应体。
fn decode_json_<T>(bytes_: &[u8], alloc_: T::Alloc) -> std::result::Result<T, String>
where
    T: TrDecode,
    T::Alloc: core::alloc::Allocator + Clone,
{
    let config = JsonFormatConfig::compact_default();
    let parser = T::decoder_with_ctx(DecodeCtx::value(config.message, alloc_));
    let decoder = JsonDecoder::new(parser, config);
    let mut cursor = bytes_;
    let mut window = [0u8; 8192usize];
    cursor
        .decode(decoder, &mut window)
        .map_err(|error| format!("JSON 解码失败：{error}"))
}

/// 在响应缓冲区中定位 HTTP 头部结束标记。
fn header_end_(buf_: &[u8]) -> Option<usize> {
    buf_.windows(4usize)
        .position(|window| window == b"\r\n\r\n")
}

/// 解析 HTTP 状态码与响应体。
fn parse_response_(raw_: &[u8]) -> std::result::Result<(u16, Vec<u8>), String> {
    let end = header_end_(raw_).ok_or_else(|| "HTTP 响应缺少头部结束标记".to_string())?;
    let head = std::str::from_utf8(&raw_[..end])
        .map_err(|error| format!("HTTP 响应头不是有效 UTF-8：{error}"))?;
    let status = head
        .split("\r\n")
        .next()
        .and_then(|line| line.split_whitespace().nth(1usize))
        .ok_or_else(|| "HTTP 状态行缺少状态码".to_string())?
        .parse::<u16>()
        .map_err(|error| format!("HTTP 状态码非法：{error}"))?;
    let body = &raw_[end + 4usize..];
    let content_length = head
        .split("\r\n")
        .skip(1usize)
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok());
    let body = match content_length {
        Some(len) if len <= body.len() => body[..len].to_vec(),
        _ => body.to_vec(),
    };
    Ok((status, body))
}

/// 同步 Unix socket HTTP 客户端。
///
/// @ability analyze
/// @domain query
/// @layer analysis_layer
pub(super) struct Client_ {
    socket_: PathBuf,
    revision_: Option<String>,
}

impl Client_ {
    /// 创建客户端。
    pub(super) fn new_(socket_: PathBuf, revision_: Option<String>) -> Self {
        Self {
            socket_,
            revision_,
        }
    }

    /// 发送一次 HTTP 请求。
    fn request_(
        &self,
        method_: &str,
        path_: &str,
        body_: Option<&[u8]>,
    ) -> Result_<(u16, Vec<u8>)> {
        let mut stream = UnixStream::connect(&self.socket_)?;
        let body_len = body_.map(|body| body.len()).unwrap_or(0usize);
        let head = if body_.is_some() {
            format!(
                "{method_} {path_} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {body_len}\r\nConnection: close\r\n\r\n"
            )
        } else {
            format!(
                "{method_} {path_} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
        };
        stream.write_all(head.as_bytes())?;
        if let Some(body) = body_ {
            stream.write_all(body)?;
        }
        let mut raw = Vec::new();
        let mut expected_total = None;
        let mut chunk = [0u8; 8192usize];
        loop {
            let read = stream.read(&mut chunk)?;
            if read > 0usize {
                raw.extend_from_slice(&chunk[..read]);
            }
            if expected_total.is_none()
                && let Some(end) = header_end_(&raw)
            {
                let head = std::str::from_utf8(&raw[..end])
                    .map_err(|error| format!("HTTP 响应头不是有效 UTF-8：{error}"))?;
                let content_length = head
                    .split("\r\n")
                    .skip(1usize)
                    .filter_map(|line| line.split_once(':'))
                    .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                    .unwrap_or(0usize);
                expected_total = Some(end + 4usize + content_length);
            }
            if let Some(total) = expected_total
                && raw.len() >= total
            {
                break;
            }
            if read == 0usize {
                break;
            }
        }
        parse_response_(&raw).map_err(Into::into)
    }

    /// 发送一次 JSON POST 请求。
    pub(super) fn post_(&self, path_: &str, body_: &[u8]) -> Result_<(u16, Vec<u8>)> {
        self.request_("POST", path_, Some(body_))
    }

    /// 发送一次 GET 请求。
    pub(super) fn get_(&self, path_: &str) -> Result_<(u16, Vec<u8>)> {
        self.request_("GET", path_, None)
    }

    /// 执行查询文本。
    fn query_(&self, expr_: &str, limit_: u64, offset_: u64) -> Result_<QueryResponse<Global>> {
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
        let body = encode_json_(&request)?;
        let (status, response) = self.post_("/query", &body)?;
        if !(200u16..300u16).contains(&status) {
            let message = decode_json_::<ErrorResponse<Global>>(&response, Global)
                .map(|response| response.error.as_str().to_string())
                .unwrap_or_else(|_| String::from_utf8_lossy(&response).to_string());
            return Err(message.into());
        }
        let response = decode_json_::<QueryResponse<Global>>(&response, Global)?;
        Ok(response)
    }
}

/// 抓取全部符号。
pub(super) fn fetch_symbols_(client_: &Client_) -> Result_<Vec<SymbolSnapshot<Global>>> {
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
            let response = client_.query_(&format!("kind:{kind}"), 1000, offset)?;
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
fn fetch_relation_field_(
    client_: &Client_,
    expr_: &str,
    relations_: &mut Vec<RelationHit<Global>>,
    seen_: &mut HashSet<String>,
) -> Result_<()> {
    let mut offset = 0u64;
    loop {
        let response = client_.query_(expr_, 1000, offset)?;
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
pub(super) fn fetch_relations_(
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
            fetch_relation_field_(client_, &expr, &mut relations, &mut seen)?;
        }
        eprintln!("cqb_graph: 已按 crate 前缀 {prefix} 抓取关系");
    }
    Ok(relations)
}


#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：HTTP 响应解析能读取状态码并按 Content-Length 截断响应体。
    /// Test goal: HTTP response parsing reads the status code and truncates the body
    /// by Content-Length.
    ///
    /// - 手段：构造带 `Content-Length: 2` 的原始响应并调用 `parse_response_`。
    /// - 判定：状态码为 200，响应体恰好为两个字节 `{}`，忽略尾部多余数据。
    /// - Method: build a raw response with `Content-Length: 2` and call `parse_response_`.
    /// - Verdict: the status is 200 and the body is exactly the two declared bytes, ignoring
    ///   trailing extra data.
    #[test]
    fn parse_response_reads_status_and_body_() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}EXTRA";
        assert_eq!(
            parse_response_(raw).expect("响应应解析成功"),
            (200u16, b"{}".to_vec())
        );
    }

    /// 测试目标：缺少头部结束标记的 HTTP 响应返回错误。
    /// Test goal: an HTTP response without the header terminator returns an error.
    ///
    /// - 手段：调用 `parse_response_` 解析不含 `\r\n\r\n` 的字节串。
    /// - 判定：结果为 `Err`。
    /// - Method: call `parse_response_` with bytes that contain no `\r\n\r\n`.
    /// - Verdict: the result is `Err`.
    #[test]
    fn parse_response_rejects_missing_header_end_() {
        assert!(parse_response_(b"HTTP/1.1 200 OK").is_err());
    }
}
