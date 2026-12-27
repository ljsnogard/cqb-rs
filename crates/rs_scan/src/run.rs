//! rs_scan 初始化/增量扫描执行流程。

use alloc::vec::Vec as AllocVec;
use core::alloc::{Allocator, AllocatorClone};
use std::{
    collections::BTreeSet,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use abs_str::String as AbsString;
use compio::runtime::spawn_blocking;
use cqb_core::indexing::{
    CheckDiagnostic, CheckStatus, IndexRequest, ScanRange, Snapshot, SourceSpan, SymbolChange,
    VersionMeta, delta_from_snapshots, diff_relations, diff_symbols,
};
use cqb_rs_scan::{
    CheckRun, Scanner, git_changed_files_with, git_rev_parse_with, git_show_file_with,
    run_cargo_check, protocol::snapshot_of_outlines_ref,
};

use crate::{ScanAlloc, cli::Args, http, scope};

/// 文件内容映射条目：相对路径键与可选源码文本。
type ContentEntry_ = (AbsString<ScanAlloc>, Option<AbsString<ScanAlloc>>);

/// 把文件绝对路径转换为 Scanner 使用的相对路径键。
pub(crate) fn relative_key_<A: AllocatorClone>(
    root: &Path,
    file: &Path,
    alloc: &A,
) -> Result<AbsString<A>, String> {
    let relative = file
        .strip_prefix(root)
        .map_err(|_| format!("文件 {} 不在扫描根 {} 内", file.display(), root.display()))?;
    let mut key = AbsString::new_in(A::clone(alloc));
    for (index, component) in relative.components().enumerate() {
        let Some(text) = component.as_os_str().to_str() else {
            return Err(format!("路径不是有效 UTF-8：{}", file.display()));
        };
        if index > 0usize {
            key.push('/');
        }
        key.push_str(text);
    }
    if key.as_str().is_empty() {
        return Err(format!("文件路径为空：{}", file.display()));
    }
    Ok(key)
}

/// 在 compio 阻塞线程池上执行同步操作。
// 线程池边界：闭包返回值与错误文本跨线程传递，错误保留 std `String`；
// 文件系统路径仍使用 std `Path` / `PathBuf` 边界。
pub(crate) async fn run_blocking_<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    match spawn_blocking(work).await {
        Ok(result) => result,
        Err(error) => Err(error.to_string()),
    }
}

/// 当前 Unix 秒时间戳。
fn now_secs_() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// 构造版本元数据。
fn version_meta_<A: AllocatorClone>(
    root: &Path,
    git: Option<&cqb_rs_scan::GitInfo<A>>,
    commit: Option<&str>,
    parent: Option<&str>,
    workspace: bool,
    check: CheckStatus,
    alloc: &A,
) -> VersionMeta<A> {
    VersionMeta {
        repo: AbsString::from_str_in(&root.to_string_lossy(), A::clone(alloc)),
        branch: AbsString::from_str_in(
            git.map(|info| info.branch.as_str()).unwrap_or("unknown"),
            A::clone(alloc),
        ),
        commit: commit.map(|commit| AbsString::from_str_in(commit, A::clone(alloc))),
        parent: parent.map(|parent| AbsString::from_str_in(parent, A::clone(alloc))),
        created_at: now_secs_(),
        workspace,
        check,
    }
}

/// 判断符号位置是否与扫描范围相交。
fn span_in_range_<A: Allocator>(span: &SourceSpan<A>, range: ScanRange) -> bool {
    match range {
        ScanRange::Whole => true,
        ScanRange::Lines { start, end } => span.start.line <= end && start <= span.end.line,
        ScanRange::Bytes { start, end } => span.range.start < end && start < span.range.end,
    }
}

