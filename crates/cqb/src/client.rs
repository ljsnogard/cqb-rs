//! cqb 的 UDS HTTP 客户端与 QuerySpec 读取。

use std::{
    alloc::Global,
    path::{Path, PathBuf},
};

use abs_denco::{
    driver::sync::{XtReadDecode, XtWriteEncode},
    message::{DecodeCtx, TrDecode, TrEncode},
};
use compio::{
    buf::BufResult,
    io::{AsyncRead, AsyncWriteExt},
    net::UnixStream,
};
use cqb_core::indexing::QuerySpec;
use json_denco::message::{JsonDecoder, JsonEncoder, JsonFormatConfig};

/// 用 json_denco 编码协议值为 JSON 字节。
pub(super) fn encode_json_<T: TrEncode>(value: &T) -> Result<Vec<u8>, String> {
    let config = JsonFormatConfig::compact_default();
    let generator = value.encoder_with_ctx(config.message);
    let mut encoder = JsonEncoder::new(generator, config);
    let mut out = Vec::new();
    let mut window = [0u8; 8192usize];
    out.encode::<T, _>(&mut encoder, &mut window)
        .map_err(|error| format!("JSON 编码失败：{error}"))?;
    Ok(out)
}

/// 用 json_denco 解码协议值。
pub(super) fn decode_json_<T>(bytes: &[u8], alloc: T::Alloc) -> Result<T, String>
where
    T: TrDecode,
    T::Alloc: core::alloc::Allocator + Clone,
{
    let config = JsonFormatConfig::compact_default();
    let parser = T::decoder_with_ctx(DecodeCtx::value(config.message, alloc));
    let decoder = JsonDecoder::new(parser, config);
    let mut cursor: &[u8] = bytes;
    let mut window = [0u8; 8192usize];
    cursor
        .decode(decoder, &mut window)
        .map_err(|error| format!("JSON 解码失败：{error}"))
}

/// 在缓冲区中查找 HTTP 头结束位置。
fn header_end_(buf: &[u8]) -> Option<usize> {
    buf.windows(4usize).position(|window| window == b"\r\n\r\n")
}

/// 从 HTTP 头中解析 Content-Length。
fn content_length_(head: &str) -> Result<usize, String> {
    let mut content_length = 0usize;
    for line in head.split("\r\n").skip(1usize) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("content-length") {
            content_length = value
                .trim()
                .parse::<usize>()
                .map_err(|error| format!("Content-Length 非法：{error}"))?;
        }
    }
    Ok(content_length)
}

/// 解析完整 HTTP 响应，返回状态码与响应体。
fn parse_response_(buf: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let Some(end) = header_end_(buf) else {
        return Err("HTTP 响应缺少头部结束标记".into());
    };
    let head = std::str::from_utf8(&buf[..end])
        .map_err(|error| format!("HTTP 响应头不是有效 UTF-8：{error}"))?;
    let status_line = head
        .split("\r\n")
        .next()
        .ok_or_else(|| "HTTP 响应缺少状态行".to_string())?;
    let status = status_line
        .split_whitespace()
        .nth(1usize)
        .ok_or_else(|| format!("HTTP 状态行非法：{status_line}"))?
        .parse::<u16>()
        .map_err(|error| format!("HTTP 状态码非法：{error}"))?;
    let content_length = content_length_(head)?;
    let body_start = end + 4usize;
    let body_end = (body_start + content_length).min(buf.len());
    Ok((status, buf[body_start..body_end].to_vec()))
}

/// 向 UDS 上的 cqb_svr 发送一个 POST 请求。
pub(super) async fn post_http_(socket: &Path, path: &str, body: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let mut stream = UnixStream::connect(socket)
        .await
        .map_err(|error| format!("连接 UDS {} 失败：{error}", socket.display()))?;
    let header = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let mut request = header.into_bytes();
    request.extend_from_slice(body);
    let BufResult(result, _) = stream.write_all(request).await;
    result.map_err(|error| format!("写入 HTTP 请求失败：{error}"))?;

    let mut buf = Vec::new();
    let mut expected_total = None;
    loop {
        let BufResult(result, chunk) = stream.read(vec![0u8; 8192usize]).await;
        let read = result.map_err(|error| format!("读取 HTTP 响应失败：{error}"))?;
        if read > 0usize {
            buf.extend_from_slice(&chunk[..read]);
        }
        if expected_total.is_none()
            && let Some(end) = header_end_(&buf)
        {
            let head = std::str::from_utf8(&buf[..end])
                .map_err(|error| format!("HTTP 响应头不是有效 UTF-8：{error}"))?;
            expected_total = Some(end + 4usize + content_length_(head)?);
        }
        if let Some(total) = expected_total
            && buf.len() >= total
        {
            break;
        }
        if read == 0usize {
            break;
        }
    }
    parse_response_(&buf)
}

/// 查找包含 `.git` 的仓库根目录；找不到时返回当前目录。
pub(super) fn find_repo_root_() -> PathBuf {
    let current = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut dir = current.clone();
    loop {
        if dir.join(".git").exists() {
            return dir;
        }
        if !dir.pop() {
            return current;
        }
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
    decode_json_::<QuerySpec<Global>>(&bytes, Global)
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：HTTP 响应解析能读取状态码与按 Content-Length 截断的响应体。
    /// Test goal: HTTP response parsing reads the status code and truncates the body by
    /// Content-Length.
    ///
    /// - 手段：构造带 `Content-Length: 2` 的原始响应并调用 `parse_response_`。
    /// - 判定：状态码为 200，响应体恰好为两个字节 `{}`。
    /// - Method: build a raw response with `Content-Length: 2` and call `parse_response_`.
    /// - Verdict: the status is 200 and the body is exactly the two declared bytes.
    #[test]
    fn parse_response_reads_status_and_body_() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(
            parse_response_(raw).expect("响应应解析成功"),
            (200u16, b"{}".to_vec())
        );
    }
}
