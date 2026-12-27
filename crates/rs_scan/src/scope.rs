//! rs_scan 的扫描范围解析：Cargo.toml、目录、文件及文件内范围。

use std::{
    fs,
    path::{Path, PathBuf},
};

use compio::{fs as cfs, runtime::spawn_blocking};
use cqb_core::indexing::{ScanRange, ScanScope};
use serde::Deserialize;

// serde/TOML 反序列化边界：`CargoManifest_` / `Workspace_` 的字段保留 std 容器与
// Global 默认参数，不参与 allocator 泛型化；解析后的路径范围由 PathBuf 边界承接。
/// Cargo.toml 中与扫描范围有关的部分。
///
/// @ability scan
/// @domain project
/// @layer acquisition_layer
#[derive(Deserialize)]
struct CargoManifest_ {
    /// `[package]` 是否存在。
    #[serde(rename = "package")]
    package_: Option<toml::Value>,
    /// `[workspace]` 配置。
    #[serde(rename = "workspace")]
    workspace_: Option<Workspace_>,
}

/// Cargo.toml 的 `[workspace]` 配置。
///
/// @ability scan
/// @domain project
/// @layer acquisition_layer
#[derive(Deserialize)]
struct Workspace_ {
    /// workspace 成员路径或 glob。
    #[serde(rename = "members", default)]
    members_: Option<Vec<String>>,
    /// workspace 排除路径。
    #[serde(rename = "exclude", default)]
    exclude_: Option<Vec<String>>,
}

// 路径边界：`ResolvedScope_` 只保存 OS 路径（PathBuf）与其容器，目录遍历和
// 文件系统路径不强行套用 allocator；需要 allocator 的源文件路径由 Scanner 在
// 扫描阶段转换为 `SourcePath<A>`。
/// 解析后的扫描范围。
///
/// @ability scan
/// @domain project
/// @layer acquisition_layer
pub(crate) struct ResolvedScope_ {
    /// 要扫描的 `.rs` 文件（绝对路径）。
    pub(crate) files_: Vec<PathBuf>,
    /// 文件内范围；Cargo.toml/目录范围没有该限制。
    pub(crate) range_: Option<ScanRange>,
    /// 扫描覆盖的根目录，用于识别范围内被删除的旧文件。
    pub(crate) roots_: Vec<PathBuf>,
}

/// 把扫描范围中的路径按扫描根补齐为绝对路径。
fn resolve_path_(root: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

/// 在 compio 的阻塞线程池上执行目录/glob 等没有异步接口的操作。
async fn run_blocking_<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    match spawn_blocking(work).await {
        Ok(result) => result,
        Err(error) => Err(error.to_string()),
    }
}

/// 递归收集目录下的 `.rs` 文件。
fn collect_rs_files_(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries =
        fs::read_dir(dir).map_err(|error| format!("读取目录 {} 失败：{error}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("读取目录项失败：{error}"))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|error| format!("读取文件类型 {} 失败：{error}", path.display()))?;
        if file_type.is_dir() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if matches!(name, "target" | ".git" | ".cqb" | ".tmp") {
                continue;
            }
            collect_rs_files_(&path, out)?;
        } else if file_type.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("rs")
        {
            out.push(path);
        }
    }
    Ok(())
}

/// 收集多个根目录下的全部 `.rs` 文件并去重排序。
fn collect_all_rs_(roots: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    for root in roots {
        collect_rs_files_(root, &mut files)?;
    }
    files.sort();
    files.dedup();
    Ok(files)
}

/// 展开 Cargo workspace 的成员目录。
fn expand_member_dirs_(
    manifest_dir: PathBuf,
    members: Vec<String>,
    excludes: Vec<String>,
    has_package: bool,
) -> Result<Vec<PathBuf>, String> {
    let mut dirs = Vec::new();
    if members.is_empty() {
        if has_package {
            dirs.push(manifest_dir.clone());
        }
    } else {
        for member in &members {
            let joined = manifest_dir.join(member);
            if member.contains(['*', '?', '[']) {
                let pattern = joined.to_string_lossy().to_string();
                let paths = glob::glob(&pattern)
                    .map_err(|error| format!("workspace member 模式无效：{error}"))?;
                for path in paths {
                    let path = path.map_err(|error| error.to_string())?;
                    if path.is_dir() {
                        dirs.push(path);
                    }
                }
            } else if joined.is_dir() {
                dirs.push(joined);
            } else {
                return Err(format!(
                    "workspace member 不存在或不是目录：{}",
                    joined.display()
                ));
            }
        }
        if has_package && !dirs.iter().any(|dir| dir == &manifest_dir) {
            dirs.push(manifest_dir.clone());
        }
    }

    if !excludes.is_empty() {
        let mut patterns = Vec::new();
        for exclude in &excludes {
            patterns.push(
                glob::Pattern::new(exclude)
                    .map_err(|error| format!("workspace exclude 模式无效：{error}"))?,
            );
        }
        dirs.retain(|dir| {
            let relative = dir.strip_prefix(&manifest_dir).unwrap_or(dir);
            let text = relative.to_string_lossy().replace('\\', "/");
            !patterns.iter().any(|pattern| pattern.matches(&text))
        });
    }

    dirs.sort();
    dirs.dedup();
    Ok(dirs)
}

