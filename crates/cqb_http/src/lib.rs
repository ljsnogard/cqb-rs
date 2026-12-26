//! CQB 工具共用的 UDS HTTP 与 JSON 辅助。
//!
//! - [`wire`] 集中 `json_denco` 编解码；
//! - [`client`]（feature `client`，默认开启）提供基于 hyper 与 compio 的异步 UDS 客户端；
//! - [`server`]（feature `server`，默认关闭）提供 axum 服务端通用响应与查询参数辅助；
//! - [`path`] 提供仓库根目录与默认 UDS socket 路径查找。
//!
//! 客户端公开异步入口遵守 `abs_cancel` 约定：返回 `{Op}Async` 类型，调用者可以直接
//! `.await`，也可以先 `.may_cancel_with(token)` 再 `.await`；取消错误映射为
//! `HttpError::Cancelled`。当前 hyper 在途请求不会被 compio 取消令牌中断，取消是上层
//! 竞速实现，详见 [`client`] 模块文档。

#![cfg_attr(feature = "server", feature(allocator_ext))]
#![cfg_attr(feature = "client", feature(impl_trait_in_assoc_type))]

mod error;
pub mod path;
pub mod wire;

pub use error::HttpError;

#[cfg(feature = "client")]
pub mod client;

#[cfg(feature = "server")]
pub mod server;
