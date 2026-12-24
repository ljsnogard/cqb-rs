//! 通过 `cqb_svr.http.uds` 发送索引更新的最小 HTTP/1.1 客户端。

use core::alloc::Allocator;
use std::{alloc::Global, path::Path};

use abs_denco::{
    driver::sync::{XtReadDecode, XtWriteEncode},
    message::{DecodeCtx, TrDecode, TrEncode},
};
use alloc::vec::Vec;
use compio::{
    buf::BufResult,
    io::{AsyncRead, AsyncWriteExt},
    net::UnixStream,
};
use cqb_core::indexing::{IndexOp, IndexUpdate, IndexUpdateResponse};
use json_denco::message::{JsonDecoder, JsonEncoder, JsonFormatConfig};

/// 单次 HTTP 请求最多携带的索引操作数。
const K_INDEX_BATCH: usize = 256usize;

/// 用 json_denco 把一个协议值编码为 JSON 字节。
fn encode_json_<T: TrEncode>(value: &T) -> Result<Vec<u8>, String> {
    let config = JsonFormatConfig::compact_default();
    let generator = value.encoder_with_ctx(config.message);
    let mut encoder = JsonEncoder::new(generator, config);
    let mut out = Vec::new();
    let mut window = [0u8; 8192usize];
    out.encode::<T, _>(&mut encoder, &mut window)
        .map_err(|error| format!("JSON 编码失败：{error}"))?;
    Ok(out)
}

/// 用 json_denco 把 JSON 字节解码为协议值，分配器由调用方注入。
fn decode_json_<T>(bytes: &[u8], alloc: T::Alloc) -> Result<T, String>
where
    T: TrDecode,
    T::Alloc: Allocator + Clone,
{
    let config = JsonFormatConfig::compact_default();
    let parser = T::decoder_with_ctx(DecodeCtx::value(config.message, alloc));
    let decoder = JsonDecoder::new(parser, config);
    let mut cursor: &[u8] = bytes;
    let mut window = [0u8; 8192usize];
    let decoded: T = cursor
        .decode(decoder, &mut window)
        .map_err(|error| format!("JSON 解码失败：{error}"))?;
    Ok(decoded)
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

/// 解析完整的 HTTP 响应，返回状态码与响应体。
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
async fn post_http_(socket: &Path, path: &str, body: &[u8]) -> Result<Vec<u8>, String> {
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
    let (status, response_body) = parse_response_(&buf)?;
    if !(200u16..300u16).contains(&status) {
        let text = String::from_utf8_lossy(&response_body);
        return Err(format!("cqb_svr 返回 HTTP {status}：{text}"));
    }
    Ok(response_body)
}

/// 把索引操作分批通过 HTTP 提交给 cqb_svr。
pub(crate) async fn send_index_update_<A: Allocator + Clone>(
    socket: &Path,
    ops: &[IndexOp<A>],
    alloc: &A,
) -> Result<IndexUpdateResponse, String> {
    let mut applied = 0u64;
    for chunk in ops.chunks(K_INDEX_BATCH) {
        let mut batch = Vec::new_in(A::clone(alloc));
        for op in chunk {
            batch.push(op.clone());
        }
        let update = IndexUpdate { ops: batch };
        let body = encode_json_(&update)?;
        let response_body = post_http_(socket, "/index", &body).await?;
        let response: IndexUpdateResponse = decode_json_(&response_body, Global)?;
        applied += response.applied;
    }
    Ok(IndexUpdateResponse { applied })
}
