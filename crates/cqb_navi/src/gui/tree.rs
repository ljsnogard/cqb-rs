//! 文件树的目录读取与忽略规则。

use std::path::{Path, PathBuf};

use ignore::WalkBuilder;

/// 文件树中的一个条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TreeEntry_ {
    /// 条目绝对路径。
    pub(super) path_: PathBuf,
    /// 条目显示名。
    pub(super) name_: String,
    /// 是否为目录。
    pub(super) is_dir_: bool,
}

/// 列出 `dir` 的直接子项，遵循工作区的忽略规则。
///
/// `.git` 与 `.cqb` 在任何层级都隐藏；其余隐藏文件保留。结果按目录优先、
/// 名称不区分大小写排序。
pub(super) fn list_dir_(dir: &Path) -> Result<Vec<TreeEntry_>, String> {
    let mut builder = WalkBuilder::new(dir);
    builder
        .max_depth(Some(1usize))
        .hidden(false)
        .parents(true)
        .git_ignore(true)
        .git_exclude(true)
        .git_global(false)
        .ignore(true)
        .require_git(false)
        .follow_links(false);
    let mut entries = Vec::new();
    for entry in builder.build() {
        let entry = entry.map_err(|error| format!("读取目录 {} 失败：{error}", dir.display()))?;
        if entry.depth() == 0usize {
            continue;
        }
        let path = entry.path().to_path_buf();
        let Some(name) = path.file_name() else {
            continue;
        };
        if name == ".git" || name == ".cqb" {
            continue;
        }
        let Some(file_type) = entry.file_type() else {
            continue;
        };
        entries.push(TreeEntry_ {
            name_: name.to_string_lossy().into_owned(),
            is_dir_: file_type.is_dir(),
            path_: path,
        });
    }
    entries.sort_by(|left, right| {
        right
            .is_dir_
            .cmp(&left.is_dir_)
            .then_with(|| left.name_.to_lowercase().cmp(&right.name_.to_lowercase()))
            .then_with(|| left.name_.cmp(&right.name_))
    });
    Ok(entries)
}

#[cfg(test)]
mod tests_ {
    use std::{
        fs,
        sync::atomic::{AtomicU64, Ordering},
    };

    use super::*;

    static NEXT_TEMP_: AtomicU64 = AtomicU64::new(0u64);

    /// 创建本次测试独占的临时工作区。
    fn temp_workspace_() -> PathBuf {
        let id = NEXT_TEMP_.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("cqb_navi_tree_{}_{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("临时工作区应可创建");
        dir
    }

    /// 测试目标：目录列表遵循 `.gitignore`、保留其他隐藏文件并隐藏 `.git`/`.cqb`。
    /// Test goal: directory listing follows `.gitignore`, keeps other hidden files and hides
    /// `.git`/`.cqb`.
    ///
    /// - 手段：创建含 `.gitignore`、隐藏文件、`.git`、`.cqb`、子目录与忽略文件的临时目录，
    ///   调用 `list_dir_`；再在子目录上调用以检查父目录忽略规则。
    /// - 判定：列表不包含忽略文件、`.git` 与 `.cqb`；隐藏文件存在；目录排序在前。
    /// - Method: create a temporary tree with `.gitignore`, a hidden file, `.git`, `.cqb`, a
    ///   subdirectory and an ignored file, then list it and a subdirectory.
    /// - Verdict: ignored files, `.git` and `.cqb` are absent; the hidden file is present;
    ///   directories sort first.
    #[test]
    fn list_dir_respects_ignore_and_hides_repo_dirs_() {
        let workspace = temp_workspace_();
        fs::write(workspace.join(".gitignore"), "ignored.txt\n").expect("应写入 .gitignore");
        fs::write(workspace.join(".hidden"), "hidden").expect("应写入隐藏文件");
        fs::write(workspace.join("ignored.txt"), "ignored").expect("应写入忽略文件");
        fs::create_dir_all(workspace.join(".git")).expect("应创建 .git");
        fs::create_dir_all(workspace.join(".cqb")).expect("应创建 .cqb");
        fs::create_dir_all(workspace.join("sub")).expect("应创建子目录");
        fs::write(workspace.join("sub").join("ignored.txt"), "ignored")
            .expect("应写入子目录忽略文件");
        fs::write(workspace.join("sub").join("kept.rs"), "fn main() {}")
            .expect("应写入子目录保留文件");

        let entries = list_dir_(&workspace).expect("根目录应可列出");
        let names: Vec<&str> = entries.iter().map(|entry| entry.name_.as_str()).collect();
        assert!(names.contains(&".hidden"), "隐藏文件不应被隐藏");
        assert!(!names.contains(&"ignored.txt"));
        assert!(!names.contains(&".git"));
        assert!(!names.contains(&".cqb"));
        assert_eq!(
            entries.first().map(|entry| entry.name_.as_str()),
            Some("sub"),
            "目录应排在文件前"
        );

        let sub_entries = list_dir_(&workspace.join("sub")).expect("子目录应可列出");
        let sub_names: Vec<&str> = sub_entries
            .iter()
            .map(|entry| entry.name_.as_str())
            .collect();
        assert!(sub_names.contains(&"kept.rs"));
        assert!(!sub_names.contains(&"ignored.txt"));
        let _ = fs::remove_dir_all(&workspace);
    }
}
