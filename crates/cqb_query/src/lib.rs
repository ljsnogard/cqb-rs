//! CQB 查询语法适配层。
//!
//! 本 crate 使用 `tantivy-query-grammar` 解析 GitHub/Lucene 风格的查询文本，并把 AST
//! 校验、归一化为 `cqb_core::indexing::QuerySpec`。字段白名单、取值校验与 schema
//! 输出也集中在这里，`cqb_svr` 与 `cqb` 小工具共享同一套规则。
//!
//! # allocator
//!
//! [`QueryError`] 使用 `A = Global` 且约束 `A: AllocatorClone`；`parse_query` 返回
//! `Global` 结果，`parse_query_with` 接受调用方 allocator。schema 输出提供 `_in`
//! 变体（`schema_json_in`、`schema_json_pretty_in`、`schema_text_in`、`field_names_in`），
//! 其余入口以 `Global` 作为便捷默认。
//!
//! schema 的 denco wire 类型声明 `A: Allocator = Global`（嵌套容器子机只生成
//! `A: Allocator` 约束），编码缓冲仍由 `json_denco` 的 `Vec<u8>` 边界承接，结果再
//! 复制进调用方 allocator。

#![feature(allocator_ext)]

extern crate alloc;

mod adapter;
mod error;
mod schema;

pub use adapter::{
    parse_query, parse_query_with,
};
pub use error::QueryError;
pub use schema::{
    FIELDS, FieldSpec, field_names, field_names_in, fields, schema_json, schema_json_in,
    schema_json_pretty, schema_json_pretty_in, schema_text, schema_text_in,
};
