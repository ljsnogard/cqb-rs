//! cqb_svr 的时间与哈希辅助。

use std::time::{SystemTime, UNIX_EPOCH};

/// 当前 Unix 秒。
pub(super) fn now_secs_() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// 计算稳定的 FNV-1a 哈希文本。
pub(super) fn fnv1a_(bytes_: &[u8]) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for &byte in bytes_ {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3u64);
    }
    format!("{hash:016x}")
}
