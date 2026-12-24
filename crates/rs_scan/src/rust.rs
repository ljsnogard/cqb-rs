//! 基于 tree-sitter 的 Rust 源码解析：提取声明轮廓并关联 doc comment。

use alloc::vec::Vec;
use core::alloc::Allocator;

use abs_str::String as AbsString;
use tree_sitter::{Node, Parser};

use crate::{
    doc::{DocKind, RawDoc, build_doc_block_},
    error::ScanError,
    model::{
        DeclKind, DeclTarget, DiagnosticKind, DocBlock, FileFingerprint, FileOutline, LabelHit,
        OutlineItem, ScanDiagnostic,
    },
    span::{LineIndex, SourcePath, SourceSpan, TextRange},
};

/// 把 tree-sitter 节点种类映射为声明种类；非声明节点返回 `None`。
///
/// @role::operate
/// @ability scan
/// @domain tree_sitter
fn item_kind_(kind: &str) -> Option<DeclKind> {
    match kind {
        "function_item" | "function_signature_item" => Some(DeclKind::Function),
        "struct_item" => Some(DeclKind::Struct),
        "enum_item" => Some(DeclKind::Enum),
        "union_item" => Some(DeclKind::Union),
        "trait_item" => Some(DeclKind::Trait),
        "type_item" => Some(DeclKind::TypeAlias),
        "const_item" => Some(DeclKind::Const),
        "static_item" => Some(DeclKind::Static),
        "mod_item" => Some(DeclKind::Module),
        "impl_item" => Some(DeclKind::Impl),
        "macro_definition" => Some(DeclKind::Macro),
        _ => None,
    }
}

/// 把注释节点转换为文档原始范围；不是 doc comment 时返回 `None`。
fn raw_doc_(node: Node<'_>) -> Option<RawDoc> {
    let node_kind = node.kind();
    if node_kind != "line_comment" && node_kind != "block_comment" {
        return None;
    }
    let outer = node.child_by_field_name("outer").is_some();
    let inner = node.child_by_field_name("inner").is_some();
    if outer == inner {
        // 既不是外置文档也不是内置文档：普通注释（或两个标记都不存在）。
        return None;
    }
    let kind_ = match (node_kind, outer) {
        ("line_comment", true) => DocKind::OuterLine,
        ("line_comment", false) => DocKind::InnerLine,
        (_, true) => DocKind::OuterBlock,
        _ => DocKind::InnerBlock,
    };
    let content_range_ = match node.child_by_field_name("doc") {
        Some(doc) => TextRange {
            start: doc.start_byte(),
            end: doc.end_byte(),
        },
        None => {
            let at = node.end_byte();
            TextRange { start: at, end: at }
        }
    };
    Some(RawDoc {
        kind_,
        node_range_: TextRange {
            start: node.start_byte(),
            end: node.end_byte(),
        },
        content_range_,
    })
}

/// 折叠一段源码文本中的空白，用于生成单行签名。
fn collapse_ws_<A: Allocator + Clone>(
    source: &str,
    start: usize,
    end: usize,
    alloc: &A,
) -> AbsString<A> {
    let mut out = AbsString::new_in(A::clone(alloc));
    let mut pending_space = false;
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

/// impl 块的目标类型名：取类型文本中第一个 `<` 之前的部分。
fn impl_type_name_<A: Allocator + Clone>(node: Node<'_>, source: &str, alloc: &A) -> AbsString<A> {
    let text = &source[node.start_byte()..node.end_byte()];
    let base = text.split('<').next().unwrap_or(text).trim();
    AbsString::from_str_in(base, A::clone(alloc))
}

/// 本次文件解析的收集状态。
struct Parsed<A: Allocator> {
    file_doc_: Option<DocBlock<A>>,
    items_: Vec<OutlineItem<A>, A>,
    orphans_: Vec<DocBlock<A>, A>,
    diagnostics_: Vec<ScanDiagnostic<A>, A>,
}

/// 解析上下文，供各层作用域共享。
struct Ctx<'a, A: Allocator> {
    file_: &'a SourcePath<A>,
    source_: &'a str,
    line_index_: &'a LineIndex<A>,
    alloc_: &'a A,
    parsed_: &'a mut Parsed<A>,
}

/// 一个作用域（文件顶层或声明列表）的解析结果。
struct ScopeResult<A: Allocator> {
    inner_doc_: Option<DocBlock<A>>,
    items_: Vec<OutlineItem<A>, A>,
}

