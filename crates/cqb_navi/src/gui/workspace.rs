//! 工作区路径、索引标志与访问历史。

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

/// 把用户给出的路径规范化为工作区根目录。
///
/// 传入 `.cqb` 目录本身时返回其父目录；其余情况返回规范化后的目录。
pub(super) fn normalize_workspace_path_(path: &Path) -> Result<PathBuf, String> {
    let canonical = fs::canonicalize(path)
        .map_err(|error| format!("无法打开工作区 {}：{error}", path.display()))?;
    let metadata = fs::metadata(&canonical)
        .map_err(|error| format!("无法读取工作区 {}：{error}", canonical.display()))?;
    if !metadata.is_dir() {
        return Err(format!("工作区不是目录：{}", canonical.display()));
    }
    if canonical
        .file_name()
        .is_some_and(|name| name == std::ffi::OsStr::new(".cqb"))
    {
        return canonical
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("无法确定 {} 的父目录", canonical.display()));
    }
    Ok(canonical)
}

/// 工作区是否已有 `.cqb` 索引目录。
pub(super) fn has_index_(root: &Path) -> bool {
    root.join(".cqb").is_dir()
}

/// 工作区根目录是否有 `Cargo.toml`。
pub(super) fn has_cargo_(root: &Path) -> bool {
    root.join("Cargo.toml").is_file()
}

/// 工作区显示名称。
pub(super) fn workspace_name_(root: &Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| root.display().to_string())
}

/// 一条工作区访问记录。
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct WorkspaceEntry_ {
    /// 规范化后的工作区根目录。
    #[serde(rename = "path")]
    pub(super) path_: PathBuf,
    /// 最近一次打开的 Unix 秒时间戳。
    #[serde(rename = "opened_at")]
    pub(super) opened_at_: u64,
}

/// 历史文件的磁盘结构。
#[derive(Debug, Default, Deserialize, Serialize)]
struct HistoryFile_ {
    /// 最近访问在前的工作区列表。
    #[serde(default, rename = "workspaces")]
    workspaces_: Vec<WorkspaceEntry_>,
}

/// 工作区访问历史，负责内存中的 MRU 列表与 JSON 持久化。
#[derive(Debug, Clone, Default)]
pub(super) struct WorkspaceHistory_ {
    /// 历史文件路径；`None` 时只在内存中维护。
    path_: Option<PathBuf>,
    /// 最近访问在前的工作区列表。
    entries_: Vec<WorkspaceEntry_>,
}

impl WorkspaceHistory_ {
    /// 创建空历史；`path` 是后续保存的位置。
    pub(super) fn empty_(path: Option<PathBuf>) -> Self {
        Self {
            path_: path,
            entries_: Vec::new(),
        }
    }

    /// 从 `path` 读取历史；文件不存在时返回空历史。
    pub(super) fn load_(path: Option<PathBuf>) -> Result<Self, String> {
        let Some(path) = path else {
            return Ok(Self::default());
        };
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    entries_: Vec::new(),
                    path_: Some(path),
                });
            }
            Err(error) => {
                return Err(format!("无法读取工作区历史 {}：{error}", path.display()));
            }
        };
        let file: HistoryFile_ = serde_json::from_slice(&bytes)
            .map_err(|error| format!("无法解析工作区历史 {}：{error}", path.display()))?;
        let mut seen = HashSet::new();
        let entries_ = file
            .workspaces_
            .into_iter()
            .filter(|entry| seen.insert(entry.path_.clone()))
            .collect();
        Ok(Self {
            entries_,
            path_: Some(path),
        })
    }

    /// 最近访问在前的工作区记录。
    pub(super) fn entries_(&self) -> &[WorkspaceEntry_] {
        &self.entries_
    }

    /// 记录一次工作区访问，并把该记录移到最前。
    pub(super) fn record_(&mut self, root: &Path) -> bool {
        let root = root.to_path_buf();
        self.entries_.retain(|entry| entry.path_ != root);
        self.entries_.insert(
            0usize,
            WorkspaceEntry_ {
                path_: root,
                opened_at_: now_secs_(),
            },
        );
        true
    }

    /// 移除一个工作区记录。
    pub(super) fn remove_(&mut self, root: &Path) -> bool {
        let before = self.entries_.len();
        self.entries_.retain(|entry| entry.path_ != root);
        self.entries_.len() != before
    }

    /// 清空全部工作区记录。
    pub(super) fn clear_(&mut self) {
        self.entries_.clear();
    }

    /// 最近一条仍存在的工作区。
    pub(super) fn last_valid_(&self) -> Option<PathBuf> {
        self.entries_
            .iter()
            .map(|entry| entry.path_.clone())
            .find(|path| path.is_dir())
    }

    /// 把当前历史写回磁盘。
    pub(super) fn save_(&self) -> Result<(), String> {
        let Some(path) = &self.path_ else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("无法创建工作区历史目录 {}：{error}", parent.display()))?;
        }
        let file = HistoryFile_ {
            workspaces_: self.entries_.clone(),
        };
        let json = serde_json::to_vec_pretty(&file)
            .map_err(|error| format!("无法序列化工作区历史：{error}"))?;
        let tmp = path.with_file_name(format!(
            "{}.{}.tmp",
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "workspaces.json".to_owned()),
            std::process::id()
        ));
        fs::write(&tmp, json)
            .map_err(|error| format!("无法写入工作区历史 {}：{error}", tmp.display()))?;
        fs::rename(&tmp, path)
            .map_err(|error| format!("无法替换工作区历史 {}：{error}", path.display()))
    }
}

