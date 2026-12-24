//! 项目级扫描与增量索引。

use core::alloc::AllocatorClone;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use abs_str::String as AbsString;
use bumplist_alloc::TrBumpListAlloc;

use crate::{
    error::ScanError,
    model::{FileFingerprint, FileOutline, FileUpdate, LabelHit, ScanDelta},
    rust::parse_source_,
    span::SourcePath,
};

/// 项目扫描器：维护「源文件 → 代码轮廓」缓存，并支持增量刷新。
///
/// 扫描入口约束 `A: TrBumpListAlloc + AllocatorClone`，可直接传入
/// `bumplist_alloc::BumpListAlloc`。所有结果都通过该 allocator 分配。
pub struct Scanner<A: TrBumpListAlloc + AllocatorClone> {
    root_: AbsString<A>,
    files_: BTreeMap<SourcePath<A>, FileOutline<A>, A>,
    alloc_: A,
}

/// 计算文件内容的哈希值。
fn hash_bytes_(bytes: &[u8]) -> u64 {
    use std::hash::{DefaultHasher, Hasher};

    let mut hasher = DefaultHasher::new();
    hasher.write(bytes);
    hasher.finish()
}

/// 递归收集目录下的所有 `.rs` 文件，跳过 `target` 与 `.git`。
fn walk_rs_files_<A: TrBumpListAlloc + AllocatorClone>(
    dir: &Path,
    out: &mut std::vec::Vec<PathBuf>,
    alloc: &A,
) -> Result<(), ScanError<A>> {
    let entries =
        std::fs::read_dir(dir).map_err(|error| ScanError::io_(dir, error, A::clone(alloc)))?;
    for entry in entries {
        let entry = entry.map_err(|error| ScanError::io_(dir, error, A::clone(alloc)))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|error| ScanError::io_(&path, error, A::clone(alloc)))?;
        if file_type.is_dir() {
            let name = entry.file_name();
            if name == "target" || name == ".git" {
                continue;
            }
            walk_rs_files_(&path, out, alloc)?;
        } else if file_type.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("rs")
        {
            out.push(path);
        }
    }
    Ok(())
}

/// 把文件系统路径转换为相对扫描根、以 `/` 分隔的 UTF-8 路径。
fn relative_source_path_<A: TrBumpListAlloc + AllocatorClone>(
    root: &str,
    path: &Path,
    alloc: &A,
) -> Result<SourcePath<A>, ScanError<A>> {
    let relative = if path.is_absolute() {
        path.strip_prefix(Path::new(root))
            .map_err(|_| ScanError::PathOutsideRoot {
                path: AbsString::from_str_in(&path.to_string_lossy(), A::clone(alloc)),
            })?
    } else {
        path
    };
    let mut normalized = AbsString::new_in(A::clone(alloc));
    for (index, component) in relative.components().enumerate() {
        let Some(text) = component.as_os_str().to_str() else {
            return Err(ScanError::non_utf8_path_(relative, A::clone(alloc)));
        };
        if index > 0usize {
            normalized.push('/');
        }
        normalized.push_str(text);
    }
    if normalized.as_str().is_empty() {
        return Err(ScanError::PathOutsideRoot {
            path: AbsString::from_str_in(&path.to_string_lossy(), A::clone(alloc)),
        });
    }
    Ok(SourcePath::from_str_in(
        normalized.as_str(),
        A::clone(alloc),
    ))
}

/// 收集扫描根下的所有 Rust 源文件（相对路径）。
fn discover_rs_files_<A: TrBumpListAlloc + AllocatorClone>(
    root: &Path,
    root_str: &str,
    alloc: &A,
) -> Result<alloc::vec::Vec<SourcePath<A>, A>, ScanError<A>> {
    let mut found = std::vec::Vec::new();
    walk_rs_files_(root, &mut found, alloc)?;
    let mut result = alloc::vec::Vec::new_in(A::clone(alloc));
    for path in found {
        result.push(relative_source_path_(root_str, &path, alloc)?);
    }
    Ok(result)
}

impl<A: TrBumpListAlloc + AllocatorClone> Scanner<A> {
    /// 创建一个扫描器；`root` 必须是已存在的目录。
    ///
    /// `alloc` 用于分配所有结果与索引结构。
    pub fn new_in(root: &Path, alloc: A) -> Result<Self, ScanError<A>> {
        let Some(root_str) = root.to_str() else {
            return Err(ScanError::non_utf8_path_(root, A::clone(&alloc)));
        };
        let metadata = std::fs::metadata(root)
            .map_err(|error| ScanError::io_(root, error, A::clone(&alloc)))?;
        if !metadata.is_dir() {
            return Err(ScanError::RootNotDirectory {
                path: AbsString::from_str_in(root_str, A::clone(&alloc)),
            });
        }
        Ok(Self {
            root_: AbsString::from_str_in(root_str, A::clone(&alloc)),
            files_: BTreeMap::new_in(A::clone(&alloc)),
            alloc_: alloc,
        })
    }

    /// 返回扫描根路径文本。
    pub fn root(&self) -> &str {
        self.root_.as_str()
    }

