//! syn 完整 AST 解析：提取符号、关系与解析状态。

use alloc::{alloc::Global, vec::Vec};
use core::alloc::Allocator;
use std::hash::{DefaultHasher, Hash, Hasher};

use abs_str::String as AbsString;
use cqb_core::indexing::{
    DeclKind, RelationKind, RelationResolution, RelationSnapshot, RelationTarget, SourcePos as WirePos,
    SourceSpan as WireSpan, SymbolId, SymbolSnapshot, TextRange as WireRange, Visibility,
};
use proc_macro2::Span;
use syn::{
    FnArg, ImplItem, Item, ItemFn, ItemImpl, ItemMacro, ItemMod, ItemStruct, ItemTrait, ItemType,
    ReturnType, TraitItem, Type, UseTree,
    spanned::Spanned,
    visit::{self, Visit},
};

use crate::{
    model::{DiagnosticKind, ScanDiagnostic},
    semantics::{
        generic_names_, is_excluded_call_path_, is_excluded_type_path_, kind_allows_relation_,
    },
    span::{LineIndex, SourcePath, TextRange},
};

use super::quick::{SyntaxFile, SyntaxItem};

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

/// 把 proc-macro2 span 转为源码字节范围。
fn range_of_span_(span: Span) -> TextRange {
    let range = span.byte_range();
    if range.start <= range.end {
        TextRange {
            start: range.start,
            end: range.end,
        }
    } else {
        TextRange { start: 0, end: 0 }
    }
}

