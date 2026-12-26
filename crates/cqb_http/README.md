# cqb_http

CQB 工具共用的 UDS HTTP 与 JSON 辅助 crate。用 hyper 处理 HTTP/1.1 协议与连接，用
compio + `cyper-core` 提供异步运行时适配；不再手写 HTTP 头、`Content-Length` 或响应解析。

## 模块

- `wire`：`encode_json` / `decode_json`，集中 `json_denco` + `abs_denco` 同步驱动；
  `decode_json` 接收调用方注入的 allocator。
- `client`（feature `client`，默认开启）：
  - `UdsClient::new(socket)`，`post(path, body)` 与 `get(path)` 发送 HTTP/1.1 请求；
  - 使用 hyper legacy 连接池客户端 + 薄 UDS connector（`compio::net::UnixStream` +
    `cyper_core::HyperStream` + `CompioExecutor` / `CompioTimer`）；
  - 返回 `PostAsync` / `GetAsync`，遵循 `abs_cancel` 约定：直接 `.await`，或
    `.may_cancel_with(token).await`；取消错误映射为 `HttpError::Cancelled`；
  - `HttpError`（crate 根导出）实现 `std::error::Error`，区分 `Json` / `Http` / `Cancelled`。
- `server`（feature `server`，默认关闭）：`json_response`、`error_response`、
  `query_params`。`query_params<A>` 的键、值、哈希表与解码缓冲使用调用方 allocator；
  axum/hyper `Response` 与 `Bytes` 仍是 `Global` 边界。
- `path`：`find_repo_root`（compio 异步，找不到返回 `NotFound`）与 `uds_path`
  （`<root>/.cqb/cqb_svr.http.uds`）。

`cqb_svr` 以 `default-features = false, features = ["server"]` 依赖本 crate，避免把 axum
带给客户端。

## 用法

```rust
use abs_cancel::TrMayCancel;
use cqb_http::client::UdsClient;

let client = UdsClient::new(".cqb/cqb_svr.http.uds");
// 不可取消路径
let response = client.post("/query", b"{\"query\":\"kind:struct\"}").await?;
assert_eq!(response.status, 200);
// 可取消路径；取消返回 cqb_http::HttpError::Cancelled
let response = client
    .get("/health")
    .may_cancel_with(token)
    .await?;
```

客户端必须运行在 compio 运行时内（`#[compio::test]` 或 `compio::runtime::Runtime`）。

## 取消限制

当前 hyper 在途请求不会被 compio 取消令牌中断。`may_cancel_with` 按 `rs_scan` 现有的
`abs_cancel::ok_or::XtOkOr` 上层竞速模式实现：令牌先触发时丢弃请求 future 并返回
`HttpError::Cancelled`，连接随 future 释放。若需要真正中断底层 IO，需要另行评估
hyper/cyper 适配或上游支持。

## 版本与测试

依赖版本与 workspace 对齐：compio 0.19.2、hyper 1.13.x、hyper-util 0.1.22、
cyper-core 0.9.0（cyper 0.10 beta 需要 compio 0.20，本轮不升级 compio）。

```bash
cargo test -p cqb_http --all-features
```

集成测试 `tests/uds_client.rs` 用真实 UDS hyper 服务覆盖 POST/GET、404 状态返回、
连接错误与已取消令牌路径。
