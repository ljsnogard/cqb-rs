//! 根据源码路径推导所属 crate 与文件级模块路径。

use alloc::vec::Vec;
use core::alloc::Allocator;
use std::{fs, path::Path};

use abs_str::String as AbsString;

use crate::syntax::FileContext;

/// 从 `Cargo.toml` 读取 package 名。
fn package_name_<A: Allocator + Clone>(manifest: &Path, alloc: &A) -> Option<AbsString<A>> {
    // TOML 文件读取与解析属于 serde/TOML 边界，中间文本保留 std String，
    // 最终 crate 名复制进调用者的 allocator。
    let text = fs::read_to_string(manifest).ok()?;
    let value: toml::Value = toml::from_str(&text).ok()?;
    let name = value.get("package")?.get("name")?.as_str()?;
    Some(AbsString::from_str_in(name, A::clone(alloc)))
}

/// 把相对路径展开为 UTF-8 组件列表。
fn path_components_<A: Allocator + Clone>(relative: &Path, alloc: &A) -> Vec<AbsString<A>, A> {
    let mut components = Vec::new_in(A::clone(alloc));
    for component in relative.components() {
        if let Some(text) = component.as_os_str().to_str() {
            components.push(AbsString::from_str_in(text, A::clone(alloc)));
        }
    }
    components
}

/// 把文件相对 crate 根目录的路径转换为模块路径。
fn module_path_of_<A: Allocator + Clone>(relative: &Path, alloc: &A) -> Vec<AbsString<A>, A> {
    let mut components = path_components_(relative, alloc);
    if components.first().map(|part| part.as_str()) == Some("src") {
        components.remove(0usize);
    }
    if let Some(last) = components.last().cloned() {
        match last.as_str() {
            "lib.rs" | "main.rs" | "mod.rs" => {
                components.pop();
            }
            _ => {
                components.pop();
                let stem = last.as_str().strip_suffix(".rs").unwrap_or(last.as_str());
                components.push(AbsString::from_str_in(stem, A::clone(alloc)));
            }
        }
    }
    components
}

/// 为扫描根内的相对文件路径推导 crate 名与模块路径。
pub(crate) fn file_context_<A: Allocator + Clone>(
    root: &str,
    relative: &str,
    alloc: &A,
) -> FileContext<A> {
    let root_path = Path::new(root);
    let file_path = root_path.join(relative);
    let mut dir = file_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| root_path.to_path_buf());
    loop {
        let manifest = dir.join("Cargo.toml");
        if manifest.is_file()
            && let Some(crate_name) = package_name_(&manifest, alloc)
        {
            let relative_to_crate = file_path
                .strip_prefix(&dir)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| Path::new(relative).to_path_buf());
            return FileContext {
                crate_name_: Some(crate_name),
                module_path_: module_path_of_(&relative_to_crate, alloc),
            };
        }
        if dir == root_path || !dir.pop() || !dir.starts_with(root_path) {
            break;
        }
    }
    let relative_path = Path::new(relative);
    let mut components = path_components_(relative_path, alloc);
    if let Some(last) = components.last().cloned() {
        components.pop();
        let stem = last.as_str().strip_suffix(".rs").unwrap_or(last.as_str());
        components.push(AbsString::from_str_in(stem, A::clone(alloc)));
    }
    FileContext {
        crate_name_: None,
        module_path_: components,
    }
}
