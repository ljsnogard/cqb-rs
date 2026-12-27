//! rs_scan 可执行入口：初始化/增量扫描并推送版本化快照或增量到 cqb_svr。
//!
//! 初始化模式解析扫描范围内的全部文件并提交完整快照；增量模式用
//! `git diff --name-only` 确定脏文件，用 `cargo check --message-format=json` 收集
//! 构建诊断与检查状态，并对仅文档/标签变化的脏文件走局部差分，其余情况升级为
//! 全量重算后提交相对基线版本的增量。

#![feature(allocator_ext, btreemap_alloc)]

extern crate alloc;

mod cli;
mod http;
mod run;
mod scope;

use std::{
    alloc::Global,
    collections::BTreeSet,
    process::ExitCode,
};

use bumplist_alloc::{BigPage, BumpListAlloc, PageSize};
use cqb_rs_scan::git_info_with;

use crate::{
    cli::{Args, parse_args_},
    run::{relative_key_, run_blocking_, run_init_, run_incremental_},
};

/// rs_scan 使用的 arena allocator。
///
/// @ability scan
/// @domain allocator
/// @layer acquisition_layer
pub(crate) type ScanAlloc = BumpListAlloc<BigPage>;

/// 解析扫描范围、扫描并提交。
async fn run_async_(args: Args) -> Result<(), String> {
    let alloc: ScanAlloc = BumpListAlloc::with_big_page(Global, PageSize::P64K)
        .map_err(|error| format!("创建 BumpListAlloc 失败：{error}"))?;
    let resolved = scope::resolve_scope_(&args.root_, &args.scope_).await?;
    let mut target_keys = BTreeSet::new_in(alloc.clone());
    for file in &resolved.files_ {
        target_keys.insert(relative_key_(&args.root_, file, &alloc)?);
    }
    let root = args.root_.clone();
    let git_alloc = alloc.clone();
    let git = run_blocking_(move || {
        git_info_with(&root, git_alloc).map_err(|error| error.to_string())
    })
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
    let args = match parse_args_(std::env::args().skip(1usize)) {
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
