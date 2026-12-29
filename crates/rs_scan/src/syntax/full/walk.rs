//! 顶层 item 与声明类型的遍历方法。

use alloc::vec::Vec;
use core::alloc::Allocator;

use abs_str::String as AbsString;
use cqb_core::indexing::{DeclKind, RelationKind, SymbolId};
use syn::{
    Item, ItemMod, ItemStruct,
    spanned::Spanned,
};

use crate::semantics::generic_names_;

use super::{
    builder::{Builder_, item_attributes_},
    paths::visibility_of_,
};

impl<A: Allocator + Clone> Builder_<'_, A> {
    /// 解析一个 item 并递归处理子项与关系。
    pub(super) fn walk_item_(&mut self, item: &Item, parent_path: &[AbsString<A>], parent_id: &SymbolId<A>) {
        let marker = self.begin_cfg_(item_attributes_(item));
        match item {
            Item::Use(item_use) => self.add_use_(parent_id, item_use),
            Item::Mod(item_mod) => self.walk_mod_(item_mod, parent_path, parent_id),
            Item::Struct(item_struct) => self.walk_struct_(item_struct, parent_path, parent_id),
            Item::Enum(item_enum) => self.walk_enum_(item_enum, parent_path, parent_id),
            Item::Union(item_union) => self.walk_union_(item_union, parent_path, parent_id),
            Item::Trait(item_trait) => self.walk_trait_(item_trait, parent_path, parent_id),
            Item::Fn(item_fn) => self.walk_fn_(item_fn, parent_path, parent_id),
            Item::Impl(item_impl) => self.walk_impl_(item_impl, parent_path, parent_id),
            Item::Type(item_type) => self.walk_type_(item_type, parent_path, parent_id),
            Item::Const(item_const) => {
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
                generic_names_(&item_const.generics, &mut generics, self.alloc_);
                self.add_type_refs_(&id, &item_const.ty, &generics);
            }
            Item::Static(item_static) => {
                let name = item_static.ident.to_string();
                let path = self.child_path_(parent_path, &name);
                let visibility = visibility_of_(&item_static.vis, self.alloc_);
                let (id, span) = self.add_symbol_(
                    DeclKind::Static,
                    &name,
                    path,
                    item_static.span(),
                    visibility,
                );
                self.push_contains_(parent_id, &id, span);
                self.add_type_refs_(&id, &item_static.ty, &[]);
            }
            Item::Macro(item_macro) => self.walk_macro_(item_macro, parent_path, parent_id),
            _ => {}
        }
        self.end_cfg_(marker);
    }

    /// 遍历一组 item。
    pub(super) fn walk_items_(
        &mut self,
        items: &[Item],
        parent_path: &[AbsString<A>],
        parent_id: &SymbolId<A>,
    ) {
        for item in items {
            self.walk_item_(item, parent_path, parent_id);
        }
    }

    /// 处理 mod 声明。
    pub(super) fn walk_mod_(&mut self, item_mod: &ItemMod, parent_path: &[AbsString<A>], parent_id: &SymbolId<A>) {
        let name = item_mod.ident.to_string();
        let path = self.child_path_(parent_path, &name);
        let visibility = visibility_of_(&item_mod.vis, self.alloc_);
        let (id, span) = self.add_symbol_(
            DeclKind::Module,
            &name,
            path.clone(),
            item_mod.span(),
            visibility,
        );
        self.push_contains_(parent_id, &id, span);
        if let Some((_, content)) = &item_mod.content {
            self.walk_items_(content, &path, &id);
        }
    }

    /// 处理结构体声明。
    pub(super) fn walk_struct_(
        &mut self,
        item_struct: &ItemStruct,
        parent_path: &[AbsString<A>],
        parent_id: &SymbolId<A>,
    ) {
        let name = item_struct.ident.to_string();
        let path = self.child_path_(parent_path, &name);
        let visibility = visibility_of_(&item_struct.vis, self.alloc_);
        let (id, span) = self.add_symbol_(
            DeclKind::Struct,
            &name,
            path,
            item_struct.span(),
            visibility,
        );
        self.push_contains_(parent_id, &id, span);
        let mut generics = Vec::new_in(A::clone(self.alloc_));
        generic_names_(&item_struct.generics, &mut generics, self.alloc_);
        for field in &item_struct.fields {
            self.add_type_refs_with_(
                &id,
                &field.ty,
                &generics,
                Some(RelationKind::TypeContains),
            );
        }
    }

    /// 处理枚举声明。
    pub(super) fn walk_enum_(
        &mut self,
        item_enum: &syn::ItemEnum,
        parent_path: &[AbsString<A>],
        parent_id: &SymbolId<A>,
    ) {
        let name = item_enum.ident.to_string();
        let path = self.child_path_(parent_path, &name);
        let visibility = visibility_of_(&item_enum.vis, self.alloc_);
        let (id, span) = self.add_symbol_(
            DeclKind::Enum,
            &name,
            path,
            item_enum.span(),
            visibility,
        );
        self.push_contains_(parent_id, &id, span);
        let mut generics = Vec::new_in(A::clone(self.alloc_));
        generic_names_(&item_enum.generics, &mut generics, self.alloc_);
        for variant in &item_enum.variants {
            for field in &variant.fields {
                self.add_type_refs_with_(
                    &id,
                    &field.ty,
                    &generics,
                    Some(RelationKind::TypeContains),
                );
            }
        }
    }

    /// 处理 union 声明。
    pub(super) fn walk_union_(
        &mut self,
        item_union: &syn::ItemUnion,
        parent_path: &[AbsString<A>],
        parent_id: &SymbolId<A>,
    ) {
        let name = item_union.ident.to_string();
        let path = self.child_path_(parent_path, &name);
        let visibility = visibility_of_(&item_union.vis, self.alloc_);
        let (id, span) = self.add_symbol_(
            DeclKind::Union,
            &name,
            path,
            item_union.span(),
            visibility,
        );
        self.push_contains_(parent_id, &id, span);
        let mut generics = Vec::new_in(A::clone(self.alloc_));
        generic_names_(&item_union.generics, &mut generics, self.alloc_);
        for field in &item_union.fields.named {
            self.add_type_refs_with_(
                &id,
                &field.ty,
                &generics,
                Some(RelationKind::TypeContains),
            );
        }
    }
}
