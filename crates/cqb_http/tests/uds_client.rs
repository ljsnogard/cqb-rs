//! `cqb_http` 异步 UDS 客户端的集成测试。

use std::{
    convert::Infallible,
    path::{Path, PathBuf},
};

use abs_cancel::{CancelledToken, NonCancellableToken, TrMayCancel};
use bytes::Bytes;
use compio::net::{UnixListener, UnixStream};
use cqb_http::{HttpError, client::UdsClient};
use cyper_core::HyperStream;
use http_body_util::{BodyExt, Full};
use hyper::{
    Request, Response, StatusCode,
    body::Incoming,
    server::conn::http1,
    service::service_fn,
};

/// 创建本测试专用目录并返回 socket 路径。
fn prepare_socket_(name_: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "cqb_http_{}_{}",
        std::process::id(),
        name_
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("测试目录应可创建");
    let socket = dir.join("srv.uds");
    (dir, socket)
}

/// 处理一个连接：回显方法、路径与请求体；`/missing` 返回 404。
async fn serve_connection_(stream: UnixStream) {
    let io = HyperStream::new_plain(stream);
    let service = service_fn(|request: Request<Incoming>| async move {
        let method = request.method().clone();
        let path = request.uri().path().to_string();
        let body = request
            .into_body()
            .collect()
            .await
            .map(|collected| collected.to_bytes())
            .unwrap_or_default();
        let status = if path == "/missing" {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::OK
        };
        let text = format!("{method} {path} {}", String::from_utf8_lossy(&body));
        let response = Response::builder()
            .status(status)
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(text)))
            .expect("响应应可构造");
        Ok::<_, Infallible>(response)
    });
    let _ = http1::Builder::new()
        .serve_connection(io, service)
        .await;
}

/// 在后台接受连接并逐个处理。
fn serve_in_background_(listener: UnixListener) {
    compio::runtime::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    compio::runtime::spawn(serve_connection_(stream)).detach();
                }
                Err(_) => continue,
            }
        }
    })
    .detach();
}

/// 测试目标：客户端可经 UDS 发送 HTTP/1.1 POST 与 GET 并读取状态码与完整响应体，
/// 可取消路径在未取消令牌下正常完成。
/// Test goal: the client sends HTTP/1.1 POST and GET over UDS, reads the status code and
/// full body, and the cancellable path completes with an uncancelled token.
///
/// - 手段：启动回显请求方法/路径/请求体的 UDS hyper 服务，依次 POST `/echo`、GET
///   `/missing` 并使用 `NonCancellableToken` 调用 `may_cancel_with`。
/// - 判定：POST 状态 200 且响应体含方法与请求体；GET 状态 404；响应体与请求内容一致。
/// - Method: start a UDS hyper server echoing method/path/body, POST `/echo`, GET
///   `/missing`, and use `may_cancel_with(NonCancellableToken)`.
/// - Verdict: POST returns 200 with the method and body echoed; GET returns 404; bodies
///   match the request content.
#[compio::test]
async fn post_get_and_uncancelled_token_() {
    let (dir, socket) = prepare_socket_("post_get");
    let listener = UnixListener::bind(&socket).await.expect("应可绑定 UDS");
    serve_in_background_(listener);
    let client = UdsClient::new(&socket);

    let response = client
        .post("/echo", b"{\"a\":1}")
        .may_cancel_with(NonCancellableToken::new())
        .await
        .expect("POST 应成功");
    assert_eq!(response.status, 200u16);
    assert_eq!(
        String::from_utf8_lossy(&response.body),
        "POST /echo {\"a\":1}"
    );

    let response = client.get("/missing").await.expect("GET 应成功");
    assert_eq!(response.status, 404u16);
    assert_eq!(String::from_utf8_lossy(&response.body), "GET /missing ");

    let _ = std::fs::remove_dir_all(dir);
}

/// 测试目标：已取消的令牌让客户端异步入口立即返回 `HttpError::Cancelled`。
/// Test goal: an already-cancelled token makes the async client entry return
/// `HttpError::Cancelled` immediately.
///
/// - 手段：即使 UDS socket 不存在，也对 `get` / `post` 返回的 future 调用
///   `may_cancel_with(CancelledToken::new())`。
/// - 判定：两者都返回 `Err(HttpError::Cancelled)`，而不是连接错误。
/// - Method: call `may_cancel_with(CancelledToken::new())` on futures from `get` / `post`
///   even though the UDS socket does not exist.
/// - Verdict: both return `Err(HttpError::Cancelled)`, not a connection error.
#[compio::test]
async fn cancelled_token_returns_cancelled_() {
    let (dir, socket) = prepare_socket_("cancelled");
    let client = UdsClient::new(&socket);

    let result = client
        .get("/echo")
        .may_cancel_with(CancelledToken::new())
        .await;
    assert!(matches!(result, Err(HttpError::Cancelled)));

    let result = client
        .post("/echo", b"{}")
        .may_cancel_with(CancelledToken::new())
        .await;
    assert!(matches!(result, Err(HttpError::Cancelled)));

    let _ = std::fs::remove_dir_all(dir);
}

/// 测试目标：连接不存在的 UDS socket 时返回带上下文的 `HttpError::Http`。
/// Test goal: connecting to a missing UDS socket returns a context-bearing
/// `HttpError::Http`.
///
/// - 手段：对不存在的 socket 调用 `get` 并 `.await`。
/// - 判定：结果为 `Err(HttpError::Http(_))`，错误文本包含目标 UDS 路径。
/// - Method: call `get` against a nonexistent socket and await it.
/// - Verdict: the result is `Err(HttpError::Http(_))` whose message contains the target
///   UDS path.
#[compio::test]
async fn missing_socket_reports_http_error_() {
    let (dir, socket) = prepare_socket_("missing");
    let client = UdsClient::new(&socket);
    let result = client.get("/echo").await;
    match result {
        Err(HttpError::Http(message)) => {
            assert!(message.contains(socket.to_string_lossy().as_ref()), "{message}");
        }
        other => panic!("应返回 HTTP 错误：{other:?}"),
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// 测试目标：客户端只保留按状态码返回响应的语义，不把非 2xx 转成错误。
/// Test goal: the client returns non-2xx responses with their status instead of turning
/// them into errors.
///
/// - 手段：通过 `UdsClient::new` 创建客户端并用 `get("/missing")` 请求 404 路径。
/// - 判定：返回 `Ok` 且状态码为 404。
/// - Method: create a client with `UdsClient::new` and request a 404 path with
///   `get("/missing")`.
/// - Verdict: returns `Ok` with status 404.
#[compio::test]
async fn keeps_non_success_status_() {
    let (dir, socket) = prepare_socket_("status");
    let listener = UnixListener::bind(&socket).await.expect("应可绑定 UDS");
    serve_in_background_(listener);
    let client = UdsClient::new(Path::new(&socket));
    let response = client.get("/missing").await.expect("请求应得到响应");
    assert_eq!(response.status, 404u16);
    let _ = std::fs::remove_dir_all(dir);
}
