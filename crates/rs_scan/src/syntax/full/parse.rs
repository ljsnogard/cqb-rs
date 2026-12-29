//! 完整解析入口。

use alloc::vec::Vec;
use core::alloc::Allocator;
use std::hash::{DefaultHasher, Hash, Hasher};

use abs_str::String as AbsString;
use cqb_core::indexing::{
    DeclKind, SymbolId, SymbolSnapshot, Visibility,
};

use crate::{
    model::{DiagnosticKind, ScanDiagnostic},
    syntax::quick::SyntaxFile,
    span::{LineIndex, SourcePath, TextRange},
};

use super::{
    builder::Builder_,
    model::{FileContext, FullParse},
    span::{local_span_of_, range_of_span_, source_span_of_},
    use_paths::file_stem_,
};

/// 解析一份 Rust 源码的完整符号与关系。
pub(crate) fn parse_full_<A: Allocator + Clone>(
    file: &SourcePath<A>,
    source: &str,
    line_index: &LineIndex<A>,
    context: &FileContext<A>,
    syntax: &SyntaxFile<A>,
    alloc: &A,
) -> FullParse<A> {
    let crate_name = context.crate_name_.clone();
    let mut module_path = Vec::new_in(A::clone(alloc));
    for part in &context.module_path_ {
        module_path.push(part.clone());
    }
    let root_name = match module_path
        .last()
        .map(|name| name.as_str())
        .or(crate_name.as_deref())
    {
        Some(name) => AbsString::from_str_in(name, A::clone(alloc)),
        None => file_stem_(file, alloc),
    };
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
        let stem = file_stem_(file, alloc);
        root_full_path.push_str(stem.as_str());
    }
    let root_id = SymbolId {
        file: AbsString::from_str_in(file.as_str(), A::clone(alloc)),
        kind: DeclKind::Module,
        path: Vec::new_in(A::clone(alloc)),
    };
    let mut root_signature = AbsString::from_str_in("mod ", A::clone(alloc));
    root_signature.push_str(root_name.as_str());
    let root_fingerprint = {
        let mut hasher = DefaultHasher::new();
        DeclKind::Module.hash(&mut hasher);
        root_name.hash(&mut hasher);
        hasher.finish()
    };
    let root_symbol = SymbolSnapshot {
        id: root_id.clone(),
        name: root_name.clone(),
        full_path: root_full_path.clone(),
        crate_name: crate_name.clone(),
        module_path: module_path.clone(),
        cfg: None,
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
        imports_: Vec::new_in(A::clone(alloc)),
        cfg_stack_: Vec::new_in(A::clone(alloc)),
        test_entry_: false,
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
