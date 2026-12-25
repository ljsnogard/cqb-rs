//! rs_scan 可执行入口：初始化/增量扫描并推送版本化快照或增量到 cqb_svr。
//!
//! 初始化模式解析扫描范围内的全部文件并提交完整快照；增量模式用
//! `git diff --name-only` 确定脏文件，用 `cargo check --message-format=json` 收集
//! 构建诊断与检查状态，并对仅文档/标签变化的脏文件走局部差分，其余情况升级为
//! 全量重算后提交相对基线版本的增量。

extern crate alloc;

mod http;
mod scope;

use alloc::vec::Vec as AllocVec;
use core::alloc::Allocator;
use std::{
    alloc::Global,
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::ExitCode,
    time::{SystemTime, UNIX_EPOCH},
};

use abs_str::String as AbsString;
use bumplist_alloc::{BigPage, BumpListAlloc, PageSize};
use compio::runtime::spawn_blocking;
use cqb_core::indexing::{
    CheckDiagnostic, CheckStatus, IndexRequest, ScanRange, ScanScope, Snapshot, SourceSpan,
    SymbolChange, VersionMeta, delta_from_snapshots, diff_relations, diff_symbols,
};
use cqb_rs_scan::{
    CheckRun, Scanner,
    git_changed_files, git_info, git_rev_parse, git_show_file, run_cargo_check,
    protocol::snapshot_of_outlines_ref,
};

/// rs_scan 使用的 arena allocator。
///
/// @ability scan
/// @domain rs_scan_scan_allocator
/// @layer rs_scan_scan_layer
type ScanAlloc = BumpListAlloc<BigPage>;

/// 命令行参数。
///
/// @ability report
/// @domain rs_scan_report_command
/// @layer rs_scan_report_layer
struct Args {
    /// 扫描根（绝对路径）。
    root_: PathBuf,
    /// cqb_svr 的 UDS 路径。
    socket_: PathBuf,
    /// 扫描范围。
    scope_: ScanScope<Global>,
    /// 提交完后立即退出。
    once_: bool,
    /// 是否运行增量扫描。
    incremental_: bool,
    /// 增量扫描的基线版本。
    base_: Option<String>,
    /// 跳过 cargo check。
    no_check_: bool,
}

/// 读取一个需要值的选项。
fn next_value_(iter: &mut impl Iterator<Item = String>, name: &str) -> Result<String, String> {
    iter.next().ok_or_else(|| format!("选项 {name} 缺少参数"))
}

/// 解析 `a-b` 形式的闭区间行号。
fn parse_lines_(text: &str) -> Result<ScanRange, String> {
    let (start, end) = text
        .split_once('-')
        .ok_or_else(|| format!("行范围必须形如 start-end：{text}"))?;
    let start = start
        .parse::<u32>()
        .map_err(|error| format!("行号非法：{error}"))?;
    let end = end
        .parse::<u32>()
        .map_err(|error| format!("行号非法：{error}"))?;
    if start == 0u32 || end < start {
        return Err(format!("行范围非法：{text}"));
    }
    Ok(ScanRange::Lines { start, end })
}

/// 解析 `a-b` 形式的字节范围。
fn parse_bytes_(text: &str) -> Result<ScanRange, String> {
    let (start, end) = text
        .split_once('-')
        .ok_or_else(|| format!("字节范围必须形如 start-end：{text}"))?;
    let start = start
        .parse::<u64>()
        .map_err(|error| format!("字节偏移非法：{error}"))?;
    let end = end
        .parse::<u64>()
        .map_err(|error| format!("字节偏移非法：{error}"))?;
    if end < start {
        return Err(format!("字节范围非法：{text}"));
    }
    Ok(ScanRange::Bytes { start, end })
}

