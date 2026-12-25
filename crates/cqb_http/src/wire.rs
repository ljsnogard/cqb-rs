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