/// 当前 Unix 秒时间戳。
fn now_secs_() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests_ {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static NEXT_TEMP_: AtomicU64 = AtomicU64::new(0u64);

    /// 创建本次测试独占的临时目录。
    fn temp_dir_(name: &str) -> PathBuf {
        let id = NEXT_TEMP_.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("cqb_navi_{name}_{}_{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("临时目录应可创建");
        dir
    }

    /// 测试目标：工作区路径能规范化父子入口，并拒绝文件路径。
    /// Test goal: workspace paths normalize both the parent and `.cqb` entry points and
    /// reject file paths.
    ///
    /// - 手段：创建含 `.cqb` 子目录的临时工作区、一个普通文件，分别调用规范化函数。
    /// - 判定：父目录与 `.cqb` 都得到同一个规范化父目录；文件路径返回错误。
    /// - Method: create a temporary workspace with a `.cqb` directory and a regular file,
    ///   then call the normalizer for each.
    /// - Verdict: the parent and `.cqb` both yield the same canonical parent; the file
    ///   path returns an error.
    #[test]
    fn normalize_workspace_accepts_cqb_and_parent_() {
        let workspace = temp_dir_("normalize");
        let cqb = workspace.join(".cqb");
        fs::create_dir_all(&cqb).expect("应创建 .cqb 目录");
        let file = workspace.join("file.txt");
        fs::write(&file, "x").expect("应写入临时文件");

        assert_eq!(
            normalize_workspace_path_(&workspace).expect("父目录应可规范化"),
            fs::canonicalize(&workspace).expect("工作区应可规范化")
        );
        assert_eq!(
            normalize_workspace_path_(&cqb).expect("`.cqb` 应可规范化"),
            fs::canonicalize(&workspace).expect("工作区应可规范化")
        );
        assert!(normalize_workspace_path_(&file).is_err());
        let _ = fs::remove_dir_all(&workspace);
    }

    /// 测试目标：历史记录按最近访问排序、去重，并能持久化、移除和清空。
    /// Test goal: history is ordered by recency, de-duplicated, and can persist, remove and
    /// clear entries.
    ///
    /// - 手段：创建两个临时工作区和历史文件，依次记录、保存、重新加载并修改。
    /// - 判定：记录后顺序为后访问者在前；重新加载后顺序保持；移除与清空生效。
    /// - Method: create two temporary workspaces and a history file, record, save, reload and
    ///   modify them in turn.
    /// - Verdict: the most recently opened workspace comes first; reload preserves order;
    ///   removal and clearing take effect.
    #[test]
    fn history_records_persists_and_clears_() {
        let workspace_a = temp_dir_("history_a");
        let workspace_b = temp_dir_("history_b");
        let history_path = temp_dir_("history_file").join("workspaces.json");
        let mut history =
            WorkspaceHistory_::load_(Some(history_path.clone())).expect("缺失文件应视为空历史");
        assert!(history.entries_().is_empty());
        history.record_(&workspace_a);
        history.record_(&workspace_b);
        history.record_(&workspace_a);
        assert_eq!(history.entries_().len(), 2usize);
        assert_eq!(history.entries_()[0].path_, workspace_a);
        assert_eq!(history.entries_()[1].path_, workspace_b);
        history.save_().expect("历史应可保存");

        let mut loaded =
            WorkspaceHistory_::load_(Some(history_path.clone())).expect("历史应可加载");
        assert_eq!(loaded.entries_(), history.entries_());
        assert!(loaded.remove_(&workspace_a));
        assert_eq!(loaded.entries_().len(), 1usize);
        loaded.clear_();
        assert!(loaded.entries_().is_empty());
        let _ = fs::remove_dir_all(&workspace_a);
        let _ = fs::remove_dir_all(&workspace_b);
        if let Some(parent) = history_path.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }
}
