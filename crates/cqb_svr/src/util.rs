//! cqb_svr 的时间与哈希辅助。

use core::alloc::AllocatorClone;
use std::time::{SystemTime, UNIX_EPOCH};

use abs_str::String as AbsString;

/// 当前 Unix 秒。
pub(super) fn now_secs_() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// 计算稳定的 FNV-1a 哈希文本并写入注入的 allocator。
pub(super) fn fnv1a_<A: AllocatorClone>(bytes_: &[u8], alloc_: &A) -> AbsString<A> {
    let mut hash = 0xcbf29ce484222325u64;
    for &byte in bytes_ {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3u64);
    }
    const K_HEX: &[u8; 16] = b"0123456789abcdef";
    let mut text = AbsString::new_in(A::clone(alloc_));
    for shift in (0usize..16usize).rev() {
        let nibble = ((hash >> (shift * 4usize)) & 0xf) as usize;
        text.push(char::from(K_HEX[nibble]));
    }
    text
}

#[cfg(test)]
mod tests_ {
    use std::alloc::Global;

    use bumplist_alloc::{BigPage, BumpListAlloc, MostFullFirst, PageSize};

    use super::*;

    /// 测试目标：`fnv1a_` 在自定义 arena allocator 上输出与 FNV-1a 64 参考值一致的文本。
    /// Test goal: `fnv1a_` produces the FNV-1a 64 reference text using a custom arena
    /// allocator.
    ///
    /// - 手段：创建 `BumpListAlloc<BigPage<MostFullFirst>>`，对 `b"hello"` 调用 `fnv1a_`。
    /// - 判定：结果为 16 位小写十六进制 `a430d84680aabd0b`。
    /// - Method: create a `BumpListAlloc<BigPage<MostFullFirst>>` and call `fnv1a_` on
    ///   `b"hello"`.
    /// - Verdict: the result is the 16-digit lowercase hex string `a430d84680aabd0b`.
    #[test]
    fn fnv1a_matches_reference_in_arena_() {
        let alloc = BumpListAlloc::with_policy::<BigPage<MostFullFirst>>(Global, PageSize::P4K)
            .expect("P4K 应受支持");
        let text = fnv1a_(b"hello", &alloc);
        assert_eq!(text.as_str(), "a430d84680aabd0b");
    }
}
