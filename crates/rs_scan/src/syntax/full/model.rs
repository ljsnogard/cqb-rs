//! 完整解析的输入上下文与输出类型。

use alloc::{alloc::Global, vec::Vec};
use core::alloc::Allocator;

use cqb_core::indexing::{RelationSnapshot, SymbolSnapshot};

use crate::model::ScanDiagnostic;

/// 文件所属 crate 与模块路径上下文。
///
/// @ability analyze
/// @domain syntax
/// @layer semantic_layer
pub(crate) struct FileContext {
    /// crate 名；无法判断时为 `None`。
    pub(crate) crate_name_: Option<String>,
    /// 文件级模块路径，例如 `src/labels.rs` 为 `["labels"]`。
    pub(crate) module_path_: Vec<String>,
}

/// 一个文件的完整符号/关系解析结果。
///
/// @ability analyze
/// @domain syntax
/// @layer semantic_layer
pub(crate) struct FullParse<A: Allocator = Global> {
    /// 符号。
    pub(crate) symbols_: Vec<SymbolSnapshot<A>, A>,
    /// 关系。
    pub(crate) relations_: Vec<RelationSnapshot<A>, A>,
    /// syn 解析诊断。
    pub(crate) diagnostics_: Vec<ScanDiagnostic<A>, A>,
}

