//! 符号、关系、调用与 use 关系的构建方法。

use alloc::vec::Vec;
use core::alloc::Allocator;

use abs_str::String as AbsString;
use cqb_core::indexing::{
    DeclKind, RelationKind, RelationResolution, RelationSnapshot, RelationTarget,
    SourceSpan as WireSpan, SymbolId, SymbolSnapshot, Visibility,
};
use proc_macro2::Span;
use syn::{
    FnArg, ReturnType, Type,
    spanned::Spanned,
    visit::Visit,
};

use crate::{
    semantics::{is_excluded_call_path_, is_excluded_type_path_},
    span::TextRange,
};

use super::{
    builder::Builder_,
    collect::{CallCollector_, TypeCollector_},
    paths::find_syntax_,
    span::{
        collapse_ws_, range_of_span_, source_span_of_, wire_span_from_local_,
    },
    use_paths::{collect_use_imports_, collect_use_paths_},
};

impl<A: Allocator + Clone> Builder_<'_, A> {
    /// 追加一个符号并返回其身份与位置。
    pub(super) fn add_symbol_(
        &mut self,
        kind: DeclKind,
        name: &str,
        path: Vec<AbsString<A>, A>,
        item_span: Span,
        visibility: Visibility<A>,
    ) -> (SymbolId<A>, WireSpan<A>) {
        let syntax = find_syntax_(self.syntax_items_, &path, kind);
        let (span, signature) = match syntax {
            Some(item) => (
                wire_span_from_local_(&item.span_, self.alloc_),
                item.header_.clone(),
            ),
            None => {
                let source_span =
                    source_span_of_(
                        self.file_,
                        self.source_,
                        self.line_index_,
                        range_of_span_(item_span),
                        self.alloc_,
                    );
                let signature =
                    collapse_ws_(self.source_, range_of_span_(item_span), self.alloc_);
                (source_span, signature)
            }
        };
        let fingerprint = self.fingerprint_(kind, name, item_span, signature.as_str());
        let full_path = self.full_path_of_(&path);
        let mut id = SymbolId {
            file: AbsString::from_str_in(self.file_.as_str(), A::clone(self.alloc_)),
            kind,
            path,
        };
        // 同一文件允许出现多个同路径的 impl 块（或 cfg 分支中的重名声明）；
        // 为后续同路径符号追加顺序后缀，保证 (file, kind, path) 键唯一。
        if self
            .symbols_
            .iter()
            .any(|symbol| symbol.id.eq_id(&id))
        {
            let base_path = id.path;
            let mut ordinal = 2usize;
            loop {
                let mut candidate_path = Vec::new_in(A::clone(self.alloc_));
                for part in &base_path {
                    candidate_path.push(part.clone());
                }
                let mut suffix = AbsString::new_in(A::clone(self.alloc_));
                suffix.push('#');
                suffix.push_str(&ordinal.to_string());
                candidate_path.push(suffix);
                let candidate = SymbolId {
                    file: AbsString::from_str_in(
                        self.file_.as_str(),
                        A::clone(self.alloc_),
                    ),
                    kind,
                    path: candidate_path,
                };
                if !self
                    .symbols_
                    .iter()
                    .any(|symbol| symbol.id.eq_id(&candidate))
                {
                    id = candidate;
                    break;
                }
                ordinal += 1usize;
            }
        }
        let symbol = SymbolSnapshot {
            id: id.clone(),
            name: AbsString::from_str_in(name, A::clone(self.alloc_)),
            full_path,
            crate_name: self.crate_name_.clone(),
            module_path: self.module_path_.clone(),
            cfg: self.current_cfg_(),
            visibility,
            signature,
            doc: AbsString::from_str_in("", A::clone(self.alloc_)),
            span: span.clone(),
            tags: Vec::new_in(A::clone(self.alloc_)),
            fingerprint,
        };
        self.symbols_.push(symbol);
        (id, span)
    }

    /// 追加一条 contains 关系。
    pub(super) fn push_contains_(
        &mut self,
        parent: &SymbolId<A>,
        child: &SymbolId<A>,
        child_span: WireSpan<A>,
    ) {
        self.relations_.push(RelationSnapshot {
            source: parent.clone(),
            target: RelationTarget::Symbol(child.clone()),
            kind: RelationKind::Contains,
            resolution: RelationResolution::Resolved,
            span: child_span,
        });
    }

    /// 追加一条以路径为目标的未解析关系（带精确去重）。
    pub(super) fn push_path_relation_(
        &mut self,
        source: &SymbolId<A>,
        kind: RelationKind,
        target_path: &str,
        range: TextRange,
    ) {
        let target = self.normalize_target_(target_path);
        let span = source_span_of_(
            self.file_,
            self.source_,
            self.line_index_,
            range,
            self.alloc_,
        );
        let duplicate = self.relations_.iter().any(|relation| {
            relation.kind == kind
                && relation.source.eq_id(source)
                && wire_span_eq_(&relation.span, &span)
                && matches!(
                    &relation.target,
                    RelationTarget::External(path) if path.as_str() == target.as_str()
                )
        });
        if duplicate {
            return;
        }
        self.relations_.push(RelationSnapshot {
            source: source.clone(),
            target: RelationTarget::External(target),
            kind,
            resolution: RelationResolution::Unresolved,
            span,
        });
    }

    /// 收集一个类型中的全部 type_ref 关系。
    pub(super) fn add_type_refs_(
        &mut self,
        source: &SymbolId<A>,
        ty: &Type,
        generics: &[AbsString<A>],
    ) {
        self.add_type_refs_with_(source, ty, generics, None);
    }

    /// 收集一个类型中的 type_ref 关系，并可同时生成语义关系种类。
    pub(super) fn add_type_refs_with_(
        &mut self,
        source: &SymbolId<A>,
        ty: &Type,
        generics: &[AbsString<A>],
        semantic_kind: Option<RelationKind>,
    ) {
        let paths = {
            let mut collector = TypeCollector_ {
                paths_: Vec::new_in(A::clone(self.alloc_)),
                alloc_: self.alloc_,
            };
            collector.visit_type(ty);
            collector.paths_
        };
        for (path, range) in paths {
            if is_excluded_type_path_(path.as_str(), generics) {
                continue;
            }
            self.push_path_relation_(source, RelationKind::TypeRef, path.as_str(), range);
            if let Some(kind) = semantic_kind {
                self.push_path_relation_(source, kind, path.as_str(), range);
            }
        }
    }

    /// 收集函数签名中的 type_ref 关系。
    pub(super) fn add_sig_type_refs_(
        &mut self,
        source: &SymbolId<A>,
        sig: &syn::Signature,
        generics: &[AbsString<A>],
    ) {
        for input in &sig.inputs {
            if let FnArg::Typed(typed) = input {
                self.add_type_refs_with_(
                    source,
                    &typed.ty,
                    generics,
                    Some(RelationKind::SignatureDepends),
                );
            }
        }
        if let ReturnType::Type(_, ty) = &sig.output {
            self.add_type_refs_with_(
                source,
                ty,
                generics,
                Some(RelationKind::SignatureDepends),
            );
        }
    }

    /// 收集函数体中的调用关系。
    pub(super) fn add_calls_(
        &mut self,
        source: &SymbolId<A>,
        block: &syn::Block,
        generics: &[AbsString<A>],
    ) {
        let calls = {
            let mut collector = CallCollector_ {
                calls_: Vec::new_in(A::clone(self.alloc_)),
                alloc_: self.alloc_,
            };
            collector.visit_block(block);
            collector.calls_
        };
        for (path, range) in calls {
            if is_excluded_call_path_(path.as_str(), generics) {
                continue;
            }
            self.push_path_relation_(source, RelationKind::Calls, path.as_str(), range);
        }
    }

    /// 收集 use 声明产生的 uses 与 depends 关系。
    pub(super) fn add_use_(&mut self, source: &SymbolId<A>, item_use: &syn::ItemUse) {
        let mut paths = Vec::new_in(A::clone(self.alloc_));
        let mut prefix = Vec::new_in(A::clone(self.alloc_));
        collect_use_paths_(&item_use.tree, &mut prefix, &mut paths, self.alloc_);
        let range = range_of_span_(item_use.span());
        for path in paths {
            self.push_path_relation_(source, RelationKind::Uses, path.as_str(), range);
            let first = path.as_str().split("::").next().unwrap_or("");
            if !matches!(first, "" | "crate" | "self" | "super") {
                let root = self.root_id_.clone();
                self.push_path_relation_(&root, RelationKind::Depends, first, range);
            }
        }
        let mut imports = Vec::new_in(A::clone(self.alloc_));
        let mut imports_prefix = Vec::new_in(A::clone(self.alloc_));
        collect_use_imports_(
            &item_use.tree,
            &mut imports_prefix,
            &mut imports,
            self.alloc_,
        );
        for (alias, full_path) in imports {
            let normalized = self.normalize_target_(full_path.as_str());
            if !self.imports_.iter().any(|(existing_alias, existing_path)| {
                existing_alias.as_str() == alias.as_str()
                    && existing_path.as_str() == normalized.as_str()
            }) {
                self.imports_.push((alias, normalized));
            }
        }
    }
}

/// 比较两个协议源码位置是否相同。
fn wire_span_eq_<A: Allocator>(
    left: &WireSpan<A>,
    right: &WireSpan<A>,
) -> bool {
    left.file.as_str() == right.file.as_str()
        && left.range.start == right.range.start
        && left.range.end == right.range.end
        && left.start.line == right.start.line
        && left.start.column == right.start.column
        && left.end.line == right.end.line
        && left.end.column == right.end.column
}
