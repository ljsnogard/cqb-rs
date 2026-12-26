//! use tree 路径/别名收集与文件主名。

use core::alloc::Allocator;

use syn::UseTree;

use crate::span::SourcePath;

/// 递归收集 use tree 的完整路径。
pub(super) fn collect_use_paths_(tree: &UseTree, prefix: &mut Vec<String>, out: &mut Vec<String>) {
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
pub(super) fn collect_use_imports_(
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
pub(super) fn file_stem_<A: Allocator>(file: &SourcePath<A>) -> String {
    let text = file.as_str();
    let name = text.rsplit('/').next().unwrap_or(text);
    name.strip_suffix(".rs").unwrap_or(name).to_string()
}