    /// 全量扫描：重新解析所有发现的 Rust 文件，并返回相对旧索引的变化。
    ///
    /// 首次扫描时所有文件都归入 `added`。
    pub fn scan_all(&mut self) -> Result<ScanDelta<A>, ScanError<A>> {
        self.rescan_(true)
    }

    /// 增量刷新：只重新解析内容发生变化的文件，未变文件复用旧轮廓。
    pub fn refresh(&mut self) -> Result<ScanDelta<A>, ScanError<A>> {
        self.rescan_(false)
    }

    /// 用内存中的新内容更新单个文件；`path` 必须是扫描根内的路径（相对或绝对）。
    pub fn set_file(&mut self, path: &Path, source: &str) -> Result<FileUpdate, ScanError<A>> {
        let alloc = A::clone(&self.alloc_);
        let relative = relative_source_path_(&self.root_, path, &alloc)?;
        let size = u64::try_from(source.len()).unwrap_or(u64::MAX);
        let hash = hash_bytes_(source.as_bytes());
        let existed = self.files_.contains_key(&relative);
        let same = self
            .files_
            .get(&relative)
            .map(|outline| {
                outline.fingerprint.content_hash == hash && outline.fingerprint.size == size
            })
            .unwrap_or(false);
        if same {
            if let Some(outline) = self.files_.get_mut(&relative) {
                outline.fingerprint.modified_nanos = None;
                outline.fingerprint.size = size;
                outline.fingerprint.content_hash = hash;
            }
            return Ok(FileUpdate::Unchanged);
        }
        let fingerprint = FileFingerprint {
            size,
            modified_nanos: None,
            content_hash: hash,
        };
        let outline = parse_source_(&relative, source, fingerprint, &alloc)?;
        self.files_.insert(relative, outline);
        Ok(if existed {
            FileUpdate::Modified
        } else {
            FileUpdate::Added
        })
    }

    /// 遍历当前索引中的文件轮廓。
    pub fn outlines(&self) -> impl Iterator<Item = &FileOutline<A>> {
        self.files_.values()
    }

    /// 遍历当前索引中的全部标签命中。
    pub fn hits(&self) -> impl Iterator<Item = &LabelHit<A>> {
        self.files_.values().flat_map(|outline| outline.hits.iter())
    }

    /// 重新扫描项目文件；`force_reparse` 为真时即使内容未变也重新解析。
    fn rescan_(&mut self, force_reparse: bool) -> Result<ScanDelta<A>, ScanError<A>> {
        let alloc = A::clone(&self.alloc_);
        let root = self.root_.clone();
        let root_path = PathBuf::from(root.as_str());
        let discovered = discover_rs_files_(&root_path, root.as_str(), &alloc)?;
        let mut delta = ScanDelta {
            added: alloc::vec::Vec::new_in(A::clone(&alloc)),
            modified: alloc::vec::Vec::new_in(A::clone(&alloc)),
            removed: alloc::vec::Vec::new_in(A::clone(&alloc)),
            unchanged: 0usize,
        };

        for relative in &discovered {
            let absolute = root_path.join(relative.as_str());
            let metadata = std::fs::metadata(&absolute)
                .map_err(|error| ScanError::io_(&absolute, error, A::clone(&alloc)))?;
            let size = metadata.len();
            let modified_nanos = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_nanos());
            let existed = self.files_.contains_key(relative);

            if !force_reparse
                && let Some(existing) = self.files_.get(relative)
                && modified_nanos.is_some()
                && existing.fingerprint.size == size
                && existing.fingerprint.modified_nanos == modified_nanos
            {
                delta.unchanged += 1;
                continue;
            }

            let bytes = std::fs::read(&absolute)
                .map_err(|error| ScanError::io_(&absolute, error, A::clone(&alloc)))?;
            let hash = hash_bytes_(&bytes);
            let fingerprint = FileFingerprint {
                size,
                modified_nanos,
                content_hash: hash,
            };
            let same_content = self
                .files_
                .get(relative)
                .map(|existing| {
                    existing.fingerprint.content_hash == hash && existing.fingerprint.size == size
                })
                .unwrap_or(false);
            if same_content && !force_reparse {
                if let Some(existing) = self.files_.get_mut(relative) {
                    existing.fingerprint = fingerprint;
                }
                delta.unchanged += 1;
                continue;
            }

            let source = std::str::from_utf8(&bytes).map_err(|error| ScanError::InvalidUtf8 {
                path: relative.clone(),
                error,
            })?;
            let outline = parse_source_(relative, source, fingerprint, &alloc)?;
            self.files_.insert(relative.clone(), outline);
            if !existed {
                delta.added.push(relative.clone());
            } else if same_content {
                delta.unchanged += 1;
            } else {
                delta.modified.push(relative.clone());
            }
        }

        let mut stale = alloc::vec::Vec::new_in(A::clone(&alloc));
        for key in self.files_.keys() {
            if !discovered.contains(key) {
                stale.push(key.clone());
            }
        }
        for key in stale {
            self.files_.remove(&key);
            delta.removed.push(key);
        }
        Ok(delta)
    }
}