/// 把挂起的外置文档作为游离文档保存；没有标签的文档直接丢弃。
fn flush_orphan_<A: Allocator + Clone>(pending: &mut Vec<RawDoc>, ctx: &mut Ctx<'_, A>) {
    if pending.is_empty() {
        return;
    }
    let doc = build_doc_block_(
        pending,
        ctx.source_,
        ctx.file_,
        ctx.line_index_,
        ctx.alloc_,
        &mut ctx.parsed_.diagnostics_,
    );
    pending.clear();
    if let Some(doc) = doc
        && !doc.tags.is_empty()
    {
        ctx.parsed_.orphans_.push(doc);
    }
}

/// 读取一个声明节点的名字。
fn decl_name_<A: Allocator + Clone>(
    node: Node<'_>,
    kind: DeclKind,
    source: &str,
    alloc: &A,
) -> Option<AbsString<A>> {
    let field = if kind == DeclKind::Impl {
        "type"
    } else {
        "name"
    };
    let name_node = node.child_by_field_name(field)?;
    if kind == DeclKind::Impl {
        Some(impl_type_name_(name_node, source, alloc))
    } else {
        Some(AbsString::from_str_in(
            &source[name_node.start_byte()..name_node.end_byte()],
            A::clone(alloc),
        ))
    }
}

/// 解析一个声明节点，并递归解析 `mod`、`trait`、`impl` 的成员。
fn build_item_<A: Allocator + Clone>(
    node: Node<'_>,
    kind: DeclKind,
    parent_path: &[AbsString<A>],
    outer_doc: Option<DocBlock<A>>,
    ctx: &mut Ctx<'_, A>,
) -> OutlineItem<A> {
    let file_ = ctx.file_;
    let source_ = ctx.source_;
    let line_index_ = ctx.line_index_;
    let alloc_ = ctx.alloc_;
    let name = decl_name_(node, kind, source_, alloc_);

    let mut path = Vec::new_in(A::clone(alloc_));
    for parent in parent_path {
        path.push(parent.clone());
    }
    if let Some(name) = &name {
        path.push(name.clone());
    }
    if kind == DeclKind::Impl
        && let Some(trait_node) = node.child_by_field_name("trait")
    {
        path.push(impl_type_name_(trait_node, source_, alloc_));
    }

    let span = SourceSpan::from_range_(
        file_,
        TextRange {
            start: node.start_byte(),
            end: node.end_byte(),
        },
        source_,
        line_index_,
    );
    let body = node.child_by_field_name("body");
    let header_end = body
        .map(|body| body.start_byte())
        .unwrap_or_else(|| node.end_byte());
    let header = collapse_ws_(source_, node.start_byte(), header_end, alloc_);
    let decl = DeclTarget {
        kind,
        name,
        path,
        span,
        header,
    };

    let mut docs = Vec::new_in(A::clone(alloc_));
    if let Some(outer_doc) = outer_doc {
        docs.push(outer_doc);
    }
    let mut children = Vec::new_in(A::clone(alloc_));
    if matches!(kind, DeclKind::Module | DeclKind::Trait | DeclKind::Impl)
        && let Some(body) = body
    {
        let scope = collect_scope_(body, &decl.path, ctx);
        children = scope.items_;
        if let Some(inner_doc) = scope.inner_doc_ {
            docs.push(inner_doc);
        }
    }
    OutlineItem {
        decl,
        docs,
        children,
    }
}

/// 解析一个作用域中的直接子节点。
fn collect_scope_<A: Allocator + Clone>(
    scope: Node<'_>,
    parent_path: &[AbsString<A>],
    ctx: &mut Ctx<'_, A>,
) -> ScopeResult<A> {
    let mut items = Vec::new_in(A::clone(ctx.alloc_));
    let mut outer_pending: Vec<RawDoc> = Vec::new();
    let mut inner_pending: Vec<RawDoc> = Vec::new();
    let mut child_index = 0u32;
    while let Some(child) = scope.child(child_index) {
        child_index += 1;
        let child_kind = child.kind();
        if child_kind == "line_comment" || child_kind == "block_comment" {
            if let Some(raw) = raw_doc_(child) {
                if raw.kind_.is_inner_() {
                    inner_pending.push(raw);
                } else {
                    outer_pending.push(raw);
                }
            }
            continue;
        }
        if !child.is_named() {
            continue;
        }
        if child_kind == "attribute_item" || child_kind == "inner_attribute_item" {
            continue;
        }
        if let Some(kind) = item_kind_(child_kind) {
            let outer_doc = build_doc_block_(
                &outer_pending,
                ctx.source_,
                ctx.file_,
                ctx.line_index_,
                ctx.alloc_,
                &mut ctx.parsed_.diagnostics_,
            );
            outer_pending.clear();
            let item = build_item_(child, kind, parent_path, outer_doc, ctx);
            items.push(item);
            continue;
        }
        // 其他具名节点（例如 use 声明、宏调用）不是本版建模的声明，
        // 它前面的外置文档作为游离文档保留标签，但不关联到后面的声明。
        flush_orphan_(&mut outer_pending, ctx);
    }

    let inner_doc = build_doc_block_(
        &inner_pending,
        ctx.source_,
        ctx.file_,
        ctx.line_index_,
        ctx.alloc_,
        &mut ctx.parsed_.diagnostics_,
    );
    flush_orphan_(&mut outer_pending, ctx);
    ScopeResult {
        inner_doc_: inner_doc,
        items_: items,
    }
}

