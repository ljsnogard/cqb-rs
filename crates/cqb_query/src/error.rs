//! 查询适配错误类型。

use core::fmt;

/// 查询语法或字段校验错误。
///
/// @ability search
/// @domain cqb_query_search_grammar, cqb_query_search_diagnostic
/// @layer cqb_query_search_layer
#[derive(Debug)]
pub struct QueryError {
    /// 面向调用方的错误说明。
    pub message: String,
    /// 错误在查询文本中的字节位置（如果可确定）。
    pub position: Option<usize>,
    /// 遇到非法字段或取值时给出的候选项。
    pub candidates: Vec<String>,
}

impl QueryError {
    /// 构造一个不带位置与候选的错误。
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            position: None,
            candidates: Vec::new(),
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
        I: IntoIterator<Item = String>,
    {
        self.candidates = candidates.into_iter().collect();
        self
    }
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)?;
        if let Some(position) = self.position {
            write!(f, "（位置 {position}）")?;
        }
        if !self.candidates.is_empty() {
            write!(f, "；候选：{}", self.candidates.join("、"))?;
        }
        Ok(())
    }
}

impl std::error::Error for QueryError {}
