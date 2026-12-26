//! syn 完整 AST 解析：提取符号、关系与解析状态。

mod builder;
mod collect;
mod model;
mod parse;
mod paths;
mod relations;
mod resolve;
mod span;
mod use_paths;
mod walk;
mod walk_impl;

pub(crate) use model::FileContext;
pub(crate) use parse::parse_full_;
