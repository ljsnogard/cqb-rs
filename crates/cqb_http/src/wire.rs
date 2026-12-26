//! `json_denco` 协议编解码辅助。

use core::alloc::Allocator;

use abs_denco::{
    driver::sync::{XtReadDecode, XtWriteEncode},
    message::{DecodeCtx, TrDecode, TrEncode},
};
use json_denco::message::{JsonDecoder, JsonEncoder, JsonFormatConfig};

use crate::HttpError;

/// 用 `json_denco` 把协议值编码为紧凑 JSON 字节。
///
/// # Example
///
/// ```no_run
/// use abs_str::String as AbsString;
/// use cqb_core::indexing::ErrorResponse;
/// let response = ErrorResponse {
///     error: AbsString::from_str_in("demo", std::alloc::Global),
/// };
/// let bytes = cqb_http::wire::encode_json(&response).expect("编码应成功");
/// assert!(!bytes.is_empty());
/// ```
pub fn encode_json<T: TrEncode>(value: &T) -> Result<Vec<u8>, HttpError> {
    let config = JsonFormatConfig::compact_default();
    let generator = value.encoder_with_ctx(config.message);
    let mut encoder = JsonEncoder::new(generator, config);
    let mut out = Vec::new();
    let mut window = [0u8; 8192usize];
    out.encode::<T, _>(&mut encoder, &mut window)
        .map_err(|error| HttpError::Json(format!("JSON 编码失败：{error}")))?;
    Ok(out)
}

/// 用 `json_denco` 把紧凑 JSON 字节解码为协议值。
///
/// 分配器由调用方通过 `alloc` 注入到协议值的 allocator 参数中。
pub fn decode_json<T>(bytes: &[u8], alloc: T::Alloc) -> Result<T, HttpError>
where
    T: TrDecode,
    T::Alloc: Allocator + Clone,
{
    let config = JsonFormatConfig::compact_default();
    let parser = T::decoder_with_ctx(DecodeCtx::value(config.message, alloc));
    let decoder = JsonDecoder::new(parser, config);
    let mut cursor: &[u8] = bytes;
    let mut window = [0u8; 8192usize];
    cursor
        .decode(decoder, &mut window)
        .map_err(|error| HttpError::Json(format!("JSON 解码失败：{error}")))
}

#[cfg(test)]
mod tests_ {
    use std::alloc::Global;

    use abs_str::String as AbsString;
    use cqb_core::indexing::ErrorResponse;

    use super::*;

    /// 测试目标：协议值编码后能解码回相同内容，非法 JSON 返回 `HttpError::Json`。
    /// Test goal: an encoded protocol value decodes back to the same content, and invalid
    /// JSON returns `HttpError::Json`.
    ///
    /// - 手段：构造 `ErrorResponse<Global>`，调用 `encode_json` 与 `decode_json`，再用非法
    ///   字节调用 `decode_json`。
    /// - 判定：往返解码错误文本一致；非法输入返回 `Err(HttpError::Json(_))`。
    /// - Method: build `ErrorResponse<Global>`, call `encode_json` and `decode_json`, then
    ///   call `decode_json` with invalid bytes.
    /// - Verdict: the round-tripped error text matches; invalid input returns
    ///   `Err(HttpError::Json(_))`.
    #[test]
    fn wire_round_trips_and_rejects_invalid_json_() {
        let response = ErrorResponse {
            error: AbsString::from_str_in("oops", Global),
        };
        let bytes = encode_json(&response).expect("编码应成功");
        let decoded: ErrorResponse<Global> =
            decode_json(&bytes, Global).expect("解码应成功");
        assert_eq!(decoded.error.as_str(), "oops");
        assert!(matches!(
            decode_json::<ErrorResponse<Global>>(b"{", Global),
            Err(HttpError::Json(_))
        ));
    }
}
