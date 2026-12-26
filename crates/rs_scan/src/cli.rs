//! rs_scan 命令行参数解析。

use std::{alloc::Global, path::PathBuf};

use abs_str::String as AbsString;
use cqb_core::indexing::{ScanRange, ScanScope};

/// 命令行参数。
///
/// @ability report
/// @domain command
/// @layer reporting_layer
pub(crate) struct Args {
    /// 扫描根（绝对路径）。
    pub(crate) root_: PathBuf,
    /// cqb_svr 的 UDS 路径。
    pub(crate) socket_: PathBuf,
    /// 扫描范围。
    pub(crate) scope_: ScanScope<Global>,
    /// 提交完后立即退出。
    pub(crate) once_: bool,
    /// 是否运行增量扫描。
    pub(crate) incremental_: bool,
    /// 增量扫描的基线版本。
    pub(crate) base_: Option<String>,
    /// 跳过 cargo check。
    pub(crate) no_check_: bool,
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
pub(crate) fn parse_args_() -> Result<Args, String> {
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

