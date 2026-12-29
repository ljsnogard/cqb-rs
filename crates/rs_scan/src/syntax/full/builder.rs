//! 符号与关系构建器状态及路径/指纹辅助。

use alloc::vec::Vec;
use core::alloc::Allocator;
use std::hash::{DefaultHasher, Hash, Hasher};

use abs_str::String as AbsString;
use cqb_core::indexing::{
    CfgCondition, DeclKind, RelationSnapshot, SymbolId, SymbolSnapshot,
};
use proc_macro2::Span;
use syn::{Attribute, ImplItem, Item, Meta, TraitItem};

use crate::{
    model::ScanDiagnostic,
    span::{LineIndex, SourcePath},
};

use super::{
    paths::normalize_own_name_,
    span::range_of_span_,
};
use crate::syntax::quick::SyntaxItem;

/// 符号与关系构建器。
///
/// @ability analyze
/// @domain symbol
/// @layer semantic_layer
pub(super) struct Builder_<'a, A: Allocator + Clone> {
    /// 源文件路径。
    pub(super) file_: &'a SourcePath<A>,
    /// 源码文本。
    pub(super) source_: &'a str,
    /// 行首索引。
    pub(super) line_index_: &'a LineIndex<A>,
    /// 分配器。
    pub(super) alloc_: &'a A,
    /// tree-sitter 语法条目。
    pub(super) syntax_items_: &'a [SyntaxItem<A>],
    /// crate 名。
    pub(super) crate_name_: Option<AbsString<A>>,
    /// 文件级模块路径。
    pub(super) module_path_: Vec<AbsString<A>, A>,
    /// 根模块符号身份。
    pub(super) root_id_: SymbolId<A>,
    /// 已构建符号。
    pub(super) symbols_: Vec<SymbolSnapshot<A>, A>,
    /// 已构建关系。
    pub(super) relations_: Vec<RelationSnapshot<A>, A>,
    /// 诊断。
    pub(super) diagnostics_: Vec<ScanDiagnostic<A>, A>,
    /// 已收集的 use 导入别名（alias -> 规范化目标路径）。
    pub(super) imports_: Vec<(AbsString<A>, AbsString<A>), A>,
    /// 当前继承的 cfg 条件栈（多个条件按 AND 组合）。
    pub(super) cfg_stack_: Vec<AbsString<A>, A>,
    /// 当前声明是否为测试入口。
    pub(super) test_entry_: bool,
}


