//! 项目级扫描与增量索引。
//!
//! 文件系统访问全部经过 `compio` 的异步接口：目录枚举由调用方传入文件列表，
//! 本模块只负责文件 metadata 与内容读取；取消信号采用 `abs_cancel` 的令牌约定，
//! 公开入口返回可 `await` 也可 `may_cancel_with` 的 future 类型。

use alloc::vec::Vec as AllocVec;
use core::alloc::AllocatorClone;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use abs_cancel::{TrCancellationToken, ok_or::XtOkOr};
use abs_str::String as AbsString;
use bumplist_alloc::TrBumpListAlloc;
use gen_mcf2::gen_may_cancel_future;

use crate::{
    context::file_context_,
    error::ScanError,
    model::{FileFingerprint, FileOutline, FileUpdate, LabelHit, ScanDelta},
    parse::parse_source_,
    span::SourcePath,
};

/// 计算文件内容的哈希值。
fn hash_bytes_(bytes: &[u8]) -> u64 {
    use std::hash::{DefaultHasher, Hasher};

    let mut hasher = DefaultHasher::new();
    hasher.write(bytes);
    hasher.finish()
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

/// 把 compio IO 与取消信号竞速后的结果转换为本地结果。
///
/// 内层 `Ok` 是 IO 结果，外层 `Ok`/`Err` 来自 [`XtOkOr`] 的竞速：外层 `Err` 表示
/// 取消令牌先触发。
fn unwrap_io_<A: TrBumpListAlloc + AllocatorClone, T, E>(
    result: Result<io::Result<T>, E>,
    path: &Path,
    alloc: &A,
) -> Result<T, ScanError<A>> {
    match result {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(ScanError::io_(path, error, A::clone(alloc))),
        Err(_) => Err(ScanError::Cancelled),
    }
}

/// 项目扫描器：维护「源文件 → 代码轮廓」缓存，并支持增量刷新。
///
/// 扫描器不枚举目录：调用方通过 [`Scanner::scan_all_async`] 或
/// [`Scanner::refresh_async`] 传入要扫描的文件列表。所有文件元数据与内容读取都走
/// `compio::fs` 的异步接口。
///
/// 扫描入口约束 `A: TrBumpListAlloc + AllocatorClone`，可直接传入
/// `bumplist_alloc::BumpListAlloc`。所有结果都通过该 allocator 分配。
///
/// @ability analyze
/// @domain project
/// @layer semantic_layer
pub struct Scanner<A: TrBumpListAlloc + AllocatorClone> {
    root_: AbsString<A>,
    files_: BTreeMap<SourcePath<A>, FileOutline<A>, A>,
    alloc_: A,
}

/// 构造扫描器的 step 函数。
///
/// 会先校验 `root` 是已存在的目录；`root` 只用于把传入文件路径规范化为结果中的
/// 相对路径，实际扫描哪些文件由调用方决定。
#[gen_may_cancel_future(ScannerNew, pub, new(pub(crate)))]
async fn new_in_async_<'r, A, C>(
    root: &'r Path,
    alloc: A,
    cancel: C,
) -> Result<Scanner<A>, ScanError<A>>
where
    A: 'r + TrBumpListAlloc + AllocatorClone,
    C: TrCancellationToken,
{
    if cancel.is_cancelled() {
        return Err(ScanError::Cancelled);
    }
    let Some(root_str) = root.to_str() else {
        return Err(ScanError::non_utf8_path_(root, A::clone(&alloc)));
    };
    let metadata = compio::fs::metadata(root)
        .ok_or(cancel.child_token().cancellation())
        .await;
    let metadata = unwrap_io_(metadata, root, &alloc)?;
    if !metadata.is_dir() {
        return Err(ScanError::RootNotDirectory {
            path: AbsString::from_str_in(root_str, A::clone(&alloc)),
        });
    }
    Ok(Scanner {
        root_: AbsString::from_str_in(root_str, A::clone(&alloc)),
        files_: BTreeMap::new_in(A::clone(&alloc)),
        alloc_: alloc,
    })
}

