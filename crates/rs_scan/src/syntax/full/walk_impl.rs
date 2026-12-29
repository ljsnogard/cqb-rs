//! trait 与 impl 块及其关联项的遍历方法。

use alloc::vec::Vec;
use core::alloc::Allocator;

use abs_str::String as AbsString;
use cqb_core::indexing::{DeclKind, RelationKind, SymbolId, Visibility};
use syn::{
    ImplItem, ItemFn, ItemImpl, ItemMacro, ItemTrait, ItemType, TraitItem, Type,
    spanned::Spanned,
};

use crate::semantics::{generic_names_, is_excluded_type_path_};

use super::{
    builder::{Builder_, impl_item_attributes_, trait_item_attributes_},
    paths::{impl_type_base_, path_string_, visibility_of_},
    span::range_of_span_,
};

impl<A: Allocator + Clone> Builder_<'_, A> {
    /// 处理 trait 声明及其关联项。
    pub(super) fn walk_trait_(
        &mut self,
        item_trait: &ItemTrait,
        parent_path: &[AbsString<A>],
        parent_id: &SymbolId<A>,
    ) {
        let name = item_trait.ident.to_string();
        let path = self.child_path_(parent_path, &name);
        let visibility = visibility_of_(&item_trait.vis, self.alloc_);
        let (id, span) = self.add_symbol_(
            DeclKind::Trait,
            &name,
            path.clone(),
            item_trait.span(),
            visibility,
        );
        self.push_contains_(parent_id, &id, span);
        let mut generics = Vec::new_in(A::clone(self.alloc_));
        generic_names_(&item_trait.generics, &mut generics, self.alloc_);
        for bound in &item_trait.supertraits {
            if let syn::TypeParamBound::Trait(bound) = bound {
                let text = path_string_(&bound.path, self.alloc_);
                if !text.as_str().is_empty() && !is_excluded_type_path_(text.as_str(), &generics) {
                    self.push_path_relation_(
                        &id,
                        RelationKind::TypeRef,
                        text.as_str(),
                        range_of_span_(bound.span()),
                    );
                }
            }
        }
        self.walk_trait_items_(&item_trait.items, &path, &id, &generics);
    }

    /// 处理函数声明。
    pub(super) fn walk_fn_(&mut self, item_fn: &ItemFn, parent_path: &[AbsString<A>], parent_id: &SymbolId<A>) {
        let name = item_fn.sig.ident.to_string();
        let path = self.child_path_(parent_path, &name);
        let visibility = visibility_of_(&item_fn.vis, self.alloc_);
        let (id, span) = self.add_symbol_(
            DeclKind::Function,
            &name,
            path,
            item_fn.span(),
            visibility,
        );
        self.push_contains_(parent_id, &id, span);
        let mut generics = Vec::new_in(A::clone(self.alloc_));
        generic_names_(&item_fn.sig.generics, &mut generics, self.alloc_);
        self.add_sig_type_refs_(&id, &item_fn.sig, &generics);
        self.add_calls_(&id, &item_fn.block, &generics);
    }

    /// 处理 impl 块及其关联项。
    pub(super) fn walk_impl_(
        &mut self,
        item_impl: &ItemImpl,
        parent_path: &[AbsString<A>],
        parent_id: &SymbolId<A>,
    ) {
        let type_name = impl_type_base_(&item_impl.self_ty, self.source_, self.alloc_);
        let trait_path = item_impl
            .trait_
            .as_ref()
            .map(|(_, path, _)| path_string_(path, self.alloc_));
        let path = self.impl_path_(parent_path, type_name.as_str(), trait_path.as_deref());
        let (id, span) = self.add_symbol_(
            DeclKind::Impl,
            type_name.as_str(),
            path.clone(),
            item_impl.span(),
            Visibility::Private,
        );
        self.push_contains_(parent_id, &id, span);
        let mut generics = Vec::new_in(A::clone(self.alloc_));
        generic_names_(&item_impl.generics, &mut generics, self.alloc_);
        if let Some((_, trait_path_node, _)) = &item_impl.trait_ {
            let text = path_string_(trait_path_node, self.alloc_);
            if !text.as_str().is_empty() && !is_excluded_type_path_(text.as_str(), &generics) {
                self.push_path_relation_(
                    &id,
                    RelationKind::Impl,
                    text.as_str(),
                    range_of_span_(trait_path_node.span()),
                );
                self.add_type_refs_(&id, &Type::Path(syn::TypePath {
                    qself: None,
                    path: trait_path_node.clone(),
                }), &generics);
            }
        }
        self.add_type_refs_(&id, &item_impl.self_ty, &generics);
        self.walk_impl_items_(&item_impl.items, &path, &id, &generics);
    }

    /// 处理类型别名。
    pub(super) fn walk_type_(
        &mut self,
        item_type: &ItemType,
        parent_path: &[AbsString<A>],
        parent_id: &SymbolId<A>,
    ) {
        let name = item_type.ident.to_string();
        let path = self.child_path_(parent_path, &name);
        let visibility = visibility_of_(&item_type.vis, self.alloc_);
        let (id, span) = self.add_symbol_(
            DeclKind::TypeAlias,
            &name,
            path,
            item_type.span(),
            visibility,
        );
        self.push_contains_(parent_id, &id, span);
        let mut generics = Vec::new_in(A::clone(self.alloc_));
        generic_names_(&item_type.generics, &mut generics, self.alloc_);
        self.add_type_refs_(&id, &item_type.ty, &generics);
    }

    /// 处理 macro_rules! 定义。
    pub(super) fn walk_macro_(
        &mut self,
        item_macro: &ItemMacro,
        parent_path: &[AbsString<A>],
        parent_id: &SymbolId<A>,
    ) {
        if !item_macro.mac.path.is_ident("macro_rules") {
            return;
        }
        let Some(ident) = &item_macro.ident else {
            return;
        };
        let name = ident.to_string();
        let path = self.child_path_(parent_path, &name);
        let (id, span) = self.add_symbol_(
            DeclKind::Macro,
            &name,
            path,
            item_macro.span(),
            Visibility::Private,
        );
        self.push_contains_(parent_id, &id, span);
    }

    /// 处理 trait 关联项。
    pub(super) fn walk_trait_items_(
        &mut self,
        items: &[TraitItem],
        parent_path: &[AbsString<A>],
        parent_id: &SymbolId<A>,
        outer_generics: &[AbsString<A>],
    ) {
        for item in items {
            let marker = self.begin_cfg_(trait_item_attributes_(item));
            match item {
                TraitItem::Fn(item_fn) => {
                    let name = item_fn.sig.ident.to_string();
                    let path = self.child_path_(parent_path, &name);
                    let (id, span) = self.add_symbol_(
                        DeclKind::Function,
                        &name,
                        path,
                        item_fn.span(),
                        Visibility::Private,
                    );
                    self.push_contains_(parent_id, &id, span);
                    let mut generics = Vec::new_in(A::clone(self.alloc_));
                    for name in outer_generics {
                        generics.push(name.clone());
                    }
                    generic_names_(&item_fn.sig.generics, &mut generics, self.alloc_);
                    self.add_sig_type_refs_(&id, &item_fn.sig, &generics);
                    if let Some(block) = &item_fn.default {
                        self.add_calls_(&id, block, &generics);
                    }
                }
                TraitItem::Const(item_const) => {
                    let name = item_const.ident.to_string();
                    let path = self.child_path_(parent_path, &name);
                    let (id, span) = self.add_symbol_(
                        DeclKind::Const,
                        &name,
                        path,
                        item_const.span(),
                        Visibility::Private,
                    );
                    self.push_contains_(parent_id, &id, span);
                    let mut generics = Vec::new_in(A::clone(self.alloc_));
                    for name in outer_generics {
                        generics.push(name.clone());
                    }
                    generic_names_(&item_const.generics, &mut generics, self.alloc_);
                    self.add_type_refs_(&id, &item_const.ty, &generics);
                }
                TraitItem::Type(item_type) => {
                    let name = item_type.ident.to_string();
                    let path = self.child_path_(parent_path, &name);
                    let (id, span) = self.add_symbol_(
                        DeclKind::TypeAlias,
                        &name,
                        path,
                        item_type.span(),
                        Visibility::Private,
                    );
                    self.push_contains_(parent_id, &id, span);
                    if let Some((_, ty)) = &item_type.default {
                        let mut generics = Vec::new_in(A::clone(self.alloc_));
                        for name in outer_generics {
                            generics.push(name.clone());
                        }
                        generic_names_(&item_type.generics, &mut generics, self.alloc_);
                        self.add_type_refs_(&id, ty, &generics);
                    }
                }
                _ => {}
            }
            self.end_cfg_(marker);
        }
    }

    /// 处理 impl 关联项。
    pub(super) fn walk_impl_items_(
        &mut self,
        items: &[ImplItem],
        parent_path: &[AbsString<A>],
        parent_id: &SymbolId<A>,
        outer_generics: &[AbsString<A>],
    ) {
        for item in items {
            let marker = self.begin_cfg_(impl_item_attributes_(item));
            match item {
                ImplItem::Fn(item_fn) => {
                    let name = item_fn.sig.ident.to_string();
                    let path = self.child_path_(parent_path, &name);
                    let visibility = visibility_of_(&item_fn.vis, self.alloc_);
                    let (id, span) = self.add_symbol_(
                        DeclKind::Function,
                        &name,
                        path,
                        item_fn.span(),
                        visibility,
                    );
                    self.push_contains_(parent_id, &id, span);
                    let mut generics = Vec::new_in(A::clone(self.alloc_));
                    for name in outer_generics {
                        generics.push(name.clone());
                    }
                    generic_names_(&item_fn.sig.generics, &mut generics, self.alloc_);
                    self.add_sig_type_refs_(&id, &item_fn.sig, &generics);
                    self.add_calls_(&id, &item_fn.block, &generics);
                }
                ImplItem::Const(item_const) => {
                    let name = item_const.ident.to_string();
                    let path = self.child_path_(parent_path, &name);
                    let visibility = visibility_of_(&item_const.vis, self.alloc_);
                    let (id, span) = self.add_symbol_(
                        DeclKind::Const,
                        &name,
                        path,
                        item_const.span(),
                        visibility,
                    );
                    self.push_contains_(parent_id, &id, span);
                    let mut generics = Vec::new_in(A::clone(self.alloc_));
                    for name in outer_generics {
                        generics.push(name.clone());
                    }
                    generic_names_(&item_const.generics, &mut generics, self.alloc_);
                    self.add_type_refs_(&id, &item_const.ty, &generics);
                }
                ImplItem::Type(item_type) => {
                    let name = item_type.ident.to_string();
                    let path = self.child_path_(parent_path, &name);
                    let visibility = visibility_of_(&item_type.vis, self.alloc_);
                    let (id, span) = self.add_symbol_(
                        DeclKind::TypeAlias,
                        &name,
                        path,
                        item_type.span(),
                        visibility,
                    );
                    self.push_contains_(parent_id, &id, span);
                    let mut generics = Vec::new_in(A::clone(self.alloc_));
                    for name in outer_generics {
                        generics.push(name.clone());
                    }
                    generic_names_(&item_type.generics, &mut generics, self.alloc_);
                    self.add_type_refs_(&id, &item_type.ty, &generics);
                }
                _ => {}
            }
            self.end_cfg_(marker);
        }
    }
}