impl<A: Allocator + Clone> Builder_<'_, A> {
    /// 加入一个去重后的 cfg 条件。
    fn push_cfg_condition_(&mut self, condition: &str) {
        if self
            .cfg_stack_
            .iter()
            .any(|existing| existing.as_str() == condition)
        {
            return;
        }
        self.cfg_stack_
            .push(AbsString::from_str_in(condition, A::clone(self.alloc_)));
    }

    /// 进入一个声明的 cfg 上下文，返回恢复标记。
    pub(super) fn begin_cfg_(&mut self, attrs: &[Attribute]) -> (usize, bool) {
        let marker = (self.cfg_stack_.len(), self.test_entry_);
        let mut test_entry = marker.1;
        for attr in attrs {
            if attr.path().is_ident("cfg")
                && let Meta::List(list) = &attr.meta
            {
                let condition = list.tokens.to_string();
                if !condition.is_empty() {
                    self.push_cfg_condition_(&condition);
                }
            } else if attr
                .path()
                .segments
                .last()
                .is_some_and(|segment| segment.ident == "test")
            {
                test_entry = true;
                self.push_cfg_condition_("test");
            }
        }
        self.test_entry_ = test_entry;
        marker
    }

    /// 恢复进入声明前的 cfg 上下文。
    pub(super) fn end_cfg_(&mut self, marker: (usize, bool)) {
        self.cfg_stack_.truncate(marker.0);
        self.test_entry_ = marker.1;
    }

    /// 返回当前声明的 cfg 归属。
    pub(super) fn current_cfg_(&self) -> Option<CfgCondition<A>> {
        if self.cfg_stack_.is_empty() && !self.test_entry_ {
            return None;
        }
        let mut conditions = Vec::new_in(A::clone(self.alloc_));
        for condition in &self.cfg_stack_ {
            conditions.push(condition.clone());
        }
        Some(CfgCondition {
            conditions,
            test_entry: self.test_entry_,
        })
    }

    /// 构造子路径。
    pub(super) fn child_path_(
        &self,
        parent: &[AbsString<A>],
        name: &str,
    ) -> Vec<AbsString<A>, A> {
        let mut path = Vec::new_in(A::clone(self.alloc_));
        for part in parent {
            path.push(part.clone());
        }
        path.push(AbsString::from_str_in(name, A::clone(self.alloc_)));
        path
    }

    /// 构造 impl 块路径：父路径 + 类型基名 + 可选 trait 名。
    pub(super) fn impl_path_(
        &self,
        parent: &[AbsString<A>],
        type_name: &str,
        trait_name: Option<&str>,
    ) -> Vec<AbsString<A>, A> {
        let mut path = self.child_path_(parent, type_name);
        if let Some(trait_name) = trait_name {
            path.push(AbsString::from_str_in(trait_name, A::clone(self.alloc_)));
        }
        path
    }

    /// 计算符号全路径。
    pub(super) fn full_path_of_(&self, path: &[AbsString<A>]) -> AbsString<A> {
        let mut out = AbsString::new_in(A::clone(self.alloc_));
        let mut first = true;
        let push_part = |part: &str, out: &mut AbsString<A>, first: &mut bool| {
            if *first {
                *first = false;
            } else {
                out.push_str("::");
            }
            out.push_str(part);
        };
        if let Some(crate_name) = &self.crate_name_ {
            push_part(crate_name.as_str(), &mut out, &mut first);
        }
        for part in &self.module_path_ {
            push_part(part.as_str(), &mut out, &mut first);
        }
        for part in path {
            push_part(part.as_str(), &mut out, &mut first);
        }
        out
    }

    /// 规范化关系目标路径（把 `crate::` 前缀换成 crate 名）。
    pub(super) fn normalize_target_(&self, path: &str) -> AbsString<A> {
        if let Some(crate_name) = &self.crate_name_ {
            if let Some(rest) = path.strip_prefix("crate::") {
                let mut out = AbsString::new_in(A::clone(self.alloc_));
                out.push_str(crate_name.as_str());
                out.push_str("::");
                out.push_str(rest);
                return out;
            }
            if path == "crate" {
                return crate_name.clone();
            }
        }
        AbsString::from_str_in(path, A::clone(self.alloc_))
    }

    /// 计算内容指纹。
    pub(super) fn fingerprint_(&self, kind: DeclKind, name: &str, item_span: Span, header: &str) -> u64 {
        let is_container = matches!(kind, DeclKind::Module | DeclKind::Trait | DeclKind::Impl);
        let raw = if is_container {
            AbsString::from_str_in(header, A::clone(self.alloc_))
        } else {
            let range = range_of_span_(item_span);
            let start = range.start.min(self.source_.len());
            let end = range.end.min(self.source_.len()).max(start);
            AbsString::from_str_in(&self.source_[start..end], A::clone(self.alloc_))
        };
        let normalized = normalize_own_name_(raw.as_str(), name, self.alloc_);
        let mut hasher = DefaultHasher::new();
        kind.hash(&mut hasher);
        normalized.hash(&mut hasher);
        for condition in &self.cfg_stack_ {
            condition.hash(&mut hasher);
        }
        self.test_entry_.hash(&mut hasher);
        hasher.finish()
    }
}

/// 读取顶层 item 的属性列表。
pub(super) fn item_attributes_(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::ExternCrate(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::ForeignMod(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::TraitAlias(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        Item::Union(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        Item::Verbatim(_) => &[],
        _ => &[],
    }
}

/// 读取 trait 关联项的属性列表。
pub(super) fn trait_item_attributes_(item: &TraitItem) -> &[Attribute] {
    match item {
        TraitItem::Const(item) => &item.attrs,
        TraitItem::Fn(item) => &item.attrs,
        TraitItem::Type(item) => &item.attrs,
        TraitItem::Macro(item) => &item.attrs,
        TraitItem::Verbatim(_) => &[],
        _ => &[],
    }
}

/// 读取 impl 关联项的属性列表。
pub(super) fn impl_item_attributes_(item: &ImplItem) -> &[Attribute] {
    match item {
        ImplItem::Const(item) => &item.attrs,
        ImplItem::Fn(item) => &item.attrs,
        ImplItem::Type(item) => &item.attrs,
        ImplItem::Macro(item) => &item.attrs,
        ImplItem::Verbatim(_) => &[],
        _ => &[],
    }
}
