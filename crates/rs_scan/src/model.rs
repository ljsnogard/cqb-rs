//! 扫描结果的数据模型。
//!
//! 结果中的所有字符串使用 `abs_str::String<A>`，容器使用带 allocator 的
//! `Vec`，因此整个结果树可以按调用者指定的 allocator 分配。

use alloc::{alloc::Global, vec::Vec};
use core::{alloc::Allocator, fmt};

use abs_str::String as AbsString;

use crate::span::{SourcePath, SourceSpan};

/// Rust 声明的种类。
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum DeclKind {
    /// 函数、方法或 trait 中的函数签名。
    Function,
    /// 结构体。
    Struct,
    /// 枚举。
    Enum,
    /// union。
    Union,
    /// trait。
    Trait,
    /// 类型别名。
    TypeAlias,
    /// 常量。
    Const,
    /// 静态变量。
    Static,
    /// 模块。
    Module,
    /// impl 块。
    Impl,
    /// `macro_rules!` 宏定义。
    Macro,
}

/// 一条符合标签语法的 `@` 标签。
///
/// 语法为 `@` + 元标签（小写标识符）+ 可选的 `::` 与用户标签列表；用户标签列表
/// 可以是单个标识符，也可以是 `[a, b, ...]`。换行终结一个标签语法单元。
///
/// @role::define
/// @domain tag
pub struct Tag<A: Allocator = Global> {
    /// 元标签，例如 `@role::[define]` 中的 `role`。
    pub meta: AbsString<A>,
    /// 用户标签列表，例如 `@role::[define, integrate]` 中的 `define` 与 `integrate`。
    /// `@role` 这种不带列表的标签对应空列表。
    pub labels: Vec<AbsString<A>, A>,
    /// 标签原文，例如 `@role::[define]`。
    pub raw: AbsString<A>,
    /// 标签在源码中的位置。
    pub span: SourceSpan<A>,
}

impl<A: Allocator + Clone> Clone for Tag<A> {
    fn clone(&self) -> Self {
        Self {
            meta: self.meta.clone(),
            labels: self.labels.clone(),
            raw: self.raw.clone(),
            span: self.span.clone(),
        }
    }
}

impl<A: Allocator> fmt::Debug for Tag<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tag")
            .field("meta", &self.meta)
            .field("labels", &self.labels)
            .field("raw", &self.raw)
            .field("span", &self.span)
            .finish()
    }
}

/// 一段 doc comment（连续的 `///`、`//!`、`/** */` 或 `/*! */`）。
pub struct DocBlock<A: Allocator = Global> {
    /// 整段文档在源码中的位置。
    pub span: SourceSpan<A>,
    /// 去掉注释标记后的各行文本。
    pub lines: Vec<AbsString<A>, A>,
    /// 文档中识别出的标签。
    pub tags: Vec<Tag<A>, A>,
}

impl<A: Allocator + Clone> Clone for DocBlock<A> {
    fn clone(&self) -> Self {
        Self {
            span: self.span.clone(),
            lines: self.lines.clone(),
            tags: self.tags.clone(),
        }
    }
}

impl<A: Allocator> fmt::Debug for DocBlock<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DocBlock")
            .field("span", &self.span)
            .field("lines", &self.lines)
            .field("tags", &self.tags)
            .finish()
    }
}

/// 被 doc comment 关联的 Rust 声明。
pub struct DeclTarget<A: Allocator = Global> {
    /// 声明种类。
    pub kind: DeclKind,
    /// 声明名；impl 块取被实现的类型名。
    pub name: Option<AbsString<A>>,
    /// 文件内的语法路径，例如 `["RoleLabel", "meta"]`。
    pub path: Vec<AbsString<A>, A>,
    /// 整个声明在源码中的位置。
    pub span: SourceSpan<A>,
    /// 代码轮廓用的签名文本，空白已折叠为单个空格。
    pub header: AbsString<A>,
}

impl<A: Allocator + Clone> Clone for DeclTarget<A> {
    fn clone(&self) -> Self {
        Self {
            kind: self.kind,
            name: self.name.clone(),
            path: self.path.clone(),
            span: self.span.clone(),
            header: self.header.clone(),
        }
    }
}

impl<A: Allocator> fmt::Debug for DeclTarget<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeclTarget")
            .field("kind", &self.kind)
            .field("name", &self.name)
            .field("path", &self.path)
            .field("span", &self.span)
            .field("header", &self.header)
            .finish()
    }
}

/// 代码轮廓中的一个条目。
pub struct OutlineItem<A: Allocator = Global> {
    /// 该条目的声明信息。
    pub decl: DeclTarget<A>,
    /// 关联到该声明的文档块：外置 doc 在前，内置 doc 在后。
    pub docs: Vec<DocBlock<A>, A>,
    /// 嵌套在 `mod`、`impl` 或 `trait` 内的条目。
    pub children: Vec<OutlineItem<A>, A>,
}

impl<A: Allocator + Clone> Clone for OutlineItem<A> {
    fn clone(&self) -> Self {
        Self {
            decl: self.decl.clone(),
            docs: self.docs.clone(),
            children: self.children.clone(),
        }
    }
}

impl<A: Allocator> fmt::Debug for OutlineItem<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutlineItem")
            .field("decl", &self.decl)
            .field("docs", &self.docs)
            .field("children", &self.children)
            .finish()
    }
}

