//! `cidb`：CQB 的代码索引数据库。
//!
//! 本 crate 是 Turso 的唯一入口：SQL、表、FTS 索引、事务与历史查询都封装在这里。
//! 对外只暴露类型化的快照/增量应用与查询 API；`cqb_svr` 不接触 Turso 类型、表或 SQL。
//! 数据库操作通过独占连接的 worker 线程串行执行，公共 API 为同步阻塞调用。

mod db;
mod error;
mod query;
mod store;
mod tables;

pub use db::IndexDb;
pub use error::DbError;
