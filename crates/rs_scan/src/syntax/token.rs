//! 语法层输出的通用注释 token。
//!
//! token 只描述注释种类与源码字节范围，不解释 `///` 等文档标记；文档标记识别由
//! comments 层的适配器负责。

use crate::span::TextRange;

/// 注释种类。
///
/// @ability scan
/// @domain rs_scan_scan_comment, rs_scan_scan_syntax
/// @layer rs_scan_scan_layer
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CommentKind {
    /// 行注释 `//...`。
    Line,
    /// 块注释 `/*...*/`。
    Block,
}

/// 一个源码注释 token。
///
/// @ability scan
/// @domain rs_scan_scan_comment, rs_scan_scan_syntax
/// @layer rs_scan_scan_layer
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CommentToken {
    /// 注释种类。
    pub(crate) kind_: CommentKind,
    /// 整个注释节点的字节范围（含注释标记）。
    pub(crate) node_range_: TextRange,
    /// 是否为语法上的内置注释（`//!` 或 `/*! */`）。
    pub(crate) inner_: bool,
}
