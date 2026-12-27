//! 组合语法层、注释/标签层与完整符号解析，生成 [`FileOutline`]。

use alloc::vec::Vec;
use core::alloc::Allocator;
use std::hash::{DefaultHasher, Hash, Hasher};

use abs_str::String as AbsString;
use cqb_core::indexing::{
    SymbolSnapshot, TagOccurrence,
};

use crate::{
    comments::build_doc_block_from_tokens_,
    error::ScanError,
    model::{
        DeclTarget, DocBlock, FileFingerprint, FileOutline, LabelHit, OutlineItem,
        ScanDiagnostic,
    },
    span::{LineIndex, SourcePath},
    syntax::{self, FileContext, SyntaxItem},
};

/// 把语法层的条目转换为带文档与标签的代码轮廓条目。
fn outline_item_of_<A: Allocator + Clone>(
    item: &SyntaxItem<A>,
    source: &str,
    file: &SourcePath<A>,
    line_index: &LineIndex<A>,
    alloc: &A,
    diagnostics: &mut Vec<ScanDiagnostic<A>, A>,
) -> OutlineItem<A> {
    let mut docs = Vec::new_in(A::clone(alloc));
    if let Some(doc) = build_doc_block_from_tokens_(
        &item.outer_comments_,
        source,
        file,
        line_index,
        alloc,
        diagnostics,
    ) {
        docs.push(doc);
    }
    if !item.inner_comments_.is_empty()
        && let Some(doc) = build_doc_block_from_tokens_(
            &item.inner_comments_,
            source,
            file,
            line_index,
            alloc,
            diagnostics,
        )
    {
        docs.push(doc);
    }
    let mut children = Vec::new_in(A::clone(alloc));
    for child in &item.children_ {
        children.push(outline_item_of_(
            child,
            source,
            file,
            line_index,
            alloc,
            diagnostics,
        ));
    }
    OutlineItem {
        decl: DeclTarget {
            kind: item.kind_,
            name: item.name_.clone(),
            path: item.path_.clone(),
            span: item.span_.clone(),
            header: item.header_.clone(),
        },
        docs,
        children,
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

/// 按文件内路径查找轮廓条目。
fn find_outline_item_<'a, A: Allocator>(
    items: &'a [OutlineItem<A>],
    path: &[AbsString<A>],
    kind: crate::model::DeclKind,
) -> Option<&'a OutlineItem<A>> {
    let path = if path
        .last()
        .is_some_and(|part| part.as_str().starts_with('#'))
    {
        &path[..path.len() - 1]
    } else {
        path
    };
    for item in items {
        if item.decl.kind == kind
            && item.decl.path.len() == path.len()
            && item
                .decl
                .path
                .iter()
                .zip(path.iter())
                .all(|(left, right)| left.as_str() == right.as_str())
        {
            return Some(item);
        }
        if let Some(found) = find_outline_item_(&item.children, path, kind) {
            return Some(found);
        }
    }
    None
}

/// 把文档块的行合并成单段文本。
fn doc_text_of_<A: Allocator + Clone>(
    docs: &[DocBlock<A>],
    alloc: &A,
) -> AbsString<A> {
    let mut out = AbsString::new_in(A::clone(alloc));
    let mut first = true;
    for doc in docs {
        for line in &doc.lines {
            if !first {
                out.push('\n');
            }
            out.push_str(line.as_str());
            first = false;
        }
    }
    out
}

/// 收集一组文档块中的标签。
fn tags_of_<A: Allocator + Clone>(
    docs: &[DocBlock<A>],
    alloc: &A,
) -> Vec<TagOccurrence<A>, A> {
    let mut tags = Vec::new_in(A::clone(alloc));
    for doc in docs {
        for tag in &doc.tags {
            tags.push(TagOccurrence {
                kind: tag.kind,
                meta: tag.meta,
                label: tag.label.clone(),
                span: cqb_core::indexing::SourceSpan {
                    file: AbsString::from_str_in(tag.span.file.as_str(), A::clone(alloc)),
                    range: cqb_core::indexing::TextRange {
                        start: u64::try_from(tag.span.range.start).unwrap_or(u64::MAX),
                        end: u64::try_from(tag.span.range.end).unwrap_or(u64::MAX),
                    },
                    start: cqb_core::indexing::SourcePos {
                        line: tag.span.start.line,
                        column: tag.span.start.column,
                    },
                    end: cqb_core::indexing::SourcePos {
                        line: tag.span.end.line,
                        column: tag.span.end.column,
                    },
                },
            });
        }
    }
    tags
}

