//! tree-sitter 快速解析：声明轮廓与原始注释 token。

use alloc::vec::Vec;
use core::alloc::Allocator;

use abs_str::String as AbsString;
use tree_sitter::{Node, Parser};

use crate::{
    error::ScanError,
    model::{DeclKind, DiagnosticKind, ScanDiagnostic},
    span::{LineIndex, SourcePath, SourceSpan, TextRange},
};

use super::token::{CommentKind, CommentToken};

/// 一个带源码位置与注释 token 的声明轮廓条目。
///
/// @ability scan
/// @domain syntax
/// @layer acquisition_layer
pub(crate) struct SyntaxItem<A: Allocator = alloc::alloc::Global> {
    /// 声明种类。
    pub(crate) kind_: DeclKind,
    /// 声明名；impl 块取被实现的类型基名。
    pub(crate) name_: Option<AbsString<A>>,
    /// 文件内语法路径。
    pub(crate) path_: Vec<AbsString<A>, A>,
    /// 声明在源码中的位置。
    pub(crate) span_: SourceSpan<A>,
    /// 折叠空白后的签名头部。
    pub(crate) header_: AbsString<A>,
    /// 挂在该声明前的外置注释 token。
    pub(crate) outer_comments_: Vec<CommentToken, A>,
    /// 挂在该声明内部的内置注释 token。
    pub(crate) inner_comments_: Vec<CommentToken, A>,
    /// 嵌套条目。
    pub(crate) children_: Vec<SyntaxItem<A>, A>,
}

/// 一个文件的快速解析结果。
///
/// @ability scan
/// @domain syntax
/// @layer acquisition_layer
pub(crate) struct SyntaxFile<A: Allocator = alloc::alloc::Global> {
    /// 文件级内置注释 token。
    pub(crate) file_comments_: Vec<CommentToken, A>,
    /// 顶层条目。
    pub(crate) items_: Vec<SyntaxItem<A>, A>,
    /// 未关联到声明的外置注释组。
    pub(crate) orphan_groups_: Vec<Vec<CommentToken, A>, A>,
    /// 语法诊断。
    pub(crate) diagnostics_: Vec<ScanDiagnostic<A>, A>,
}

/// 把 tree-sitter 节点种类映射为声明种类；非声明节点返回 `None`。
///
/// @role::operate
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

