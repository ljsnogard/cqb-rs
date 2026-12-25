//! 共享 HTTP 辅助的错误类型。

use std::fmt;

/// `cqb_http` 的错误类型。
///
/// JSON 编解码错误保留中文说明；客户端连接、请求与响应读取失败归入 [`HttpError::Http`]；
/// 取消令牌先于请求完成触发时返回 [`HttpError::Cancelled`]。
#[derive(Debug)]
pub enum HttpError {
    /// JSON 编解码失败。
    Json(String),
    /// 连接、请求发送或 HTTP 响应读取失败。
    Http(String),
    /// 取消令牌在请求完成前触发。
    Cancelled,
}

impl fmt::Display for HttpError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(message) | Self::Http(message) => formatter.write_str(message),
            Self::Cancelled => formatter.write_str("请求已取消"),
        }
    }
}

impl std::error::Error for HttpError {}
