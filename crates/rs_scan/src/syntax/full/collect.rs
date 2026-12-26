//! 类型路径与调用路径的 AST visitor。

use alloc::vec::Vec;
use core::alloc::Allocator;

use abs_str::String as AbsString;
use syn::{
    visit::{self, Visit},
    spanned::Spanned,
};

use crate::span::TextRange;

use super::{
    paths::path_string_,
    span::range_of_span_,
};

/// 收集类型路径的 visitor。
///
/// @ability analyze
/// @domain symbol
/// @layer semantic_layer
pub(super) struct TypeCollector_<'a, A: Allocator> {
    /// 收集到的类型路径与位置。
    pub(super) paths_: Vec<(AbsString<A>, TextRange), A>,
    /// 分配器。
    pub(super) alloc_: &'a A,
}

impl<'ast, A: Allocator + Clone> Visit<'ast> for TypeCollector_<'_, A> {
    fn visit_type_path(&mut self, node: &'ast syn::TypePath) {
        let text = path_string_(&node.path);
        if !text.is_empty() {
            self.paths_.push((
                AbsString::from_str_in(&text, A::clone(self.alloc_)),
                range_of_span_(node.span()),
            ));
        }
        visit::visit_type_path(self, node);
    }
}

/// 收集函数/方法调用路径的 visitor。
///
/// @ability analyze
/// @domain relation
/// @layer semantic_layer
pub(super) struct CallCollector_<'a, A: Allocator> {
    /// 调用目标与位置。
    pub(super) calls_: Vec<(AbsString<A>, TextRange), A>,
    /// 分配器。
    pub(super) alloc_: &'a A,
}

impl<'ast, A: Allocator + Clone> Visit<'ast> for CallCollector_<'_, A> {
    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = &*node.func {
            let text = path_string_(&path.path);
            if !text.is_empty() {
                self.calls_.push((
                    AbsString::from_str_in(&text, A::clone(self.alloc_)),
                    range_of_span_(node.span()),
                ));
            }
        }
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        self.calls_.push((
            AbsString::from_str_in(&node.method.to_string(), A::clone(self.alloc_)),
            range_of_span_(node.span()),
        ));
        visit::visit_expr_method_call(self, node);
    }
}