/// 解析命令行参数。
fn parse_args_() -> Result<Args, String> {
    let mut root: Option<PathBuf> = None;
    let mut socket: Option<PathBuf> = None;
    let mut cargo: Option<String> = None;
    let mut dir: Option<String> = None;
    let mut file: Option<String> = None;
    let mut lines: Option<ScanRange> = None;
    let mut bytes: Option<ScanRange> = None;
    let mut once = false;
    let mut incremental = false;
    let mut base: Option<String> = None;
    let mut no_check = false;
    let mut iter = std::env::args().skip(1usize);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--root" => root = Some(PathBuf::from(next_value_(&mut iter, "--root")?)),
            "--socket" => socket = Some(PathBuf::from(next_value_(&mut iter, "--socket")?)),
            "--cargo" => cargo = Some(next_value_(&mut iter, "--cargo")?),
            "--dir" => dir = Some(next_value_(&mut iter, "--dir")?),
            "--file" => file = Some(next_value_(&mut iter, "--file")?),
            "--lines" => lines = Some(parse_lines_(&next_value_(&mut iter, "--lines")?)?),
            "--bytes" => bytes = Some(parse_bytes_(&next_value_(&mut iter, "--bytes")?)?),
            "--once" => once = true,
            "--init" => incremental = false,
            "--incremental" => incremental = true,
            "--base" => base = Some(next_value_(&mut iter, "--base")?),
            "--no-check" => no_check = true,
            "--help" | "-h" => {
                return Err(
                    "用法: rs_scan --socket <uds> [--root <dir>] (--cargo <Cargo.toml> | --dir <dir> | --file <rs> [--lines a-b | --bytes a-b]) [--init|--incremental [--base <rev>]] [--no-check] [--once]"
                        .to_string(),
                );
            }
            other => return Err(format!("未知参数：{other}")),
        }
    }
    let socket = socket.ok_or_else(|| "缺少 --socket 参数".to_string())?;
    let root = root.unwrap_or_else(|| PathBuf::from("."));
    let root = if root.is_absolute() {
        root
    } else {
        std::env::current_dir()
            .map_err(|error| format!("获取当前目录失败：{error}"))?
            .join(root)
    };
    let scope_count =
        usize::from(cargo.is_some()) + usize::from(dir.is_some()) + usize::from(file.is_some());
    if scope_count != 1usize {
        return Err("必须且只能指定 --cargo、--dir、--file 之一".into());
    }
    if lines.is_some() && bytes.is_some() {
        return Err("--lines 与 --bytes 不能同时使用".into());
    }
    if base.is_some() && !incremental {
        return Err("--base 只能与 --incremental 一起使用".into());
    }
    let scope = if let Some(manifest) = cargo {
        ScanScope::Cargo(AbsString::from_str_in(&manifest, Global))
    } else if let Some(path) = dir {
        ScanScope::Directory(AbsString::from_str_in(&path, Global))
    } else {
        let path = file.expect("scope_count 已保证 file 存在");
        let range = lines.or(bytes).unwrap_or(ScanRange::Whole);
        ScanScope::File {
            path: AbsString::from_str_in(&path, Global),
            range,
        }
    };
    Ok(Args {
        root_: root,
        socket_: socket,
        scope_: scope,
        once_: once,
        incremental_: incremental,
        base_: base,
        no_check_: no_check,
    })
}

/// 把文件绝对路径转换为 Scanner 使用的相对路径键。
fn relative_key_(root: &Path, file: &Path) -> Result<String, String> {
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
async fn run_blocking_<T: Send + 'static>(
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
async fn run_init_(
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
async fn run_incremental_(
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

/// 解析扫描范围、扫描并提交。
async fn run_async_(args: Args) -> Result<(), String> {
    let alloc: ScanAlloc = BumpListAlloc::with_big_page(Global, PageSize::P64K)
        .map_err(|error| format!("创建 BumpListAlloc 失败：{error}"))?;
    let resolved = scope::resolve_scope_(&args.root_, &args.scope_).await?;
    let mut target_keys = BTreeSet::new();
    for file in &resolved.files_ {
        target_keys.insert(relative_key_(&args.root_, file)?);
    }
    let root = args.root_.clone();
    let git = run_blocking_(move || git_info(&root).map_err(|error| error.to_string()))
        .await
        .ok();
    if args.incremental_ {
        let Some(git) = git.as_ref() else {
            return Err("增量扫描需要 git 仓库".into());
        };
        run_incremental_(&args, &alloc, &resolved, git, &target_keys).await?;
    } else {
        run_init_(&args, &alloc, &resolved, git.as_ref()).await?;
    }
    if !args.once_ {
        std::future::pending::<()>().await;
    }
    Ok(())
}

/// 程序入口。
fn main() -> ExitCode {
    let args = match parse_args_() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("rs_scan: {error}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match compio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("rs_scan: 创建 compio 运行时失败：{error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run_async_(args)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rs_scan: {error}");
            ExitCode::FAILURE
        }
    }
}
