//! 基于 hyper 与 compio 的异步 UDS HTTP 客户端。
//!
//! 客户端使用 hyper 1.x 的 legacy 连接池客户端与一个很薄的 UDS connector：connector 用
//! `compio::net::UnixStream` 连接 socket，再交给 `cyper_core::HyperStream` 适配为 hyper
//! 的运行时 IO；HTTP/1.1 请求序列化、响应解析与连接复用全部由 hyper 完成。
//!
//! 公开异步入口返回 `{Op}Async` 类型，可以 `.await`，也可以调用
//! `.may_cancel_with(token)` 后 `.await`。取消由 `abs_cancel::ok_or::XtOkOr` 在上层与
//! 请求 future 竞速实现：compio 的取消令牌无法中断 hyper 在途请求，因此取消会丢弃
//! 请求 future 并返回 [`HttpError::Cancelled`]，底层连接在 drop 时释放。若需要真正中断
//! 在途 IO，需另行评估 hyper/cyper 适配或上游支持。

use std::{
    future::Future,
    io,
    path::PathBuf,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use abs_cancel::{TrCancellationToken, ok_or::XtOkOr};
use bytes::Bytes;
use compio::net::UnixStream;
use cyper_core::{CompioExecutor, CompioTimer, HyperStream};
use gen_mcf2::gen_may_cancel_future;
use http_body_util::{BodyExt, Full};
use hyper::{
    Method, Request, Uri, Version,
    rt::{Read, ReadBufCursor, Write},
};
use hyper_util::client::legacy::{
    Client,
    connect::{Connected, Connection},
};
use send_wrapper::SendWrapper;
use tower_service::Service;

pub use crate::error::HttpError;

/// HTTP 响应状态码与响应体。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Response {
    /// HTTP 状态码。
    pub status: u16,
    /// 响应体字节。
    pub body: Vec<u8>,
}

/// 通过一条 UDS 连接发送请求的 timeout 设置。
const K_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(90u64);

/// 包一层 `HyperStream<UnixStream>` 以提供本地 `Connection` 实现（孤儿规则要求本地类型）。
#[derive(Debug)]
struct UdsStream_ {
    stream_: HyperStream<UnixStream>,
}

impl Connection for UdsStream_ {
    fn connected(&self) -> Connected {
        Connected::new()
    }
}

impl Read for UdsStream_ {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: ReadBufCursor<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream_).poll_read(cx, buf)
    }
}

impl Write for UdsStream_ {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream_).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream_).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream_).poll_shutdown(cx)
    }
}

/// 忽略 URI 目的地、始终连接固定 UDS socket 的 connector。
#[derive(Clone, Debug)]
struct UdsConnector_ {
    socket_: Arc<PathBuf>,
}

impl Service<Uri> for UdsConnector_ {
    type Response = UdsStream_;
    type Error = io::Error;
    type Future = SendWrapper<Pin<Box<dyn Future<Output = io::Result<Self::Response>>>>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, _uri: Uri) -> Self::Future {
        let socket = Arc::clone(&self.socket_);
        SendWrapper::new(Box::pin(async move {
            let stream = UnixStream::connect(socket.as_path()).await?;
            Ok(UdsStream_ {
                stream_: HyperStream::new_plain(stream),
            })
        }))
    }
}

/// 异步 UDS HTTP 客户端。
///
/// 同一实例复用 hyper 连接池；clone 后共享连接池与目标 socket。
#[derive(Clone)]
pub struct UdsClient {
    client_: Client<UdsConnector_, Full<Bytes>>,
    socket_: Arc<PathBuf>,
}

impl UdsClient {
    /// 创建指向 `socket` 的 UDS 客户端。
    ///
    /// 创建本身不发起连接；首次请求在 compio 运行时中连接 socket。
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        let socket_ = Arc::new(socket.into());
        let mut builder = Client::builder(CompioExecutor);
        builder
            .pool_timer(CompioTimer)
            .pool_idle_timeout(K_POOL_IDLE_TIMEOUT);
        let client_ = builder.build(UdsConnector_ {
            socket_: Arc::clone(&socket_),
        });
        Self { client_, socket_ }
    }

    /// 发送一个 POST 请求；响应体为 JSON 字节。
    ///
    /// 需要取消时对返回的 future 调用 `.may_cancel_with(token)`。
    pub fn post<'f>(&'f self, path: &'f str, body: &'f [u8]) -> PostAsync<'f, 'f> {
        PostAsync::new(self, path, body)
    }

    /// 发送一个 GET 请求。
    ///
    /// 需要取消时对返回的 future 调用 `.may_cancel_with(token)`。
    pub fn get<'f>(&'f self, path: &'f str) -> GetAsync<'f, 'f> {
        GetAsync::new(self, path)
    }

}