/// 为一份文档中的每个标签生成 [`LabelHit`]。
fn push_doc_hits_<A: Allocator + Clone>(
    doc: &DocBlock<A>,
    target: Option<&DeclTarget<A>>,
    file: &SourcePath<A>,
    hits: &mut Vec<LabelHit<A>, A>,
) {
    for tag in &doc.tags {
        hits.push(LabelHit {
            file: file.clone(),
            tag: tag.clone(),
            doc: doc.clone(),
            target: target.cloned(),
        });
    }
}

/// 递归为轮廓树中的文档生成标签命中。
fn push_item_hits_<A: Allocator + Clone>(
    items: &[OutlineItem<A>],
    file: &SourcePath<A>,
    hits: &mut Vec<LabelHit<A>, A>,
) {
    for item in items {
        for doc in &item.docs {
            push_doc_hits_(doc, Some(&item.decl), file, hits);
        }
        push_item_hits_(&item.children, file, hits);
    }
}

/// 解析一份 Rust 源码，建立代码轮廓与标签命中。
///
/// `file` 是相对于扫描根的路径，`fingerprint` 由调用方计算后记录到结果中。
pub(crate) fn parse_source_<A: Allocator + Clone>(
    file: &SourcePath<A>,
    source: &str,
    fingerprint: FileFingerprint,
    alloc: &A,
) -> Result<FileOutline<A>, ScanError<A>> {
    let mut parser = Parser::new();
    let language = tree_sitter_rust::LANGUAGE.into();
    parser
        .set_language(&language)
        .map_err(|_| ScanError::ParseFailed { path: file.clone() })?;
    let Some(tree) = parser.parse(source, None) else {
        return Err(ScanError::ParseFailed { path: file.clone() });
    };
    let line_index = LineIndex::new_(source, alloc);
    let root = tree.root_node();
    let mut parsed = Parsed {
        file_doc_: None,
        items_: Vec::new_in(A::clone(alloc)),
        orphans_: Vec::new_in(A::clone(alloc)),
        diagnostics_: Vec::new_in(A::clone(alloc)),
    };
    {
        let mut ctx = Ctx {
            file_: file,
            source_: source,
            line_index_: &line_index,
            alloc_: alloc,
            parsed_: &mut parsed,
        };
        let scope = collect_scope_(root, &[], &mut ctx);
        ctx.parsed_.file_doc_ = scope.inner_doc_;
        ctx.parsed_.items_ = scope.items_;
    }
    if root.has_error() {
        parsed.diagnostics_.push(ScanDiagnostic {
            kind: DiagnosticKind::SyntaxError,
            message: "tree-sitter 报告该文件存在语法错误",
            span: SourceSpan::from_range_(
                file,
                TextRange {
                    start: 0,
                    end: source.len(),
                },
                source,
                &line_index,
            ),
        });
    }

    let mut hits = Vec::new_in(A::clone(alloc));
    if let Some(doc) = &parsed.file_doc_ {
        push_doc_hits_(doc, None, file, &mut hits);
    }
    push_item_hits_(&parsed.items_, file, &mut hits);
    for doc in &parsed.orphans_ {
        push_doc_hits_(doc, None, file, &mut hits);
    }

    Ok(FileOutline {
        path: file.clone(),
        fingerprint,
        doc: parsed.file_doc_,
        items: parsed.items_,
        orphans: parsed.orphans_,
        hits,
        diagnostics: parsed.diagnostics_,
    })
}
