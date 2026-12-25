//! cqb_svr 在独立线程中执行 cqb_graph 分析任务。

use core::alloc::AllocatorClone;
use std::{
    fs,
    process::{Command, Stdio},
    sync::atomic::Ordering,
    thread,
    time::Duration,
};

use abs_str::String as AbsString;

use crate::{
    jobs::{JobTask_, JobsMap_, update_job_},
    util::now_secs_,
};

/// 删除任务临时参数与契约文件。
fn cleanup_task_<A: AllocatorClone>(task_: &JobTask_<A>) {
    let _ = fs::remove_file(&task_.params_path_);
    if let Some(path) = &task_.contract_path_ {
        let _ = fs::remove_file(path);
    }
}

/// 把任务标记为取消并写入结束时间。
fn mark_cancelled_<A: AllocatorClone>(
    task_: &JobTask_<A>,
    jobs_: &JobsMap_<A>,
    alloc_: &A,
) {
    update_job_(jobs_, task_.job_id_.as_str(), |state| {
        state.status_ = AbsString::from_str_in("cancelled", A::clone(alloc_));
        state.finished_at_ = Some(now_secs_());
    });
}

/// 执行一个异步分析任务（在独立 worker 线程中运行 cqb_graph）。
pub(super) fn run_analysis_task_<A>(
    task_: &JobTask_<A>,
    jobs_: &JobsMap_<A>,
    alloc_: &A,
) where
    A: AllocatorClone,
{
    if task_.cancel_.load(Ordering::Relaxed) {
        mark_cancelled_(task_, jobs_, alloc_);
        cleanup_task_(task_);
        return;
    }
    update_job_(jobs_, task_.job_id_.as_str(), |state| {
        state.status_ = AbsString::from_str_in("running", A::clone(alloc_));
        state.progress_ = 5u8;
        state.started_at_ = Some(now_secs_());
    });
    let mut command = Command::new(&task_.cqb_graph_);
    command
        .arg("--socket")
        .arg(&task_.socket_)
        .arg("--no-svg")
        .arg("--report")
        .arg(&task_.json_path_)
        .arg("--format")
        .arg("both")
        .arg("--params")
        .arg(&task_.params_path_)
        .arg("--rev")
        .arg(format!("v{}", task_.version_id_));
    if let Some(contract) = &task_.contract_path_ {
        command.arg("--contract").arg(contract);
    }
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            update_job_(jobs_, task_.job_id_.as_str(), |state| {
                state.status_ = AbsString::from_str_in("failed", A::clone(alloc_));
                state.error_ = Some(AbsString::from_str_in(
                    &format!(
                        "无法启动 cqb_graph {}：{error}",
                        task_.cqb_graph_.display()
                    ),
                    A::clone(alloc_),
                ));
                state.finished_at_ = Some(now_secs_());
            });
            cleanup_task_(task_);
            return;
        }
    };
    let exit_status = loop {
        if task_.cancel_.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            mark_cancelled_(task_, jobs_, alloc_);
            cleanup_task_(task_);
            return;
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(Duration::from_millis(100)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                update_job_(jobs_, task_.job_id_.as_str(), |state| {
                    state.status_ = AbsString::from_str_in("failed", A::clone(alloc_));
                    state.error_ = Some(AbsString::from_str_in(
                        &format!("等待 cqb_graph 失败：{error}"),
                        A::clone(alloc_),
                    ));
                    state.finished_at_ = Some(now_secs_());
                });
                cleanup_task_(task_);
                return;
            }
        }
    };
    cleanup_task_(task_);
    if task_.cancel_.load(Ordering::Relaxed) {
        mark_cancelled_(task_, jobs_, alloc_);
        return;
    }
    if exit_status.success()
        && task_.json_path_.exists()
        && task_.sarif_path_.exists()
    {
        update_job_(jobs_, task_.job_id_.as_str(), |state| {
            state.status_ = AbsString::from_str_in("succeeded", A::clone(alloc_));
            state.progress_ = 100u8;
            state.finished_at_ = Some(now_secs_());
        });
    } else {
        update_job_(jobs_, task_.job_id_.as_str(), |state| {
            state.status_ = AbsString::from_str_in("failed", A::clone(alloc_));
            state.error_ = Some(AbsString::from_str_in(
                &format!("cqb_graph 退出码 {:?}", exit_status.code()),
                A::clone(alloc_),
            ));
            state.finished_at_ = Some(now_secs_());
        });
    }
}
