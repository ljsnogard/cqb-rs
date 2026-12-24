//! rs_scan 可执行入口：按扫描范围解析文件、扫描并推送索引更新到 cqb_svr。

extern crate alloc;

mod http;
mod scope;

use alloc::vec::Vec as AllocVec;
use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::ExitCode,
};

use abs_str::String as AbsString;
use bumplist_alloc::{BigPage, BumpListAlloc, PageSize};
use cqb_core::indexing::{DeclSnapshot, IndexOp, ScanRange, ScanScope};
use cqb_rs_scan::{
    Scanner,
    protocol::{index_ops_between_in_range, snapshots_of_outline},
};

/// rs_scan 使用的 arena allocator。
type ScanAlloc = BumpListAlloc<BigPage>;

/// 命令行参数。
struct Args {
    /// 扫描根（绝对路径）。
    root_: PathBuf,
    /// cqb_svr 的 UDS 路径。
    socket_: PathBuf,
    /// 扫描范围。
    scope_: ScanScope<Global>,
    /// 推送完初始索引后立即退出。
    once_: bool,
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
            "--help" | "-h" => {
                return Err(
                    "用法: rs_scan --socket <uds> [--root <dir>] (--cargo <Cargo.toml> | --dir <dir> | --file <rs> [--lines a-b | --bytes a-b]) [--once]"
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

/// 解析扫描范围、扫描并提交索引操作。
async fn run_async_(args: Args) -> Result<(), String> {
    let alloc: ScanAlloc = BumpListAlloc::with_big_page(Global, PageSize::P64K)
        .map_err(|error| format!("创建 BumpListAlloc 失败：{error}"))?;
    let resolved = scope::resolve_scope_(&args.root_, &args.scope_).await?;
    let mut target_keys = BTreeSet::new();
    for file in &resolved.files_ {
        target_keys.insert(relative_key_(&args.root_, file)?);
    }

    let mut scanner = Scanner::new_in_async(&args.root_, alloc.clone())
        .await
        .map_err(|error| error.to_string())?;

    // 记录扫描范围内旧快照，用于计算声明级变化。
    let mut old_map: BTreeMap<String, AllocVec<DeclSnapshot<ScanAlloc>, ScanAlloc>> =
        BTreeMap::new();
    for outline in scanner.outlines() {
        let key = outline.path.as_str().to_owned();
        let in_scope =
            target_keys.contains(&key) || scope::key_in_roots_(&args.root_, &key, &resolved.roots_);
        if in_scope {
            old_map.insert(key, snapshots_of_outline(outline, &alloc));
        }
    }

    scanner
        .scan_all_async(&resolved.files_)
        .await
        .map_err(|error| error.to_string())?;

    let mut new_map: BTreeMap<String, AllocVec<DeclSnapshot<ScanAlloc>, ScanAlloc>> =
        BTreeMap::new();
    for outline in scanner.outlines() {
        let key = outline.path.as_str();
        if target_keys.contains(key) {
            new_map.insert(key.to_owned(), snapshots_of_outline(outline, &alloc));
        }
    }

    let mut ops: AllocVec<IndexOp<ScanAlloc>, ScanAlloc> = AllocVec::new_in(alloc.clone());
    for key in &target_keys {
        let old = old_map
            .get(key)
            .map(|snapshots| snapshots.as_slice())
            .unwrap_or(&[]);
        let new = new_map
            .get(key)
            .map(|snapshots| snapshots.as_slice())
            .unwrap_or(&[]);
        for op in index_ops_between_in_range(old, new, resolved.range_, &alloc) {
            ops.push(op);
        }
    }
    for key in old_map.keys() {
        if !target_keys.contains(key) && scope::key_in_roots_(&args.root_, key, &resolved.roots_) {
            ops.push(IndexOp::RemoveFile(AbsString::from_str_in(
                key,
                alloc.clone(),
            )));
        }
    }

    let response = http::send_index_update_(&args.socket_, &ops, &alloc).await?;
    eprintln!("rs_scan: 已提交 {} 条索引操作", response.applied);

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