/// 把文档与标签并入符号指纹。
fn combine_fingerprint_<A: Allocator>(code_fingerprint: u64, doc: &str, tags: &[TagOccurrence<A>]) -> u64 {
    let mut hasher = DefaultHasher::new();
    code_fingerprint.hash(&mut hasher);
    doc.hash(&mut hasher);
    for tag in tags {
        tag.kind.hash(&mut hasher);
        tag.meta.meta_tag_name().hash(&mut hasher);
        tag.label
            .as_ref()
            .map(|label| label.as_str())
            .hash(&mut hasher);
    }
    hasher.finish()
}

/// 把文档与标签关联到符号，并补充根模块的文件级/游离标签。
fn attach_docs_<A: Allocator + Clone>(
    symbols: &mut [SymbolSnapshot<A>],
    outline: &FileOutline<A>,
    alloc: &A,
) {
    let file_doc_text = outline
        .doc
        .as_ref()
        .map(|doc| doc_text_of_(core::slice::from_ref(doc), alloc))
        .unwrap_or_else(|| AbsString::from_str_in("", A::clone(alloc)));
    let file_tags = outline
        .doc
        .as_ref()
        .map(|doc| tags_of_(core::slice::from_ref(doc), alloc))
        .unwrap_or_else(|| Vec::new_in(A::clone(alloc)));
    let mut orphan_tags = Vec::new_in(A::clone(alloc));
    for orphan in &outline.orphans {
        for tag in tags_of_(core::slice::from_ref(orphan), alloc) {
            orphan_tags.push(tag);
        }
    }
    for symbol in symbols {
        let (doc, tags) = if symbol.id.path.is_empty() {
            let mut all_tags = file_tags.clone();
            for tag in &orphan_tags {
                all_tags.push(tag.clone());
            }
            (file_doc_text.clone(), all_tags)
        } else if let Some(item) =
            find_outline_item_(&outline.items, &symbol.id.path, symbol.id.kind)
        {
            (doc_text_of_(&item.docs, alloc), tags_of_(&item.docs, alloc))
        } else {
            (
                AbsString::from_str_in("", A::clone(alloc)),
                Vec::new_in(A::clone(alloc)),
            )
        };
        symbol.fingerprint = combine_fingerprint_(symbol.fingerprint, doc.as_str(), &tags);
        symbol.doc = doc;
        symbol.tags = tags;
    }
}

/// 解析一份 Rust 源码，建立代码轮廓、标签命中、符号与关系。
pub(crate) fn parse_source_<A: Allocator + Clone>(
    file: &SourcePath<A>,
    source: &str,
    fingerprint: FileFingerprint,
    context: &FileContext<A>,
    alloc: &A,
) -> Result<FileOutline<A>, ScanError<A>> {
    let line_index = LineIndex::new_(source, alloc);
    let syntax = syntax::parse_quick_(file, source, &line_index, alloc)?;
    let mut diagnostics = Vec::new_in(A::clone(alloc));
    for diagnostic in &syntax.diagnostics_ {
        diagnostics.push(diagnostic.clone());
    }
    let file_doc = build_doc_block_from_tokens_(
        &syntax.file_comments_,
        source,
        file,
        &line_index,
        alloc,
        &mut diagnostics,
    );
    let mut items = Vec::new_in(A::clone(alloc));
    for item in &syntax.items_ {
        items.push(outline_item_of_(
            item,
            source,
            file,
            &line_index,
            alloc,
            &mut diagnostics,
        ));
    }
    let mut orphans = Vec::new_in(A::clone(alloc));
    for group in &syntax.orphan_groups_ {
        if let Some(doc) = build_doc_block_from_tokens_(
            group,
            source,
            file,
            &line_index,
            alloc,
            &mut diagnostics,
        ) && !doc.tags.is_empty()
        {
            orphans.push(doc);
        }
    }
    let full = syntax::parse_full_(
        file,
        source,
        &line_index,
        context,
        &syntax,
        alloc,
    );
    for diagnostic in full.diagnostics_ {
        diagnostics.push(diagnostic);
    }
    let mut hits = Vec::new_in(A::clone(alloc));
    if let Some(doc) = &file_doc {
        push_doc_hits_(doc, None, file, &mut hits);
    }
    push_item_hits_(&items, file, &mut hits);
    for doc in &orphans {
        push_doc_hits_(doc, None, file, &mut hits);
    }
    let mut outline = FileOutline {
        path: file.clone(),
        fingerprint,
        doc: file_doc,
        items,
        orphans,
        hits,
        diagnostics,
        symbols: Vec::new_in(A::clone(alloc)),
        relations: full.relations_,
    };
    let mut symbols = full.symbols_;
    attach_docs_(&mut symbols, &outline, alloc);
    outline.symbols = symbols;
    Ok(outline)
}
