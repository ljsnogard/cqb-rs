//! 查询适配错误类型。

use alloc::vec::Vec;
use core::{
    alloc::AllocatorClone,
    fmt,
};

use std::alloc::Global;

use abs_str::String as AbsString;

/// 查询语法或字段校验错误。
///
/// @ability search
/// @domain diagnostic
/// @layer query_layer
pub struct QueryError<A: AllocatorClone = Global> {
    /// 面向调用方的错误说明。
    pub message: AbsString<A>,
    /// 错误在查询文本中的字节位置（如果可确定）。
    pub position: Option<usize>,
    /// 遇到非法字段或取值时给出的候选项。
    pub candidates: Vec<AbsString<A>, A>,
}

impl<A: AllocatorClone> QueryError<A> {
    /// 使用给定 allocator 构造一个不带位置与候选的错误。
    pub fn new_in(message: &str, allocator: A) -> Self {
        let message = AbsString::from_str_in(message, A::clone(&allocator));
        Self {
            message,
            position: None,
            candidates: Vec::new_in(allocator),
        }
    }

    /// 附加错误位置。
    pub fn with_position(mut self, position: usize) -> Self {
        self.position = Some(position);
        self
    }

    /// 附加候选项列表。
    pub fn with_candidates<I>(mut self, candidates: I) -> Self
    where
        I: IntoIterator<Item = AbsString<A>>,
    {
        self.candidates.clear();
        for candidate in candidates {
            self.candidates.push(candidate);
        }
        self
    }
}

impl QueryError<Global> {
    /// 使用全局 allocator 构造一个不带位置与候选的错误。
    pub fn new(message: impl Into<String>) -> Self {
        let message: String = message.into();
        Self {
            message: AbsString::from_str_in(&message, Global),
            position: None,
            candidates: Vec::new(),
        }
    }
}

impl<A: AllocatorClone> fmt::Debug for QueryError<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QueryError")
            .field("message", &self.message.as_str())
            .field("position", &self.position)
            .field(
                "candidates",
                &self
                    .candidates
                    .iter()
                    .map(|candidate| candidate.as_str())
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl<A: AllocatorClone> fmt::Display for QueryError<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message.as_str())?;
        if let Some(position) = self.position {
            write!(f, "（位置 {position}）")?;
        }
        if !self.candidates.is_empty() {
            f.write_str("；候选：")?;
            for (index, candidate) in self.candidates.iter().enumerate() {
                if index > 0usize {
                    f.write_str("、")?;
                }
                f.write_str(candidate.as_str())?;
            }
        }
        Ok(())
    }
}

impl<A: AllocatorClone> std::error::Error for QueryError<A> {}
