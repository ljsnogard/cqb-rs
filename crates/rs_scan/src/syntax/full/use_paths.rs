//! use tree 路径/别名收集与文件主名。

use alloc::vec::Vec;
use core::alloc::Allocator;

use abs_str::String as AbsString;
use syn::UseTree;

use crate::span::SourcePath;

/// 用 `::` 连接前缀路径与可选尾段。
fn join_parts_<A: Allocator + Clone>(
    prefix: &[AbsString<A>],
    tail: Option<&str>,
    alloc: &A,
) -> AbsString<A> {
    let mut out = AbsString::new_in(A::clone(alloc));
    for (index, part) in prefix.iter().enumerate() {
        if index > 0usize {
            out.push_str("::");
        }
        out.push_str(part.as_str());
    }
    if let Some(tail) = tail {
        if !prefix.is_empty() {
            out.push_str("::");
        }
        out.push_str(tail);
    }
    out
}

/// 递归收集 use tree 的完整路径。
pub(super) fn collect_use_paths_<A: Allocator + Clone>(
    tree: &UseTree,
    prefix: &mut Vec<AbsString<A>, A>,
    out: &mut Vec<AbsString<A>, A>,
    alloc: &A,
) {
    match tree {
        UseTree::Path(path) => {
            prefix.push(AbsString::from_str_in(
                &path.ident.to_string(),
                A::clone(alloc),
            ));
            collect_use_paths_(&path.tree, prefix, out, alloc);
            prefix.pop();
        }
        UseTree::Name(name) => {
            let ident = name.ident.to_string();
            out.push(join_parts_(prefix, Some(ident.as_str()), alloc));
        }
        UseTree::Rename(rename) => {
            let ident = rename.ident.to_string();
            out.push(join_parts_(prefix, Some(ident.as_str()), alloc));
        }
        UseTree::Glob(_) => {
            if !prefix.is_empty() {
                out.push(join_parts_(prefix, None, alloc));
            }
        }
        UseTree::Group(group) => {
            for item in &group.items {
                collect_use_paths_(item, prefix, out, alloc);
            }
        }
    }
}

/// 递归收集 use tree 的导入别名映射（alias -> 完整路径）。
pub(super) fn collect_use_imports_<A: Allocator + Clone>(
    tree: &UseTree,
    prefix: &mut Vec<AbsString<A>, A>,
    out: &mut Vec<(AbsString<A>, AbsString<A>), A>,
    alloc: &A,
) {
    match tree {
        UseTree::Path(path) => {
            prefix.push(AbsString::from_str_in(
                &path.ident.to_string(),
                A::clone(alloc),
            ));
            collect_use_imports_(&path.tree, prefix, out, alloc);
            prefix.pop();
        }
        UseTree::Name(name) => {
            let ident = name.ident.to_string();
            if ident != "self" {
                out.push((
                    AbsString::from_str_in(&ident, A::clone(alloc)),
                    join_parts_(prefix, Some(ident.as_str()), alloc),
                ));
            }
        }
        UseTree::Rename(rename) => {
            let ident = rename.ident.to_string();
            let alias = rename.rename.to_string();
            out.push((
                AbsString::from_str_in(&alias, A::clone(alloc)),
                join_parts_(prefix, Some(ident.as_str()), alloc),
            ));
        }
        UseTree::Glob(_) => {}
        UseTree::Group(group) => {
            for item in &group.items {
                collect_use_imports_(item, prefix, out, alloc);
            }
        }
    }
}

/// 读取文件主名。
pub(super) fn file_stem_<A: Allocator + Clone>(
    file: &SourcePath<A>,
    alloc: &A,
) -> AbsString<A> {
    let text = file.as_str();
    let name = text.rsplit('/').next().unwrap_or(text);
    AbsString::from_str_in(name.strip_suffix(".rs").unwrap_or(name), A::clone(alloc))
}