/// 扫描文件列表的 step 函数；`force_reparse` 为真时即使内容未变也重新解析。
async fn rescan_async_<'f, A, C>(
    me: &'f mut Scanner<A>,
    files: &'f [PathBuf],
    force_reparse: bool,
    cancel: C,
) -> Result<ScanDelta<A>, ScanError<A>>
where
    A: 'f + TrBumpListAlloc + AllocatorClone,
    C: TrCancellationToken,
{
    if cancel.is_cancelled() {
        return Err(ScanError::Cancelled);
    }
    let alloc = A::clone(&me.alloc_);
    let root = me.root_.clone();
    let root_path = PathBuf::from(root.as_str());

    // 去重并按相对路径排序，保证 delta 的顺序稳定。
    // `PathBuf` 是 OS 路径边界，键 `SourcePath` 与值容器使用调用者 allocator。
    let mut targets: BTreeMap<SourcePath<A>, PathBuf, A> = BTreeMap::new_in(A::clone(&alloc));
    for file in files {
        let relative = relative_source_path_(&root, file, &alloc)?;
        let absolute = if file.is_absolute() {
            file.clone()
        } else {
            root_path.join(file)
        };
        targets.insert(relative, absolute);
    }

    let mut delta = ScanDelta {
        added: AllocVec::new_in(A::clone(&alloc)),
        modified: AllocVec::new_in(A::clone(&alloc)),
        removed: AllocVec::new_in(A::clone(&alloc)),
        unchanged: 0usize,
    };

    for (relative, absolute) in &targets {
        if cancel.is_cancelled() {
            return Err(ScanError::Cancelled);
        }
        let metadata = compio::fs::metadata(absolute)
            .ok_or(cancel.child_token().cancellation())
            .await;
        let metadata = unwrap_io_(metadata, absolute, &alloc)?;
        let size = metadata.len();
        let modified_nanos = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_nanos());
        let existed = me.files_.contains_key(relative);

        if !force_reparse
            && let Some(existing) = me.files_.get(relative)
            && modified_nanos.is_some()
            && existing.fingerprint.size == size
            && existing.fingerprint.modified_nanos == modified_nanos
        {
            delta.unchanged += 1;
            continue;
        }

        let bytes = compio::fs::read(absolute)
            .ok_or(cancel.child_token().cancellation())
            .await;
        let bytes = unwrap_io_(bytes, absolute, &alloc)?;
        let hash = hash_bytes_(&bytes);
        let fingerprint = FileFingerprint {
            size,
            modified_nanos,
            content_hash: hash,
        };
        let same_content = me
            .files_
            .get(relative)
            .map(|existing| {
                existing.fingerprint.content_hash == hash && existing.fingerprint.size == size
            })
            .unwrap_or(false);
        if same_content && !force_reparse {
            if let Some(existing) = me.files_.get_mut(relative) {
                existing.fingerprint = fingerprint;
            }
            delta.unchanged += 1;
            continue;
        }

        let source = std::str::from_utf8(&bytes).map_err(|error| ScanError::InvalidUtf8 {
            path: relative.clone(),
            error,
        })?;
        let context = file_context_(root.as_str(), relative.as_str(), &alloc);
        let outline = parse_source_(relative, source, fingerprint, &context, &alloc)?;
        me.files_.insert(relative.clone(), outline);
        if !existed {
            delta.added.push(relative.clone());
        } else if same_content {
            delta.unchanged += 1;
        } else {
            delta.modified.push(relative.clone());
        }
    }

    let mut stale = AllocVec::new_in(A::clone(&alloc));
    for key in me.files_.keys() {
        if !targets.contains_key(key) {
            stale.push(key.clone());
        }
    }
    for key in stale {
        me.files_.remove(&key);
        delta.removed.push(key);
    }
    Ok(delta)
}

/// 全量扫描文件列表的 step 函数。
#[gen_may_cancel_future(ScanAll, pub, new(pub(crate)))]
async fn scan_all_async_<'f, A, C>(
    me: &'f mut Scanner<A>,
    files: &'f [PathBuf],
    cancel: C,
) -> Result<ScanDelta<A>, ScanError<A>>
where
    A: 'f + TrBumpListAlloc + AllocatorClone,
    C: TrCancellationToken,
{
    rescan_async_(me, files, true, cancel).await
}

/// 增量刷新文件列表的 step 函数。
#[gen_may_cancel_future(Refresh, pub, new(pub(crate)))]
async fn refresh_async_<'f, A, C>(
    me: &'f mut Scanner<A>,
    files: &'f [PathBuf],
    cancel: C,
) -> Result<ScanDelta<A>, ScanError<A>>
where
    A: 'f + TrBumpListAlloc + AllocatorClone,
    C: TrCancellationToken,
{
    rescan_async_(me, files, false, cancel).await
}

