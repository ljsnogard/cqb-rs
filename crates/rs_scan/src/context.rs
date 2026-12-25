//! 根据源码路径推导所属 crate 与文件级模块路径。

use std::{fs, path::Path};

use crate::syntax::FileContext;

/// 从 `Cargo.toml` 读取 package 名。
fn package_name_(manifest: &Path) -> Option<String> {
    let text = fs::read_to_string(manifest).ok()?;
    let value: toml::Value = toml::from_str(&text).ok()?;
    let name = value.get("package")?.get("name")?.as_str()?;
    Some(name.to_string())
}

/// 把文件相对 crate 根目录的路径转换为模块路径。
fn module_path_of_(relative: &Path) -> Vec<String> {
    let mut components: Vec<String> = relative
        .components()
        .filter_map(|component| component.as_os_str().to_str().map(str::to_string))
        .collect();
    if components.first().map(String::as_str) == Some("src") {
        components.remove(0usize);
    }
    if let Some(last) = components.last().cloned() {
        match last.as_str() {
            "lib.rs" | "main.rs" => {
                components.pop();
            }
            "mod.rs" => {
                components.pop();
            }
            _ => {
                components.pop();
                let stem = last.strip_suffix(".rs").unwrap_or(&last).to_string();
                components.push(stem);
            }
        }
    }
    components
}

/// 为扫描根内的相对文件路径推导 crate 名与模块路径。
pub(crate) fn file_context_(root: &str, relative: &str) -> FileContext {
    let root_path = Path::new(root);
    let file_path = root_path.join(relative);
    let mut dir = file_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| root_path.to_path_buf());
    loop {
        let manifest = dir.join("Cargo.toml");
        if manifest.is_file()
            && let Some(crate_name) = package_name_(&manifest)
        {
            let relative_to_crate = file_path
                .strip_prefix(&dir)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| Path::new(relative).to_path_buf());
            return FileContext {
                crate_name_: Some(crate_name),
                module_path_: module_path_of_(&relative_to_crate),
            };
        }
        if dir == root_path || !dir.pop() || !dir.starts_with(root_path) {
            break;
        }
    }
    let relative_path = Path::new(relative);
    let mut components: Vec<String> = relative_path
        .components()
        .filter_map(|component| component.as_os_str().to_str().map(str::to_string))
        .collect();
    if let Some(last) = components.pop() {
        components.push(last.strip_suffix(".rs").unwrap_or(&last).to_string());
    }
    FileContext {
        crate_name_: None,
        module_path_: components,
    }
}
