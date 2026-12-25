//! 独立的语法解析层。
//!
//! `quick` 使用 tree-sitter 做快速的声明轮廓与注释 token 提取；`full` 使用 syn
//! 做完整 AST 的符号、关系提取。两层都不包含标签语法。

mod full;
mod quick;
mod token;

pub(crate) use full::{
    FileContext, parse_full_,
};
pub(crate) use quick::{
    SyntaxItem, parse_quick_,
};
pub(crate) use token::{
    CommentKind, CommentToken,
};