impl<A: TrBumpListAlloc + AllocatorClone> Scanner<A> {
    /// 构造扫描器 future；`await` 后得到校验过扫描根的 [`Scanner`]。
    ///
    /// 需要取消时对返回的 future 调用 `may_cancel_with(token)`。`root` 必须是已存在的
    /// 目录；该检查通过 `compio::fs::metadata` 异步执行。
    pub fn new_in_async<'r>(root: &'r Path, alloc: A) -> ScannerNewAsync<'r, 'r, A>
    where
        A: 'r,
    {
        ScannerNewAsync::new(root, alloc)
    }

    /// 全量扫描调用方给出的文件列表，返回相对旧索引的变化。
    ///
    /// `files` 可以是相对 `root` 的路径，也可以是扫描根内的绝对路径；列表本身不会触发
    /// 目录枚举。首次扫描时所有文件都归入 `added`。需要取消时调用
    /// `may_cancel_with(token)`。
    pub fn scan_all_async<'f>(&'f mut self, files: &'f [PathBuf]) -> ScanAllAsync<'f, 'f, A>
    where
        A: 'f,
    {
        ScanAllAsync::new(self, files)
    }

    /// 增量刷新调用方给出的文件列表：只重新解析内容变化的文件。
    ///
    /// 未变化的文件复用旧轮廓；不在列表中的旧文件会被移出索引。需要取消时调用
    /// `may_cancel_with(token)`。
    pub fn refresh_async<'f>(&'f mut self, files: &'f [PathBuf]) -> RefreshAsync<'f, 'f, A>
    where
        A: 'f,
    {
        RefreshAsync::new(self, files)
    }

    /// 返回扫描根路径文本。
    pub fn root(&self) -> &str {
        self.root_.as_str()
    }

    /// 用内存中的新内容更新单个文件；`path` 必须是扫描根内的路径（相对或绝对）。
    ///
    /// 本方法不访问文件系统，因此保持同步。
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
        let context = file_context_(self.root_.as_str(), relative.as_str(), &alloc);
        let outline = parse_source_(&relative, source, fingerprint, &context, &alloc)?;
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
}

#[cfg(test)]
mod tests_ {
    use std::path::PathBuf;

    use abs_cancel::NonCancellableToken;
    use bumplist_alloc::{BumpListAlloc, PageSize};

    use super::*;
    use crate::error::ScanError;

    /// 测试目标：IO 竞速结果在成功、IO 错误与取消三种路径上映射为正确错误类型。
    /// Test goal: IO race results map to the correct error types on success, IO error and
    /// cancellation paths.
    ///
    /// - 手段：分别以 `Ok(Ok(7))`、`Ok(Err(io))` 与 `Err(())` 调用 `unwrap_io_`。
    /// - 判定：成功返回 7；IO 失败返回 `ScanError::Io`；竞速取消返回 `ScanError::Cancelled`。
    /// - Method: call `unwrap_io_` with `Ok(Ok(7))`, `Ok(Err(io))` and `Err(())`.
    /// - Verdict: success returns 7; IO failure returns `ScanError::Io`; race cancellation
    ///   returns `ScanError::Cancelled`.
    #[test]
    fn unwrap_io_maps_io_and_cancel_errors_() {
        let alloc = BumpListAlloc::new(PageSize::P64K).expect("P64K 应受支持");
        let ok = unwrap_io_(
            Ok::<io::Result<u32>, ()>(Ok(7u32)),
            Path::new("a.rs"),
            &alloc,
        );
        assert_eq!(ok.expect("应成功"), 7u32);
        let failed = unwrap_io_(
            Ok::<io::Result<u32>, ()>(Err(io::Error::new(io::ErrorKind::NotFound, "demo"))),
            Path::new("a.rs"),
            &alloc,
        );
        assert!(matches!(failed, Err(ScanError::Io { .. })));
        let cancelled = unwrap_io_(
            Err::<io::Result<u32>, ()>(()),
            Path::new("a.rs"),
            &alloc,
        );
        assert!(matches!(cancelled, Err(ScanError::Cancelled)));
    }

    /// 测试目标：直接调用 `rescan_async_` 能添加并在空文件列表下移除已扫描文件。
    /// Test goal: calling `rescan_async_` directly adds a scanned file and removes it when
    /// the file list becomes empty.
    ///
    /// - 手段：在临时目录写入 `lib.rs`，直接调用 `new_in_async_` 与 `rescan_async_`。
    /// - 判定：首次扫描 `added` 为 1；空列表刷新后 `removed` 为 1。
    /// - Method: write `lib.rs` in a temporary directory, then call `new_in_async_` and
    ///   `rescan_async_` directly.
    /// - Verdict: the first scan has one `added` entry; refreshing with an empty list has
    ///   one `removed` entry.
    #[compio::test]
    async fn rescan_async_adds_and_removes_files_() {
        let dir = std::env::temp_dir().join(format!(
            "cqb_rs_scan_project_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("测试目录应可创建");
        std::fs::write(dir.join("lib.rs"), "pub fn demo() {}\n")
            .expect("测试源码应可写入");
        let alloc = BumpListAlloc::new(PageSize::P64K).expect("P64K 应受支持");
        let mut scanner = new_in_async_(
            dir.as_path(),
            alloc.clone(),
            NonCancellableToken::new(),
        )
        .await
        .expect("扫描器应创建成功");
        let files = vec![dir.join("lib.rs")];
        let delta = rescan_async_(
            &mut scanner,
            &files,
            true,
            NonCancellableToken::new(),
        )
        .await
        .expect("扫描应成功");
        assert_eq!(delta.added.len(), 1usize);
        let empty: Vec<PathBuf> = Vec::new();
        let delta = rescan_async_(
            &mut scanner,
            &empty,
            false,
            NonCancellableToken::new(),
        )
        .await
        .expect("刷新应成功");
        assert_eq!(delta.removed.len(), 1usize);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
