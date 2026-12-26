//! rs_scan 初始化/增量扫描执行流程。

use alloc::vec::Vec as AllocVec;
use core::alloc::Allocator;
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
    CheckRun, Scanner, git_changed_files, git_rev_parse, git_show_file, run_cargo_check,
    protocol::snapshot_of_outlines_ref,
};

use crate::{ScanAlloc, cli::Args, http, scope};

/// 把文件绝对路径转换为 Scanner 使用的相对路径键。
pub(crate) fn relative_key_(root: &Path, file: &Path) -> Result<String, String> {
    let relative = file
        .strip_prefix(root)
        .map_err(|_| format!("文件 {} 不在扫描根 {} 内", file.display(), root.display()))?;
    let mut key = String::new();
    for (index, component) in relative.components().enumerate() {
        let Some(text) = component.as_os_str().to_str() else {
            return Err(format!("路径不是有效 UTF-8：{}", file.display()));
        };
        if index > 0usize {
            key.push('/');
        }
        key.push_str(text);
    }
    if key.is_empty() {
        return Err(format!("文件路径为空：{}", file.display()));
    }
    Ok(key)
}

/// 在 compio 阻塞线程池上执行同步操作。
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
fn version_meta_<A: Allocator + Clone>(
    root: &Path,
    git: Option<&cqb_rs_scan::GitInfo>,
    commit: Option<String>,
    parent: Option<String>,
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
        commit: commit.map(|commit| AbsString::from_str_in(&commit, A::clone(alloc))),
        parent: parent.map(|parent| AbsString::from_str_in(&parent, A::clone(alloc))),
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
    keys: &[String],
) -> Result<Vec<(String, Option<String>)>, String> {
    let mut out = Vec::new();
    for key in keys {
        let path = root.join(key);
        match compio::fs::read(&path).await {
            Ok(bytes) => {
                let text = String::from_utf8(bytes)
                    .map_err(|error| format!("源文件 {key} 不是有效 UTF-8：{error}"))?;
                out.push((key.clone(), Some(text)));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                out.push((key.clone(), None));
            }
            Err(error) => return Err(format!("读取 {key} 失败：{error}")),
        }
    }
    Ok(out)
}

/// 同步读取基线版本中的文件内容。
fn read_base_contents_(
    root: &Path,
    revision: &str,
    keys: &[String],
) -> Result<Vec<(String, Option<String>)>, String> {
    let mut out = Vec::new();
    for key in keys {
        out.push((
            key.clone(),
            git_show_file(root, revision, key)?,
        ));
    }
    Ok(out)
}

/// 用内存中的文件内容构造扫描器。
async fn scanner_with_contents_(
    root: &Path,
    contents: &[(String, Option<String>)],
    alloc: ScanAlloc,
) -> Result<Scanner<ScanAlloc>, String> {
    let mut scanner = Scanner::new_in_async(root, alloc)
        .await
        .map_err(|error| error.to_string())?;
    for (key, content) in contents {
        if let Some(source) = content {
            scanner
                .set_file(Path::new(key), source)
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
    git: Option<&cqb_rs_scan::GitInfo>,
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
        git.and_then(|info| info.commit.clone()),
        git.and_then(|info| info.parent.clone()),
        git.map(|info| info.dirty).unwrap_or(true),
        check.status,
        alloc,
    );
    let mut snapshot = snapshot_from_scanner_(&scanner, meta, check.diagnostics, alloc);
    trim_snapshot_(&mut snapshot, resolved.range_, alloc);
    let request = IndexRequest::Snapshot(snapshot);
    let response = http::send_index_request_(&args.socket_, &request).await?;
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
    git: &cqb_rs_scan::GitInfo,
    target_keys: &BTreeSet<String>,
) -> Result<(), String> {
    let base_ref = args.base_.as_deref().unwrap_or("HEAD");
    let root = args.root_.clone();
    let base_ref_owned = base_ref.to_string();
    let base_commit = run_blocking_(move || git_rev_parse(&root, &base_ref_owned)).await?;
    let root = args.root_.clone();
    let base_ref_owned = base_ref.to_string();
    let dirty_paths = run_blocking_(move || {
        git_changed_files(&root, Some(&base_ref_owned))
    })
    .await?;
    let relevant_dirty: Vec<String> = dirty_paths
        .into_iter()
        .filter(|key| key.ends_with(".rs"))
        .filter(|key| {
            target_keys.contains(key)
                || scope::key_in_roots_(&args.root_, key, &resolved.roots_)
        })
        .collect();

    let check = run_check_(args, alloc).await?;
    let base_meta = version_meta_(
        &args.root_,
        Some(git),
        Some(base_commit.clone()),
        None,
        true,
        CheckStatus::Skipped,
        alloc,
    );
    let head_meta = version_meta_(
        &args.root_,
        Some(git),
        git.commit.clone(),
        git.parent.clone(),
        git.dirty,
        check.status,
        alloc,
    );

    let old_base = {
        let root = args.root_.clone();
        let revision = base_commit.clone();
        let keys = relevant_dirty.clone();
        run_blocking_(move || read_base_contents_(&root, &revision, &keys)).await?
    };
    let new_current = read_current_contents_(&args.root_, &relevant_dirty).await?;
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
        let old_keys_set: BTreeSet<String> = target_keys
            .iter()
            .cloned()
            .chain(relevant_dirty.iter().cloned())
            .collect();
        let old_keys: Vec<String> = old_keys_set.into_iter().collect();
        let old_base = {
            let root = args.root_.clone();
            let revision = base_commit.clone();
            let keys = old_keys;
            run_blocking_(move || read_base_contents_(&root, &revision, &keys)).await?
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
    let response = http::send_index_request_(&args.socket_, &request).await?;
    eprintln!(
        "rs_scan: 已提交增量版本 {}（{} 个变化）",
        response.version.id, response.applied
    );
    Ok(())
}