/// 解析 Cargo.toml 扫描范围。
async fn resolve_cargo_(root: &Path, manifest: &str) -> Result<ResolvedScope_, String> {
    let manifest_path = resolve_path_(root, manifest);
    let manifest_dir = manifest_path
        .parent()
        .ok_or_else(|| format!("Cargo.toml 路径没有父目录：{}", manifest_path.display()))?
        .to_path_buf();
    let bytes = cfs::read(&manifest_path)
        .await
        .map_err(|error| format!("读取 {} 失败：{error}", manifest_path.display()))?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|error| format!("{} 不是有效 UTF-8：{error}", manifest_path.display()))?;
    let parsed: CargoManifest_ = toml::from_str(text)
        .map_err(|error| format!("解析 {} 失败：{error}", manifest_path.display()))?;
    let has_package = parsed.package_.is_some();
    let workspace = parsed.workspace_;
    let members = workspace
        .as_ref()
        .and_then(|workspace| workspace.members_.clone())
        .unwrap_or_default();
    let excludes = workspace
        .as_ref()
        .and_then(|workspace| workspace.exclude_.clone())
        .unwrap_or_default();
    let roots =
        run_blocking_(move || expand_member_dirs_(manifest_dir, members, excludes, has_package))
            .await?;
    if roots.is_empty() {
        return Err(format!(
            "{} 没有可扫描的 package 或 workspace member",
            manifest_path.display()
        ));
    }
    let walk_roots = roots.clone();
    let files = run_blocking_(move || collect_all_rs_(&walk_roots)).await?;
    Ok(ResolvedScope_ {
        files_: files,
        range_: None,
        roots_: roots,
    })
}

/// 解析目录扫描范围。
async fn resolve_directory_(root: &Path, path: &str) -> Result<ResolvedScope_, String> {
    let dir = resolve_path_(root, path);
    let metadata = cfs::metadata(&dir)
        .await
        .map_err(|error| format!("读取 {} 失败：{error}", dir.display()))?;
    if !metadata.is_dir() {
        return Err(format!("扫描范围不是目录：{}", dir.display()));
    }
    let roots = vec![dir];
    let walk_roots = roots.clone();
    let files = run_blocking_(move || collect_all_rs_(&walk_roots)).await?;
    Ok(ResolvedScope_ {
        files_: files,
        range_: None,
        roots_: roots,
    })
}

/// 解析单文件或文件内范围扫描。
async fn resolve_file_(
    root: &Path,
    path: &str,
    range: ScanRange,
) -> Result<ResolvedScope_, String> {
    let file = resolve_path_(root, path);
    let metadata = cfs::metadata(&file)
        .await
        .map_err(|error| format!("读取 {} 失败：{error}", file.display()))?;
    if !metadata.is_file() {
        return Err(format!("扫描范围不是文件：{}", file.display()));
    }
    Ok(ResolvedScope_ {
        files_: vec![file],
        range_: Some(range),
        roots_: Vec::new(),
    })
}

/// 把协议中的扫描范围解析为具体文件列表。
pub(crate) async fn resolve_scope_(
    root: &Path,
    scope: &ScanScope,
) -> Result<ResolvedScope_, String> {
    match scope {
        ScanScope::Cargo(manifest) => resolve_cargo_(root, manifest.as_str()).await,
        ScanScope::Directory(path) => resolve_directory_(root, path.as_str()).await,
        ScanScope::File { path, range } => resolve_file_(root, path.as_str(), *range).await,
    }
}

/// 判断一个相对文件路径是否位于给定根目录下。
pub(crate) fn key_in_roots_(root: &Path, key: &str, roots: &[PathBuf]) -> bool {
    roots
        .iter()
        .any(|scope_root| root.join(key).starts_with(scope_root))
}

