//! cqb_svr 的 JSON 编解码辅助（json_denco + abs_denco 同步驱动）。

use core::alloc::Allocator;

use abs_denco::{
    driver::sync::{XtReadDecode, XtWriteEncode},
    message::{DecodeCtx, TrDecode, TrEncode},
};
use json_denco::message::{JsonDecoder, JsonEncoder, JsonFormatConfig};

/// 用 json_denco 编码协议值为 JSON 字节。
pub(crate) fn encode_json_<T: TrEncode>(value: &T) -> Result<Vec<u8>, String> {
    let config = JsonFormatConfig::compact_default();
    let generator = value.encoder_with_ctx(config.message);
    let mut encoder = JsonEncoder::new(generator, config);
    let mut out = Vec::new();
    let mut window = [0u8; 8192usize];
    out.encode::<T, _>(&mut encoder, &mut window)
        .map_err(|error| format!("JSON 编码失败：{error}"))?;
    Ok(out)
}

/// 用 json_denco 解码协议值；allocator 由调用方注入。
pub(crate) fn decode_json_<T>(bytes: &[u8], alloc: T::Alloc) -> Result<T, String>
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
