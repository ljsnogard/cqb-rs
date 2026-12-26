//! 类型化查询翻译：把 [`QuerySpec`] 转为 Turso FTS/SQL 并组装响应。

mod deps;
mod expr;
mod fields;
mod history;
mod search;
mod sql;