/// 按文件内扫描范围裁剪快照的符号与关系。
fn trim_snapshot_<A: Allocator + Clone>(
    snapshot: &mut Snapshot<A>,
    range: Option<ScanRange>,
    alloc: &A,
) {
    let Some(range) = range else {
        return;
    };
    let old_symbols = core::mem::replace(&mut snapshot.symbols, AllocVec::new_in(A::clone(alloc)));
    for symbol in old_symbols {
        let in_range = span_in_range_(&symbol.span, range)
            || symbol
                .tags
                .iter()
                .any(|tag| span_in_range_(&tag.span, range));
        if in_range {
            snapshot.symbols.push(symbol);
        }
    }
    let old_relations =
        core::mem::replace(&mut snapshot.relations, AllocVec::new_in(A::clone(alloc)));
    for relation in old_relations {
        let source_kept = snapshot
            .symbols
            .iter()
            .any(|symbol| symbol.id.eq_id(&relation.source));
        if source_kept || span_in_range_(&relation.span, range) {
            snapshot.relations.push(relation);
        }
    }
}

/// 判断两个符号路径列表是否相同。
fn path_eq_<A: Allocator>(left: &[AbsString<A>], right: &[AbsString<A>]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right.iter())
            .all(|(left, right)| left.as_str() == right.as_str())
}

/// 判断一次脏文件差分是否必须升级为全量重算。
fn requires_full_rebuild_<A: Allocator + Clone>(
    old: &Snapshot<A>,
    new: &Snapshot<A>,
    alloc: &A,
) -> bool {
    let symbol_changes = diff_symbols(&old.symbols, &new.symbols, alloc);
    let relation_changes = diff_relations(&old.relations, &new.relations, &symbol_changes, alloc);
    if !relation_changes.is_empty() {
        return true;
    }
    for change in &symbol_changes {
        match change {
            SymbolChange::Updated {
                old,
                new,
            } => {
                let structural = old.full_path.as_str() != new.full_path.as_str()
                    || old.signature.as_str() != new.signature.as_str()
                    || old.visibility.to_string() != new.visibility.to_string()
                    || old.crate_name.as_ref().map(|value| value.as_str())
                        != new.crate_name.as_ref().map(|value| value.as_str())
                    || !path_eq_(&old.module_path, &new.module_path)
                    || old.id.kind != new.id.kind;
                if structural {
                    return true;
                }
            }
            _ => return true,
        }
    }
    false
}