/// 一条标签搜索结果：标签、所属文档以及关联的 Rust 声明。
pub struct LabelHit<A: Allocator = Global> {
    /// 标签所在的源文件。
    pub file: SourcePath<A>,
    /// 标签本身。
    pub tag: Tag<A>,
    /// 标签所属的文档块。
    pub doc: DocBlock<A>,
    /// 关联的 Rust 声明；游离文档或文件级 `//!` 文档为 `None`。
    pub target: Option<DeclTarget<A>>,
}

impl<A: Allocator + Clone> Clone for LabelHit<A> {
    fn clone(&self) -> Self {
        Self {
            file: self.file.clone(),
            tag: self.tag.clone(),
            doc: self.doc.clone(),
            target: self.target.clone(),
        }
    }
}

impl<A: Allocator> fmt::Debug for LabelHit<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LabelHit")
            .field("file", &self.file)
            .field("tag", &self.tag)
            .field("doc", &self.doc)
            .field("target", &self.target)
            .finish()
    }
}

/// 源文件内容指纹，用于判断增量扫描时是否需要重新解析。
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FileFingerprint {
    /// 文件字节数。
    pub size: u64,
    /// 修改时间（自 Unix 纪元起的纳秒数）；无法读取时为 `None`。
    pub modified_nanos: Option<u128>,
    /// 文件内容的哈希值。
    pub content_hash: u64,
}

/// 诊断信息的类别。
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DiagnosticKind {
    /// doc comment 中出现了不符合标签语法的 `@` 行。
    InvalidTag,
    /// tree-sitter 报告了语法错误。
    SyntaxError,
}

/// 一条扫描诊断。
pub struct ScanDiagnostic<A: Allocator = Global> {
    /// 诊断类别。
    pub kind: DiagnosticKind,
    /// 面向人的诊断说明。
    pub message: &'static str,
    /// 诊断对应的源码位置。
    pub span: SourceSpan<A>,
}

impl<A: Allocator + Clone> Clone for ScanDiagnostic<A> {
    fn clone(&self) -> Self {
        Self {
            kind: self.kind,
            message: self.message,
            span: self.span.clone(),
        }
    }
}

impl<A: Allocator> fmt::Debug for ScanDiagnostic<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScanDiagnostic")
            .field("kind", &self.kind)
            .field("message", &self.message)
            .field("span", &self.span)
            .finish()
    }
}

/// 单个 Rust 文件的扫描结果与代码轮廓。
pub struct FileOutline<A: Allocator = Global> {
    /// 源文件路径。
    pub path: SourcePath<A>,
    /// 文件内容指纹。
    pub fingerprint: FileFingerprint,
    /// 文件级 `//!` 文档。
    pub doc: Option<DocBlock<A>>,
    /// 文件内的顶层声明；嵌套声明在各自条目的 `children` 中。
    pub items: Vec<OutlineItem<A>, A>,
    /// 带标签但没有关联声明的文档块。
    pub orphans: Vec<DocBlock<A>, A>,
    /// 该文件内所有标签命中，按文件级文档、声明、游离文档的顺序展开。
    pub hits: Vec<LabelHit<A>, A>,
    /// 解析过程中产生的诊断。
    pub diagnostics: Vec<ScanDiagnostic<A>, A>,
}

impl<A: Allocator + Clone> Clone for FileOutline<A> {
    fn clone(&self) -> Self {
        Self {
            path: self.path.clone(),
            fingerprint: self.fingerprint,
            doc: self.doc.clone(),
            items: self.items.clone(),
            orphans: self.orphans.clone(),
            hits: self.hits.clone(),
            diagnostics: self.diagnostics.clone(),
        }
    }
}

impl<A: Allocator> fmt::Debug for FileOutline<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileOutline")
            .field("path", &self.path)
            .field("fingerprint", &self.fingerprint)
            .field("doc", &self.doc)
            .field("items", &self.items)
            .field("orphans", &self.orphans)
            .field("hits", &self.hits)
            .field("diagnostics", &self.diagnostics)
            .finish()
    }
}

/// 一次增量扫描相对上次索引的变化。
pub struct ScanDelta<A: Allocator = Global> {
    /// 新增的文件。
    pub added: Vec<SourcePath<A>, A>,
    /// 内容发生变化的文件。
    pub modified: Vec<SourcePath<A>, A>,
    /// 被删除或不再属于扫描范围的文件。
    pub removed: Vec<SourcePath<A>, A>,
    /// 内容未变、复用旧结果的文件数。
    pub unchanged: usize,
}

impl<A: Allocator + Clone> Clone for ScanDelta<A> {
    fn clone(&self) -> Self {
        Self {
            added: self.added.clone(),
            modified: self.modified.clone(),
            removed: self.removed.clone(),
            unchanged: self.unchanged,
        }
    }
}

impl<A: Allocator> fmt::Debug for ScanDelta<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScanDelta")
            .field("added", &self.added)
            .field("modified", &self.modified)
            .field("removed", &self.removed)
            .field("unchanged", &self.unchanged)
            .finish()
    }
}

/// [`crate::Scanner::set_file`] 的更新结果。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileUpdate {
    /// 该路径此前不在索引中。
    Added,
    /// 文件内容发生变化，轮廓已重建。
    Modified,
    /// 内容未变，复用旧轮廓。
    Unchanged,
}
