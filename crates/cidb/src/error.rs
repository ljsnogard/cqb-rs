//! cidb 错误类型。

use core::fmt;

/// cidb 操作错误。
///
/// @ability index
/// @domain cidb_index_diagnostic
/// @layer cidb_index_layer
#[derive(Debug)]
pub enum DbError {
    /// 底层数据库或 SQL 执行错误。
    Database(String),
    /// worker 线程已退出。
    Closed,
    /// 当前没有任何已索引版本。
    NotIndexed,
    /// 找不到指定版本。
    VersionNotFound(String),
    /// 增量请求的基线版本与当前版本不一致。
    BaseMismatch {
        /// 请求声明的基线版本。
        expected: String,
        /// 当前版本提交号。
        actual: Option<String>,
    },
    /// 查询请求不合法。
    InvalidQuery(String),
}

impl DbError {
    /// 构造数据库错误。
    pub fn database(message: impl Into<String>) -> Self {
        Self::Database(message.into())
    }
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(message) => write!(f, "数据库错误：{message}"),
            Self::Closed => f.write_str("cidb worker 已关闭"),
            Self::NotIndexed => f.write_str("当前没有已索引版本"),
            Self::VersionNotFound(revision) => write!(f, "找不到版本：{revision}"),
            Self::BaseMismatch {
                expected,
                actual,
            } => write!(
                f,
                "增量基线不匹配：期望 {expected}，当前 {}",
                actual.as_deref().unwrap_or("<无提交号>")
            ),
            Self::InvalidQuery(message) => write!(f, "查询不合法：{message}"),
        }
    }
}

impl std::error::Error for DbError {}
