//! rs_scan 命令行参数解析。

use std::{alloc::Global, path::PathBuf};

use abs_str::String as AbsString;
use cqb_core::indexing::{ScanRange, ScanScope};

// CLI 边界：参数解析发生在 arena allocator 创建之前，命令行文本、--base 版本名与
// OS 路径保留 std `String` / `PathBuf`，扫描范围沿用 `ScanScope<Global>`。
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
pub(crate) fn parse_args_<I: Iterator<Item = String>>(iter: I) -> Result<Args, String> {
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
    let mut iter = iter;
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


#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：行号与字节范围解析接受合法闭区间并拒绝非法输入。
    /// Test goal: line and byte range parsing accepts valid closed intervals and rejects
    /// invalid input.
    ///
    /// - 手段：调用 `parse_lines_` 与 `parse_bytes_` 解析 `"3-5"`、`"1-4"` 及非法字符串。
    /// - 判定：合法输入返回对应范围；非法输入返回 `Err`。
    /// - Method: call `parse_lines_` and `parse_bytes_` with `"3-5"`, `"1-4"` and invalid
    ///   strings.
    /// - Verdict: valid inputs return the expected ranges; invalid inputs return `Err`.
    #[test]
    fn range_parsers_validate_intervals_() {
        assert_eq!(
            parse_lines_("3-5").expect("行范围应解析成功"),
            ScanRange::Lines { start: 3, end: 5 }
        );
        assert_eq!(
            parse_bytes_("1-4").expect("字节范围应解析成功"),
            ScanRange::Bytes { start: 1, end: 4 }
        );
        assert!(parse_lines_("0-1").is_err());
        assert!(parse_lines_("5-3").is_err());
        assert!(parse_lines_("x").is_err());
        assert!(parse_bytes_("4-1").is_err());
    }

    /// 测试目标：参数解析识别扫描范围、增量选项与错误组合。
    /// Test goal: argument parsing recognizes scan scope, incremental options and invalid
    /// combinations.
    ///
    /// - 手段：用合成的参数迭代器调用 `parse_args_`，覆盖完整增量参数与缺少 `--socket`、
    ///   多个范围、`--base` 无 `--incremental` 等错误。
    /// - 判定：合法参数得到预期字段；错误组合与缺少参数返回 `Err`。
    /// - Method: call `parse_args_` with synthetic argument iterators for a full incremental
    ///   invocation and for missing `--socket`, multiple scopes and `--base` without
    ///   `--incremental`.
    /// - Verdict: valid arguments produce the expected fields; invalid combinations and
    ///   missing values return `Err`.
    #[test]
    fn parse_args_handles_scope_and_incremental_options_() {
        let args = parse_args_(
            [
                "--socket",
                "/tmp/cqb.uds",
                "--root",
                "/tmp/repo",
                "--cargo",
                "Cargo.toml",
                "--once",
                "--incremental",
                "--base",
                "HEAD",
                "--no-check",
            ]
            .into_iter()
            .map(str::to_string),
        )
        .expect("参数应解析成功");
        assert_eq!(args.socket_, PathBuf::from("/tmp/cqb.uds"));
        assert_eq!(args.root_, PathBuf::from("/tmp/repo"));
        assert!(args.once_);
        assert!(args.incremental_);
        assert_eq!(args.base_.as_deref(), Some("HEAD"));
        assert!(args.no_check_);
        assert!(parser_err_(
            ["--root", "/tmp/repo", "--cargo", "Cargo.toml"]
                .into_iter()
                .map(str::to_string)
        )
        .contains("缺少 --socket"));
        let iterator = || {
            [
                "--socket",
                "/tmp/cqb.uds",
                "--cargo",
                "Cargo.toml",
                "--dir",
                "src",
            ]
            .into_iter()
            .map(str::to_string)
        };
        assert!(parse_args_(iterator()).is_err());
        let iterator = || {
            [
                "--socket",
                "/tmp/cqb.uds",
                "--cargo",
                "Cargo.toml",
                "--base",
                "HEAD",
            ]
            .into_iter()
            .map(str::to_string)
        };
        assert!(parse_args_(iterator()).is_err());
        let mut next = ["a"].into_iter().map(str::to_string);
        assert_eq!(next_value_(&mut next, "--x").expect("取值应成功"), "a");
        assert!(next_value_(&mut next, "--x").is_err());
    }

    /// 辅助函数：把参数解析错误转为文本，便于断言错误信息。
    fn parser_err_(iter: impl Iterator<Item = String>) -> String {
        parse_args_(iter).err().unwrap_or_default()
    }
}