/// 把错误连同 source 链格式化为可读文本。
fn describe_error_(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(inner) = source {
        text.push('：');
        text.push_str(&inner.to_string());
        source = inner.source();
    }
    text
}

/// 发送一次原始 HTTP 请求并读取完整响应。
async fn send_request_(
    client_: &UdsClient,
    method_: Method,
    path_: &str,
    body_: Option<&[u8]>,
) -> Result<Response, HttpError> {
    let uri = format!("http://localhost{path_}")
        .parse::<Uri>()
        .map_err(|error| HttpError::Http(format!("HTTP 请求路径非法 {path_}：{error}")))?;
    let body = Full::new(Bytes::copy_from_slice(body_.unwrap_or_default()));
    let mut request = Request::builder()
        .method(method_)
        .uri(uri)
        .version(Version::HTTP_11)
        .body(body)
        .map_err(|error| HttpError::Http(format!("构造 HTTP 请求失败：{error}")))?;
    if body_.is_some() {
        request.headers_mut().insert(
            hyper::header::CONTENT_TYPE,
            hyper::header::HeaderValue::from_static("application/json"),
        );
    }
    let response = client_.client_.request(request).await.map_err(|error| {
        HttpError::Http(format!(
            "向 UDS {} 发送 HTTP 请求失败：{}",
            client_.socket_.display(),
            describe_error_(&error)
        ))
    })?;
    let status = response.status().as_u16();
    let body = response
        .into_body()
        .collect()
        .await
        .map_err(|error| {
            HttpError::Http(format!(
                "读取 UDS {} 的 HTTP 响应失败：{}",
                client_.socket_.display(),
                describe_error_(&error)
            ))
        })?
        .to_bytes()
        .to_vec();
    Ok(Response { status, body })
}

/// POST 请求 step 函数。
#[gen_may_cancel_future(Post, pub, new(pub(crate)))]
async fn post_async_<'f, C>(
    client_: &'f UdsClient,
    path_: &'f str,
    body_: &'f [u8],
    cancel: C,
) -> Result<Response, HttpError>
where
    C: TrCancellationToken,
{
    if cancel.is_cancelled() {
        return Err(HttpError::Cancelled);
    }
    let outcome = send_request_(client_, Method::POST, path_, Some(body_))
        .ok_or(cancel.child_token().cancellation())
        .await;
    match outcome {
        Ok(result) => result,
        Err(_) => Err(HttpError::Cancelled),
    }
}

/// GET 请求 step 函数。
#[gen_may_cancel_future(Get, pub, new(pub(crate)))]
async fn get_async_<'f, C>(
    client_: &'f UdsClient,
    path_: &'f str,
    cancel: C,
) -> Result<Response, HttpError>
where
    C: TrCancellationToken,
{
    if cancel.is_cancelled() {
        return Err(HttpError::Cancelled);
    }
    let outcome = send_request_(client_, Method::GET, path_, None)
        .ok_or(cancel.child_token().cancellation())
        .await;
    match outcome {
        Ok(result) => result,
        Err(_) => Err(HttpError::Cancelled),
    }
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：错误链格式化与连接缺失 socket 时通过 `send_request_` 返回 HTTP 错误。
    /// Test goal: error-chain formatting works and `send_request_` returns an HTTP error
    /// when the socket is missing.
    ///
    /// - 手段：用带 message 的 `io::Error` 调用 `describe_error_`；对不存在的临时 socket
    ///   调用 `send_request_`。
    /// - 判定：格式化文本包含原始错误文本；请求返回 `Err(HttpError::Http(_))`。
    /// - Method: call `describe_error_` with a message-bearing `io::Error`; call
    ///   `send_request_` against a nonexistent temporary socket.
    /// - Verdict: the formatted text contains the original message; the request returns
    ///   `Err(HttpError::Http(_))`.
    #[compio::test]
    async fn send_request_reports_missing_socket_() {
        let error = io::Error::new(io::ErrorKind::NotFound, "demo failure");
        assert!(describe_error_(&error).contains("demo failure"));
        let socket = std::env::temp_dir().join(format!(
            "cqb_http_missing_{}.uds",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&socket);
        let client = UdsClient::new(&socket);
        let result = send_request_(&client, Method::GET, "/health", None).await;
        assert!(matches!(result, Err(HttpError::Http(_))));
    }
}