/// 读取当前工作区中若干相对路径的文件内容；不存在的文件返回 `None`。
async fn read_current_contents_(
    root: &Path,
    keys: &[AbsString<ScanAlloc>],
    alloc: &ScanAlloc,
) -> Result<AllocVec<ContentEntry_, ScanAlloc>, String> {
    let mut out = AllocVec::new_in(alloc.clone());
    for key in keys {
        let path = root.join(key.as_str());
        match compio::fs::read(&path).await {
            Ok(bytes) => {
                let text = core::str::from_utf8(&bytes)
                    .map_err(|error| format!("源文件 {} 不是有效 UTF-8：{error}", key.as_str()))?;
                out.push((
                    key.clone(),
                    Some(AbsString::from_str_in(text, alloc.clone())),
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                out.push((key.clone(), None));
            }
            Err(error) => {
                return Err(format!("读取 {} 失败：{error}", key.as_str()));
            }
        }
    }
    Ok(out)
}

/// 同步读取基线版本中的文件内容。
fn read_base_contents_(
    root: &Path,
    revision: &str,
    keys: &[AbsString<ScanAlloc>],
    alloc: &ScanAlloc,
) -> Result<AllocVec<ContentEntry_, ScanAlloc>, String> {
    let mut out = AllocVec::new_in(alloc.clone());
    for key in keys {
        let content = git_show_file_with(root, revision, key.as_str(), alloc.clone())?;
        out.push((key.clone(), content));
    }
    Ok(out)
}

/// 用内存中的文件内容构造扫描器。
async fn scanner_with_contents_(
    root: &Path,
    contents: &[ContentEntry_],
    alloc: ScanAlloc,
) -> Result<Scanner<ScanAlloc>, String> {
    let mut scanner = Scanner::new_in_async(root, alloc)
        .await
        .map_err(|error| error.to_string())?;
    for (key, content) in contents {
        if let Some(source) = content {
            scanner
                .set_file(Path::new(key.as_str()), source.as_str())
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(scanner)
}

/// 从扫描器构建快照。
fn snapshot_from_scanner_(
    scanner: &Scanner<ScanAlloc>,
    meta: VersionMeta<ScanAlloc>,
    diagnostics: AllocVec<CheckDiagnostic<ScanAlloc>, ScanAlloc>,
    alloc: &ScanAlloc,
) -> Snapshot<ScanAlloc> {
    snapshot_of_outlines_ref(scanner.outlines(), meta, diagnostics, alloc)
}

/// 执行 cargo check（可跳过）。
async fn run_check_(args: &Args, alloc: &ScanAlloc) -> Result<CheckRun<ScanAlloc>, String> {
    if args.no_check_ {
        return Ok(CheckRun {
            status: CheckStatus::Skipped,
            diagnostics: AllocVec::new_in(alloc.clone()),
        });
    }
    let root = args.root_.clone();
    let check_alloc = alloc.clone();
    run_blocking_(move || run_cargo_check(&root, &check_alloc)).await
}

/// 初始化扫描：全量解析并提交完整快照。
pub(crate) async fn run_init_(
    args: &Args,
    alloc: &ScanAlloc,
    resolved: &scope::ResolvedScope_,
    git: Option<&cqb_rs_scan::GitInfo<ScanAlloc>>,
) -> Result<(), String> {
    let check = run_check_(args, alloc).await?;
    let mut scanner = Scanner::new_in_async(&args.root_, alloc.clone())
        .await
        .map_err(|error| error.to_string())?;
    scanner
        .scan_all_async(&resolved.files_)
        .await
        .map_err(|error| error.to_string())?;
    let meta = version_meta_(
        &args.root_,
        git,
        git.and_then(|info| info.commit.as_deref()),
        git.and_then(|info| info.parent.as_deref()),
        git.map(|info| info.dirty).unwrap_or(true),
        check.status,
        alloc,
    );
    let mut snapshot = snapshot_from_scanner_(&scanner, meta, check.diagnostics, alloc);
    trim_snapshot_(&mut snapshot, resolved.range_, alloc);
    let request = IndexRequest::Snapshot(snapshot);
    let response = http::send_index_request_(&args.socket_, &request, alloc).await?;
    eprintln!(
        "rs_scan: 已提交快照版本 {}（{} 个符号，{} 个关系）",
        response.version.id, response.symbols, response.relations
    );
    Ok(())
}

/// 增量扫描：局部差分，必要时升级为全量重算。
pub(crate) async fn run_incremental_(
    args: &Args,
    alloc: &ScanAlloc,
    resolved: &scope::ResolvedScope_,
    git: &cqb_rs_scan::GitInfo<ScanAlloc>,
    target_keys: &BTreeSet<AbsString<ScanAlloc>, ScanAlloc>,
) -> Result<(), String> {
    let base_ref = args.base_.as_deref().unwrap_or("HEAD");
    let base_commit = {
        let root = args.root_.clone();
        let base_ref_owned = base_ref.to_string();
        let parse_alloc = alloc.clone();
        run_blocking_(move || git_rev_parse_with(&root, &base_ref_owned, parse_alloc)).await?
    };
    let root = args.root_.clone();
    let base_ref_owned = base_ref.to_string();
    let dirty_alloc = alloc.clone();
    let dirty_paths = run_blocking_(move || {
        git_changed_files_with(&root, Some(&base_ref_owned), dirty_alloc)
    })
    .await?;
    let mut relevant_dirty = AllocVec::new_in(alloc.clone());
    for key in dirty_paths {
        if key.as_str().ends_with(".rs")
            && (target_keys.contains(key.as_str())
                || scope::key_in_roots_(&args.root_, key.as_str(), &resolved.roots_))
        {
            relevant_dirty.push(key);
        }
    }

    let check = run_check_(args, alloc).await?;
    let base_meta = version_meta_(
        &args.root_,
        Some(git),
        Some(base_commit.as_str()),
        None,
        true,
        CheckStatus::Skipped,
        alloc,
    );
    let head_meta = version_meta_(
        &args.root_,
        Some(git),
        git.commit.as_deref(),
        git.parent.as_deref(),
        git.dirty,
        check.status,
        alloc,
    );

    let old_base = {
        let root = args.root_.clone();
        let revision = base_commit.clone();
        let keys = relevant_dirty.clone();
        let read_alloc = alloc.clone();
        run_blocking_(move || read_base_contents_(&root, &revision, &keys, &read_alloc)).await?
    };
    let new_current = read_current_contents_(&args.root_, &relevant_dirty, alloc).await?;
    let old_scanner = scanner_with_contents_(&args.root_, &old_base, alloc.clone()).await?;
    let new_scanner = scanner_with_contents_(&args.root_, &new_current, alloc.clone()).await?;
    let mut old_fragment = snapshot_from_scanner_(
        &old_scanner,
        base_meta.clone(),
        AllocVec::new_in(alloc.clone()),
        alloc,
    );
    let mut new_fragment = snapshot_from_scanner_(
        &new_scanner,
        head_meta.clone(),
        AllocVec::new_in(alloc.clone()),
        alloc,
    );
    trim_snapshot_(&mut old_fragment, resolved.range_, alloc);
    trim_snapshot_(&mut new_fragment, resolved.range_, alloc);

    let delta = if requires_full_rebuild_(&old_fragment, &new_fragment, alloc) {
        // 跨文件关系或符号结构变化：解析范围内的全部当前文件与基线文件。
        let mut new_scanner = Scanner::new_in_async(&args.root_, alloc.clone())
            .await
            .map_err(|error| error.to_string())?;
        new_scanner
            .scan_all_async(&resolved.files_)
            .await
            .map_err(|error| error.to_string())?;
        let mut old_keys_set = BTreeSet::new_in(alloc.clone());
        for key in target_keys {
            old_keys_set.insert(key.clone());
        }
        for key in &relevant_dirty {
            old_keys_set.insert(key.clone());
        }
        let mut old_keys = AllocVec::new_in(alloc.clone());
        for key in old_keys_set {
            old_keys.push(key);
        }
        let old_base = {
            let root = args.root_.clone();
            let revision = base_commit.clone();
            let keys = old_keys;
            let read_alloc = alloc.clone();
            run_blocking_(move || read_base_contents_(&root, &revision, &keys, &read_alloc)).await?
        };
        let old_scanner =
            scanner_with_contents_(&args.root_, &old_base, alloc.clone()).await?;
        let mut old_snapshot = snapshot_from_scanner_(
            &old_scanner,
            base_meta,
            AllocVec::new_in(alloc.clone()),
            alloc,
        );
        let mut new_snapshot = snapshot_from_scanner_(
            &new_scanner,
            head_meta,
            check.diagnostics,
            alloc,
        );
        trim_snapshot_(&mut old_snapshot, resolved.range_, alloc);
        trim_snapshot_(&mut new_snapshot, resolved.range_, alloc);
        delta_from_snapshots(&old_snapshot, &new_snapshot, alloc)
    } else {
        new_fragment.diagnostics = check.diagnostics;
        delta_from_snapshots(&old_fragment, &new_fragment, alloc)
    };
    let request = IndexRequest::Delta(delta);
    let response = http::send_index_request_(&args.socket_, &request, alloc).await?;
    eprintln!(
        "rs_scan: 已提交增量版本 {}（{} 个变化）",
        response.version.id, response.applied
    );
    Ok(())
}


#[cfg(test)]
mod tests_ {
    use std::{
        alloc::Global,
        path::PathBuf,
    };

    use abs_str::String as AbsString;
    use bumplist_alloc::{BumpListAlloc, PageSize};
    use cqb_core::indexing::{
        CheckStatus, ScanRange, SourcePos, SourceSpan, TextRange,
    };

    use super::*;

    /// 创建测试用临时目录。
    fn temp_dir_(name_: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cqb_rs_scan_run_{}_{}",
            std::process::id(),
            name_
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("测试目录应可创建");
        dir
    }

    /// 测试目标：相对路径转换与路径列表比较按预期工作。
    /// Test goal: relative-key conversion and path-list comparison behave as expected.
    ///
    /// - 手段：调用 `relative_key_` 处理根目录内/外路径，调用 `path_eq_` 比较相同与不同的
    ///   字符串路径。
    /// - 判定：根内路径返回以 `/` 分隔的相对键；根外路径报错；路径比较仅在完全相等时为真。
    /// - Method: call `relative_key_` with paths inside and outside the root, and `path_eq_`
    ///   with equal and different string paths.
    /// - Verdict: an inside path yields a slash-separated relative key; an outside path
    ///   errors; path comparison is true only when fully equal.
    #[test]
    fn relative_key_and_path_eq_() {
        let key = relative_key_(Path::new("/repo"), Path::new("/repo/src/lib.rs"), &Global)
            .expect("根内路径应可转换");
        assert_eq!(key.as_str(), "src/lib.rs");
        assert!(relative_key_(Path::new("/repo"), Path::new("/other/lib.rs"), &Global).is_err());
        let left = [AbsString::from_str_in("a", Global)];
        let same = [AbsString::from_str_in("a", Global)];
        let other = [AbsString::from_str_in("b", Global)];
        assert!(path_eq_(&left, &same));
        assert!(!path_eq_(&left, &other));
        assert!(now_secs_() > 0);
    }

    /// 测试目标：压缩线程池调用、源码读取与扫描器快照辅助在临时目录上工作。
    /// Test goal: blocking-pool delegation, source reading and scanner snapshot helpers work
    /// in a temporary directory.
    ///
    /// - 手段：在 compio 运行时中调用 `run_blocking_`，写入临时源码文件并调用
    ///   `read_current_contents_`、`scanner_with_contents_`、`snapshot_from_scanner_` 与
    ///   `trim_snapshot_`，再检查快照与重建判定。
    /// - 判定：阻塞调用返回传入值；读取返回源码；快照包含符号；按第 1 行裁剪后仍可判定
    ///   不触发全量重建。
    /// - Method: inside the compio runtime call `run_blocking_`, write a temporary source
    ///   file and call `read_current_contents_`, `scanner_with_contents_`,
    ///   `snapshot_from_scanner_` and `trim_snapshot_`, then inspect the snapshot and rebuild
    ///   decision.
    /// - Verdict: the blocking call returns its value; reading returns the source; the
    ///   snapshot contains symbols; trimming to line 1 still reports no full rebuild.
    #[compio::test]
    async fn scanner_helpers_build_and_trim_snapshot_() {
        let root = temp_dir_("scanner");
        let source = "pub struct Alpha {\n    pub value: u32,\n}\n\npub fn make() -> Alpha {\n    Alpha { value: 1 }\n}\n";
        std::fs::write(root.join("lib.rs"), source).expect("测试源码应可写入");
        let value = run_blocking_(|| Ok::<u32, String>(42u32))
            .await
            .expect("阻塞调用应成功");
        assert_eq!(value, 42u32);
        let alloc: ScanAlloc =
            BumpListAlloc::with_big_page(Global, PageSize::P64K).expect("P64K 应受支持");
        let keys = [AbsString::from_str_in("lib.rs", alloc.clone())];
        let contents = read_current_contents_(&root, &keys, &alloc)
            .await
            .expect("当前源码应可读取");
        assert_eq!(contents.len(), 1usize);
        assert_eq!(contents[0].1.as_deref(), Some(source));
        let scanner = scanner_with_contents_(
            &root,
            &[(
                AbsString::from_str_in("lib.rs", alloc.clone()),
                Some(AbsString::from_str_in(source, alloc.clone())),
            )],
            alloc.clone(),
        )
        .await
        .expect("扫描器应可创建");
        let meta = version_meta_(
            &root,
            None,
            None,
            None,
            false,
            CheckStatus::Skipped,
            &alloc,
        );
        assert_eq!(meta.repo.as_str(), root.to_string_lossy());
        let mut snapshot =
            snapshot_from_scanner_(&scanner, meta, AllocVec::new_in(alloc.clone()), &alloc);
        assert!(!snapshot.symbols.is_empty());
        let rebuild = requires_full_rebuild_(&snapshot, &snapshot.clone(), &alloc);
        assert!(!rebuild, "相同快照不应要求全量重建");
        trim_snapshot_(&mut snapshot, Some(ScanRange::Lines { start: 1, end: 1 }), &alloc);
        let span = SourceSpan::<Global> {
            file: AbsString::from_str_in("lib.rs", Global),
            range: TextRange { start: 0, end: 1 },
            start: SourcePos { line: 1, column: 1 },
            end: SourcePos { line: 1, column: 2 },
        };
        assert!(span_in_range_(&span, ScanRange::Lines { start: 1, end: 1 }));
        assert!(!span_in_range_(&span, ScanRange::Lines { start: 2, end: 3 }));
        let _ = std::fs::remove_dir_all(root);
    }
}