#[cfg(test)]
mod tests_ {
    use std::{
        alloc::Global,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    use abs_str::String as AbsString;

    use super::*;

    /// 创建测试用临时目录。
    async fn test_dir_() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "cqb_rs_scan_scope_test_{}_{}",
            std::process::id(),
            id
        ));
        compio::fs::create_dir_all(&path)
            .await
            .expect("创建临时目录应当成功");
        path
    }

    /// 用 compio 写入测试文件。
    async fn write_file_(path: &Path, text: &str) {
        let compio::buf::BufResult(result, _) =
            compio::fs::write(path, text.as_bytes().to_vec()).await;
        result.expect("写入测试文件应当成功");
    }

    /// 测试目标：Cargo.toml 扫描范围会按 workspace members 收集成员 crate 下的 rs 文件。
    /// Test goal: the Cargo.toml scope collects Rust files under workspace member crates.
    ///
    /// - 手段：构造临时 workspace（`members = ["crates/*"]`）与成员 crate 的两个源文件，
    ///   解析 Cargo 范围。
    /// - 判定：文件列表包含两个源文件，根目录包含成员 crate 目录。
    /// - Method: create a temp workspace with `members = ["crates/*"]` and two source files
    ///   in the member crate, then resolve the Cargo scope.
    /// - Verdict: the file list contains both source files and the scope roots contain the
    ///   member crate directory.
    #[compio::test]
    async fn cargo_scope_collects_member_sources_() {
        let root = test_dir_().await;
        let crate_dir = root.join("crates/demo");
        let src_dir = crate_dir.join("src");
        compio::fs::create_dir_all(&src_dir)
            .await
            .expect("创建 crate 目录应当成功");
        write_file_(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"3\"\n",
        )
        .await;
        write_file_(
            &crate_dir.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .await;
        write_file_(&src_dir.join("lib.rs"), "pub fn a() {}\n").await;
        write_file_(&src_dir.join("nested.rs"), "pub fn b() {}\n").await;

        let scope = ScanScope::Cargo(AbsString::from_str_in("Cargo.toml", Global));
        let resolved = resolve_scope_(&root, &scope)
            .await
            .expect("Cargo 范围应解析成功");
        assert_eq!(resolved.files_.len(), 2, "应找到两个源文件");
        assert!(
            resolved
                .files_
                .iter()
                .any(|file| file.ends_with("src/lib.rs"))
        );
        assert!(
            resolved
                .files_
                .iter()
                .any(|file| file.ends_with("src/nested.rs"))
        );
        assert!(
            resolved.roots_.iter().any(|dir| dir == &crate_dir),
            "扫描根应包含成员 crate 目录"
        );
        assert!(resolved.range_.is_none());
    }

    /// 测试目标：目录范围收集目录下全部 rs 文件，文件范围只返回该文件与范围。
    /// Test goal: the directory scope collects all Rust files under the directory, while
    /// the file scope returns only that file and its range.
    ///
    /// - 手段：构造含两个源文件的临时目录，分别用 Directory 与带 Lines 范围的 File 范围
    ///   解析。
    /// - 判定：目录范围返回两个文件；文件范围返回单个文件且范围与输入一致。
    /// - Method: create a temp directory with two source files and resolve both a Directory
    ///   scope and a File scope carrying a Lines range.
    /// - Verdict: the directory scope returns both files; the file scope returns only that
    ///   file with the requested range.
    #[compio::test]
    async fn directory_and_file_scopes_() {
        let root = test_dir_().await;
        let src = root.join("src");
        compio::fs::create_dir_all(&src)
            .await
            .expect("创建 src 目录应当成功");
        write_file_(&src.join("a.rs"), "pub fn a() {}\n").await;
        write_file_(&src.join("b.rs"), "pub fn b() {}\n").await;

        let dir_scope = ScanScope::Directory(AbsString::from_str_in("src", Global));
        let resolved = resolve_scope_(&root, &dir_scope)
            .await
            .expect("目录范围应解析成功");
        assert_eq!(resolved.files_.len(), 2, "目录范围应返回两个文件");
        assert!(resolved.range_.is_none());

        let file_scope = ScanScope::File {
            path: AbsString::from_str_in("src/a.rs", Global),
            range: ScanRange::Lines { start: 1, end: 1 },
        };
        let resolved = resolve_scope_(&root, &file_scope)
            .await
            .expect("文件范围应解析成功");
        assert_eq!(resolved.files_.len(), 1, "文件范围只返回一个文件");
        assert!(resolved.files_[0].ends_with("src/a.rs"));
        assert_eq!(resolved.range_, Some(ScanRange::Lines { start: 1, end: 1 }));
        assert!(resolved.roots_.is_empty());
    }
}

#[cfg(test)]
mod key_tests_ {
    use std::path::{Path, PathBuf};

    use super::*;

    /// 测试目标：相对文件键只匹配给定根目录前缀。
    /// Test goal: a relative file key matches only the configured root prefixes.
    ///
    /// - 手段：以 `/repo` 为根，对 `src/lib.rs`、`tests/lib.rs` 与越界路径调用
    ///   `key_in_roots_`。
    /// - 判定：仅 `src/lib.rs` 命中 `/repo/src` 根。
    /// - Method: call `key_in_roots_` with root `/repo` for `src/lib.rs`, `tests/lib.rs`
    ///   and an out-of-root path.
    /// - Verdict: only `src/lib.rs` matches the `/repo/src` root.
    #[test]
    fn key_in_roots_matches_prefix_only_() {
        let root = Path::new("/repo");
        let roots = vec![PathBuf::from("/repo/src")];
        assert!(key_in_roots_(root, "src/lib.rs", &roots));
        assert!(!key_in_roots_(root, "tests/lib.rs", &roots));
        assert!(!key_in_roots_(root, "../lib.rs", &roots));
    }
}