/// 把注释节点转换为通用注释 token；不是注释时返回 `None`。
fn comment_token_(node: Node<'_>) -> Option<CommentToken> {
    let kind_ = match node.kind() {
        "line_comment" => CommentKind::Line,
        "block_comment" => CommentKind::Block,
        _ => return None,
    };
    Some(CommentToken {
        kind_,
        node_range_: TextRange {
            start: node.start_byte(),
            end: node.end_byte(),
        },
        inner_: node.child_by_field_name("inner").is_some(),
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
///
/// @ability scan
/// @domain syntax
/// @layer acquisition_layer
struct Parsed<A: Allocator> {
    items_: Vec<SyntaxItem<A>, A>,
    orphan_groups_: Vec<Vec<CommentToken, A>, A>,
    diagnostics_: Vec<ScanDiagnostic<A>, A>,
}

/// 解析上下文，供各层作用域共享。
///
/// @ability scan
/// @domain syntax
/// @layer acquisition_layer
struct Ctx<'a, A: Allocator> {
    file_: &'a SourcePath<A>,
    source_: &'a str,
    line_index_: &'a LineIndex<A>,
    alloc_: &'a A,
    parsed_: &'a mut Parsed<A>,
}

/// 一个作用域（文件顶层或声明列表）的解析结果。
///
/// @ability scan
/// @domain syntax
/// @layer acquisition_layer
struct ScopeResult<A: Allocator> {
    inner_comments_: Vec<CommentToken, A>,
    items_: Vec<SyntaxItem<A>, A>,
}

/// 把挂起的外置注释组作为游离注释保存。
fn flush_orphan_<A: Allocator + Clone>(pending: &mut Vec<CommentToken, A>, ctx: &mut Ctx<'_, A>) {
    if pending.is_empty() {
        return;
    }
    let orphan = core::mem::replace(pending, Vec::new_in(A::clone(ctx.alloc_)));
    ctx.parsed_.orphan_groups_.push(orphan);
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
    outer_comments: Vec<CommentToken, A>,
    ctx: &mut Ctx<'_, A>,
) -> SyntaxItem<A> {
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

    let mut inner_comments = Vec::new_in(A::clone(alloc_));
    let mut children = Vec::new_in(A::clone(alloc_));
    if matches!(kind, DeclKind::Module | DeclKind::Trait | DeclKind::Impl)
        && let Some(body) = body
    {
        let scope = collect_scope_(body, &path, ctx);
        children = scope.items_;
        inner_comments = scope.inner_comments_;
    }
    SyntaxItem {
        kind_: kind,
        name_: name,
        path_: path,
        span_: span,
        header_: header,
        outer_comments_: outer_comments,
        inner_comments_: inner_comments,
        children_: children,
    }
}

/// 解析一个作用域中的直接子节点。
fn collect_scope_<A: Allocator + Clone>(
    scope: Node<'_>,
    parent_path: &[AbsString<A>],
    ctx: &mut Ctx<'_, A>,
) -> ScopeResult<A> {
    let mut items = Vec::new_in(A::clone(ctx.alloc_));
    let mut outer_pending: Vec<CommentToken, A> = Vec::new_in(A::clone(ctx.alloc_));
    let mut inner_pending: Vec<CommentToken, A> = Vec::new_in(A::clone(ctx.alloc_));
    let mut child_index = 0u32;
    while let Some(child) = scope.child(child_index) {
        child_index += 1;
        let child_kind = child.kind();
        if child_kind == "line_comment" || child_kind == "block_comment" {
            if let Some(token) = comment_token_(child) {
                if token.inner_ {
                    inner_pending.push(token);
                } else {
                    outer_pending.push(token);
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
            let outer_comments =
                core::mem::replace(&mut outer_pending, Vec::new_in(A::clone(ctx.alloc_)));
            let item = build_item_(child, kind, parent_path, outer_comments, ctx);
            items.push(item);
            continue;
        }
        flush_orphan_(&mut outer_pending, ctx);
    }
    flush_orphan_(&mut outer_pending, ctx);
    ScopeResult {
        inner_comments_: inner_pending,
        items_: items,
    }
}

/// 解析一份 Rust 源码，建立代码轮廓与注释 token。
pub(crate) fn parse_quick_<A: Allocator + Clone>(
    file: &SourcePath<A>,
    source: &str,
    line_index: &LineIndex<A>,
    alloc: &A,
) -> Result<SyntaxFile<A>, ScanError<A>> {
    let mut parser = Parser::new();
    let language = tree_sitter_rust::LANGUAGE.into();
    parser
        .set_language(&language)
        .map_err(|_| ScanError::ParseFailed { path: file.clone() })?;
    let Some(tree) = parser.parse(source, None) else {
        return Err(ScanError::ParseFailed { path: file.clone() });
    };
    let root = tree.root_node();
    let mut parsed = Parsed {
        items_: Vec::new_in(A::clone(alloc)),
        orphan_groups_: Vec::new_in(A::clone(alloc)),
        diagnostics_: Vec::new_in(A::clone(alloc)),
    };
    let file_comments;
    {
        let mut ctx = Ctx {
            file_: file,
            source_: source,
            line_index_: line_index,
            alloc_: alloc,
            parsed_: &mut parsed,
        };
        let scope = collect_scope_(root, &[], &mut ctx);
        file_comments = scope.inner_comments_;
        parsed.items_ = scope.items_;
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
                line_index,
            ),
        });
    }
    Ok(SyntaxFile {
        file_comments_: file_comments,
        items_: parsed.items_,
        orphan_groups_: parsed.orphan_groups_,
        diagnostics_: parsed.diagnostics_,
    })
}
