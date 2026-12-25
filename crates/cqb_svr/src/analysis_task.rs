//! cqb_svr 在独立线程中执行 cqb_graph 分析任务。

use std::{
    collections::BTreeMap,
    fs,
    process::{Command, Stdio},
    sync::{Arc, Mutex, atomic::Ordering},
    thread,
    time::Duration,
};

use crate::{
    jobs::{JobState_, JobTask_, update_job_},
    util::now_secs_,
};

/// 执行一个异步分析任务（在独立 worker 线程中运行 cqb_graph）。
pub(super) fn run_analysis_task_(
    task_: &JobTask_,
    jobs_: &Arc<Mutex<BTreeMap<String, JobState_>>>,
) {
    if task_.cancel_.load(Ordering::Relaxed) {
        update_job_(jobs_, &task_.job_id_, |state| {
            state.status_ = "cancelled".to_string();
            state.finished_at_ = Some(now_secs_());
        });
        let _ = fs::remove_file(&task_.params_path_);
        if let Some(path) = &task_.contract_path_ {
            let _ = fs::remove_file(path);
        }
        return;
    }
    update_job_(jobs_, &task_.job_id_, |state| {
        state.status_ = "running".to_string();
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
            update_job_(jobs_, &task_.job_id_, |state| {
                state.status_ = "failed".to_string();
                state.error_ = Some(format!(
                    "无法启动 cqb_graph {}：{error}",
                    task_.cqb_graph_.display()
                ));
                state.finished_at_ = Some(now_secs_());
            });
            let _ = fs::remove_file(&task_.params_path_);
            if let Some(path) = &task_.contract_path_ {
                let _ = fs::remove_file(path);
            }
            return;
        }
    };
    let exit_status = loop {
        if task_.cancel_.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            update_job_(jobs_, &task_.job_id_, |state| {
                state.status_ = "cancelled".to_string();
                state.finished_at_ = Some(now_secs_());
            });
            let _ = fs::remove_file(&task_.params_path_);
            if let Some(path) = &task_.contract_path_ {
                let _ = fs::remove_file(path);
            }
            return;
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(Duration::from_millis(100)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                update_job_(jobs_, &task_.job_id_, |state| {
                    state.status_ = "failed".to_string();
                    state.error_ = Some(format!("等待 cqb_graph 失败：{error}"));
                    state.finished_at_ = Some(now_secs_());
                });
                let _ = fs::remove_file(&task_.params_path_);
                if let Some(path) = &task_.contract_path_ {
                    let _ = fs::remove_file(path);
                }
                return;
            }
        }
    };
    let _ = fs::remove_file(&task_.params_path_);
    if let Some(path) = &task_.contract_path_ {
        let _ = fs::remove_file(path);
    }
    if task_.cancel_.load(Ordering::Relaxed) {
        update_job_(jobs_, &task_.job_id_, |state| {
            state.status_ = "cancelled".to_string();
            state.finished_at_ = Some(now_secs_());
        });
        return;
    }
    if exit_status.success()
        && task_.json_path_.exists()
        && task_.sarif_path_.exists()
    {
        update_job_(jobs_, &task_.job_id_, |state| {
            state.status_ = "succeeded".to_string();
            state.progress_ = 100u8;
            state.finished_at_ = Some(now_secs_());
        });
    } else {
        update_job_(jobs_, &task_.job_id_, |state| {
            state.status_ = "failed".to_string();
            state.error_ = Some(format!(
                "cqb_graph 退出码 {:?}",
                exit_status.code()
            ));
            state.finished_at_ = Some(now_secs_());
        });
    }
}