/// 把字节下标调整到字符边界。
fn boundary_floor_(source: &str, index: usize) -> usize {
    let mut index = index.min(source.len());
    while index > 0usize && !source.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// 把字节范围夹到源码长度并构造源码位置。
fn source_span_of_<A: Allocator + Clone>(
    file: &SourcePath<A>,
    source: &str,
    line_index: &LineIndex<A>,
    range: TextRange,
    alloc: &A,
) -> WireSpan<A> {
    let start = boundary_floor_(source, range.start);
    let end = range.end.min(source.len()).max(start);
    let end = boundary_floor_(source, end);
    let start_pos = line_index.pos_(source, start);
    let end_pos = line_index.pos_(source, end);
    WireSpan {
        file: AbsString::from_str_in(file.as_str(), A::clone(alloc)),
        range: WireRange {
            start: u64::try_from(start).unwrap_or(u64::MAX),
            end: u64::try_from(end).unwrap_or(u64::MAX),
        },
        start: WirePos {
            line: start_pos.line,
            column: start_pos.column,
        },
        end: WirePos {
            line: end_pos.line,
            column: end_pos.column,
        },
    }
}

/// 把本地源码位置转换为协议位置。
fn wire_span_from_local_<A: Allocator + Clone>(
    span: &crate::span::SourceSpan<A>,
    alloc: &A,
) -> WireSpan<A> {
    WireSpan {
        file: AbsString::from_str_in(span.file.as_str(), A::clone(alloc)),
        range: WireRange {
            start: u64::try_from(span.range.start).unwrap_or(u64::MAX),
            end: u64::try_from(span.range.end).unwrap_or(u64::MAX),
        },
        start: WirePos {
            line: span.start.line,
            column: span.start.column,
        },
        end: WirePos {
            line: span.end.line,
            column: span.end.column,
        },
    }
}

/// 构造本地源码位置（用于诊断）。
fn local_span_of_<A: Allocator + Clone>(
    file: &SourcePath<A>,
    source: &str,
    line_index: &LineIndex<A>,
    range: TextRange,
) -> crate::span::SourceSpan<A> {
    let start = boundary_floor_(source, range.start);
    let end = boundary_floor_(source, range.end.min(source.len()).max(start));
    crate::span::SourceSpan::from_range_(
        file,
        TextRange { start, end },
        source,
        line_index,
    )
}

/// 折叠空白为单行文本。
fn collapse_ws_<A: Allocator + Clone>(source: &str, range: TextRange, alloc: &A) -> AbsString<A> {
    let mut out = AbsString::new_in(A::clone(alloc));
    let mut pending_space = false;
    let start = range.start.min(source.len());
    let end = range.end.min(source.len()).max(start);
    for ch in source[start..end].chars() {
        if ch.is_whitespace() {
            if !out.as_str().is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

/// 判断字符是否属于 Rust 标识符组成字符。
fn is_ident_char_(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// 把文本中作为独立标识符出现的自身名字替换为占位符，避免改名影响内容指纹。
fn normalize_own_name_(text: &str, name: &str) -> String {
    if name.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < text.len() {
        if text[index..].starts_with(name) {
            let before_ok = !text[..index]
                .chars()
                .next_back()
                .is_some_and(is_ident_char_);
            let after = index + name.len();
            let after_ok = !text[after..]
                .chars()
                .next()
                .is_some_and(is_ident_char_);
            if before_ok && after_ok {
                out.push_str("<self>");
                index = after;
                continue;
            }
        }
        let Some(ch) = text[index..].chars().next() else {
            break;
        };
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

/// 读取 impl 的类型基名（第一个 `<` 之前并去掉空白）。
fn impl_type_base_(ty: &Type, source: &str) -> String {
    let range = range_of_span_(ty.span());
    let start = range.start.min(source.len());
    let end = range.end.min(source.len()).max(start);
    source[start..end]
        .split('<')
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

/// 把 syn 路径转换为 `a::b::C` 文本。
fn path_string_(path: &syn::Path) -> String {
    let mut out = String::new();
    for (index, segment) in path.segments.iter().enumerate() {
        if index > 0usize {
            out.push_str("::");
        }
        out.push_str(&segment.ident.to_string());
    }
    out
}

/// 把 syn 可见性转换为协议可见性。
fn visibility_of_<A: Allocator + Clone>(
    visibility: &syn::Visibility,
    alloc: &A,
) -> Visibility<A> {
    match visibility {
        syn::Visibility::Public(_) => Visibility::Public,
        syn::Visibility::Inherited => Visibility::Private,
        syn::Visibility::Restricted(restricted) => {
            let text = path_string_(&restricted.path);
            match text.as_str() {
                "crate" => Visibility::Crate,
                "super" => Visibility::Super,
                "self" => Visibility::Self_,
                _ => Visibility::Restricted(AbsString::from_str_in(&text, A::clone(alloc))),
            }
        }
    }
}

/// 在语法条目树中按文件内路径查找声明。
fn find_syntax_<'a, A: Allocator>(
    items: &'a [SyntaxItem<A>],
    path: &[AbsString<A>],
    kind: DeclKind,
) -> Option<&'a SyntaxItem<A>> {
    for item in items {
        if item.kind_ == kind
            && item.path_.len() == path.len()
            && item
                .path_
                .iter()
                .zip(path.iter())
                .all(|(left, right)| left.as_str() == right.as_str())
        {
            return Some(item);
        }
        if let Some(found) = find_syntax_(&item.children_, path, kind) {
            return Some(found);
        }
    }
    None
}

/// 收集类型路径的 visitor。
///
/// @ability analyze
/// @domain symbol
/// @layer semantic_layer
struct TypeCollector_<'a, A: Allocator> {
    /// 收集到的类型路径与位置。
    paths_: Vec<(AbsString<A>, TextRange), A>,
    /// 分配器。
    alloc_: &'a A,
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
struct CallCollector_<'a, A: Allocator> {
    /// 调用目标与位置。
    calls_: Vec<(AbsString<A>, TextRange), A>,
    /// 分配器。
    alloc_: &'a A,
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

/// 符号与关系构建器。
///
/// @ability analyze
/// @domain symbol
/// @layer semantic_layer
struct Builder_<'a, A: Allocator + Clone> {
    /// 源文件路径。
    file_: &'a SourcePath<A>,
    /// 源码文本。
    source_: &'a str,
    /// 行首索引。
    line_index_: &'a LineIndex<A>,
    /// 分配器。
    alloc_: &'a A,
    /// tree-sitter 语法条目。
    syntax_items_: &'a [SyntaxItem<A>],
    /// crate 名。
    crate_name_: Option<AbsString<A>>,
    /// 文件级模块路径。
    module_path_: Vec<AbsString<A>, A>,
    /// 根模块符号身份。
    root_id_: SymbolId<A>,
    /// 已构建符号。
    symbols_: Vec<SymbolSnapshot<A>, A>,
    /// 已构建关系。
    relations_: Vec<RelationSnapshot<A>, A>,
    /// 诊断。
    diagnostics_: Vec<ScanDiagnostic<A>, A>,
    /// 已收集的 use 导入别名（alias -> 规范化目标路径）。
    imports_: Vec<(String, String)>,
}

impl<A: Allocator + Clone> Builder_<'_, A> {
    /// 构造子路径。
    fn child_path_(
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
    fn impl_path_(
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
    fn full_path_of_(&self, path: &[AbsString<A>]) -> AbsString<A> {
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
    fn normalize_target_(&self, path: &str) -> AbsString<A> {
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
    fn fingerprint_(&self, kind: DeclKind, name: &str, item_span: Span, header: &str) -> u64 {
        let is_container = matches!(kind, DeclKind::Module | DeclKind::Trait | DeclKind::Impl);
        let raw = if is_container {
            header.to_string()
        } else {
            let range = range_of_span_(item_span);
            let start = range.start.min(self.source_.len());
            let end = range.end.min(self.source_.len()).max(start);
            self.source_[start..end].to_string()
        };
        let normalized = normalize_own_name_(&raw, name);
        let mut hasher = DefaultHasher::new();
        kind.hash(&mut hasher);
        normalized.hash(&mut hasher);
        hasher.finish()
    }

    /// 追加一个符号并返回其身份与位置。
    fn add_symbol_(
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
    fn push_contains_(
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
    fn push_path_relation_(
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
    fn add_type_refs_(&mut self, source: &SymbolId<A>, ty: &Type, generics: &[String]) {
        self.add_type_refs_with_(source, ty, generics, None);
    }

    /// 收集一个类型中的 type_ref 关系，并可同时生成语义关系种类。
    fn add_type_refs_with_(
        &mut self,
        source: &SymbolId<A>,
        ty: &Type,
        generics: &[String],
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
    fn add_sig_type_refs_(
        &mut self,
        source: &SymbolId<A>,
        sig: &syn::Signature,
        generics: &[String],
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
    fn add_calls_(&mut self, source: &SymbolId<A>, block: &syn::Block, generics: &[String]) {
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
    fn add_use_(&mut self, source: &SymbolId<A>, item_use: &syn::ItemUse) {
        let mut paths = Vec::new();
        let mut prefix = Vec::new();
        collect_use_paths_(&item_use.tree, &mut prefix, &mut paths);
        let range = range_of_span_(item_use.span());
        for path in paths {
            self.push_path_relation_(source, RelationKind::Uses, &path, range);
            let first = path.split("::").next().unwrap_or("");
            if !matches!(first, "" | "crate" | "self" | "super") {
                let root = self.root_id_.clone();
                self.push_path_relation_(&root, RelationKind::Depends, first, range);
            }
        }
        let mut imports = Vec::new();
        collect_use_imports_(&item_use.tree, &mut Vec::new(), &mut imports);
        for (alias, full_path) in imports {
            let normalized = self.normalize_target_(&full_path);
            if !self.imports_.iter().any(|(existing_alias, existing_path)| {
                existing_alias == &alias && existing_path == normalized.as_str()
            }) {
                self.imports_
                    .push((alias, normalized.as_str().to_string()));
            }
        }
    }

    /// 解析一个 item 并递归处理子项与关系。
    fn walk_item_(&mut self, item: &Item, parent_path: &[AbsString<A>], parent_id: &SymbolId<A>) {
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
                let mut generics = Vec::new();
                generic_names_(&item_const.generics, &mut generics);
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
    }

    /// 遍历一组 item。
    fn walk_items_(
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
    fn walk_mod_(&mut self, item_mod: &ItemMod, parent_path: &[AbsString<A>], parent_id: &SymbolId<A>) {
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
    fn walk_struct_(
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
        let mut generics = Vec::new();
        generic_names_(&item_struct.generics, &mut generics);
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
    fn walk_enum_(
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
        let mut generics = Vec::new();
        generic_names_(&item_enum.generics, &mut generics);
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
    fn walk_union_(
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
        let mut generics = Vec::new();
        generic_names_(&item_union.generics, &mut generics);
        for field in &item_union.fields.named {
            self.add_type_refs_with_(
                &id,
                &field.ty,
                &generics,
                Some(RelationKind::TypeContains),
            );
        }
    }

    /// 处理 trait 声明及其关联项。
    fn walk_trait_(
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
        let mut generics = Vec::new();
        generic_names_(&item_trait.generics, &mut generics);
        for bound in &item_trait.supertraits {
            if let syn::TypeParamBound::Trait(bound) = bound {
                let text = path_string_(&bound.path);
                if !text.is_empty() && !is_excluded_type_path_(&text, &generics) {
                    self.push_path_relation_(
                        &id,
                        RelationKind::TypeRef,
                        &text,
                        range_of_span_(bound.span()),
                    );
                }
            }
        }
        self.walk_trait_items_(&item_trait.items, &path, &id, &generics);
    }

    /// 处理函数声明。
    fn walk_fn_(&mut self, item_fn: &ItemFn, parent_path: &[AbsString<A>], parent_id: &SymbolId<A>) {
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
        let mut generics = Vec::new();
        generic_names_(&item_fn.sig.generics, &mut generics);
        self.add_sig_type_refs_(&id, &item_fn.sig, &generics);
        self.add_calls_(&id, &item_fn.block, &generics);
    }

    /// 处理 impl 块及其关联项。
    fn walk_impl_(
        &mut self,
        item_impl: &ItemImpl,
        parent_path: &[AbsString<A>],
        parent_id: &SymbolId<A>,
    ) {
        let type_name = impl_type_base_(&item_impl.self_ty, self.source_);
        let trait_path = item_impl
            .trait_
            .as_ref()
            .map(|(_, path, _)| path_string_(path));
        let path = self.impl_path_(parent_path, &type_name, trait_path.as_deref());
        let (id, span) = self.add_symbol_(
            DeclKind::Impl,
            &type_name,
            path.clone(),
            item_impl.span(),
            Visibility::Private,
        );
        self.push_contains_(parent_id, &id, span);
        let mut generics = Vec::new();
        generic_names_(&item_impl.generics, &mut generics);
        if let Some((_, trait_path_node, _)) = &item_impl.trait_ {
            let text = path_string_(trait_path_node);
            if !text.is_empty() && !is_excluded_type_path_(&text, &generics) {
                self.push_path_relation_(
                    &id,
                    RelationKind::Impl,
                    &text,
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
    fn walk_type_(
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
        let mut generics = Vec::new();
        generic_names_(&item_type.generics, &mut generics);
        self.add_type_refs_(&id, &item_type.ty, &generics);
    }

    /// 处理 macro_rules! 定义。
    fn walk_macro_(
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
    fn walk_trait_items_(
        &mut self,
        items: &[TraitItem],
        parent_path: &[AbsString<A>],
        parent_id: &SymbolId<A>,
        outer_generics: &[String],
    ) {
        for item in items {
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
                    let mut generics = outer_generics.to_vec();
                    generic_names_(&item_fn.sig.generics, &mut generics);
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
                    let mut generics = outer_generics.to_vec();
                    generic_names_(&item_const.generics, &mut generics);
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
                        let mut generics = outer_generics.to_vec();
                        generic_names_(&item_type.generics, &mut generics);
                        self.add_type_refs_(&id, ty, &generics);
                    }
                }
                _ => {}
            }
        }
    }

    /// 处理 impl 关联项。
    fn walk_impl_items_(
        &mut self,
        items: &[ImplItem],
        parent_path: &[AbsString<A>],
        parent_id: &SymbolId<A>,
        outer_generics: &[String],
    ) {
        for item in items {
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
                    let mut generics = outer_generics.to_vec();
                    generic_names_(&item_fn.sig.generics, &mut generics);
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
                    let mut generics = outer_generics.to_vec();
                    generic_names_(&item_const.generics, &mut generics);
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
                    let mut generics = outer_generics.to_vec();
                    generic_names_(&item_type.generics, &mut generics);
                    self.add_type_refs_(&id, &item_type.ty, &generics);
                }
                _ => {}
            }
        }
    }

    /// 在当前文件范围内把外部路径目标解析到符号。
    fn resolve_local_(&mut self) {
        let import_map: Vec<(String, String)> = self.imports_.clone();
        let mut by_full_path: Vec<(AbsString<A>, SymbolId<A>), A> =
            Vec::new_in(A::clone(self.alloc_));
        let mut by_name: Vec<(AbsString<A>, SymbolId<A>), A> =
            Vec::new_in(A::clone(self.alloc_));
        for symbol in &self.symbols_ {
            by_full_path.push((symbol.full_path.clone(), symbol.id.clone()));
            by_name.push((symbol.name.clone(), symbol.id.clone()));
        }
        for relation in &mut self.relations_ {
            let RelationTarget::External(path) = &relation.target else {
                continue;
            };
            let original_text = path.as_str().to_string();
            let mut path_text = original_text.clone();
            if !path_text.contains("::") {
                let mut matched: Option<&str> = None;
                let mut ambiguous = false;
                for (alias, full_path) in &import_map {
                    if alias != &path_text {
                        continue;
                    }
                    match matched {
                        None => matched = Some(full_path.as_str()),
                        Some(previous) if previous == full_path.as_str() => {}
                        Some(_) => {
                            ambiguous = true;
                            break;
                        }
                    }
                }
                if !ambiguous && let Some(full_path) = matched {
                    path_text = full_path.to_string();
                }
            }
            if path_text != original_text {
                relation.target = RelationTarget::External(AbsString::from_str_in(
                    &path_text,
                    A::clone(self.alloc_),
                ));
            }
            let mut prefix_candidates = Vec::new_in(A::clone(self.alloc_));
            if let Some(crate_name) = &self.crate_name_ {
                let mut prefixed = AbsString::new_in(A::clone(self.alloc_));
                prefixed.push_str(crate_name.as_str());
                prefixed.push_str("::");
                prefixed.push_str(path_text.as_str());
                prefix_candidates.push(prefixed);
                if !self.module_path_.is_empty() {
                    let mut module_prefixed = AbsString::new_in(A::clone(self.alloc_));
                    module_prefixed.push_str(crate_name.as_str());
                    for part in &self.module_path_ {
                        module_prefixed.push_str("::");
                        module_prefixed.push_str(part.as_str());
                    }
                    module_prefixed.push_str("::");
                    module_prefixed.push_str(path_text.as_str());
                    prefix_candidates.push(module_prefixed);
                }
            }
            let mut candidate: Option<SymbolId<A>> = None;
            let mut count = 0usize;
            for (full_path, id) in &by_full_path {
                if kind_allows_relation_(relation.kind, id.kind)
                    && full_path.as_str() == path_text.as_str()
                {
                    candidate = Some(id.clone());
                    count += 1usize;
                }
            }
            if count == 0usize {
                for prefixed in &prefix_candidates {
                    for (full_path, id) in &by_full_path {
                        if kind_allows_relation_(relation.kind, id.kind)
                            && full_path.as_str() == prefixed.as_str()
                        {
                            candidate = Some(id.clone());
                            count += 1usize;
                        }
                    }
                    if count > 0usize {
                        break;
                    }
                }
            }
            if count == 0usize {
                let last = path_text.rsplit("::").next().unwrap_or(path_text.as_str());
                for (name, id) in &by_name {
                    if kind_allows_relation_(relation.kind, id.kind)
                        && name.as_str() == last
                    {
                        candidate = Some(id.clone());
                        count += 1usize;
                    }
                }
            }
            if count == 1usize
                && let Some(id) = candidate
            {
                relation.target = RelationTarget::Symbol(id);
                relation.resolution = RelationResolution::Resolved;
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

/// 递归收集 use tree 的完整路径。
fn collect_use_paths_(tree: &UseTree, prefix: &mut Vec<String>, out: &mut Vec<String>) {
    match tree {
        UseTree::Path(path) => {
            prefix.push(path.ident.to_string());
            collect_use_paths_(&path.tree, prefix, out);
            prefix.pop();
        }
        UseTree::Name(name) => {
            let mut parts = prefix.clone();
            parts.push(name.ident.to_string());
            out.push(parts.join("::"));
        }
        UseTree::Rename(rename) => {
            let mut parts = prefix.clone();
            parts.push(rename.ident.to_string());
            out.push(parts.join("::"));
        }
        UseTree::Glob(_) => {
            if !prefix.is_empty() {
                out.push(prefix.join("::"));
            }
        }
        UseTree::Group(group) => {
            for item in &group.items {
                collect_use_paths_(item, prefix, out);
            }
        }
    }
}

/// 递归收集 use tree 的导入别名映射（alias -> 完整路径）。
fn collect_use_imports_(
    tree: &UseTree,
    prefix: &mut Vec<String>,
    out: &mut Vec<(String, String)>,
) {
    match tree {
        UseTree::Path(path) => {
            prefix.push(path.ident.to_string());
            collect_use_imports_(&path.tree, prefix, out);
            prefix.pop();
        }
        UseTree::Name(name) => {
            let ident = name.ident.to_string();
            if ident != "self" {
                let mut parts = prefix.clone();
                parts.push(ident.clone());
                out.push((ident, parts.join("::")));
            }
        }
        UseTree::Rename(rename) => {
            let mut parts = prefix.clone();
            parts.push(rename.ident.to_string());
            out.push((rename.rename.to_string(), parts.join("::")));
        }
        UseTree::Glob(_) => {}
        UseTree::Group(group) => {
            for item in &group.items {
                collect_use_imports_(item, prefix, out);
            }
        }
    }
}

/// 读取文件主名。
fn file_stem_<A: Allocator>(file: &SourcePath<A>) -> String {
    let text = file.as_str();
    let name = text.rsplit('/').next().unwrap_or(text);
    name.strip_suffix(".rs").unwrap_or(name).to_string()
}

/// 解析一份 Rust 源码的完整符号与关系。
pub(crate) fn parse_full_<A: Allocator + Clone>(
    file: &SourcePath<A>,
    source: &str,
    line_index: &LineIndex<A>,
    context: &FileContext,
    syntax: &SyntaxFile<A>,
    alloc: &A,
) -> FullParse<A> {
    let crate_name = context
        .crate_name_
        .as_deref()
        .map(|name| AbsString::from_str_in(name, A::clone(alloc)));
    let mut module_path = Vec::new_in(A::clone(alloc));
    for part in &context.module_path_ {
        module_path.push(AbsString::from_str_in(part, A::clone(alloc)));
    }
    let root_name = module_path
        .last()
        .map(|name| name.as_str())
        .or(crate_name.as_deref())
        .map(str::to_string)
        .unwrap_or_else(|| file_stem_(file));
    let crate_name_opt = crate_name.as_deref();
    let mut root_full_path = AbsString::new_in(A::clone(alloc));
    let mut first = true;
    if let Some(crate_name) = crate_name_opt {
        root_full_path.push_str(crate_name);
        first = false;
    }
    for part in &module_path {
        if !first {
            root_full_path.push_str("::");
        }
        root_full_path.push_str(part.as_str());
        first = false;
    }
    if first {
        root_full_path.push_str(&file_stem_(file));
    }
    let root_id = SymbolId {
        file: AbsString::from_str_in(file.as_str(), A::clone(alloc)),
        kind: DeclKind::Module,
        path: Vec::new_in(A::clone(alloc)),
    };
    let mut root_signature = AbsString::from_str_in("mod ", A::clone(alloc));
    root_signature.push_str(&root_name);
    let root_fingerprint = {
        let mut hasher = DefaultHasher::new();
        DeclKind::Module.hash(&mut hasher);
        root_name.hash(&mut hasher);
        hasher.finish()
    };
    let root_symbol = SymbolSnapshot {
        id: root_id.clone(),
        name: AbsString::from_str_in(&root_name, A::clone(alloc)),
        full_path: root_full_path.clone(),
        crate_name: crate_name.clone(),
        module_path: module_path.clone(),
        visibility: Visibility::Private,
        signature: root_signature,
        doc: AbsString::from_str_in("", A::clone(alloc)),
        span: source_span_of_(
            file,
            source,
            line_index,
            TextRange { start: 0, end: 0 },
            alloc,
        ),
        tags: Vec::new_in(A::clone(alloc)),
        fingerprint: root_fingerprint,
    };
    let mut builder = Builder_ {
        file_: file,
        source_: source,
        line_index_: line_index,
        alloc_: alloc,
        syntax_items_: &syntax.items_,
        crate_name_: crate_name,
        module_path_: module_path,
        root_id_: root_id.clone(),
        symbols_: {
            let mut symbols = Vec::new_in(A::clone(alloc));
            symbols.push(root_symbol);
            symbols
        },
        relations_: Vec::new_in(A::clone(alloc)),
        diagnostics_: Vec::new_in(A::clone(alloc)),
        imports_: Vec::new(),
    };
    match syn::parse_file(source) {
        Ok(parsed) => {
            builder.walk_items_(&parsed.items, &[], &root_id);
            builder.resolve_local_();
        }
        Err(error) => {
            let range = range_of_span_(error.span());
            let span = local_span_of_(file, source, line_index, range);
            builder.diagnostics_.push(ScanDiagnostic {
                kind: DiagnosticKind::SyntaxError,
                message: "syn 无法解析该源文件",
                span,
            });
        }
    }
    FullParse {
        symbols_: builder.symbols_,
        relations_: builder.relations_,
        diagnostics_: builder.diagnostics_,
    }
}
